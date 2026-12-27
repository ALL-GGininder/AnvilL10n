//! 玩家的存檔：物品、村民商人、生怪磚，一個存檔是一個 JSON（P4-U1）。
//!
//! 內容用介面給的 JSON 原樣存放，格式由呼叫的一方核對；重新序列化會改變意思，例如生怪磚的 `light: {}`
//! （不限亮度）會變成自訂。

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::atomic::{AtomicU32, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumePathNameW, MoveFileExW};
use windows_sys::Win32::System::SystemInformation::GetSystemTime;
use windows_sys::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW,
    SHFileOperationW, SHQUERYRBINFO, SHQueryRecycleBinW,
};

use crate::Home;

/// 目前的格式。之後的版本改了格式就加 1，舊的程式才不會看錯。
const FORMAT: u32 = 1;
/// 檔名最多幾個字。
const LONGEST: usize = 80;
/// 超過這個大小的不讀，也不存；正常的存檔只有幾 KB。
const LARGEST: u64 = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Item,
    Villager,
    Spawner,
}

impl Kind {
    fn folder(self) -> &'static str {
        match self {
            Self::Item => "items",
            Self::Villager => "villagers",
            Self::Spawner => "spawners",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Item => "物品",
            Self::Villager => "村民商人",
            Self::Spawner => "生怪磚",
        }
    }
}

/// 給誰與座標。存檔可能被人用記事本改過，型別不對時當成損壞，不交給畫面。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Places {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<String>,
}

/// 要存的內容。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Draft {
    pub name: String,
    /// 存檔時的指令版本；開啟時只用來提醒。
    pub version: String,
    #[serde(default)]
    pub places: Places,
    /// 輸出方式。
    #[serde(default)]
    pub form: String,
    pub value: Value,
}

/// 存檔的檔案內容。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    format: u32,
    kind: Kind,
    /// 存檔的時間（UTC），例如 `2026-12-25T02:30:00Z`。
    pub saved_at: String,
    #[serde(flatten)]
    pub draft: Draft,
}

/// 清單的一列。壞掉的也列出來，使用者才知道檔案還在。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Listed {
    /// 檔名，不含 `.json`；開啟、改名、刪除時交回來。
    pub file: String,
    pub name: String,
    pub path: PathBuf,
    pub version: Option<String>,
    pub saved_at: Option<String>,
    /// 不能開啟的原因。
    pub problem: Option<String>,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LibraryError {
    /// 已經有同名的存檔（不分大小寫）；`name` 是它的名稱。
    Exists { name: String },
    /// 給人看的原因。
    Failed { message: String },
}

impl LibraryError {
    fn failed(message: impl Into<String>) -> Self {
        Self::Failed { message: message.into() }
    }
}

type Result<T> = std::result::Result<T, LibraryError>;
/// 核對內容是不是這一種；錯誤是給人看的原因。
pub type Check = fn(Kind, &Value) -> std::result::Result<(), String>;

/// 名稱對應的檔名。規則重複套用，結果不變；沒有剩下任何字時是 `None`。
pub fn file_name(name: &str) -> Option<String> {
    let trimmed = |text: &str| text.trim_end_matches(|c: char| c.is_whitespace() || c == '.').to_owned();
    let shortened = |text: &str| trimmed(&text.chars().take(LONGEST).collect::<String>());
    let safe: String = name.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c }).collect();
    let mut file = shortened(&trimmed(safe.trim_start()));
    if is_reserved(&file) {
        file = shortened(&format!("_{file}"));
    }
    (!file.is_empty()).then_some(file)
}

/// Windows 保留給裝置的名稱；第一個點之前相同就算，不管副檔名。
fn is_reserved(file: &str) -> bool {
    let stem = file.split('.').next().unwrap_or_default().trim_end().to_uppercase();
    let numbered = |device: &str| {
        stem.strip_prefix(device).is_some_and(|rest| {
            let mut rest = rest.chars();
            matches!((rest.next(), rest.next()), (Some('1'..='9' | '¹' | '²' | '³'), None))
        })
    };
    ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str()) || numbered("COM") || numbered("LPT")
}

pub struct Library {
    folder: PathBuf,
    check: Check,
}

