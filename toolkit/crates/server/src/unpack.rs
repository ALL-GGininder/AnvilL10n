//! 安全地解開別人給的 zip：不寫到外面，不被壓縮炸彈塞滿磁碟。備份、加入世界和資料包共用。

use std::fs::{self, File};
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};

use zip::ZipArchive;

use crate::fetch::Cancel;
use crate::paths;

/// 解開之後最多幾個檔案、多少位元組。世界可以很大，所以總量由剩下的空間決定。
const COUNT: usize = 2_000_000;
/// 解開的總量不能超過壓縮檔的這麼多倍，再加上固定的一份。
const RATIO: u64 = 200;
const EXTRA: u64 = 64 << 20;
/// 最多幾層資料夾、整個路徑多長。太深的要建立很久，之後別的程式也打不開。
const DEPTH: usize = 64;
const LENGTH: usize = 1_000;

fn refused(reason: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

/// 磁碟上做得出來的一個名稱，不會跑到別的地方。
fn is_possible(part: &str) -> bool {
    !["", ".", ".."].contains(&part)
        && !part.contains(['<', '>', ':', '"', '|', '?', '*', '\\', '/'])
        && !part.chars().any(char::is_control)
}

/// 不管在哪個 Windows、用什麼程式都打得開的名稱。
fn is_plain(part: &str) -> bool {
    const DEVICES: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];
    let stem = part.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let port = stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit());
    is_possible(part) && !part.ends_with(['.', ' ']) && !DEVICES.contains(&stem.as_str()) && !port
}

/// 能不能當成一個資料夾或檔案的名稱。
pub fn plain_name(name: &str) -> bool {
    is_plain(name) && name.encode_utf16().count() <= 200
}

/// zip 裡的名稱換成 `/` 分隔的安全路徑；資料夾的結尾沒有 `/`。
fn safe(name: &str, own: bool) -> io::Result<Vec<String>> {
    let name = name.replace('\\', "/");
    let name = name.strip_suffix('/').unwrap_or(&name);
    if !own && (name.split('/').count() > DEPTH || name.encode_utf16().count() > LENGTH) {
        return Err(refused("裡面的資料夾太多層，或檔名太長，不能使用".into()));
    }
    let parts: Vec<String> = name.split('/').map(str::to_owned).collect();
    let good = |part: &String| if own { is_possible(part) } else { is_plain(part) };
    if parts.iter().all(good) { Ok(parts) } else { Err(refused(format!("「{name}」這個檔名不能使用"))) }
}

/// 裡面的一項。
pub struct Entry {
    pub index: usize,
    pub path: Vec<String>,
    pub folder: bool,
    pub size: u64,
}

/// 開啟並檢查全部的檔名和大小，還沒有解開任何東西。
pub fn open(path: &Path) -> io::Result<(ZipArchive<File>, Vec<Entry>)> {
    let file = File::open(path)?;
    let packed = file.metadata()?.len();
    let (zip, entries) = list(file, false)?;
    let total = entries.iter().fold(0u64, |total, entry| total.saturating_add(entry.size));
    if total > packed.saturating_mul(RATIO).saturating_add(EXTRA) {
        return Err(refused("解開之後大得不合理，不能使用".into()));
    }
    Ok((zip, entries))
}

/// 開啟自己做的備份。裡面是磁碟上本來就有的東西，所以只擋會跑到外面的名稱：
/// 照別人給的 zip 那麼嚴格的話，世界裡只要有一個 `aux.mcfunction` 就永遠不能備份。
pub fn open_own<R: Read + Seek>(file: R) -> io::Result<(ZipArchive<R>, Vec<Entry>)> {
    list(file, true)
}

fn list<R: Read + Seek>(file: R, own: bool) -> io::Result<(ZipArchive<R>, Vec<Entry>)> {
    let mut zip = ZipArchive::new(file)?;
    if !own && zip.len() > COUNT {
        return Err(refused("裡面的檔案太多".into()));
    }
    let mut entries = Vec::with_capacity(zip.len());
    for index in 0..zip.len() {
        let entry = zip.by_index_raw(index)?;
        if entry.is_symlink() {
            return Err(refused("裡面有連結，不能使用".into()));
        }
        let name = entry.name()?.into_owned();
        entries.push(Entry { index, path: safe(&name, own)?, folder: entry.is_dir(), size: entry.size() });
    }
    Ok((zip, entries))
}

