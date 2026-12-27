//! 備份與還原（計畫 6.6）。執行中的伺服器要先由保管程序停下自動存檔，見 `keeper.rs`。
//!
//! 每一份先寫成 `.part`，重新開啟檢查過才換成正式的檔名，所以看得到的 zip 一定是完整的。
//! 自動刪除只刪這裡記錄過的自動備份，使用者自己放的檔案不動。

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::thread::sleep;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::UI::Shell::{FOLDERID_Documents, SHGetKnownFolderPath};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::check::free;
use crate::console::Core;
use crate::fetch::Cancel;
use crate::folder::{BackupPlan, Config, Folder, Place, part, read_json, write_json};
use crate::journal::now;
use crate::keeper::{What, note};
use crate::schedule::Local;
use crate::unpack::{self, Entry};
use crate::worlds::{self, same_world};
use crate::{level, paths};

const ABOUT: &str = "anvilkit-backup.json";
/// 還原時解到這個開頭的資料夾，做完就改名。
const HALF: &str = ".anvilkit-restore-";
/// 還原正在換資料夾，見 [`Restoring`]。
const RESTORING: &str = ".anvilkit-restoring.json";
/// 保留的空間，不把磁碟塞滿。
const ROOM: u64 = 512 << 20;
/// 備份的途中最多可以不見幾個檔案；再多就是有人在搬動世界，不能算備份好了。
const GONE: usize = 20;

/// zip 裡的說明。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct About {
    pub format: u32,
    pub world: String,
    pub version: String,
    pub core: Core,
    /// 1970 年起的秒數。
    pub time: u64,
    pub manual: bool,
}

/// 一份備份的紀錄。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Saved {
    pub file: String,
    pub world: String,
    pub version: String,
    pub core: Core,
    pub time: u64,
    /// 手動做的，或換版本之前強制做的；永遠不自動刪除。
    pub manual: bool,
    pub size: u64,
    pub sha256: String,
    /// 本機的位置；刪掉了是 `None`。
    #[serde(default)]
    pub local: Option<PathBuf>,
    /// 同步資料夾裡的位置，已經核對過內容。
    #[serde(default)]
    pub cloud: Option<PathBuf>,
    /// Google 雲端硬碟的檔案編號，已經核對過內容。
    #[serde(default)]
    pub google: Option<String>,
    /// 換版本之前做的：新版成功啟動之前，本機這一份不刪。
    #[serde(default)]
    pub hold: bool,
    /// 從本機改成雲端時，使用者選擇不放上去的舊備份；一直留在本機。
    #[serde(default)]
    pub stay: bool,
    /// 備份時世界的種子，和一共玩了幾刻。
    #[serde(default)]
    pub seed: Option<String>,
    #[serde(default)]
    pub ticks: Option<i64>,
    /// 同名的世界換過幾次，見 [`continues`]。
    #[serde(default)]
    pub line: u32,
    /// 沒有放進去的檔案和原因，見 [`pack`]。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<String>,
}

impl Saved {
    fn in_cloud(&self) -> bool {
        self.cloud.is_some() || self.google.is_some()
    }

    /// 寫進事件的說明。
    pub fn told(&self) -> String {
        let more = if self.skipped.is_empty() { String::new() } else { format!("。沒有放進去：{}", self.skipped.join("、")) };
        self.file.clone() + &more
    }
}

/// `after` 是不是 `before` 的世界接著玩下去的。種子不同，或玩過的時間反而變少，就是換成了另一個世界，
/// 或還原過以前的。沒有記的不知道，當成同一個。
fn continues(before: &Saved, after: &Saved) -> bool {
    let seeds = before.seed.as_ref().zip(after.seed.as_ref());
    let ticks = before.ticks.zip(after.ticks);
    seeds.is_none_or(|(before, after)| before == after) && ticks.is_none_or(|(before, after)| before <= after)
}

/// `backups.json`。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Book {
    #[serde(default)]
    pub saved: Vec<Saved>,
    /// 上次自動備份排程算過的時間。
    #[serde(default)]
    pub last: u64,
    /// 上次備份之後有玩家進來過，使用中的世界可能改變了。
    #[serde(default)]
    pub dirty: bool,
    /// `dirty` 說的是哪一個世界；沒有記的是使用中的。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<String>,
    /// 有改變、還沒備份就切換走的世界。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting: Vec<String>,
}

impl Book {
    /// `world` 有改變，還沒備份。
    pub fn touch(&mut self, world: &str) {
        self.follow(world);
        (self.dirty, self.changed) = (true, Some(world.into()));
    }

    /// 現在使用的是 `now`。使用者自己改過 `level-name` 時，有改變的是以前那一個，要移到 `waiting` 才不會忘記。
    pub fn follow(&mut self, now: &str) {
        let waits = |book: &Self, world: &str| book.waiting.iter().any(|other| same_world(other, world));
        if self.dirty {
            let changed = self.changed.take().unwrap_or_else(|| now.into());
            self.dirty = same_world(&changed, now);
            if self.dirty {
                self.changed = Some(changed);
            } else if !waits(self, &changed) {
                self.waiting.push(changed);
            }
        }
        if waits(self, now) {
            (self.dirty, self.changed) = (true, Some(now.into()));
        }
    }
}

fn book_file(folder: &Folder) -> PathBuf {
    folder.path().join("backups.json")
}

/// 只看。讀不到或讀不懂時當成沒有紀錄：只會少刪，不會多刪。
pub fn book(folder: &Folder) -> Book {
    read_json(&book_file(folder)).ok().flatten().unwrap_or_default()
}

/// 改之前讀的。讀不到就不能改，否則會用空的蓋掉；讀不懂的改名留著，再重新開始記。
fn current(folder: &Folder) -> io::Result<Book> {
    let path = book_file(folder);
    match retry(|| read_json(&path)) {
        Ok(book) => Ok(book.unwrap_or_default()),
        Err(e) if matches!(e.kind(), io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof) => {
            let name = format!("backups.json.broken-{}", now());
            fs::rename(&path, folder.path().join(&name))?;
            note(
                folder,
                What::RecordsReset,
                &format!("讀不懂備份的紀錄（{e}），已經改名成 {name}。備份的檔案都還在，只是清單重新開始"),
            );
            Ok(Book::default())
        }
        Err(e) => Err(e),
    }
}

/// 改紀錄。備份、上傳和記下「有人進來過」在不同的執行緒，視窗和保管程序又是不同的程序，
/// 一次只讓一個改，才不會互相蓋掉。
pub fn change<T>(folder: &Folder, action: impl FnOnce(&mut Book) -> T) -> io::Result<T> {
    static HERE: Mutex<()> = Mutex::new(());
    let _here = HERE.lock().unwrap_or_else(PoisonError::into_inner);
    let _turn = folder.turn("backups.lock")?;
    let before = current(folder)?;
    let mut after = before.clone();
    let result = action(&mut after);
    if after != before {
        write_json(&book_file(folder), &after)?;
    }
    Ok(result)
}

/// 這些資料夾是不是由同步軟體管理。只看名稱，所以是「可能」。
pub fn is_synced(path: &Path) -> bool {
    let by_variable = ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"]
        .iter()
        .filter_map(std::env::var_os)
        .any(|root| !root.is_empty() && path.starts_with(root));
    by_variable
        || path.components().any(|part| {
            let part = part.as_os_str().to_string_lossy().to_lowercase();
            // 有兩個帳號時，後面會加上「 - 名稱」或「 (名稱)」。
            ["onedrive", "dropbox", "google drive", "google 雲端硬碟", "my drive", "我的雲端硬碟", "icloud drive", "iclouddrive"]
                .iter()
                .filter_map(|name| part.strip_prefix(name))
                .any(|rest| rest.is_empty() || rest.starts_with(" - ") || rest.starts_with(" ("))
        })
}

/// 預設的備份資料夾：「文件」裡。「文件」被 OneDrive 等同步時，改放使用者資料夾，選「本機」才真的只在本機。
pub fn default_folder(documents: Option<PathBuf>, profile: &Path) -> PathBuf {
    let name = "AnvilKit 備份";
    match documents.filter(|documents| !is_synced(documents)) {
        Some(documents) => documents.join(name),
        None => profile.join(name),
    }
}