impl Library {
    pub fn new(home: &Home, check: Check) -> Self {
        Self { folder: home.path().join("library"), check }
    }

    fn folder(&self, kind: Kind) -> PathBuf {
        self.folder.join(kind.folder())
    }

    fn path(&self, kind: Kind, file: &str) -> PathBuf {
        self.folder(kind).join(format!("{file}.json"))
    }

    /// 介面傳來的檔名。套用規則後要和自己相同，所以不會指到別的資料夾。
    fn known(&self, kind: Kind, file: &str) -> Result<PathBuf> {
        if file_name(file).as_deref() != Some(file) {
            return Err(LibraryError::failed(format!("檔名「{file}」不能使用。請在檔案總管改名，再重新開啟清單。")));
        }
        Ok(self.path(kind, file))
    }

    /// 由新到舊；不能開啟的在最後。
    pub fn list(&self, kind: Kind) -> Result<Vec<Listed>> {
        let folder = match fs::read_dir(self.folder(kind)) {
            Ok(folder) => folder,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(LibraryError::failed(format!("讀不到存檔的資料夾（{e}）。"))),
        };
        let mut found: Vec<Listed> = folder
            .filter_map(|entry| {
                let path = entry.ok()?.path();
                let is_save = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) && path.is_file();
                let file = path.file_stem()?.to_str()?.to_owned();
                is_save.then(|| match self.known(kind, &file).and_then(|path| self.read(kind, &path)) {
                    Ok(saved) => Listed {
                        file,
                        name: saved.draft.name,
                        path,
                        version: Some(saved.draft.version),
                        saved_at: Some(saved.saved_at),
                        problem: None,
                    },
                    Err(e) => {
                        let (LibraryError::Failed { message } | LibraryError::Exists { name: message }) = e;
                        Listed { name: file.clone(), file, path, version: None, saved_at: None, problem: Some(message) }
                    }
                })
            })
            .collect();
        found.sort_by(|a, b| b.saved_at.cmp(&a.saved_at).then_with(|| a.name.cmp(&b.name)));
        Ok(found)
    }

    pub fn load(&self, kind: Kind, file: &str) -> Result<Saved> {
        self.read(kind, &self.known(kind, file)?)
    }

    fn read(&self, kind: Kind, path: &Path) -> Result<Saved> {
        let failed = LibraryError::failed;
        let size = fs::metadata(path).map_err(|e| failed(format!("讀不到這個存檔（{e}）。")))?.len();
        if size > LARGEST {
            return Err(LibraryError::failed("檔案超過 1 MB，不像是存檔，所以沒有讀取。"));
        }
        let text = fs::read(path).map_err(|e| failed(format!("讀不到這個存檔（{e}）。")))?;
        // 用記事本改過的檔案，開頭可能有 BOM。
        let text = text.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&text);
        let all: Value = serde_json::from_slice(text).map_err(|e| failed(format!("檔案損壞，讀不懂內容（{e}）。")))?;
        if all["format"].as_u64().is_some_and(|format| format > u64::from(FORMAT)) {
            return Err(LibraryError::failed("這是比較新的 AnvilKit 存的，請更新程式再開啟。"));
        }
        let saved: Saved = serde_json::from_value(all).map_err(|e| failed(format!("檔案損壞，讀不懂內容（{e}）。")))?;
        if saved.kind != kind {
            return Err(failed(format!("這是{}的存檔，不是{}。", saved.kind.title(), kind.title())));
        }
        (self.check)(kind, &saved.draft.value).map_err(failed)?;
        Ok(saved)
    }

    /// 存成新的檔案；已經有同名的時，`replace` 才會取代。回傳檔名。
    pub fn save(&self, kind: Kind, draft: Draft, replace: bool) -> Result<String> {
        (self.check)(kind, &draft.value).map_err(LibraryError::failed)?;
        let saved = Saved { format: FORMAT, kind, saved_at: now(), draft };
        let file = self.name_for(&saved)?;
        let path = self.path(kind, &file);
        let temporary = self.write(kind, &saved)?;
        self.place(kind, &temporary, &path, replace)?;
        Ok(file)
    }

    /// 改名。中途失敗時，至少留下一份完整的檔案。
    pub fn rename(&self, kind: Kind, file: &str, name: &str, replace: bool) -> Result<String> {
        let old = self.known(kind, file)?;
        let mut saved = self.read(kind, &old)?;
        saved.draft.name = name.to_owned();
        let renamed = self.name_for(&saved)?;
        let new = self.path(kind, &renamed);
        // 只改大小寫，或檔名沒變時就是同一個檔案，絕不能把「舊的」刪掉。
        let same = matches!((fs::canonicalize(&old), fs::canonicalize(&new)), (Ok(a), Ok(b)) if a == b);
        let temporary = self.write(kind, &saved)?;
        if same {
            self.place(kind, &temporary, &old, true)?;
            if old != new {
                fs::rename(&old, &new).map_err(|e| LibraryError::failed(format!("名稱已經改了，但檔名沒有跟著改（{e}）。")))?;
            }
            return Ok(renamed);
        }
        self.place(kind, &temporary, &new, replace)?;
        fs::remove_file(&old).map_err(|e| LibraryError::failed(format!("已經存成新的名稱，但舊的檔案刪不掉（{e}）。")))?;
        Ok(renamed)
    }

    /// 刪除。`recycle` 平常是移到資源回收筒，測試時換成別的。
    pub fn delete(&self, kind: Kind, file: &str, recycle: fn(&Path) -> io::Result<()>) -> Result<()> {
        // 檔名不合規則的也要刪得掉，但只限這個資料夾裡的檔案。
        let inside = !file.is_empty() && !file.contains(['/', '\\', ':']) && file != "..";
        let path = self.path(kind, file);
        if !inside || !path.is_file() {
            return Err(LibraryError::failed("找不到這個存檔，可能已經被移走。"));
        }
        recycle(&path).map_err(|e| LibraryError::failed(format!("沒有刪除，檔案還在（{e}）。")))
    }

    fn name_for(&self, saved: &Saved) -> Result<String> {
        file_name(&saved.draft.name).ok_or_else(|| LibraryError::failed("請輸入名稱；只有空白或點的不能用。"))
    }

    /// 先寫到旁邊，中途當掉不會留下一半的存檔。
    fn write(&self, kind: Kind, saved: &Saved) -> Result<PathBuf> {
        static NUMBER: AtomicU32 = AtomicU32::new(0);
        let folder = self.folder(kind);
        let path = folder.join(format!(".{}-{}.tmp", std::process::id(), NUMBER.fetch_add(1, Ordering::Relaxed)));
        let text = serde_json::to_vec_pretty(saved).map_err(|e| LibraryError::failed(format!("沒有存檔（{e}）。")))?;
        if text.len() as u64 > LARGEST {
            return Err(LibraryError::failed("內容超過 1 MB，存了會打不開，所以沒有存檔。這麼長的指令遊戲也不能用，請減少內容。"));
        }
        let written = fs::create_dir_all(&folder).and_then(|()| fs::write(&path, text));
        written.map_err(|e| {
            let _ = fs::remove_file(&path);
            LibraryError::failed(format!("沒有存檔（{e}）。"))
        })?;
        Ok(path)
    }

    /// 把寫好的檔案換成正式的名稱；不取代時由系統保證不會蓋掉別的檔案。
    fn place(&self, kind: Kind, temporary: &Path, path: &Path, replace: bool) -> Result<()> {
        let moved = if replace { fs::rename(temporary, path) } else { move_new(temporary, path) };
        moved.map_err(|e| {
            let _ = fs::remove_file(temporary);
            if !replace && path.exists() {
                let file = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                return LibraryError::Exists { name: self.read(kind, path).map_or(file, |saved| saved.draft.name) };
            }
            LibraryError::failed(format!("沒有存檔（{e}）。"))
        })
    }
}

