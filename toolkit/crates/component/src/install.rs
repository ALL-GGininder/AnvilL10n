//! 安裝元件（計畫 3.2）：全部核對正確才改名成正式的資料夾，中途失敗時正式的資料夾不會出現。
//!
//! 進行中的東西都放在 `components/` 裡以「.」開頭的資料夾，下次啟動時由 [`clean`] 清掉。

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread::sleep;
use std::time::Duration;

use sha2::{Digest, Sha256};
use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, GetDiskFreeSpaceExW};
use zip::ZipArchive;

use crate::download::{download, wide};
use crate::{Home, Lock, Manifest};

const MANIFEST: &str = "component.json";
/// `component.json` 最大多少；真的元件約幾百 KB。
const MANIFEST_LIMIT: u64 = 16 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallError {
    /// 需要與剩下的位元組；寫到一半才滿的時候不知道，都是 0。
    NoSpace {
        need: u64,
        free: u64,
    },
    Download(String),
    /// 網址上沒有這個檔案；內容是檔名。
    NotPublished(String),
    /// 本機的檔案不是這一版發佈的那一個。
    OtherFile {
        name: String,
        wanted: String,
    },
    /// 內容和記錄的 SHA-256 不同；內容是哪個檔案。
    WrongHash(String),
    /// 少了檔案、`component.json` 損壞、版本或協定不合。
    Unusable(String),
    /// 已安裝的那一份正在使用，移不開。
    InUse,
    /// 另一個視窗正在安裝。
    Busy,
    NoAddress,
    Write(String),
}

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mb = |bytes: &u64| bytes.div_ceil(1 << 20);
        match self {
            Self::NoSpace { need: 0, .. } => write!(f, "磁碟空間不足。請清出空間後再按一次安裝。"),
            Self::NoSpace { need, free } => write!(
                f,
                "磁碟空間不足：需要 {} MB，只剩 {} MB。請清出空間後再按一次安裝。",
                mb(need),
                free / (1 << 20)
            ),
            Self::Download(reason) => write!(f, "下載沒有完成（{reason}）。請確認網路連線後再按一次安裝。"),
            Self::NotPublished(name) => write!(
                f,
                "發佈頁上找不到「{name}」（伺服器回應 404），可能還沒公開或已經移走。請晚一點再試；已經有這個檔案時，可以從本機壓縮檔安裝。"
            ),
            Self::OtherFile { name, wanted } => write!(
                f,
                "「{name}」和這一版需要的檔案不同，可能是別的版本，或下載不完整，所以沒有安裝。請選從發佈頁下載的「{wanted}」。"
            ),
            Self::WrongHash(name) => {
                write!(f, "「{name}」的內容和發佈的不同，可能下載不完整或被改過，所以沒有安裝。請再安裝一次。")
            }
            Self::Unusable(reason) => write!(f, "這一份元件不能安裝：{reason}。請重新取得元件後再安裝。"),
            Self::InUse => {
                write!(
                    f,
                    "已安裝的地圖翻譯正在使用中，所以沒有更換。請先關閉 Agent（例如 Claude Code），再按一次安裝。"
                )
            }
            Self::Busy => write!(f, "另一個 AnvilKit 視窗正在安裝。請等它完成。"),
            Self::NoAddress => write!(f, "這個測試版還沒有下載網址。請從本機的元件壓縮檔或資料夾安裝。"),
            Self::Write(reason) => write!(f, "寫入檔案時失敗（{reason}）。請關閉其他程式後再按一次安裝。"),
        }
    }
}

impl std::error::Error for InstallError {}

type Result<T> = std::result::Result<T, InstallError>;

pub enum Source<'a> {
    /// 主程式內建的網址。
    Download,
    /// 本機的 zip；發佈版只收內容和 `Lock::sha256` 相同的那一個。測試版也可以是資料夾。
    Local(&'a Path),
}

pub struct Installer<'a> {
    pub home: &'a Home,
    pub lock: &'a Lock,
    /// 進度：正在做什麼、百分比。
    pub report: &'a dyn Fn(&str, u8),
    /// 磁碟剩下多少空間；測試時可以換掉。
    pub free: fn(&Path) -> io::Result<u64>,
}