/// 測試與開發用：換掉預設的備份資料夾。發佈版沒有。
#[cfg(debug_assertions)]
pub const BACKUPS_ENV: &str = "ANVILKIT_BACKUPS";

/// 這位使用者的預設備份資料夾。
pub fn fallback() -> PathBuf {
    #[cfg(debug_assertions)]
    if let Some(folder) = std::env::var_os(BACKUPS_ENV) {
        return folder.into();
    }
    let profile = PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default());
    default_folder(documents(), &profile)
}

fn documents() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let mut path = std::ptr::null_mut();
    // SAFETY: 成功時是系統給的、以 0 結尾的字串；不管成不成功都要還。
    unsafe {
        let code = SHGetKnownFolderPath(&FOLDERID_Documents, 0, std::ptr::null_mut(), &mut path);
        let found = (code == 0 && !path.is_null()).then(|| {
            let length = (0..).take_while(|at| *path.add(*at) != 0).count();
            std::ffi::OsString::from_wide(std::slice::from_raw_parts(path, length)).into()
        });
        CoTaskMemFree(path.cast());
        found
    }
}

/// 沒有壓縮效果的檔案直接存，省時間。區塊檔裡面已經壓縮過。
fn is_stored(name: &str) -> bool {
    [".mca", ".mcc", ".dat", ".png", ".zip", ".jar", ".gz"].iter().any(|end| name.ends_with(end))
}

fn options(name: &str, size: u64) -> SimpleFileOptions {
    let method = if is_stored(name) { CompressionMethod::Stored } else { CompressionMethod::Deflated };
    SimpleFileOptions::default().compression_method(method).large_file(size > u64::from(u32::MAX) - (1 << 20))
}

/// `Interrupted` 會被標準函式庫當成「再試一次」，所以用別的種類。
fn cancelled() -> io::Error {
    io::Error::new(io::ErrorKind::ConnectionAborted, "已經取消")
}

pub fn is_cancelled(error: &io::Error) -> bool {
    // 有系統代碼的是真的斷線，不是使用者取消。
    error.raw_os_error().is_none() && matches!(error.kind(), io::ErrorKind::ConnectionAborted | io::ErrorKind::Interrupted)
}

fn invalid(reason: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason.into())
}

/// 別的程式占著整個檔案，或鎖住其中一段。
fn is_busy(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(32 | 33))
}

/// 說出是世界裡的哪一個檔案。`ResourceBusy` 代表等一下可能就好了。
fn unreadable(name: &str, e: io::Error) -> io::Error {
    if is_busy(&e) {
        return io::Error::new(io::ErrorKind::ResourceBusy, format!("「{name}」正被別的程式占著，讀不到"));
    }
    io::Error::other(format!("讀不到「{name}」：{e}"))
}

/// 打開並讀第一段。暫時被占著，或正在換成新的檔案時，等一下就好。
fn first(path: &Path, buffer: &mut [u8]) -> io::Result<(File, usize)> {
    let mut open = || {
        let mut file = File::open(path)?;
        let read = file.read(buffer)?;
        Ok((file, read))
    };
    match open() {
        Err(e) if io::Error::kind(&e) == io::ErrorKind::NotFound => {
            sleep(Duration::from_millis(100));
            open()
        }
        Err(_) => retry(open),
        done => done,
    }
}

/// SQLite 的 `-shm` 是資料庫的索引，每次打開都會重建，所以少了它也沒有少資料。資料庫在用時常常讀不到。
fn is_rebuilt(path: &Path) -> bool {
    path.to_str().and_then(|text| text.strip_suffix("-shm")).is_some_and(|main| Path::new(main).is_file())
}

/// 資料夾裡的一個檔案或資料夾。
struct Item {
    path: PathBuf,
    /// 從那個資料夾算起的位置，用 `/` 分隔。
    name: String,
    size: u64,
    folder: bool,
    changed: Option<SystemTime>,
}

/// 資料夾裡全部的檔案和資料夾，照名稱排。
fn walk(root: &Path) -> io::Result<Vec<Item>> {
    let root = paths::exact(root);
    let world = root.parent().unwrap_or(&root).to_path_buf();
    let shown = |path: &Path| path.strip_prefix(&world).unwrap_or(path).to_string_lossy().replace('\\', "/");
    let (mut all, mut folders) = (vec![], vec![root.clone()]);
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).map_err(|e| unreadable(&shown(&folder), e))? {
            let entry = entry?;
            let kind = entry.file_type()?;
            // 連結可能指到世界外面，不跟過去。
            if kind.is_symlink() {
                return Err(invalid(format!("世界裡有連結「{}」，不能備份", shown(&entry.path()))));
            }
            let about = entry.metadata()?;
            let size = if kind.is_dir() { 0 } else { about.len() };
            let path = entry.path();
            let parts = path.strip_prefix(&root).map_err(io::Error::other)?.iter().map(|part| part.to_string_lossy());
            let name = parts.collect::<Vec<_>>().join("/");
            all.push(Item { path, name, size, folder: kind.is_dir(), changed: about.modified().ok() });
            if kind.is_dir() {
                folders.push(entry.path());
            }
        }
    }
    all.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(all)
}

/// 資料夾現在的樣子：每個檔案的位置、大小和修改的時間。只要有人玩過就會不同。讀不到時是 `None`。
fn look(root: &Path) -> Option<String> {
    let mut hasher = Sha256::new();
    for Item { name, size, changed, .. } in walk(root).ok()?.into_iter().filter(|item| !item.folder) {
        let changed = changed?.duration_since(UNIX_EPOCH).ok()?.as_nanos();
        hasher.update(format!("{name}\n{size}\n{changed}\n"));
    }
    Some(hex(hasher))
}