/// 把 `prefix` 底下的東西解到 `to`（要是新的資料夾）。`progress` 收到累計的位元組。
pub fn extract(
    zip: &mut ZipArchive<File>, entries: &[Entry], prefix: &[String], to: &Path, cancel: &Cancel,
    progress: &dyn Fn(u64),
) -> io::Result<()> {
    let to = paths::exact(to);
    fs::create_dir_all(&to)?;
    let mut done = 0;
    let mut made = Vec::new();
    for entry in entries {
        let Some(rest) = entry.path.strip_prefix(prefix) else { continue };
        let target: PathBuf = rest.iter().fold(to.clone(), |path, part| path.join(part));
        if entry.folder {
            fs::create_dir_all(&target)?;
            continue;
        }
        if rest.is_empty() {
            return Err(refused("資料夾的位置是一個檔案".into()));
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = zip.by_index(entry.index)?;
        // 標示的大小可能是假的，所以實際解開時再限制一次。
        let mut file = file.take(entry.size + 1);
        // 名稱只差大小寫的兩個檔案在 Windows 是同一個，不能蓋掉前面的。
        let mut out = File::create_new(&target)?;
        let mut buffer = vec![0; 1 << 16];
        let mut written = 0;
        loop {
            if cancel.is() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let read = file.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            written += read as u64;
            if written > entry.size {
                return Err(refused("內容比標示的大".into()));
            }
            out.write_all(&buffer[..read])?;
            progress(done + written);
        }
        done += written;
        made.push(target);
    }
    // 別的程式可能在途中清掉整個資料夾，後面的會自己再建立，看起來就像成功了。
    if made.iter().all(|file| file.is_file()) {
        Ok(())
    } else {
        Err(io::Error::other("解開的途中有檔案不見了"))
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    use super::*;

    fn make(path: &Path, files: &[(&str, &[u8])]) {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in files {
            if name.ends_with('/') {
                zip.add_directory(*name, SimpleFileOptions::default()).unwrap();
            } else {
                zip.start_file(*name, SimpleFileOptions::default()).unwrap();
                zip.write_all(bytes).unwrap();
            }
        }
        fs::write(path, zip.finish().unwrap().into_inner()).unwrap();
    }

    fn unpack(zip: &Path, to: &Path) -> io::Result<()> {
        let (mut archive, entries) = open(zip)?;
        extract(&mut archive, &entries, &[], to, &Cancel::default(), &|_| {})
    }

    #[test]
    fn names_that_escape_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let zip = dir.path().join("a.zip");
        for name in ["../a", "a/../../b", "/a", "C:/a", "a\\..\\b", "a//b", "CON", "a/nul.txt", "com1", "a.", "a ", "a\u{1}", "a:b", "."] {
            make(&zip, &[("ok", b""), (name, b"x")]);
            assert!(unpack(&zip, &dir.path().join("out")).is_err(), "{name}");
            assert!(!dir.path().join("out").exists(), "{name}：檢查完才開始寫");
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn everything_comes_back() {
        let dir = tempfile::tempdir().unwrap();
        let (zip, out) = (dir.path().join("a.zip"), dir.path().join("out"));
        make(&zip, &[("世界/level.dat", b"1"), ("世界/空的/", b""), ("世界/區域\\r.0.0.mca", b"22")]);
        unpack(&zip, &out).unwrap();
        assert_eq!(fs::read(out.join("世界/區域/r.0.0.mca")).unwrap(), b"22");
        assert!(out.join("世界/空的").is_dir());
        // 只差大小寫：不能悄悄蓋掉。
        make(&zip, &[("a", b"1"), ("A", b"2")]);
        assert!(unpack(&zip, &dir.path().join("two")).is_err());
    }

    #[test]
    fn bombs_are_refused_before_writing() {
        let dir = tempfile::tempdir().unwrap();
        let zip = dir.path().join("a.zip");
        make(&zip, &[("a", &vec![0; 80 << 20])]);
        assert!(unpack(&zip, &dir.path().join("out")).unwrap_err().to_string().contains("不合理"));
        fs::write(&zip, b"x").unwrap();
        assert!(open(&zip).is_err());
    }

    #[test]
    fn names_for_new_worlds() {
        for good in ["world", "我的 世界", "a.b", "新世界 (2)"] {
            assert!(plain_name(good), "{good}");
        }
        for bad in ["", "..", "a/b", "CON", "con.txt", "a.", " ", "a ", "a\nb", "LPT1", &"a".repeat(201)] {
            assert!(!plain_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn deep_or_long_paths_are_refused() {
        let folders = |count: usize| "a/".repeat(count);
        assert!(safe(&format!("{}b", folders(DEPTH - 1)), false).is_ok());
        assert!(safe(&format!("{}b", folders(DEPTH)), false).is_err());
        assert!(safe(&["a".repeat(250).as_str(); 4].join("/"), false).is_err());
    }

    /// 自己做的備份：磁碟上有的都收，會跑到外面的還是不行。
    #[test]
    fn our_own_backups_can_have_any_real_name() {
        for name in ["w/aux.mcfunction", "w/CON", "w/點.", "w/空白 /a", &format!("{}b", "a/".repeat(DEPTH))] {
            assert!(safe(name, true).is_ok() && safe(name, false).is_err(), "{name}");
        }
        for name in ["../a", "a/../../b", "/a", "C:/a", "a\\..\\b", "a//b", "a:b", ".", ""] {
            assert!(safe(name, true).is_err(), "{name}");
        }
    }
}