impl<'a> Installer<'a> {
    pub fn new(home: &'a Home, lock: &'a Lock, report: &'a dyn Fn(&str, u8)) -> Self {
        Self { home, lock, report, free: free_space }
    }

    /// 安裝；已經有一份時，核對完成後才換掉。
    pub fn install(&self, source: Source) -> Result<()> {
        let components = self.home.components();
        fs::create_dir_all(&components).map_err(write_error)?;
        let _lock = lock(&components).ok_or(InstallError::Busy)?;
        let work = Work::new(&components)?;
        let ready = work.0.join("ready");
        match source {
            Source::Local(path) if path.is_dir() && self.lock.sha256.is_empty() => {
                self.unpack(&mut Folder(path), &ready, 0)?;
            }
            Source::Local(path) => self.unpack(&mut Archive::open(self.open_local(path)?)?, &ready, 0)?,
            Source::Download => {
                let file = work.0.join("download.zip");
                self.fetch(&file)?;
                let file = File::open(&file).map_err(write_error)?;
                self.unpack(&mut Archive::open(file)?, &ready, 70)?;
            }
        }
        (self.report)("完成安裝", 99);
        self.swap(&ready, &components)
    }

    /// 打開本機的 zip，並確認它就是發佈的那一個。安裝期間別的程式不能改它。
    fn open_local(&self, path: &Path) -> Result<File> {
        let shown = |e: io::Error| InstallError::Unusable(format!("打不開「{}」（{e}）", path.display()));
        let mut file = OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(path).map_err(shown)?;
        if self.lock.sha256.is_empty() {
            return Ok(file);
        }
        (self.report)("正在核對", 0);
        let mut hash = Hashing::new(io::sink());
        // 大小不同就不必讀完。
        if file.metadata().map_err(shown)?.len() == self.lock.size {
            io::copy(&mut file, &mut hash).map_err(shown)?;
        }
        if hash.finish() != self.lock.sha256.to_lowercase() {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            return Err(InstallError::OtherFile { name, wanted: self.lock.file_name().into() });
        }
        file.rewind().map_err(shown)?;
        Ok(file)
    }

    fn fetch(&self, file: &Path) -> Result<()> {
        let Lock { url, sha256, size, .. } = self.lock;
        if url.is_empty() {
            return Err(InstallError::NoAddress);
        }
        // 解開後通常是 3 倍大；下載完會再依實際大小檢查一次。
        self.check_space(file, size * 4)?;
        let mut out = Hashing::new(File::create(file).map_err(write_error)?);
        let report = |done: u64| (self.report)("正在下載", (done * 70 / size.max(&1)).min(70) as u8);
        report(0);
        let received = download(url, &mut out, *size, &report).map_err(|e| match e.kind() {
            io::ErrorKind::StorageFull => write_error(e),
            io::ErrorKind::NotFound => InstallError::NotPublished(self.lock.file_name().into()),
            _ => InstallError::Download(e.to_string()),
        })?;
        if received != *size {
            return Err(InstallError::Download(format!("收到 {received} 位元組，應該是 {size}")));
        }
        if out.finish() != sha256.to_lowercase() {
            Err(InstallError::WrongHash("下載的檔案".into()))
        } else {
            Ok(())
        }
    }