fn hex(hasher: Sha256) -> String {
    hasher.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// 把世界（一個或三個資料夾）壓成 `to`，並重新開啟檢查。`progress` 收到（做好的, 全部）的位元組。
/// 傳回大小、SHA-256，以及沒有放進去的檔案。
///
/// 有一個檔案讀不到就不算備份好了。只有兩種可以跳過，而且一定要說：途中已經刪掉的，以及 [`is_rebuilt`] 的。
pub fn pack(
    folders: &[PathBuf], about: &About, to: &Path, cancel: &Cancel, progress: &dyn Fn(u64, u64),
) -> io::Result<(u64, String, Vec<String>)> {
    let mut all = Vec::new();
    for folder in folders {
        let world = folder.file_name().ok_or_else(|| invalid("世界沒有名稱"))?.to_string_lossy().into_owned();
        all.push((folder.clone(), world.clone(), 0, true));
        for Item { path, name, size, folder: is_folder, .. } in walk(folder)? {
            // 伺服器一直鎖著它，內容也沒有意義。
            if name != "session.lock" {
                all.push((path, format!("{world}/{name}"), size, is_folder));
            }
        }
    }
    // 打開過「區分大小寫」的資料夾（例如用 WSL）可以有只差大小寫的兩個檔案，還原時會變成同一個。
    let mut names = HashMap::with_capacity(all.len());
    for (_, name, ..) in &all {
        if let Some(other) = names.insert(name.to_lowercase(), name) {
            return Err(invalid(format!("「{other}」和「{name}」只差大小寫，還原時會變成同一個，所以沒有備份。請把其中一個改名")));
        }
    }
    drop(names);
    let total: u64 = all.iter().map(|(_, _, size, _)| size).sum();
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
        // 直接存的一點都不會變小；其他的估一半。
        let need: u64 = all.iter().map(|(_, name, size, _)| if is_stored(name) { *size } else { size / 2 }).sum();
        if free(parent).is_ok_and(|free| free < need + ROOM) {
            return Err(io::ErrorKind::StorageFull.into());
        }
    }
    let path = part(to);
    // 已經有的可能是別的伺服器正在寫的，不能蓋掉。開著的時候也不讓別人寫或刪。
    let file = File::options().read(true).write(true).create_new(true).share_mode(FILE_SHARE_READ).open(&path)?;
    let mut unfinished = Unfinished(path);
    let mut zip = ZipWriter::new(file);
    zip.start_file(ABOUT, SimpleFileOptions::default())?;
    zip.write_all(&serde_json::to_vec_pretty(about)?)?;
    let mut done = 0;
    let mut buffer = vec![0; 1 << 18];
    let mut skipped = vec![];
    for (path, name, size, is_folder) in &all {
        // 只在兩次寫入之間看有沒有取消：寫到一半失敗的話，`ZipWriter` 收尾時會算錯位置而當掉。
        if cancel.is() {
            return Err(cancelled());
        }
        if *is_folder {
            zip.add_directory(format!("{name}/"), SimpleFileOptions::default())?;
            continue;
        }
        // 開始寫進 zip 之後就不能跳過，所以先讀第一段。
        let there = path.parent().is_some_and(Path::is_dir);
        let (mut file, mut read) = match first(path, &mut buffer) {
            Ok((file, read)) => (Some(file), read),
            // 只用來占位置的空檔案，讀不讀得到都一樣。
            Err(e) if is_busy(&e) && *size == 0 => (None, 0),
            Err(e) if is_busy(&e) && is_rebuilt(path) => {
                skipped.push(format!("{name}（資料庫打開時會自己重建）"));
                continue;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound && there && skipped.len() < GONE => {
                skipped.push(format!("{name}（備份的途中刪掉了）"));
                continue;
            }
            Err(e) => return Err(unreadable(name, e)),
        };
        zip.start_file(name.as_str(), options(name, *size))?;
        while let Some(file) = file.as_mut().filter(|_| read > 0) {
            zip.write_all(&buffer[..read])?;
            done += read as u64;
            progress(done.min(total), total);
            if cancel.is() {
                return Err(cancelled());
            }
            read = retry(|| file.read(&mut buffer)).map_err(|e| unreadable(name, e))?;
        }
    }
    let file = zip.finish()?;
    file.sync_all()?;
    let files = all.iter().filter(|(.., is_folder)| !is_folder).count() - skipped.len();
    let world = folders[0].file_name().unwrap_or_default().to_string_lossy();
    let hashing = Cell::new(false);
    let written = Hashed { file: File::open(&unfinished.0)?, at: 0, done: 0, hasher: Sha256::new(), on: &hashing };
    let (mut written, entries) = unpack::open_own(written)?;
    // 開啟時會先跳到檔尾讀清單，之後才照順序讀內容。
    hashing.set(true);
    verify(&mut written, &entries, &world, Some(files), cancel)?;
    let sum = written.into_inner().finish()?;
    // 同名的是以前的備份，不能蓋掉。
    if to.exists() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let size = file.metadata()?.len();
    drop(file);
    retry(|| fs::rename(&unfinished.0, to))?;
    // 換好名稱之後，`.part` 就不是這一份的了。
    unfinished.0.clear();
    Ok((size, sum, skipped))
}

/// 讀的時候順便算整個檔案的 SHA-256，不用為了雜湊再讀一次。跳過的地方會補讀，讀過的不會重複算。
struct Hashed<'a> {
    file: File,
    /// 現在讀到哪裡。
    at: u64,
    /// 已經算到哪裡。
    done: u64,
    hasher: Sha256,
    on: &'a Cell<bool>,
}

impl Hashed<'_> {
    /// 從算到的地方補到 `end`（或檔尾），不動目前的位置。
    fn fill(&mut self, end: u64) -> io::Result<()> {
        if self.done >= end {
            return Ok(());
        }
        self.file.seek(SeekFrom::Start(self.done))?;
        let mut buffer = vec![0; 1 << 16];
        while self.done < end {
            let want = buffer.len().min(usize::try_from(end - self.done).unwrap_or(usize::MAX));
            match self.file.read(&mut buffer[..want])? {
                0 => break,
                read => {
                    self.hasher.update(&buffer[..read]);
                    self.done += read as u64;
                }
            }
        }
        self.file.seek(SeekFrom::Start(self.at))?;
        Ok(())
    }

    fn finish(mut self) -> io::Result<String> {
        self.fill(u64::MAX)?;
        Ok(hex(self.hasher))
    }
}

impl Read for Hashed<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.on.get() {
            self.fill(self.at)?;
        }
        let read = self.file.read(buffer)?;
        let end = self.at + read as u64;
        if self.on.get() && read > 0 && end > self.done {
            self.hasher.update(&buffer[(self.done - self.at) as usize..read]);
            self.done = end;
        }
        self.at = end;
        Ok(read)
    }
}

impl Seek for Hashed<'_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.at = self.file.seek(to)?;
        Ok(self.at)
    }
}

/// 寫到一半的檔案，沒有做完就刪掉。
struct Unfinished(PathBuf);

impl Drop for Unfinished {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub fn sha256(path: &Path, cancel: &Cancel) -> io::Result<String> {
    let mut hasher = Sha256::new();
    let mut file = File::open(path)?;
    let mut buffer = vec![0; 1 << 18];
    loop {
        if cancel.is() {
            return Err(cancelled());
        }
        match file.read(&mut buffer)? {
            0 => return Ok(hex(hasher)),
            read => hasher.update(&buffer[..read]),
        }
    }
}

/// 讀得完、檢查碼都對、有 `level.dat`（或遊戲留著的上一份）而且看得懂。
fn verify<R: Read + Seek>(
    zip: &mut ZipArchive<R>, entries: &[Entry], world: &str, files: Option<usize>, cancel: &Cancel,
) -> io::Result<()> {
    let mut buffer = vec![0; 1 << 18];
    let (mut seen, mut level, mut reason) = (0, false, None);
    for Entry { index, path, folder, .. } in entries {
        if *folder {
            continue;
        }
        let mut file = zip.by_index(*index).map_err(unpack::explain)?;
        if path.len() == 2 && path[0] == world && level::FILES.contains(&path[1].as_str()) {
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).map_err(unpack::damaged)?;
            match level::parse(&bytes) {
                Ok(_) => level = true,
                Err(e) => _ = reason.get_or_insert(e),
            }
        } else {
            // 讀到最後時，zip 會核對檢查碼。
            loop {
                if cancel.is() {
                    return Err(cancelled());
                }
                if file.read(&mut buffer).map_err(unpack::damaged)? == 0 {
                    break;
                }
            }
        }
        seen += usize::from(path.len() > 1);
    }
    if !level {
        return Err(reason.unwrap_or_else(|| invalid("裡面沒有 level.dat")));
    }
    if files.is_some_and(|files| files != seen) {
        return Err(invalid("備份裡的檔案數量不對"));
    }
    Ok(())
}

/// 一個世界是哪幾個資料夾：原版一個；1.21.11 以前的 Paper 有三個，要一起處理。
pub fn folders(files: &Path, core: Core, world: &str) -> Vec<PathBuf> {
    let mut all = vec![files.join(world)];
    if core == Core::Paper {
        all.extend(["_nether", "_the_end"].map(|end| files.join(format!("{world}{end}"))).into_iter().filter(|path| path.is_dir()));
    }
    all
}

/// 這個伺服器的本機備份資料夾。自選的位置裡可能有使用者自己的檔案，也可能好幾個伺服器一起用，
/// 所以一樣分到自己的資料夾。
pub fn local_folder(folder: &Folder, plan: &BackupPlan, fallback: &Path) -> PathBuf {
    plan.folder.as_deref().unwrap_or(fallback).join(&folder.id)
}

/// 這個伺服器在同步資料夾裡的位置。
fn cloud_place(folder: &Folder, plan: &BackupPlan) -> Option<PathBuf> {
    plan.cloud_folder.as_ref().map(|cloud| cloud.join(&folder.id))
}

/// 本機的和同步資料夾裡的其實是同一個地方：等於只有一份，不能這樣設定。
pub fn overlaps(folder: &Folder, plan: &BackupPlan, fallback: &Path) -> bool {
    cloud_place(folder, plan).is_some_and(|cloud| paths::same(&local_folder(folder, plan, fallback), &cloud))
}

