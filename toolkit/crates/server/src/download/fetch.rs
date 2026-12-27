//! 下載一個檔案並核對雜湊，可以取消。沒有做完或不相符時，不留下任何檔案。

use std::fmt;
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use anvilkit_component::download::download_as;
use sha1::{Digest, Sha1};
use sha2::Sha256;

/// 官方清單給的雜湊，小寫的十六進位。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sum {
    Sha1(String),
    Sha256(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    pub url: String,
    /// 最多多少位元組；官方有寫大小時就是那個數字。
    pub size: u64,
    pub sum: Sum,
}

/// 按了「取消」。複製出來的是同一個。
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn now(&self) {
        self.0.store(true, Relaxed);
    }

    pub fn is(&self) -> bool {
        self.0.load(Relaxed)
    }

    pub fn check(&self) -> Result<(), FetchError> {
        if self.is() { Err(FetchError::Cancelled) } else { Ok(()) }
    }
}

#[derive(Debug)]
pub enum FetchError {
    Cancelled,
    /// 連不上或斷線。
    Network { what: String, reason: String },
    /// 官方本來就沒有，再試也不會有。內容是整句說明，不含句號。
    Absent(String),
    /// 內容和官方給的不同。
    Mismatch { what: String },
    /// 寫不進這台電腦，例如磁碟滿了。
    Disk(io::Error),
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => write!(f, "已經取消。"),
            Self::Network { what, reason } => write!(f, "沒有下載到 {what}：{reason}。請確認網路，再試一次。"),
            Self::Absent(reason) => write!(f, "{reason}。"),
            Self::Mismatch { what } => {
                write!(f, "下載到的 {what} 和官方的不同，已經刪除。請再試一次；一直這樣時，可能是網路中間有東西改過內容。")
            }
            Self::Disk(e) if e.kind() == io::ErrorKind::StorageFull => write!(f, "磁碟空間不夠。"),
            Self::Disk(e) => write!(f, "寫不進檔案（{e}）。"),
        }
    }
}

impl std::error::Error for FetchError {}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

enum Hasher {
    Sha1(Sha1),
    Sha256(Sha256),
}

impl Hasher {
    fn new(sum: &Sum) -> Self {
        match sum {
            Sum::Sha1(_) => Self::Sha1(Sha1::new()),
            Sum::Sha256(_) => Self::Sha256(Sha256::default()),
        }
    }

    fn update(&mut self, bytes: &[u8]) {
        match self {
            Self::Sha1(hasher) => hasher.update(bytes),
            Self::Sha256(hasher) => sha2::Digest::update(hasher, bytes),
        }
    }

    fn matches(self, sum: &Sum) -> bool {
        match (self, sum) {
            (Self::Sha1(hasher), Sum::Sha1(want)) => hex(&hasher.finalize()) == want.to_lowercase(),
            (Self::Sha256(hasher), Sum::Sha256(want)) => hex(&sha2::Digest::finalize(hasher)) == want.to_lowercase(),
            _ => false,
        }
    }
}

/// 一邊寫一邊算雜湊，也看有沒有取消。
struct Checked<'a> {
    out: BufWriter<File>,
    hasher: Hasher,
    cancel: &'a Cancel,
    /// 寫檔的錯誤，和網路的分開。
    disk: Option<io::Error>,
}

impl Write for Checked<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.cancel.is() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if let Err(e) = self.out.write_all(bytes) {
            let copy = e.raw_os_error().map_or_else(|| e.kind().into(), io::Error::from_raw_os_error);
            self.disk = Some(e);
            return Err(copy);
        }
        self.hasher.update(bytes);
        Ok(bytes.len())
    }

    /// `write_all` 遇到 `Interrupted` 會一直重試，所以自己做。
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.write(bytes).map(|_| ())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// 這些位元組的雜湊和 `sum` 相同。
pub fn sum_matches(bytes: &[u8], sum: &Sum) -> bool {
    let mut hasher = Hasher::new(sum);
    hasher.update(bytes);
    hasher.matches(sum)
}