    /// 只取出清單裡的檔案，逐一核對雜湊。進度從 `from` 到 98。
    fn unpack(&self, package: &mut dyn Package, ready: &Path, from: u64) -> Result<()> {
        (self.report)("正在核對", from as u8);
        let mut text = Vec::new();
        package
            .open(MANIFEST)?
            .take(MANIFEST_LIMIT)
            .read_to_end(&mut text)
            .map_err(|e| InstallError::Unusable(format!("讀不到 {MANIFEST}（{e}）")))?;
        let manifest = Manifest::parse(&text, self.lock).map_err(InstallError::Unusable)?;
        let mut total = 0;
        for name in manifest.files.keys() {
            total += package.size(name)?;
        }
        self.check_space(ready, total)?;

        let mut done = 0;
        let mut buffer = vec![0u8; 1 << 16];
        for (name, expected) in &manifest.files {
            let path = ready.join(name);
            fs::create_dir_all(path.parent().expect("在 ready 底下")).map_err(write_error)?;
            let mut out = Hashing::new(File::create(&path).map_err(write_error)?);
            let mut input = package.open(name)?;
            loop {
                let read = input
                    .read(&mut buffer)
                    .map_err(|e| InstallError::Unusable(format!("「{name}」讀到一半就壞了（{e}）")))?;
                if read == 0 {
                    break;
                }
                out.write_all(&buffer[..read]).map_err(write_error)?;
                done += read as u64;
                (self.report)("正在解開並核對", (from + done * (98 - from) / total.max(1)).min(98) as u8);
            }
            if out.finish() != expected.to_lowercase() {
                return Err(InstallError::WrongHash(name.clone()));
            }
        }
        fs::write(ready.join(MANIFEST), text).map_err(write_error)
    }

    /// 先把舊的移開再換上新的；換不上時把舊的移回來。
    fn swap(&self, ready: &Path, components: &Path) -> Result<()> {
        let target = self.home.component(self.lock);
        fs::create_dir_all(target.parent().expect("在 components 底下")).map_err(write_error)?;
        let old = unique(components, ".old");
        let replaced = target.exists();
        if replaced {
            rename(&target, &old).map_err(|_| InstallError::InUse)?;
        }
        if let Err(e) = rename(ready, &target) {
            if replaced {
                let _ = rename(&old, &target);
            }
            return Err(write_error(e));
        }
        // 刪不掉的下次啟動再清。
        let _ = fs::remove_dir_all(old);
        Ok(())
    }

    fn check_space(&self, path: &Path, need: u64) -> Result<()> {
        // 查不到就照常安裝，真的不夠時寫入會失敗。
        match (self.free)(path.parent().expect("在 components 底下")) {
            Ok(free) if free < need => Err(InstallError::NoSpace { need, free }),
            _ => Ok(()),
        }
    }
}

/// 啟動時呼叫：清掉上次沒完成的東西，並刪除舊版，只留目前版本和前一版。正在使用的跳過，下次再試。
pub fn clean(home: &Home, lock_file: &Lock) {
    let components = home.components();
    // 沒有元件，或另一個視窗正在安裝。
    let Some(_lock) = components.is_dir().then(|| lock(&components)).flatten() else { return };
    let mut others = other_versions(home, lock_file);
    others.pop();
    for (_, path) in others {
        // 直接刪除會刪到一半才發現正在使用，所以先改名；改不動就是有人在用。
        let _ = fs::rename(&path, unique(&components, ".old"));
    }
    for (name, path) in folders(&components) {
        if name.starts_with('.') {
            let _ = fs::remove_dir_all(path);
        }
    }
}

/// 已經裝過的前一版；有的話，這次是更新，不是第一次安裝。
pub fn previous(home: &Home, lock_file: &Lock) -> Option<String> {
    other_versions(home, lock_file).pop().map(|(version, _)| version)
}

/// 目前版本以外的，由舊到新。
fn other_versions(home: &Home, lock_file: &Lock) -> Vec<(String, PathBuf)> {
    let all = folders(&home.components().join(&lock_file.name));
    let mut others: Vec<_> = all.filter(|(name, _)| *name != lock_file.version).collect();
    others.sort_by_cached_key(|(name, _)| version_key(name));
    others
}

/// `1.10.0` 要排在 `1.9.0` 後面。
fn version_key(version: &str) -> Vec<u64> {
    version.split(|c: char| !c.is_ascii_digit()).map(|part| part.parse().unwrap_or(0)).collect()
}

fn folders(path: &Path) -> impl Iterator<Item = (String, PathBuf)> + use<> {
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry.path())))
}

/// 同一時間只能有一個程式安裝或清理。程式結束時 Windows 會自動放開。
fn lock(components: &Path) -> Option<File> {
    OpenOptions::new().write(true).create(true).truncate(false).share_mode(0).open(components.join(".lock")).ok()
}