/// 這個設定會把備份放在世界或伺服器自己的資料夾裡時，說明為什麼不行。
pub fn misplaced(folder: &Folder, config: &Config, plan: &BackupPlan, fallback: &Path) -> Option<String> {
    let worlds: Vec<PathBuf> =
        worlds::names(folder, config).iter().flat_map(|world| folders(&folder.files(config), config.core, world)).collect();
    targets(folder, plan, fallback).iter().find_map(|place| {
        if let Some(world) = worlds.iter().find(|world| paths::within(place, world)) {
            let world = world.file_name().unwrap_or_default().to_string_lossy();
            return Some(format!("這個位置在世界「{world}」裡面：備份會越包越大，刪除那個世界時也會一起不見。請換一個資料夾。"));
        }
        paths::within(place, folder.path())
            .then(|| "這個位置在這個伺服器自己的資料夾裡，移除伺服器時備份會一起不見。請換一個資料夾。".into())
    })
}

/// 新的備份會放在哪裡：本機的，和選了雲端時同步資料夾裡的。
fn targets(folder: &Folder, plan: &BackupPlan, fallback: &Path) -> Vec<PathBuf> {
    let cloud = cloud_place(folder, plan).filter(|_| plan.to == Place::CloudFolder);
    [local_folder(folder, plan, fallback)].into_iter().chain(cloud).collect()
}

/// 備份的資料夾搬到別的地方（換硬碟、換電腦），設定也改過去之後，紀錄裡還是以前的位置：
/// 現在的位置有同名、大小也相同的，就改成那裡。找不到的照舊，可能只是磁碟沒有接上。
pub fn find_moved(folder: &Folder, plan: &BackupPlan, fallback: &Path) {
    let (local, cloud) = (local_folder(folder, plan, fallback), cloud_place(folder, plan));
    let look = |path: &mut Option<PathBuf>, place: Option<&PathBuf>, size: u64| {
        let new = path.as_ref().filter(|old| !old.is_file()).and_then(|old| Some(place?.join(old.file_name()?)));
        if let Some(new) = new.filter(|new| fs::metadata(new).is_ok_and(|file| file.is_file() && file.len() == size)) {
            *path = Some(new);
        }
    };
    let update = |book: &mut Book| {
        for saved in &mut book.saved {
            look(&mut saved.local, Some(&local), saved.size);
            look(&mut saved.cloud, cloud.as_ref(), saved.size);
        }
    };
    let (before, mut after) = (book(folder), book(folder));
    update(&mut after);
    if after != before {
        let _ = change(folder, update);
    }
}

/// 有備份的檔案放在這些資料夾裡面，刪掉它們就會一起不見。
pub fn any_inside(folder: &Folder, places: &[PathBuf]) -> bool {
    let files = book(folder).saved.into_iter().flat_map(|saved| [saved.local, saved.cloud]).flatten().filter(|path| path.is_file());
    let homes: HashSet<PathBuf> = files.filter_map(|path| path.parent().map(Path::to_path_buf)).collect();
    homes.iter().any(|home| places.iter().any(|place| paths::within(home, place)))
}

/// 備份的方式從 `from` 改成 `to`，在存檔之前先改紀錄。從本機改成雲端時，`bring` 是只在本機的
/// 舊備份要不要一起放上去；不要的一直留在本機，改回本機之後才又照份數算。
pub fn plan_changed(folder: &Folder, from: &BackupPlan, to: &BackupPlan, bring: bool) -> io::Result<()> {
    let stay = match (from.to, to.to) {
        (Place::Local, Place::Local) => return Ok(()),
        (_, Place::Local) => false,
        (Place::Local, _) => !bring,
        _ => return Ok(()),
    };
    change(folder, |book| {
        for saved in book.saved.iter_mut().filter(|saved| !saved.in_cloud()) {
            saved.stay = stay;
        }
    })
}

/// 切換走之前有改變、還沒備份的世界。
pub fn left_behind(folder: &Folder, config: &Config) -> Vec<String> {
    let Ok(now) = worlds::in_use(folder, config) else { return vec![] };
    let files = folder.files(config);
    let mut worlds = book(folder).waiting;
    worlds.retain(|world| !same_world(world, &now) && level::there(&files.join(world)));
    worlds
}

/// 用在檔名的時間。
fn stamp(time: u64) -> String {
    Local::at(time).map(|local| local.stamp()).unwrap_or_else(|| time.to_string())
}

/// 做一份備份並記下來。世界要已經停下寫入。`fallback` 是預設的備份資料夾。
#[allow(clippy::too_many_arguments)]
pub fn save(
    folder: &Folder, config: &Config, world: &str, manual: bool, hold: bool, fallback: &Path, cancel: &Cancel,
    progress: &dyn Fn(u64, u64),
) -> io::Result<Saved> {
    let files = folder.files(config);
    tidy(folder, config)?;
    find_moved(folder, &config.backup, fallback);
    let time = now();
    let into = local_folder(folder, &config.backup, fallback);
    let known = book(folder);
    let stamp = stamp(time);
    let about =
        About { format: 1, world: world.into(), version: config.version.clone(), core: config.core, time, manual };
    let places = folders(&files, config.core, world);
    // 不然每一份都會把以前的再包一次。
    let targets = targets(folder, &config.backup, fallback);
    if places.iter().any(|world| targets.iter().any(|place| paths::within(place, world))) {
        return Err(invalid(format!("備份的位置在世界「{world}」裡面，請到「備份」頁換一個位置")));
    }
    // 讀不到時不在這裡說：做好之後的核對會說原因。
    let level = level::read_any(&places[0]).unwrap_or_default();
    // `level-name` 可以是下一層或外面的位置，檔名只用最後一段，才不會跑到別的資料夾。
    let short = places[0].file_name().unwrap_or_default().to_string_lossy();
    let (file, to, (size, sha256, skipped)) = (1..1_000)
        .map(
            |number| if number == 1 { format!("{short}-{stamp}.zip") } else { format!("{short}-{stamp}-{number}.zip") },
        )
        // 本機的刪掉之後，雲端還有同名的，所以紀錄裡有的也不能用。
        .filter(|name| !into.join(name).exists() && !known.saved.iter().any(|saved| saved.file == *name))
        .find_map(|name| {
            let to = into.join(&name);
            match pack(&places, &about, &to, cancel, progress) {
                // 別的程式剛好也用了這個名稱：換下一個。
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => None,
                done => Some(done.map(|done| (name, to, done))),
            }
        })
        .unwrap_or_else(|| Err(io::ErrorKind::AlreadyExists.into()))?;
    let About { world, version, core, .. } = about;
    let mut saved = Saved {
        file, world, version, core, time, manual, size, sha256,
        local: Some(to), cloud: None, google: None, hold, stay: false,
        seed: level.seed, ticks: level.ticks, line: 0, skipped,
    };
    // 讀不到時照呼叫的一方說的：它要先確定是哪一個世界才會叫我們做。
    let current = worlds::in_use(folder, config).map_or(true, |now| same_world(&saved.world, &now));
    let recorded = change(folder, |book| {
        let before = book.saved.iter().rev().find(|before| same_world(&before.world, &saved.world));
        saved.line = before.map_or(0, |before| before.line + u32::from(!continues(before, &saved)));
        book.saved.push(saved.clone());
        book.waiting.retain(|world| !same_world(world, &saved.world));
        let done = book.changed.as_ref().map_or(current, |world| same_world(world, &saved.world));
        if done {
            (book.dirty, book.changed) = (false, None);
        }
        if done || current {
            // 排程從最近一次備份重新算，手動的也算。
            book.last = book.last.max(time);
        }
    });
    if let Err(e) = recorded {
        // 沒有紀錄的檔案不會列出來，也不會自動刪除，一直留著會把磁碟塞滿。
        if let Some(path) = &saved.local {
            let _ = fs::remove_file(path);
        }
        return Err(io::Error::other(format!("備份的紀錄寫不進去：{e}")));
    }
    Ok(saved)
}

