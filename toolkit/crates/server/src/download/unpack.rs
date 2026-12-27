//! 安全地解開別人給的 zip：不寫到外面，不被壓縮炸彈塞滿磁碟。備份、加入世界和資料包共用。

use std::fs::{self, File};
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::thread;

use windows_sys::Win32::Globalization::{CP_OEMCP, MB_ERR_INVALID_CHARS, MultiByteToWideChar};
use zip::ZipArchive;
use zip::result::ZipError;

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

/// zip 套件的說明是英文，換成看得懂的。
pub fn explain(e: ZipError) -> io::Error {
    refused(match e {
        ZipError::Io(e) => return e,
        ZipError::UnsupportedArchive(ZipError::PASSWORD_REQUIRED) => "這個 zip 有密碼，不能使用".into(),
        ZipError::InvalidArchive(_) => "不是完整的 zip，可能沒有下載完，或檔案壞了".into(),
        e => format!("這種 zip 不能使用（{e}）"),
    })
}

/// 讀內容時的錯誤：不是 Windows 說的，就是檔案壞了。
pub fn damaged(e: io::Error) -> io::Error {
    if e.raw_os_error().is_some() { e } else { refused("檔案壞了，內容和壓縮的時候不同".into()) }
}

/// 沒有標示 UTF-8 的檔名是用這台電腦的字碼頁寫的，例如檔案總管壓縮的 zip（繁體中文是 Big5）；
/// zip 套件會當成 CP437 而變成亂碼。Big5 有些字的後半是 `\`，所以要先解讀，才能換成 `/`。
fn decode(raw: &[u8], page: u32) -> Option<String> {
    if let Ok(name) = str::from_utf8(raw) {
        return Some(name.into());
    }
    let (length, mut wide) = (i32::try_from(raw.len()).ok()?, vec![0u16; raw.len()]);
    // SAFETY: 長度就是兩邊的大小；一個位元組最多變成一個字。
    let count = unsafe { MultiByteToWideChar(page, MB_ERR_INVALID_CHARS, raw.as_ptr(), length, wide.as_mut_ptr(), length) };
    if count > 0 { String::from_utf16(&wide[..count as usize]).ok() } else { None }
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
    sized(path, false)
}

/// 只讀、不會解開的 zip（資料包）：大小照樣要合理，但是檔名不會變成磁碟上的檔案，所以
/// `aux.mcfunction` 這種函式名稱沒有關係。會跑到外面的還是不行。
pub fn open_only(path: &Path) -> io::Result<(ZipArchive<File>, Vec<Entry>)> {
    sized(path, true)
}

fn sized(path: &Path, own: bool) -> io::Result<(ZipArchive<File>, Vec<Entry>)> {
    let file = File::open(path)?;
    let packed = file.metadata()?.len();
    let (zip, entries) = list(file, own)?;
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
    let mut zip = ZipArchive::new(file).map_err(explain)?;
    if !own && zip.len() > COUNT {
        return Err(refused("裡面的檔案太多".into()));
    }
    let mut entries = Vec::with_capacity(zip.len());
    for index in 0..zip.len() {
        let entry = zip.by_index_raw(index).map_err(explain)?;
        if entry.is_symlink() {
            return Err(refused("裡面有連結，不能使用".into()));
        }
        let name = decode(entry.name_raw(), CP_OEMCP).map_or_else(|| entry.name().map(|name| name.into_owned()), Ok);
        let name = name.map_err(explain)?;
        entries.push(Entry { index, path: safe(&name, own)?, folder: name.ends_with(['/', '\\']), size: entry.size() });
    }
    Ok((zip, entries))
}

/// 剛寫好的檔案。接著就會換上去並說做好了，內容還沒寫進磁碟就斷電的話，會留下大小正確、裡面都是 0
/// 的檔案。湊一批再同時寫：一個一個等的話，幾萬個小檔案要多好幾分鐘。
#[derive(Default)]
pub struct Fresh(Vec<File>);

impl Fresh {
    pub fn add(&mut self, file: File) -> io::Result<()> {
        self.0.push(file);
        if self.0.len() < 64 { Ok(()) } else { self.finish() }
    }

    pub fn finish(&mut self) -> io::Result<()> {
        let files = std::mem::take(&mut self.0);
        thread::scope(|scope| {
            let parts: Vec<_> = files.chunks(8).map(|part| scope.spawn(|| part.iter().try_for_each(File::sync_all))).collect();
            parts.into_iter().try_for_each(|part| part.join().unwrap_or_else(|_| Err(io::ErrorKind::Other.into())))
        })
    }
}

/// 把 `prefix` 底下的東西解到 `to`（要是新的資料夾）。`progress` 收到累計的位元組。
pub fn extract(
    zip: &mut ZipArchive<File>, entries: &[Entry], prefix: &[String], to: &Path, cancel: &Cancel,
    progress: &dyn Fn(u64),
) -> io::Result<()> {
    let to = paths::exact(to);
    fs::create_dir_all(&to)?;
    let mut done = 0;
    let (mut made, mut fresh) = (Vec::new(), Fresh::default());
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
        let file = zip.by_index(entry.index).map_err(explain)?;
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
            let read = file.read(&mut buffer).map_err(damaged)?;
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
        fresh.add(out)?;
        done += written;
        made.push(target);
    }
    fresh.finish()?;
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

    /// 繁體中文的檔案總管用 Big5 寫檔名，沒有標示。「功」「許」「蓋」的後半是反斜線，「育」的是直線。
    #[test]
    fn names_from_the_file_explorer_are_readable() {
        for (raw, name) in [
            (&b"\xA5\x5C\xAF\xE0\xA5\x5D"[..], "功能包"),
            (b"w/\xB3\x5C/\xBB\x5C.txt", "w/許/蓋.txt"),
            (b"\xA8\x7C", "育"),
            ("世界/a".as_bytes(), "世界/a"),
            (b"a\\b", "a\\b"),
        ] {
            assert_eq!(decode(raw, 950).as_deref(), Some(name));
        }
        assert_eq!(decode(b"\xA5", 950), None, "只有半個字");
        // 整條路走一次；字碼頁不同的電腦不適用。
        if decode(b"\xA5\x5C", CP_OEMCP).as_deref() != Some("功") {
            eprintln!("這台電腦的字碼頁不是 Big5，只測了一半");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let (zip, out) = (dir.path().join("a.zip"), dir.path().join("out"));
        make(&zip, &[("w/QQQQQQ/a", b"1"), ("w/QQQQQQ.zip", b"2")]);
        let mut bytes = fs::read(&zip).unwrap();
        for at in 0..bytes.len() - 6 {
            if &bytes[at..at + 6] == b"QQQQQQ" {
                bytes[at..at + 6].copy_from_slice(b"\xA5\x5C\xAF\xE0\xA5\x5D");
            }
        }
        fs::write(&zip, bytes).unwrap();
        unpack(&zip, &out).unwrap();
        assert!(out.join("w/功能包/a").is_file() && out.join("w/功能包.zip").is_file());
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