/// 檔案的內容和 `sum` 相同。
pub fn matches(path: &Path, sum: &Sum) -> io::Result<bool> {
    let mut hasher = Hasher::new(sum);
    let mut file = File::open(path)?;
    let mut buffer = vec![0; 1 << 16];
    loop {
        match io::Read::read(&mut file, &mut buffer)? {
            0 => return Ok(hasher.matches(sum)),
            read => hasher.update(&buffer[..read]),
        }
    }
}

/// 下載到 `to`；已經有一樣的就不下載。`progress` 收到這個檔案累計的位元組。
pub fn fetch(remote: &Remote, to: &Path, cancel: &Cancel, progress: &dyn Fn(u64)) -> Result<(), FetchError> {
    fetch_as("AnvilKit", remote, to, cancel, progress)
}

/// 和 [`fetch`] 相同，`agent` 是向網站表明的身分。
pub fn fetch_as(
    agent: &str, remote: &Remote, to: &Path, cancel: &Cancel, progress: &dyn Fn(u64),
) -> Result<(), FetchError> {
    let what = || to.file_name().unwrap_or_default().to_string_lossy().into_owned();
    cancel.check()?;
    if matches(to, &remote.sum).unwrap_or(false) {
        progress(remote.size);
        return Ok(());
    }
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(FetchError::Disk)?;
    }
    patient(cancel, || once(agent, remote, to, cancel, progress, &what()))
}

/// 斷線、沒有回應這類一下子就好的失敗，隔一下自己再試；一套 Java 有四百多個檔案，不能為了一個就整個重來。
/// `action` 傳回的 `true` 是再試可能會好。
pub fn patient<T>(cancel: &Cancel, mut action: impl FnMut() -> Result<T, (FetchError, bool)>) -> Result<T, FetchError> {
    for wait in [300, 1_000] {
        match action() {
            Err((_, true)) if !cancel.is() => std::thread::sleep(std::time::Duration::from_millis(wait)),
            done => return done.map_err(|(error, _)| error),
        }
    }
    cancel.check()?;
    action().map_err(|(error, _)| error)
}

/// 網路的錯誤，以及再試可不可能會好：網站上沒有的檔案，再試也沒有。
pub fn network(what: &str, error: &io::Error) -> (FetchError, bool) {
    if error.kind() == io::ErrorKind::NotFound {
        return (FetchError::Absent(format!("沒有下載到 {what}：網站上沒有這個檔案")), false);
    }
    (FetchError::Network { what: what.into(), reason: error.to_string() }, true)
}

fn once(
    agent: &str, remote: &Remote, to: &Path, cancel: &Cancel, progress: &dyn Fn(u64), what: &str,
) -> Result<(), (FetchError, bool)> {
    let disk = |e| (FetchError::Disk(e), false);
    let part = Part(crate::folder::part(to));
    let out = BufWriter::new(File::create(&part.0).map_err(disk)?);
    let mut out = Checked { out, hasher: Hasher::new(&remote.sum), cancel, disk: None };
    let done = download_as(agent, &remote.url, &mut out, remote.size, progress, &|| cancel.is());
    if let Some(e) = out.disk.take() {
        return Err(disk(e));
    }
    cancel.check().map_err(|e| (e, false))?;
    done.map_err(|e| network(what, &e))?;
    let Checked { out, hasher, .. } = out;
    let file = out.into_inner().map_err(|e| disk(e.into_error()))?;
    file.sync_all().map_err(disk)?;
    drop(file);
    if !hasher.matches(&remote.sum) {
        return Err((FetchError::Mismatch { what: what.into() }, false));
    }
    // 防毒軟體可能正在看剛寫好的檔案。
    crate::backup::retry(|| fs::rename(&part.0, to)).map_err(disk)
}

/// 不管怎麼離開，都不留下寫到一半的檔案。
struct Part(PathBuf);

impl Drop for Part {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// 下載一小段文字，例如官方的清單。
pub fn text(url: &str, limit: u64, cancel: &Cancel) -> Result<Vec<u8>, FetchError> {
    let what = url.rsplit('/').next().unwrap_or_default();
    patient(cancel, || {
        let mut out = Vec::new();
        download_as("AnvilKit", url, &mut out, limit, &|_| {}, &|| cancel.is())
            .map(|_| out)
            .map_err(|e| if cancel.is() { (FetchError::Cancelled, false) } else { network(what, &e) })
    })
}

#[cfg(test)]
#[path = "../../tests/common/site.rs"]
mod site;

#[cfg(test)]
mod tests {
    use super::site::Site;
    use super::*;