/// 伺服器停止時的備份，包括放上雲端和刪掉舊的。獨占 `run.lock`，做的時候伺服器不能啟動。
pub fn offline(
    folder: &Folder, config: &Config, world: &str, manual: bool, hold: bool, cancel: &Cancel,
    progress: &dyn Fn(u64, u64),
) -> io::Result<Saved> {
    let Some(_lock) = folder.lock()? else { return Err(io::Error::other("伺服器正在執行")) };
    offline_locked(folder, config, world, manual, hold, cancel, progress)
}

/// 和 [`offline`] 相同。呼叫的一方要已經獨占 `run.lock`。
pub fn offline_locked(
    folder: &Folder,
    config: &Config,
    world: &str,
    manual: bool,
    hold: bool,
    cancel: &Cancel,
    progress: &dyn Fn(u64, u64),
) -> io::Result<Saved> {
    let saved = save(folder, config, world, manual, hold, &fallback(), cancel, progress)?;
    // 備份已經做好了；放不上去時下次再試，不算失敗。
    send(folder, &config.backup, cancel);
    let _ = prune(folder, &config.backup);
    Ok(saved)
}

/// 清掉上次當掉時留下的 `.part` 和還原到一半的資料夾。只處理這裡會產生的名稱。
/// 還原到一半、又放不回原來的世界時是錯誤，這時不能啟動。
pub fn sweep(folder: &Folder, config: &Config, fallback: &Path) -> io::Result<()> {
    tidy(folder, config)?;
    find_moved(folder, &config.backup, fallback);
    let clear = |place: &Path, wanted: &dyn Fn(&str) -> bool| {
        for entry in fs::read_dir(place).into_iter().flatten().flatten() {
            if entry.file_name().to_str().is_some_and(wanted) {
                let path = entry.path();
                let _ = if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) };
            }
        }
    };
    // 備份的檔名結尾是時間或編號。
    let half = |name: &str| {
        let number = name.strip_suffix(".zip.part").and_then(|name| name.rsplit_once('-'));
        number.is_some_and(|(_, number)| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
    };
    clear(&local_folder(folder, &config.backup, fallback), &half);
    if let Some(cloud) = cloud_place(folder, &config.backup) {
        clear(&cloud, &half);
    }
    clear(&folder.files(config), &|name| name.starts_with(HALF));
    Ok(())
}

/// 把還沒放上去的備份放進同步資料夾，並重新讀一次核對。傳回還有幾份沒放好，以及最後的原因。
pub fn send(folder: &Folder, plan: &BackupPlan, cancel: &Cancel) -> (usize, Option<String>) {
    let Some(cloud) = plan.cloud_folder.as_ref().filter(|_| plan.to == Place::CloudFolder) else { return (0, None) };
    let Some(into) = cloud_place(folder, plan) else { return (0, None) };
    let (mut left, mut reason) = (0, None);
    // 換過同步資料夾之後，新的裡面還沒有。本機還有的才放過去，其他的留在原來的資料夾。
    let elsewhere = |saved: &Saved| {
        saved.cloud.as_ref().is_some_and(|path| path.parent() != Some(&into)) && saved.local.as_ref().is_some_and(|path| path.is_file())
    };
    let wanted = |saved: &Saved| (!saved.in_cloud() && !saved.stay) || elsewhere(saved);
    let waiting: Vec<Saved> = book(folder).saved.into_iter().filter(wanted).collect();
    for saved in waiting {
        // 使用者自己刪掉了，沒有東西可以放。放它的資料夾也不在時，可能是磁碟沒有接上，下次再試。
        if saved.local.as_ref().is_some_and(|path| !path.exists() && path.parent().is_some_and(Path::is_dir)) {
            continue;
        }
        let done = saved.local.as_ref().ok_or_else(|| io::Error::from(io::ErrorKind::NotFound)).and_then(|from| {
            // 整個同步資料夾不見了（磁碟拔掉、改了位置）時，不能自己建一個新的。
            if !cloud.is_dir() {
                return Err(io::Error::new(io::ErrorKind::NotFound, "找不到同步資料夾"));
            }
            copy(from, &into.join(&saved.file), &saved, cancel)
        });
        match done {
            Ok(to) => {
                let entry = |book: &mut Book| book.saved.iter_mut().find(|entry| entry.file == saved.file).map(|entry| entry.cloud = Some(to));
                if let Err(e) = change(folder, entry) {
                    left += 1;
                    reason = Some(e.to_string());
                }
            }
            Err(e) => {
                left += 1;
                reason = Some(e.to_string());
            }
        }
    }
    (left, reason)
}

fn copy(from: &Path, to: &Path, saved: &Saved, cancel: &Cancel) -> io::Result<PathBuf> {
    let same = |path: &Path| Ok::<_, io::Error>(sha256(path, cancel)? == saved.sha256);
    // 內容不同的同名檔案可能是另一台電腦的備份，不能蓋掉，換一個名稱。
    let name = to.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let mut to = to.to_path_buf();
    for number in 2.. {
        if same(&to).unwrap_or(false) {
            return Ok(to);
        }
        if !to.is_file() {
            break;
        }
        to.set_file_name(format!("{name}-{number}.zip"));
    }
    let to = to.as_path();
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
        if free(parent).is_ok_and(|free| free < saved.size + ROOM) {
            return Err(io::ErrorKind::StorageFull.into());
        }
    }
    let unfinished = Unfinished(part(to));
    let mut out =
        File::options().write(true).create(true).truncate(true).share_mode(FILE_SHARE_READ).open(&unfinished.0)?;
    let mut input = File::open(from)?;
    let mut buffer = vec![0; 1 << 18];
    loop {
        if cancel.is() {
            return Err(cancelled());
        }
        match input.read(&mut buffer)? {
            0 => break,
            read => out.write_all(&buffer[..read])?,
        }
    }
    out.sync_all()?;
    // 核對完才關：開著的時候別人不能刪，重開伺服器時清理半成品才不會刪到它。
    if !same(&unfinished.0)? {
        return Err(invalid("放進同步資料夾之後內容不同"));
    }
    drop(out);
    // 同步軟體可能正占著檔案，試幾次。
    retry(|| fs::rename(&unfinished.0, to))?;
    // 內容剛才核對過了，換名稱不會改變它，所以不再整份讀一次。
    if fs::metadata(to)?.len() != saved.size {
        return Err(invalid("放進同步資料夾之後內容不同"));
    }
    Ok(to.into())
}

pub(crate) fn retry<T>(mut action: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for wait in [100, 300, 1_000] {
        match action() {
            Err(e) if !matches!(e.kind(), io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof) => {
                sleep(Duration::from_millis(wait));
            }
            done => return done,
        }
    }
    action()
}

/// 不讓別人開本機的時候，雲端的照樣打得開（或已經不在），才確定是兩個檔案。
/// 有些網路磁碟看不出位置相同，所以刪之前再看一次；看不出來時當成同一個，只會少刪。
fn apart(local: &Path, cloud: &Path) -> bool {
    let missing = |e: io::Error| e.kind() == io::ErrorKind::NotFound;
    match File::options().read(true).share_mode(0).open(local) {
        Ok(_alone) => File::open(cloud).map_or_else(missing, |_| true),
        Err(e) => missing(e),
    }
}