fn wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain([0]).collect()
}

/// 改名，已經有同名的檔案時失敗。標準函式庫的 `rename` 會直接蓋掉。
fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (wide(from), wide(to));
    // SAFETY: 兩個都是以 0 結尾、呼叫期間有效的字串。
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// 真正的位置：看穿 `subst` 的代號和上層的連結。自己是連結時不看穿，才不會刪到它指到的地方。
/// 資源回收筒的函式不收 `\\?\`，所以換成一般的寫法；網路上的位置是 `None`。
fn direct(path: &Path) -> io::Result<Option<PathBuf>> {
    let (parent, name) = path.parent().zip(path.file_name()).ok_or(io::ErrorKind::InvalidInput)?;
    let parent = fs::canonicalize(parent)?;
    let mut parts = parent.components();
    let Some(Component::Prefix(prefix)) = parts.next() else { return Ok(None) };
    let (Prefix::VerbatimDisk(letter) | Prefix::Disk(letter)) = prefix.kind() else { return Ok(None) };
    let mut real = PathBuf::from(format!("{}:", char::from(letter)));
    real.extend(parts);
    Ok(Some(real.join(name)))
}

/// 這個磁碟有沒有資源回收筒。網路磁碟機和隨身碟沒有。
fn has_bin(path: &Path) -> bool {
    /// 固定的磁碟（`DRIVE_FIXED`）。
    const FIXED: u32 = 3;
    let (path, mut root) = (wide(path), [0; 300]);
    // SAFETY: 全部是 0 的結構是有效的初值；字串以 0 結尾，最多只寫入 `root` 的長度。
    unsafe {
        let mut bin: SHQUERYRBINFO = std::mem::zeroed();
        bin.cbSize = size_of::<SHQUERYRBINFO>() as u32;
        GetVolumePathNameW(path.as_ptr(), root.as_mut_ptr(), root.len() as u32) != 0
            && GetDriveTypeW(root.as_ptr()) == FIXED
            && SHQueryRecycleBinW(root.as_ptr(), &mut bin) == 0
    }
}