    fn sha1(bytes: &[u8]) -> String {
        hex(&Sha1::digest(bytes))
    }

    #[test]
    fn nothing_is_left_behind_when_it_fails() {
        let site = Site::open();
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join("a/b.jar");
        let body = vec![7u8; 300_000];
        let good = Remote { url: site.put("/good", &body), size: 300_000, sum: Sum::Sha1(sha1(&body)) };
        let count = || fs::read_dir(dir.path().join("a")).map_or(0, |all| all.count());

        let wrong = Remote { sum: Sum::Sha1(sha1(b"x")), ..good.clone() };
        assert!(matches!(fetch(&wrong, &to, &Cancel::default(), &|_| {}), Err(FetchError::Mismatch { .. })));
        let missing = Remote { url: format!("{}/none", site.url), ..good.clone() };
        let error = fetch(&missing, &to, &Cancel::default(), &|_| {}).unwrap_err().to_string();
        assert!(error.contains("沒有這個檔案") && error.contains("b.jar"), "{error}");
        let cut = Remote { url: site.put("/cut", b"!cut"), ..good.clone() };
        assert!(matches!(fetch(&cut, &to, &Cancel::default(), &|_| {}), Err(FetchError::Network { .. })));
        let large = Remote { size: 1_000, ..good.clone() };
        assert!(matches!(fetch(&large, &to, &Cancel::default(), &|_| {}), Err(FetchError::Network { .. })));
        let cancel = Cancel::default();
        assert!(matches!(fetch(&good, &to, &cancel, &|_| cancel.now()), Err(FetchError::Cancelled)));
        assert_eq!(count(), 0);

        fetch(&good, &to, &Cancel::default(), &|_| {}).unwrap();
        assert_eq!((count(), fs::read(&to).unwrap()), (1, body));
        // 已經有一樣的就不再下載；內容壞了就重新下載。
        let before = site.asked.lock().unwrap().len();
        fetch(&good, &to, &Cancel::default(), &|_| {}).unwrap();
        assert_eq!(site.asked.lock().unwrap().len(), before);
        fs::write(&to, "壞掉").unwrap();
        fetch(&good, &to, &Cancel::default(), &|_| {}).unwrap();
        assert!(matches(&to, &good.sum).unwrap());
    }

    #[test]
    fn both_kinds_of_hashes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a");
        fs::write(&path, b"abc").unwrap();
        let sum256 = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD";
        assert!(matches(&path, &Sum::Sha256(sum256.into())).unwrap());
        assert!(matches(&path, &Sum::Sha1("a9993e364706816aba3e25717850c26c9cd0d89d".into())).unwrap());
        assert!(!matches(&path, &Sum::Sha1(String::new())).unwrap());
    }

    /// 斷線一次不用使用者重來；網站上沒有的不會一直試。
    #[test]
    fn a_short_break_is_tried_again() {
        let site = Site::open();
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join("a.jar");
        let get = |path: &str| {
            let remote = Remote { url: format!("{}{path}", site.url), size: 100, sum: Sum::Sha1(sha1(b"body")) };
            fetch(&remote, &to, &Cancel::default(), &|_| {})
        };
        site.put("/a", b"!flaky body");
        get("/a").unwrap();
        assert_eq!(fs::read(&to).unwrap(), b"body");
        fs::remove_file(&to).unwrap();
        assert!(get("/none").unwrap_err().to_string().contains("網站上沒有"));
        site.put("/cut", b"!cut");
        assert!(get("/cut").is_err() && !to.exists());
        let count = |path: &str| site.asked.lock().unwrap().iter().filter(|asked| *asked == path).count();
        assert_eq!((count("/none"), count("/cut")), (1, 3));
        site.put("/list", b"!flaky [1]");
        assert_eq!(text(&format!("{}/list", site.url), 100, &Cancel::default()).unwrap(), b"[1]");
    }
}