/// 照保留的份數刪掉舊的。只處理有紀錄的；手動備份永遠至少留一份完整的。
/// 世界換成了另一個（例如不見了，由遊戲重新產生）時，以前的各留最新的一份，才不會被新的擠光。
///
/// 選雲端硬碟時：確認放上去之後，本機每個世界只留最新的一份；沒有確認的全部留著。
/// 選本機時：只數、也只刪本機的，以前放上雲端的不動。
pub fn prune(folder: &Folder, plan: &BackupPlan) -> io::Result<()> {
    let book = book(folder);
    let cloudy = plan.to != Place::Local;
    let keep = plan.keep.max(1) as usize;
    // 使用者複製伺服器的資料夾時，紀錄也跟著複製。別的伺服器做的只從紀錄拿掉，檔案不刪。
    let own = |path: &Path| path.parent().and_then(Path::file_name).is_some_and(|name| name.eq_ignore_ascii_case(&folder.id));
    // 放它的資料夾也不在時，可能是磁碟沒有接上，不能當成已經刪掉。
    let remove = |path: &Path| {
        if !own(path) {
            return true;
        }
        let gone = || match fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
        path.parent().is_some_and(Path::is_dir) && retry(gone).is_ok()
    };
    // 本機和雲端的位置可能是同一個檔案，刪了一邊兩邊都沒有。
    let one_file = |saved: &Saved| match (&saved.local, &saved.cloud) {
        (Some(local), Some(cloud)) => paths::same(local, cloud) || !apart(local, cloud),
        _ => false,
    };
    // 每個世界最新的一份放好了沒有。還沒放好時，本機的全部留著。
    let mut newest = HashMap::new();
    let mut autos = HashMap::<&str, usize>::new();
    // 每個世界現在的 `line`，以及另外留了哪幾個以前的。以前的也最多留 `keep` 份。
    let (mut lines, mut others) = (HashMap::new(), HashMap::<&str, HashSet<u32>>::new());
    // 刪掉了哪一份的哪一邊。刪檔案可能要等，所以先刪完再一次改紀錄。
    let (mut no_local, mut no_cloud) = (HashSet::new(), HashSet::new());
    // 紀錄只會往後加，所以後面的比較新。不看時間：電腦的時鐘可能調整過。
    for saved in book.saved.iter().rev() {
        let first = !newest.contains_key(saved.world.as_str());
        let settled = *newest.entry(saved.world.as_str()).or_insert(saved.in_cloud());
        // 超過份數的自動備份。選雲端時數的是雲端那一份；還沒放上去的不刪。說好留在本機的都不算：
        // 執行中改成雲端時，保管程序到重新啟動之前還照著「本機」的設定做。
        let counted = !saved.stay && if cloudy { saved.in_cloud() } else { saved.local.is_some() && !one_file(saved) };
        let replaced = *lines.entry(saved.world.as_str()).or_insert(saved.line) != saved.line;
        let mut spare = || {
            let others = others.entry(saved.world.as_str()).or_default();
            others.len() < keep && others.insert(saved.line)
        };
        if !saved.manual && !saved.hold && counted && !(replaced && spare()) {
            let count = autos.entry(saved.world.as_str()).or_default();
            *count += 1;
            if *count > keep {
                // Google 的由上傳的那一邊移到垃圾桶，見 `google.rs`。
                if saved.local.as_deref().is_none_or(remove) {
                    no_local.insert(saved.file.clone());
                }
                if cloudy && saved.cloud.as_deref().is_none_or(remove) {
                    no_cloud.insert(saved.file.clone());
                }
                continue;
            }
        }
        if cloudy && settled && !first && saved.in_cloud() && !saved.hold && !saved.stay {
            // 雲端那一份還在才能刪本機的。Google 的在上傳時已經核對過。
            let whole = |path: &Path| fs::metadata(path).is_ok_and(|file| file.len() == saved.size);
            let there = saved.google.is_some() || saved.cloud.as_deref().is_some_and(whole);
            if there && !one_file(saved) && saved.local.as_deref().is_none_or(remove) {
                no_local.insert(saved.file.clone());
            }
        }
    }
    change(folder, |book| {
        for saved in &mut book.saved {
            if no_local.contains(&saved.file) {
                saved.local = None;
            }
            if no_cloud.contains(&saved.file) {
                saved.cloud = None;
            }
        }
        book.saved.retain(|saved| saved.local.is_some() || saved.in_cloud());
    })
}

/// 舊版 Paper 把地獄和終界放在主世界旁邊的兩個資料夾，三個是同一個世界。
pub const SIDES: [&str; 2] = ["_nether", "_the_end"];

/// 還原到哪一步。測試用它在每一步注入錯誤。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Checked,
    Unpacked,
    /// 記號寫好了，還沒開始換。
    Marked,
    MovedAway(usize),
    MovedIn(usize),
}

/// 還原時要換的資料夾，在動手之前寫在伺服器的檔案旁邊，全部換好就刪掉。看到它代表上次做到一半就停了。
/// 位置都從伺服器的資料夾算起。
#[derive(Serialize, Deserialize)]
struct Restoring {
    /// 解開的東西放在哪個資料夾。
    half: String,
    moves: Vec<Move>,
}

#[derive(Serialize, Deserialize)]
struct Move {
    /// 解好的，在 `half` 裡；`None` 是備份裡沒有這一個，只把現在的收起來。
    new: Option<String>,
    to: String,
    /// 現在的要改成什麼名稱；`None` 是本來就沒有。
    old: Option<String>,
    /// 解好的時候的樣子，見 [`look`]。放回去時還相同才能刪。
    #[serde(default)]
    look: Option<String>,
}

/// 整理的結果。
struct Settled {
    /// 放回原來的世界了，也就是那次還原沒有生效。
    undone: bool,
    /// 換上去之後有人玩過，所以改名留著的。
    kept: Vec<String>,
}

/// 從伺服器的資料夾算起的位置，沒有指到外面。
pub fn is_inside(name: &str) -> bool {
    let mut parts = Path::new(name).components().filter(|part| *part != Component::CurDir).peekable();
    parts.peek().is_some() && parts.all(|part| matches!(part, Component::Normal(_)))
}

/// 紀錄裡的位置換成真的路徑。伺服器的資料夾可能是別人給的，所以不能指到外面。
fn inside(root: &Path, name: &str) -> io::Result<PathBuf> {
    if is_inside(name) {
        Ok(root.join(name))
    } else {
        Err(invalid(format!("「{name}」不在伺服器的資料夾裡")))
    }
}

/// 上次還原到一半就停了：已經全部換好的算完成，其他的放回原來的世界。`None` 是沒有這種事。
/// 做不到時是錯誤，而且不刪任何東西；這時不能啟動，否則遊戲會產生全新的世界。
fn recover(files: &Path) -> io::Result<Option<Settled>> {
    let marked = match read_json::<Restoring>(&files.join(RESTORING)) {
        Ok(None) => return Ok(None),
        Ok(Some(marked)) => settle(files, &marked, true).map(Some),
        Err(e) => {
            // 只有使用者看得出現在的世界對不對，所以說出是哪一個檔案。
            let reason = format!(
                "讀不懂上次還原的紀錄（{e}）。請打開伺服器的資料夾，確認世界還在；不見了的話，把名稱有「還原前」的改回原來的名稱。\
                 然後刪掉「{RESTORING}」，就能繼續"
            );
            return Err(io::Error::new(e.kind(), reason));
        }
    };
    marked.map_err(|e| {
        let reason = format!(
            "上次的還原沒有做完，現在也整理不好（{e}）。原來的世界沒有刪掉，在伺服器的資料夾裡，名稱有「還原前」"
        );
        io::Error::new(e.kind(), reason)
    })
}

/// [`recover`]，放回去時留下說明，使用者才知道要再還原一次。
pub fn tidy(folder: &Folder, config: &Config) -> io::Result<()> {
    if let Some(Settled { undone: true, kept }) = recover(&folder.files(config))? {
        let mut text = "還原到一半就中斷了，已經放回原來的世界。需要的話請再還原一次".to_owned();
        if !kept.is_empty() {
            text += &format!("。中斷之後有人玩過的沒有刪掉，改名成「{}」", kept.join("」「"));
        }
        note(folder, What::RestoreUndone, &text);
    }
    Ok(())
}