fn unique(components: &Path, prefix: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    components.join(format!("{prefix}-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)))
}

/// 進行中的資料夾，結束時（不論成敗）刪除。
struct Work(PathBuf);

impl Work {
    fn new(components: &Path) -> Result<Self> {
        let path = unique(components, ".new");
        fs::create_dir_all(&path).map_err(write_error)?;
        Ok(Self(path))
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 防毒軟體會短暫開啟剛寫好的執行檔，所以多試幾次。
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    for _ in 0..10 {
        if fs::rename(from, to).is_ok() {
            return Ok(());
        }
        sleep(Duration::from_millis(200));
    }
    fs::rename(from, to)
}

fn write_error(e: io::Error) -> InstallError {
    match e.kind() {
        io::ErrorKind::StorageFull => InstallError::NoSpace { need: 0, free: 0 },
        _ => InstallError::Write(e.to_string()),
    }
}

fn free_space(path: &Path) -> io::Result<u64> {
    let path = wide(path.to_str().ok_or(io::ErrorKind::InvalidInput)?);
    let mut free = 0;
    // SAFETY: 路徑以 0 結尾；不需要的輸出給空指標。
    let succeeded =
        unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    if succeeded == 0 { Err(io::Error::last_os_error()) } else { Ok(free) }
}

struct Hashing<W> {
    out: W,
    hash: Sha256,
}

impl<W> Hashing<W> {
    fn new(out: W) -> Self {
        Self { out, hash: Sha256::new() }
    }

    fn finish(self) -> String {
        self.hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }
}

impl<W: Write> Write for Hashing<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let written = self.out.write(bytes)?;
        self.hash.update(&bytes[..written]);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// 元件的來源：資料夾或 zip。
trait Package {
    fn size(&mut self, name: &str) -> Result<u64>;
    fn open<'a>(&'a mut self, name: &str) -> Result<Box<dyn Read + 'a>>;
}

fn missing(name: &str) -> InstallError {
    InstallError::Unusable(format!("缺少 {name}"))
}

struct Folder<'a>(&'a Path);

impl Package for Folder<'_> {
    fn size(&mut self, name: &str) -> Result<u64> {
        fs::metadata(self.0.join(name)).map(|m| m.len()).map_err(|_| missing(name))
    }

    fn open<'a>(&'a mut self, name: &str) -> Result<Box<dyn Read + 'a>> {
        Ok(Box::new(File::open(self.0.join(name)).map_err(|_| missing(name))?))
    }
}

struct Archive {
    zip: ZipArchive<File>,
    /// zip 裡最上層的資料夾，例如 `anvill10n/`；沒有時是空字串。
    prefix: String,
}

impl Archive {
    fn open(file: File) -> Result<Self> {
        let zip = ZipArchive::new(file).map_err(|e| InstallError::Unusable(format!("壓縮檔損壞（{e}）")))?;
        let prefix = zip
            .file_names()
            .flatten()
            .filter_map(|name| name.strip_suffix(MANIFEST).map(str::to_owned))
            .filter(|prefix| prefix.is_empty() || prefix.find('/') == Some(prefix.len() - 1))
            .min_by_key(String::len)
            .ok_or_else(|| missing(MANIFEST))?;
        Ok(Self { zip, prefix })
    }

    fn entry(&mut self, name: &str) -> Result<zip::read::ZipFile<'_, File>> {
        self.zip.by_name(&format!("{}{name}", self.prefix)).map_err(|e| match e {
            zip::result::ZipError::FileNotFound => missing(name),
            e => InstallError::Unusable(format!("「{name}」解不開（{e}）")),
        })
    }
}

impl Package for Archive {
    fn size(&mut self, name: &str) -> Result<u64> {
        Ok(self.entry(name)?.size())
    }

    fn open<'a>(&'a mut self, name: &str) -> Result<Box<dyn Read + 'a>> {
        Ok(Box::new(self.entry(name)?))
    }
}