/// 移到資源回收筒。沒有資源回收筒的位置不刪：Windows 在那裡會直接永久刪除，而且不一定會先問。
/// 太大放不下時，Windows 會先問使用者。
pub fn recycle(path: &Path) -> io::Result<()> {
    fs::symlink_metadata(path)?;
    let Some(path) = &direct(path)?.filter(|path| has_bin(path)) else {
        return Err(io::Error::other("這個位置沒有資源回收筒，刪掉就救不回來。真的不要的話，請自己到檔案總管刪除"));
    };
    let mut from = wide(path);
    from.push(0);
    let flags = FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT | FOF_WANTNUKEWARNING;
    // SAFETY: 全部是 0 的結構是有效的初值；`pFrom` 以兩個 0 結尾，呼叫期間有效。
    let (code, aborted) = unsafe {
        let mut work: SHFILEOPSTRUCTW = std::mem::zeroed();
        work.wFunc = FO_DELETE;
        work.pFrom = from.as_ptr();
        work.fFlags = flags as u16;
        (SHFileOperationW(&mut work), work.fAnyOperationsAborted)
    };
    match (code, aborted) {
        (0, 0) if !path.exists() => Ok(()),
        (0, _) => Err(io::Error::other("已經取消")),
        // 裡面有檔案開著時，實際收到的是這幾個。
        (0x05 | 0x20 | 0x78 | 0x7c, _) => Err(io::Error::other("裡面有檔案正被別的程式使用，或沒有權限")),
        (code, _) => Err(io::Error::other(format!("Windows 回報錯誤 {code:#x}"))),
    }
}