/// 換到一半的資料夾整理成其中一邊的樣子，並刪掉記號。`finished` 是全部換好時要不要算完成。
fn settle(files: &Path, marked: &Restoring, finished: bool) -> io::Result<Settled> {
    if !marked.half.starts_with(HALF) {
        return Err(invalid("紀錄的內容不對"));
    }
    let half = inside(files, &marked.half)?;
    let mut places = Vec::new();
    for Move { new, to, old, look } in &marked.moves {
        let new = new.as_ref().map(|new| inside(&half, new)).transpose()?;
        let old = old.as_ref().map(|old| inside(files, old)).transpose()?;
        places.push((new, inside(files, to)?, old, look));
    }
    let moved = |(new, to, old, _): &(Option<PathBuf>, PathBuf, Option<PathBuf>, _)| {
        new.as_ref().map_or(!to.exists(), |new| !new.exists() && to.exists())
            && old.as_ref().is_none_or(|old| old.exists())
    };
    let undone = !(finished && places.iter().all(moved));
    let mut kept = vec![];
    if undone {
        let name = |path: &Path| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        for (new, to, old, before) in places.iter().rev() {
            // 已經換成還原的那一個：先收回去。
            if let Some(new) = new
                && !new.exists()
                && to.exists()
                && old.as_ref().is_none_or(|old| old.exists())
            {
                if before.is_some() && look(to) == **before {
                    fs::create_dir_all(&half)?;
                    retry(|| fs::rename(to, new))?;
                } else {
                    // 之後在別的地方開過伺服器：這一份是玩過的世界，不能跟著 `half` 刪掉。
                    let spare = spare(files, &format!("{}-還原到一半-{}", name(to), stamp(now())))?;
                    retry(|| fs::rename(to, files.join(&spare)))?;
                    kept.push(spare);
                }
            }
            if let Some(old) = old.as_ref().filter(|old| old.exists()) {
                if to.exists() {
                    return Err(invalid(format!(
                        "已經有別的「{}」，原來的是「{}」，請移走其中一個",
                        name(to),
                        name(old)
                    )));
                }
                retry(|| fs::rename(old, to))?;
            }
        }
    }
    retry(|| fs::remove_file(files.join(RESTORING)))?;
    let _ = fs::remove_dir_all(half);
    Ok(Settled { undone, kept })
}

/// 沒有人用的名稱；有同名的就加編號。
fn spare(files: &Path, name: &str) -> io::Result<String> {
    (1..1_000)
        .map(|n| if n == 1 { name.to_owned() } else { format!("{name}-{n}") })
        .find(|name| !files.join(name).exists())
        .ok_or_else(|| io::ErrorKind::AlreadyExists.into())
}

/// 從紀錄裡的一份還原到 `world`，見 [`restore`]。本機的那一份壞了就用雲端的，都不行時說出各是什麼原因。
pub fn restore_saved(
    folder: &Folder, config: &Config, file: &str, world: &str, cancel: &Cancel, progress: &dyn Fn(u64, u64),
) -> io::Result<()> {
    find_moved(folder, &config.backup, &fallback());
    let saved = book(folder).saved.into_iter().find(|saved| saved.file == file);
    let copies = saved.map(|saved| [("本機", saved.local), ("雲端", saved.cloud)]).into_iter().flatten();
    let mut problems = vec![];
    for (place, zip) in copies.filter_map(|(place, path)| Some((place, path.filter(|path| path.is_file())?))) {
        // 核對過之後才會動到世界；在那之前失敗的，才能換下一份試。
        let checked = Cell::new(false);
        let step = |stage| {
            checked.set(checked.get() || stage == Stage::Checked);
            Ok(())
        };
        match restore(&zip, &folder.files(config), world, config.core, cancel, progress, &step) {
            Err(e) if !checked.get() && !is_cancelled(&e) => problems.push(format!("{place}的那一份：{e}")),
            done => return done,
        }
    }
    Err(if problems.is_empty() {
        let place = local_folder(folder, &config.backup, &fallback());
        io::Error::new(io::ErrorKind::NotFound, format!(
            "找不到備份「{file}」。請把它放進「{}」再試一次；備份在別的位置時，可以先到「備份」頁改本機的位置", place.display()
        ))
    } else {
        invalid(problems.join("；"))
    })
}

/// 從一份 zip 還原，伺服器要已經停止。現在的世界改名成 `<世界>-還原前-<時間>` 留著。
/// 任何一步失敗，原來的世界都會放回去。
pub fn restore(
    zip: &Path, files: &Path, world: &str, core: Core, cancel: &Cancel, progress: &dyn Fn(u64, u64),
    step: &dyn Fn(Stage) -> io::Result<()>,
) -> io::Result<()> {
    // 整個資料夾搬走了，或磁碟沒有接上：不能在原來的位置另外做一個。
    if !files.is_dir() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "找不到伺服器的資料夾"));
    }
    if !is_inside(world) {
        return Err(invalid(format!(
            "世界「{world}」放在伺服器的資料夾外面，不能直接還原。可以到「世界」頁按「加入 zip」，選這一份備份"
        )));
    }
    recover(files)?;
    let (mut archive, entries) = unpack::open_own(File::open(zip)?)?;
    let from = source(&entries)?;
    if core != Core::Paper && SIDES.iter().any(|end| entries.iter().any(|entry| entry.path[0] == format!("{from}{end}"))) {
        return Err(invalid("這是 Paper 的世界，地獄和終界在另外的資料夾，原版和 Fabric 讀不到"));
    }
    let total: u64 = entries.iter().map(|entry| entry.size).sum();
    // 還沒開始解開，先讀過一次。
    progress(0, total);
    verify(&mut archive, &entries, &from, None, cancel)?;
    if free(files)? < total + ROOM {
        return Err(io::ErrorKind::StorageFull.into());
    }
    step(Stage::Checked)?;
    let time = now();
    let mut half = HalfWay(files.join(format!("{HALF}{time}")));
    // 主世界一定有；另外兩個是舊版 Paper 的。
    let mut moves = Vec::new();
    for end in ["", "_nether", "_the_end"] {
        let prefix = [format!("{from}{end}")];
        let to = format!("{world}{end}");
        let there = inside(files, &to)?.exists();
        if end.is_empty() || (core == Core::Paper && entries.iter().any(|entry| entry.path.starts_with(&prefix))) {
            let new = format!("world{end}");
            unpack::extract(&mut archive, &entries, &prefix, &half.0.join(&new), cancel, &|done| {
                progress(done, total)
            })?;
            moves.push((Some(new), to, there));
        } else if core == Core::Paper && there {
            // 備份裡沒有這一個：現在的也要收起來，否則會和還原的主世界混在一起。
            moves.push((None, to, there));
        }
    }
    // 這一份就放在要換掉的世界裡面時，還開著就不能改名。
    drop(archive);
    level::read_any(&half.0.join("world"))?;
    step(Stage::Unpacked)?;

    let away = |to: &str| {
        let name = Path::new(to).file_name().unwrap_or_default().to_string_lossy();
        spare(files, &format!("{name}-還原前-{}", stamp(time)))
    };
    let moves = moves
        .into_iter()
        .map(|(new, to, there)| {
            let look = new.as_ref().and_then(|new| look(&half.0.join(new)));
            Ok(Move { old: there.then(|| away(&to)).transpose()?, new, to, look })
        })
        .collect::<io::Result<Vec<_>>>()?;
    let marked = Restoring { half: format!("{HALF}{time}"), moves };
    // 先記下要做什麼，中途斷電才知道怎麼整理。
    write_json(&files.join(RESTORING), &marked)?;
    let swapped = (|| {
        step(Stage::Marked)?;
        for (at, Move { new, to, old, .. }) in marked.moves.iter().enumerate() {
            let to = files.join(to);
            if let Some(old) = old {
                retry(|| fs::rename(&to, files.join(old)))?;
            }
            step(Stage::MovedAway(at))?;
            if let Some(new) = new {
                retry(|| fs::rename(half.0.join(new), &to))?;
            }
            step(Stage::MovedIn(at))?;
        }
        // 刪掉記號才算完成。
        retry(|| fs::remove_file(files.join(RESTORING)))
    })();
    let Err(e) = swapped else { return Ok(()) };
    settle(files, &marked, false).inspect_err(|_| {
        // 放不回去：都留著，下次再整理。
        half.0.clear();
    })?;
    Err(e)
}

/// 備份裡的世界叫什麼：看說明；沒有說明時（使用者自己的 zip）找唯一有 `level.dat` 的資料夾。
fn source(entries: &[Entry]) -> io::Result<String> {
    let has_level = |entry: &&Entry| entry.path.len() == 2 && level::FILES.contains(&entry.path[1].as_str());
    let worlds: HashSet<&String> = entries.iter().filter(has_level).map(|entry| &entry.path[0]).collect();
    // 舊版 Paper 的三個資料夾各有自己的 `level.dat`；主世界的名稱最短。
    let main = worlds.iter().min_by_key(|world| world.len()).ok_or_else(|| invalid("裡面沒有 level.dat，不是世界的備份"))?;
    let family = |world: &&String| ["", "_nether", "_the_end"].iter().any(|end| **world == format!("{main}{end}"));
    if worlds.iter().all(family) { Ok(main.to_string()) } else { Err(invalid("裡面有好幾個世界")) }
}

struct HalfWay(PathBuf);

impl Drop for HalfWay {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder::Servers;
    use anvilkit_component::Home;

    /// 固定種子的亂數，失敗時可以重現。
    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, sides: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 20) as usize % sides
        }

        fn bytes(&mut self, count: usize) -> Vec<u8> {
            // 一半很好壓縮，一半壓不小。
            let easy = self.roll(2) == 0;
            (0..count).map(|_| if easy { 7 } else { self.roll(256) as u8 }).collect()
        }
    }

    fn hashed<'a>(path: &Path, on: &'a Cell<bool>) -> Hashed<'a> {
        Hashed { file: File::open(path).unwrap(), at: 0, done: 0, hasher: Sha256::new(), on }
    }

    /// 和 `pack` 相同的核對：傳回順便算出來的雜湊。
    fn checked(path: &Path, files: Option<usize>) -> io::Result<String> {
        let on = Cell::new(false);
        let (mut zip, entries) = unpack::open_own(hashed(path, &on))?;
        on.set(true);
        verify(&mut zip, &entries, "world", files, &Cancel::default())?;
        zip.into_inner().finish()
    }

    /// 真的斷線（10053）和取消是同一種 `ErrorKind`，不能說成「取消了」。
    #[test]
    fn a_lost_connection_is_not_a_cancel() {
        let lost = io::Error::from_raw_os_error(10053);
        assert_eq!(lost.kind(), io::ErrorKind::ConnectionAborted);
        assert!(!is_cancelled(&lost));
        assert!(is_cancelled(&cancelled()));
    }

    /// 位置看不出相同時，還有這一關：同一個檔案一定看得出來。
    #[test]
    fn one_file_under_two_names_is_noticed() {
        let dir = tempfile::tempdir().unwrap();
        let (one, two) = (dir.path().join("a"), dir.path().join("b"));
        fs::write(&one, "x").unwrap();
        assert!(apart(&one, &two) && apart(&two, &one), "有一邊已經不在了");
        fs::write(&two, "x").unwrap();
        assert!(apart(&one, &two));
        let plain = one.to_string_lossy().replace('/', "\\");
        for (same, there) in [(one.clone(), true), (plain.replacen("C:", r"\\localhost\C$", 1).into(), false)] {
            // 有些電腦不能用網路路徑連到自己。
            assert!(same.is_file() || !there);
            assert!(!same.is_file() || !apart(&one, &same), "{}", same.display());
        }
    }

    /// 不管怎麼跳、讀幾次、從什麼時候開始算，雜湊都和整份重讀的相同，讀到的內容也沒有變。
    #[test]
    fn hashing_while_reading_gives_the_same_sum() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a");
        let mut dice = Dice(0x5EED_0001);
        for round in 0..400 {
            let size = [0, 1, 65_535, 65_536, 65_537, 200_000][dice.roll(6)] + dice.roll(3);
            let bytes = dice.bytes(size);
            fs::write(&path, &bytes).unwrap();
            let on = Cell::new(false);
            let mut file = hashed(&path, &on);
            let mut at = 0;
            for step in 0..dice.roll(30) {
                if step == dice.roll(5) {
                    on.set(true);
                }
                match dice.roll(4) {
                    0 => at = file.seek(SeekFrom::Start(dice.roll(size + 10) as u64)).unwrap() as usize,
                    1 => at = file.seek(SeekFrom::End(-(dice.roll(size + 1) as i64))).unwrap() as usize,
                    2 => at = file.seek(SeekFrom::Current(dice.roll(500) as i64 - dice.roll(at.min(500) + 1) as i64)).unwrap() as usize,
                    _ => {
                        let mut buffer = vec![0; [0, 1, 30, 70_000][dice.roll(4)]];
                        let read = file.read(&mut buffer).unwrap();
                        assert_eq!(buffer[..read], bytes[at.min(size)..(at + read).min(size)], "第 {round} 組");
                        assert!(read > 0 || buffer.is_empty() || at >= size);
                        at += read;
                    }
                }
            }
            assert_eq!(file.finish().unwrap(), sha256(&path, &Cancel::default()).unwrap(), "第 {round} 組");
        }
    }

    /// 真的 zip：空檔案、資料夾、很多小檔案、zip64、存著不壓縮的都一樣。
    #[test]
    fn checking_a_zip_gives_the_same_sum() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.zip");
        let mut dice = Dice(0x5EED_0002);
        for round in 0..60 {
            let mut zip = ZipWriter::new(File::create(&path).unwrap());
            let count = if round % 20 == 0 { 3_000 } else { dice.roll(30) };
            let level = dice.roll(count + 1);
            for number in 0..=count {
                let method = [CompressionMethod::Stored, CompressionMethod::Deflated][dice.roll(2)];
                let options = SimpleFileOptions::default().compression_method(method).large_file(dice.roll(3) == 0);
                if dice.roll(4) == 0 {
                    zip.add_directory(format!("world/d{number}/"), options).unwrap();
                }
                let (name, bytes) = if number == level {
                    ("world/level.dat".into(), LEVEL.to_vec())
                } else {
                    let size = if count == 3_000 { dice.roll(20) } else { [0, 1, 5_000, 300_000][dice.roll(4)] };
                    (format!("world/f{number}"), dice.bytes(size))
                };
                zip.start_file(name, options).unwrap();
                zip.write_all(&bytes).unwrap();
            }
            zip.finish().unwrap();
            let sum = checked(&path, Some(count + 1)).unwrap();
            assert_eq!(sum, sha256(&path, &Cancel::default()).unwrap(), "第 {round} 組");
        }
    }

    /// 最小的 `level.dat`。
    const LEVEL: &[u8] = b"\x0a\0\0\x0a\0\x04Data\x03\0\x0bDataVersion\0\0\x12\x3f\0\0";

    /// 弄壞備份的任何一個位元組：核對會失敗或算出不同的雜湊，也不會放上雲端。
    #[test]
    fn every_damaged_byte_is_noticed() {
        let dir = tempfile::tempdir().unwrap();
        let folder = Servers::new(&Home::at(dir.path().join("home"))).folder("a").unwrap();
        let config = Config::new("甲", "1.21.11");
        folder.save(&config).unwrap();
        let world = folder.files(&config).join("world");
        fs::create_dir_all(world.join("空的")).unwrap();
        fs::write(world.join("level.dat"), LEVEL).unwrap();
        fs::write(world.join("沒有內容"), "").unwrap();
        fs::write(world.join("r.mca"), Dice(9).bytes(300)).unwrap();
        let cancel = Cancel::default();
        let saved = save(&folder, &config, "world", true, false, &dir.path().join("備份"), &cancel, &|_, _| {}).unwrap();
        let (local, cloud) = (saved.local.clone().unwrap(), dir.path().join("雲端.zip"));
        let whole = fs::read(&local).unwrap();
        assert_eq!(saved.sha256, sha256(&local, &cancel).unwrap());
        let mut refused = 0;
        for at in 0..whole.len() {
            let mut bytes = whole.clone();
            bytes[at] ^= 1 << (at % 8);
            fs::write(&local, &bytes).unwrap();
            let sum = checked(&local, None);
            refused += usize::from(sum.is_err());
            assert!(sum.is_err() || sum.is_ok_and(|sum| sum != saved.sha256), "{at}");
            assert!(copy(&local, &cloud, &saved, &cancel).is_err() && !cloud.exists() && !part(&cloud).exists(), "{at}");
        }
        assert!(refused > 300, "內容壞掉時要直接失敗：{refused}");
        fs::write(&local, &whole).unwrap();
        assert_eq!(checked(&local, Some(3)).unwrap(), saved.sha256);
        copy(&local, &cloud, &saved, &cancel).unwrap();
        assert_eq!(fs::read(&cloud).unwrap(), whole);
    }
}