fn now() -> String {
    // SAFETY: 只寫入這個區域變數。
    let t = unsafe {
        let mut t = std::mem::zeroed();
        GetSystemTime(&mut t);
        t
    };
    let (year, month, day, hour, minute, second) = (t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
    format!("{year}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn check(kind: Kind, value: &Value) -> std::result::Result<(), String> {
        let bad = |e: serde_json::Error| e.to_string();
        match kind {
            Kind::Item => serde_json::from_value::<anvilkit_core::Item>(value.clone()).map(drop).map_err(bad),
            Kind::Villager => serde_json::from_value::<anvilkit_core::entity::Villager>(value.clone()).map(drop).map_err(bad),
            Kind::Spawner => serde_json::from_value::<anvilkit_core::entity::Spawner>(value.clone()).map(drop).map_err(bad),
        }
    }

    fn library() -> (tempfile::TempDir, Library) {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::new(&Home::at(dir.path()), check);
        (dir, library)
    }

    fn item(name: &str, id: &str) -> Draft {
        Draft {
            name: name.into(),
            version: "1.21.4".into(),
            places: Places { selector: Some("@p".into()), position: None },
            form: "command".into(),
            value: json!({"id": id}),
        }
    }

    fn files(library: &Library, kind: Kind) -> Vec<String> {
        let mut names: Vec<_> =
            fs::read_dir(library.folder(kind)).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    /// 網路磁碟沒有資源回收筒，Windows 會不問就永久刪除：要先擋下來。
    #[test]
    fn nothing_is_deleted_where_there_is_no_bin() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("世界");
        fs::create_dir(&path).unwrap();
        assert!(has_bin(&direct(&path).unwrap().unwrap()));
        assert!(recycle(&dir.path().join("沒有")).is_err());
        let way = PathBuf::from(path.to_string_lossy().replace('/', "\\").replacen("C:", r"\\localhost\C$", 1));
        if !way.is_dir() {
            eprintln!("這台電腦不能用網路路徑連到自己，沒有測到");
            return;
        }
        let error = recycle(&way).unwrap_err().to_string();
        assert!(error.contains("沒有資源回收筒") && path.is_dir(), "{error}");
    }

    /// 上層的連結要看穿，才找得到真正的磁碟；自己是連結時只刪連結。
    #[test]
    fn only_the_folders_above_are_followed() {
        let dir = tempfile::tempdir().unwrap();
        let (real, link) = (dir.path().join("real"), dir.path().join("link"));
        fs::create_dir(&real).unwrap();
        let plain = |path: &Path| path.to_string_lossy().replace('/', "\\");
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J", &plain(&link), &plain(&real)]).output().unwrap();
        assert!(made.status.success(), "{made:?}");
        assert_eq!(direct(&link.join("a")).unwrap(), direct(&real.join("a")).unwrap());
        assert_ne!(direct(&link).unwrap(), direct(&real).unwrap());
    }

    #[test]
    fn names_become_safe_file_names() {
        let long = "長".repeat(100);
        let spaces = format!("CON{}x", " ".repeat(77));
        let dotted = format!("CON.{}", "a".repeat(76));
        for (name, file) in [
            (r"..\x", Some(".._x".to_owned())),
            ("CON", Some("_CON".into())),
            ("con", Some("_con".into())),
            ("com¹.txt", Some("_com¹.txt".into())),
            ("COM10", Some("COM10".into())),
            ("a:b", Some("a_b".into())),
            ("a..b", Some("a..b".into())),
            ("  守夜人之劍 . ", Some("守夜人之劍".into())),
            (long.as_str(), Some("長".repeat(80))),
            ("...", None),
            (". .", None),
            ("", None),
            ("CON .a", Some("_CON .a".into())),
            (dotted.as_str(), Some(format!("_CON.{}", "a".repeat(75)))),
            (spaces.as_str(), Some("_CON".into())),
        ] {
            assert_eq!(file_name(name), file, "{name:?}");
        }
    }

    #[test]
    fn the_rule_gives_the_same_result_when_repeated() {
        // 固定的亂數，出錯時可以重現。
        let mut seed = 0x2545_F491_4F6C_DD1D_u64;
        let mut next = |most: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % most as u64) as usize
        };
        let parts = ["CON", "nul", "COM1", "lpt³", ".", "..", " ", "\u{3000}", "/", "\\", ":", "a", "劍", "\u{7}", "_", "😀", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"];
        for _ in 0..20_000 {
            let name: String = (0..next(9)).map(|_| parts[next(parts.len())]).collect();
            if let Some(file) = file_name(&name) {
                assert_eq!(file_name(&file).as_ref(), Some(&file), "{name:?}");
                assert!(file.chars().count() <= LONGEST && !file.contains(['/', '\\', ':']), "{name:?}");
            }
        }
    }

    #[test]
    fn odd_names_can_be_opened_renamed_and_deleted() {
        let (_dir, library) = library();
        for name in [r"..\x", "CON", "a:b", "a..b", "CON .a", &format!("CON{}x", " ".repeat(77)), &"長".repeat(100)] {
            let file = library.save(Kind::Item, item(name, "stone"), false).unwrap();
            assert_eq!(library.load(Kind::Item, &file).unwrap().draft.name, name);
            let renamed = library.rename(Kind::Item, &file, "新的", false).unwrap();
            assert_eq!(files(&library, Kind::Item), ["新的.json"], "{name:?}");
            library.delete(Kind::Item, &renamed, |path| fs::remove_file(path)).unwrap();
            assert!(files(&library, Kind::Item).is_empty());
        }
    }

    #[test]
    fn keeps_the_content_exactly() {
        let (_dir, library) = library();
        let value = json!({"mobs": [{"id": "zombie", "equipment": {"mainhand": {"id": "iron_sword", "count": 1}}}], "light": {}});
        let draft = Draft { value: value.clone(), form: "give".into(), places: Places { selector: None, position: Some("~ ~1 ~".into()) }, ..item("不限亮度", "") };
        let file = library.save(Kind::Spawner, draft.clone(), false).unwrap();
        let saved = library.load(Kind::Spawner, &file).unwrap();
        assert_eq!(saved.draft, draft);
        assert_eq!(serde_json::to_string(&saved.draft.value).unwrap(), serde_json::to_string(&value).unwrap());
        assert!(saved.saved_at.len() == 20 && saved.saved_at.ends_with('Z'), "{}", saved.saved_at);
        let villager = json!({"profession": "farmer", "trades": [{"buy": {"id": "emerald", "count": 64}, "sell": {"id": "bread"}}]});
        let file = library.save(Kind::Villager, Draft { value: villager.clone(), ..item("老王", "") }, false).unwrap();
        assert_eq!(library.load(Kind::Villager, &file).unwrap().draft.value, villager);
    }

    #[test]
    fn a_taken_name_never_overwrites_without_asking() {
        let (_dir, library) = library();
        library.save(Kind::Item, item("Sword", "iron_sword"), false).unwrap();
        library.save(Kind::Item, item("axe", "iron_axe"), false).unwrap();
        let taken = Err(LibraryError::Exists { name: "Sword".into() });
        assert_eq!(library.save(Kind::Item, item("sword", "gold_ingot"), false), taken);
        assert_eq!(library.rename(Kind::Item, "axe", "SWORD", false), taken);
        assert_eq!(files(&library, Kind::Item), ["Sword.json", "axe.json"], "兩份都還在，也沒有留下暫存檔");
        assert_eq!(library.load(Kind::Item, "Sword").unwrap().draft.value["id"], "iron_sword");
        library.save(Kind::Item, item("Sword", "gold_ingot"), true).unwrap();
        assert_eq!(library.load(Kind::Item, "Sword").unwrap().draft.value["id"], "gold_ingot");
        library.rename(Kind::Item, "axe", "Sword", true).unwrap();
        assert_eq!(files(&library, Kind::Item), ["Sword.json"]);
        assert_eq!(library.load(Kind::Item, "Sword").unwrap().draft.value["id"], "iron_axe");
    }

    #[test]
    fn only_changing_the_case_keeps_the_file() {
        let (_dir, library) = library();
        library.save(Kind::Item, item("sword", "iron_sword"), false).unwrap();
        assert_eq!(library.rename(Kind::Item, "sword", "Sword", false).unwrap(), "Sword");
        assert_eq!(files(&library, Kind::Item), ["Sword.json"]);
        let saved = library.load(Kind::Item, "Sword").unwrap();
        assert_eq!((saved.draft.name.as_str(), &saved.draft.value["id"]), ("Sword", &json!("iron_sword")));
        // 名稱不同但檔名相同。
        assert_eq!(library.rename(Kind::Item, "Sword", "Sword. ", false).unwrap(), "Sword");
        assert_eq!(library.load(Kind::Item, "Sword").unwrap().draft.name, "Sword. ");
        assert_eq!(files(&library, Kind::Item), ["Sword.json"]);
    }

    #[test]
    fn what_cannot_be_opened_later_is_not_saved() {
        let (_dir, library) = library();
        library.save(Kind::Item, item("劍", "stone"), false).unwrap();
        let value = json!({"id": "stone", "lore": [{"text": "長".repeat(LARGEST as usize / 3)}]});
        let huge = Draft { value, ..item("劍", "stone") };
        let LibraryError::Failed { message } = library.save(Kind::Item, huge, true).unwrap_err() else { panic!() };
        assert!(message.contains("1 MB"), "{message}");
        assert_eq!(library.load(Kind::Item, "劍").unwrap().draft, item("劍", "stone"), "原來的還在");
        assert_eq!(fs::read_dir(library.folder(Kind::Item)).unwrap().count(), 1, "沒有留下暫存檔");
    }

    #[test]
    fn a_bad_file_only_affects_its_own_row() {
        let (_dir, library) = library();
        library.save(Kind::Item, item("好的", "stone"), false).unwrap();
        let folder = library.folder(Kind::Item);
        let wrong = |kind: &str, format: u32, value: Value| {
            json!({"format": format, "kind": kind, "name": "x", "version": "1", "saved_at": "z", "value": value}).to_string()
        };
        for (file, text) in [
            ("壞掉", "{".to_owned()),
            ("空的", String::new()),
            ("太大", " ".repeat(LARGEST as usize + 1)),
            ("較新", wrong("item", 2, json!({"id": "stone", "new": 1}))),
            ("別種", wrong("villager", 1, json!({"trades": []}))),
            ("內容不對", wrong("item", 1, json!({"trades": []}))),
        ] {
            fs::write(folder.join(format!("{file}.json")), text).unwrap();
        }
        fs::write(folder.join("說明.txt"), "不是存檔").unwrap();
        let found = library.list(Kind::Item).unwrap();
        assert_eq!((found.len(), found[0].name.as_str(), &found[0].problem), (7, "好的", &None));
        for (file, words) in [("壞掉", "損壞"), ("空的", "損壞"), ("太大", "1 MB"), ("較新", "更新程式"), ("別種", "村民商人"), ("內容不對", "trades")] {
            let row = found.iter().find(|row| row.file == file).unwrap();
            assert!(row.problem.as_ref().unwrap().contains(words), "{row:?}");
            assert!(library.load(Kind::Item, file).is_err() && library.rename(Kind::Item, file, "新", false).is_err());
            assert!(row.path.is_file());
        }
        assert_eq!(library.list(Kind::Villager), Ok(vec![]), "還沒有資料夾");
    }

    #[test]
    fn places_of_the_wrong_type_are_a_damaged_file() {
        let (_dir, library) = library();
        let file = library.save(Kind::Item, item("手改", "stone"), false).unwrap();
        let path = library.path(Kind::Item, &file);
        for places in [json!({"selector": 5}), json!({"position": ["~"]}), json!("@p")] {
            let mut content: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            content["places"] = places;
            fs::write(&path, content.to_string()).unwrap();
            let Err(LibraryError::Failed { message }) = library.load(Kind::Item, &file) else { panic!() };
            assert!(message.contains("檔案損壞"), "{message}");
        }
    }

    #[test]
    fn a_failed_delete_keeps_the_file_and_explains() {
        let (dir, library) = library();
        let file = library.save(Kind::Item, item("劍", "iron_sword"), false).unwrap();
        let error = library.delete(Kind::Item, &file, |_| Err(io::Error::other("測試"))).unwrap_err();
        assert!(matches!(&error, LibraryError::Failed { message } if message.contains("檔案還在")), "{error:?}");
        assert!(library.load(Kind::Item, &file).is_ok());
        fs::write(dir.path().join("外面.json"), "{}").unwrap();
        for outside in ["..", r"..\..\外面", "../../外面", "", "沒有這個"] {
            assert!(library.delete(Kind::Item, outside, |path| fs::remove_file(path)).is_err(), "{outside}");
        }
        assert!(dir.path().join("外面.json").exists());
    }

    #[test]
    fn a_wrong_value_is_not_saved() {
        let (_dir, library) = library();
        let wrong = Draft { value: json!({"id": 3}), ..item("錯的", "") };
        assert!(matches!(library.save(Kind::Item, wrong, false), Err(LibraryError::Failed { .. })));
        assert!(!library.folder(Kind::Item).exists());
        assert!(matches!(library.save(Kind::Item, item(" . ", "stone"), false), Err(LibraryError::Failed { .. })));
    }
}
