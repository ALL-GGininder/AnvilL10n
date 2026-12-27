//! 資料包與伺服器資源包（計畫 6.11）。
//!
//! 資料包每個世界各自一份，放在 `<世界>/datapacks`。伺服器資源包只是一個網址：
//! 伺服器不會自己傳檔案，所以使用者要先放到自己的網路空間。

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use anvilkit_component::download::{Moved, download_here};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha1::{Digest, Sha1};
use zip::ZipArchive;
use zip::result::ZipError;

use crate::check::free;
use crate::fetch::Cancel;
use crate::folder::{Config, Folder};
use crate::jar;
use crate::keeper::world;
use crate::lang::entry;
use crate::nbt::{self, Tag};
use crate::unpack::{self, plain_name};

const META: &str = "pack.mcmeta";
const META_LIMIT: u64 = 1 << 20;
/// 遊戲收得下多大的伺服器資源包（推定 250 MB，還沒有實際試過）。
pub const RESOURCE_LIMIT: u64 = 250 << 20;
/// 複製資料包時，磁碟要留的空間。
const ROOM: u64 = 512 << 20;

fn refused(reason: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, reason.into())
}

/// 格式的編號。1.21.9 起分成主、次兩個數字；以前的只有主要的。
pub type Format = (u32, u32);

/// 資料包說自己支援哪些格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Range {
    pub from: Format,
    pub to: Format,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Pack {
    /// 檔名或資料夾名稱。伺服器叫它 `file/<名稱>`。
    pub name: String,
    pub about: String,
    pub range: Option<Range>,
    /// 支援這個伺服器的版本。看不懂時是 `None`。
    pub fits: Option<bool>,
    /// 有世界生成的內容：重新啟動後才生效，已經產生的地形不會改變。
    pub terrain: bool,
    /// 不能使用的原因。
    pub problem: Option<String>,
}

/// 文字元件只留文字。
fn plain(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(all) => all.iter().map(plain).collect(),
        Value::Object(map) => {
            let own = ["text", "fallback", "translate"].iter().find_map(|key| map.get(*key)).map(plain).unwrap_or_default();
            own + &map.get("extra").map(plain).unwrap_or_default()
        }
        _ => String::new(),
    }
}

fn number(value: &Value) -> Option<u32> {
    value.as_u64().and_then(|number| u32::try_from(number).ok())
}

/// `last` 是只寫主要編號時，次要的算多少：下限是 0，上限是全部。
fn format(value: &Value, last: u32) -> Option<Format> {
    match value {
        Value::Array(pair) => match pair.as_slice() {
            [major] => Some((number(major)?, last)),
            [major, minor] => Some((number(major)?, number(minor)?)),
            _ => None,
        },
        other => Some((number(other)?, last)),
    }
}

/// 1.21.9 起的寫法是 `min_format`、`max_format`；以前是 `pack_format` 和 `supported_formats`。
/// `new` 是從第幾號開始的：更舊的伺服器不認得新的寫法。
fn range(pack: &Value, server: Format, new: u32) -> Option<Range> {
    if server.0 >= new
        && let (Some(from), Some(to)) = (pack.get("min_format"), pack.get("max_format"))
    {
        return Some(Range { from: format(from, 0)?, to: format(to, u32::MAX)? });
    }
    let whole = |from: u32, to: u32| Range { from: (from, 0), to: (to, u32::MAX) };
    match pack.get("supported_formats") {
        Some(Value::Array(pair)) if pair.len() == 2 => Some(whole(number(&pair[0])?, number(&pair[1])?)),
        Some(Value::Object(map)) => Some(whole(number(map.get("min_inclusive")?)?, number(map.get("max_inclusive")?)?)),
        Some(only @ Value::Number(_)) => number(only).map(|only| whole(only, only)),
        _ => number(pack.get("pack_format")?).map(|only| whole(only, only)),
    }
}

/// 從第幾號開始用新的寫法：資料包和資源包各自編號（1.21.9 是 88 和 69）。
const NEW_DATA: u32 = 82;
const NEW_RESOURCE: u32 = 65;

fn read_meta(text: &[u8], server: Format, new: u32) -> Result<(String, Option<Range>), String> {
    let text = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(text);
    let meta: Value = serde_json::from_slice(text).map_err(|e| format!("pack.mcmeta 的格式壞了（第 {} 行）", e.line()))?;
    let pack = meta.get("pack").filter(|pack| pack.is_object()).ok_or("pack.mcmeta 裡沒有 pack")?;
    let about: String = pack.get("description").map(plain).unwrap_or_default().chars().take(300).collect();
    Ok((about, range(pack, server, new)))
}

fn is_terrain<'a>(mut paths: impl Iterator<Item = &'a [String]>) -> bool {
    paths.any(|path| path.len() > 3 && path[0] == "data" && ["worldgen", "dimension", "dimension_type"].contains(&path[2].as_str()))
}

/// 看一個資料包。只讀不改。
pub fn inspect(path: &Path, server: Format) -> Pack {
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let result = (|| -> Result<(String, Option<Range>, bool), String> {
        if path.is_dir() {
            let text = fs::read(path.join(META)).map_err(|_| "裡面沒有 pack.mcmeta".to_owned())?;
            if text.len() as u64 > META_LIMIT {
                return Err("pack.mcmeta 太大".into());
            }
            let (about, range) = read_meta(&text, server, NEW_DATA)?;
            let has = |space: fs::DirEntry| ["worldgen", "dimension", "dimension_type"].iter().any(|kind| space.path().join(kind).is_dir());
            let terrain = fs::read_dir(path.join("data")).into_iter().flatten().flatten().any(has);
            return Ok((about, range, terrain));
        }
        let broken = |e: io::Error| if jar::opens(path).is_err() { format!("{e}，請重新下載") } else { e.to_string() };
        let (mut zip, entries) = unpack::open_only(path).map_err(broken)?;
        let unreadable = |e: io::Error| match e.get_ref() {
            Some(inner) if inner.is::<ZipError>() => "讀不到 pack.mcmeta，可能有密碼，或用了特別的壓縮方式。請解開之後用 Windows 內建的壓縮重做".to_owned(),
            _ => e.to_string(),
        };
        let text = entry(&mut zip, META, META_LIMIT).map_err(unreadable)?;
        let text = text.ok_or_else(|| {
            let deeper = entries.iter().any(|entry| entry.path.len() > 1 && entry.path.last().is_some_and(|last| last == META));
            if deeper { "多包了一層資料夾，請解開之後重新壓縮裡面的內容" } else { "裡面沒有 pack.mcmeta" }.to_owned()
        })?;
        let (about, range) = read_meta(&text, server, NEW_DATA)?;
        Ok((about, range, is_terrain(entries.iter().map(|entry| entry.path.as_slice()))))
    })();
    match result {
        Ok((about, range, terrain)) => {
            let fits = range.map(|range| (range.from..=range.to).contains(&server));
            Pack { name, about, range, fits, terrain, problem: None }
        }
        Err(reason) => Pack { name, about: String::new(), range: None, fits: None, terrain: false, problem: Some(reason) },
    }
}

/// 伺服器的資料包格式和資源包格式，寫在 `version.json`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Formats {
    pub data: Format,
    pub resource: Format,
}

pub fn formats(jar: &Path) -> io::Result<Formats> {
    let bad = || io::Error::new(io::ErrorKind::InvalidData, "version.json 沒有資料包的格式");
    let text = entry(&mut ZipArchive::new(File::open(jar)?)?, "version.json", META_LIMIT)?.ok_or_else(bad)?;
    let about: Value = serde_json::from_slice(&text)?;
    let version = &about["pack_version"];
    let read = |kind: &str| {
        let part = |end: &str| number(&version[format!("{kind}{end}")]);
        part("_major").map(|major| (major, part("_minor").unwrap_or(0))).or_else(|| part("").map(|major| (major, 0)))
    };
    Ok(Formats { data: read("data").ok_or_else(bad)?, resource: read("resource").ok_or_else(bad)? })
}

fn place(folder: &Folder, config: &Config) -> PathBuf {
    folder.files(config).join(world(folder, config)).join("datapacks")
}

/// 目前的世界裡全部的資料包，照名稱排。
pub fn list(folder: &Folder, config: &Config) -> io::Result<Vec<Pack>> {
    let server = formats(&folder.game_jar(config))?.data;
    let mut found: Vec<Pack> = fs::read_dir(place(folder, config))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().is_dir() || entry.path().extension().is_some_and(|kind| kind.eq_ignore_ascii_case("zip")))
        .map(|entry| inspect(&entry.path(), server))
        .collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(found)
}

/// 停止時從 `level.dat` 看啟用了哪些，前面的先載入。讀不到時是 `None`（例如還沒產生世界）。
pub fn enabled(folder: &Folder, config: &Config) -> Option<Vec<String>> {
    listed(folder, config, "Enabled")
}

/// 使用者停用過的。兩邊都沒有的是新加入的，遊戲下次啟動時會自己啟用。
pub fn disabled(folder: &Folder, config: &Config) -> Vec<String> {
    listed(folder, config, "Disabled").unwrap_or_default()
}

fn listed(folder: &Folder, config: &Config, kind: &str) -> Option<Vec<String>> {
    let path = folder.files(config).join(world(folder, config)).join("level.dat");
    let tag = nbt::read(&fs::read(path).ok()?).ok()?;
    let Tag::List(names) = tag.get(&["Data", "DataPacks", kind])? else { return None };
    Some(names.iter().filter_map(|name| if let Tag::Text(name) = name { Some(name.clone()) } else { None }).collect())
}

/// 加入一個資料包：檢查過才**複製**，原來的不動。傳回加入之後的樣子。
pub fn add(folder: &Folder, config: &Config, from: &Path, cancel: &Cancel) -> io::Result<Pack> {
    let server = formats(&folder.game_jar(config))?.data;
    let mut pack = inspect(from, server);
    // 遊戲只認得小寫的 `.zip`。
    if let Some(at) = pack.name.len().checked_sub(4).filter(|at| from.is_file() && pack.name.is_char_boundary(*at)) {
        pack.name = pack.name[..at].to_owned() + &pack.name[at..].to_ascii_lowercase();
    }
    if let Some(reason) = &pack.problem {
        return Err(refused(format!("不能使用這個資料包：{reason}。")));
    }
    if !plain_name(&pack.name) || pack.name.contains('"') {
        return Err(refused("這個檔名不能使用，請先改名。"));
    }
    let into = place(folder, config);
    let to = into.join(&pack.name);
    if to.exists() {
        return Err(refused("已經有同名的資料包。"));
    }
    fs::create_dir_all(&into)?;
    if free(&into)? < ROOM {
        return Err(io::ErrorKind::StorageFull.into());
    }
    // 放在 `datapacks` 外面：裡面有 `pack.mcmeta` 的資料夾，伺服器都會當成資料包，複製到一半就會載入。
    // 開頭是這個名稱的，中途當掉的話下次啟動前會清掉。
    let half = HalfWay(folder.files(config).join(format!(".anvilkit-restore-pack-{}", crate::journal::now())));
    copy(from, &half.0, cancel)?;
    fs::rename(&half.0, to)?;
    Ok(pack)
}

struct HalfWay(PathBuf);

impl Drop for HalfWay {
    fn drop(&mut self) {
        let _ = if self.0.is_dir() { fs::remove_dir_all(&self.0) } else { fs::remove_file(&self.0) };
    }
}

fn copy(from: &Path, to: &Path, cancel: &Cancel) -> io::Result<()> {
    if cancel.is() {
        return Err(io::Error::new(io::ErrorKind::ConnectionAborted, "已經取消"));
    }
    if !from.is_dir() {
        return fs::copy(from, to).map(drop);
    }
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        if entry.file_type()?.is_symlink() {
            return Err(refused("裡面有連結，不能使用。"));
        }
        copy(&entry.path(), &to.join(entry.file_name()), cancel)?;
    }
    Ok(())
}

/// 移到資源回收筒。只能移除 `datapacks` 裡的檔案，遊戲內建的不在這裡。
pub fn remove(folder: &Folder, config: &Config, name: &str, recycle: &dyn Fn(&Path) -> io::Result<()>) -> io::Result<()> {
    let path = place(folder, config).join(name);
    if !plain_name(name) || !path.exists() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "找不到這個資料包。遊戲內建的不能移除。"));
    }
    recycle(&path)
}

/// 對資料包做的事。`name` 是 `datapacks` 裡的檔名。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "pack", rename_all = "snake_case")]
pub enum Act {
    Enable { name: String },
    Disable { name: String },
    /// 排到 `after` 的後面；`None` 是最前面。後面的會蓋掉前面的。
    /// `after` 是伺服器清單裡的完整名稱，例如 `file/a.zip`；內建的沒有 `file/`。
    Move { name: String, after: Option<String> },
}

impl Act {
    pub fn name(&self) -> &str {
        match self {
            Self::Enable { name } | Self::Disable { name } | Self::Move { name, .. } => name,
        }
    }

    /// 伺服器的清單怎麼叫它。內建的沒有 `file/`。
    pub fn id(&self) -> String {
        id(self.name())
    }

    pub fn check(&self) -> Result<(), String> {
        let ok = |name: &str| plain_name(name) && !name.contains(['"', '\\']);
        let after = if let Self::Move { after: Some(after), .. } = self { after.strip_prefix("file/").unwrap_or(after) } else { "a" };
        if ok(self.name()) && ok(after) { Ok(()) } else { Err("這個名稱不能使用。".into()) }
    }

    /// 要依序送出的指令。名稱放在引號裡，所以空白和中文都不會變成別的指令。
    pub fn commands(&self) -> Vec<String> {
        let quoted = |name: &str| format!("\"{}\"", id(name));
        match self {
            Self::Enable { name } => vec![format!("datapack enable {}", quoted(name))],
            Self::Disable { name } => vec![format!("datapack disable {}", quoted(name))],
            Self::Move { name, after } => vec![
                format!("datapack disable {}", quoted(name)),
                match after {
                    Some(after) => format!("datapack enable {} after \"{after}\"", quoted(name)),
                    None => format!("datapack enable {} first", quoted(name)),
                },
            ],
        }
    }
}

fn id(name: &str) -> String {
    if name.contains('/') || name == "vanilla" { name.into() } else { format!("file/{name}") }
}

pub const LISTED: &[&str] = &["commands.datapack.list.enabled.success", "commands.datapack.list.enabled.none"];
pub const GOOD: &[&str] = &["commands.datapack.modify.enable", "commands.datapack.modify.disable"];
pub const BAD: &[&str] = &[
    "commands.datapack.enable.failed",
    "commands.datapack.disable.failed",
    "commands.datapack.unknown",
    "commands.datapack.enable.failed.no_flags",
    "commands.datapack.disable.failed.feature",
];

/// `datapack list enabled` 的最後一個參數：`[vanilla (built-in)], [file/a b.zip (world)]`。
pub fn names(list: &str) -> Vec<String> {
    let inside = list.trim().strip_prefix('[').and_then(|rest| rest.strip_suffix(']')).unwrap_or_default();
    let name = |part: &str| part.rsplit_once(" (").map_or(part, |(name, _)| name).to_owned();
    inside.split("], [").filter(|part| !part.is_empty()).map(name).collect()
}

/// 資源包的網址不能用的原因，或檢查的結果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Checked {
    pub sha1: String,
    /// 遊戲用它認出是不是同一個資源包。
    pub id: String,
    pub size: u64,
    pub about: String,
    /// 支援這個版本；看不懂時是 `None`。
    pub fits: Option<bool>,
}

/// 網址裡的中文等換成 `%E4…`。這裡下載時 Windows 會自己換，玩家的遊戲（Java）不會，送出去是亂碼。
fn plain_url(url: &str) -> String {
    let fine = |b: u8| b.is_ascii_graphic() && !b"\"<>\\^`{|}".contains(&b);
    url.bytes().map(|b| if fine(b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

/// 網站說要轉到 `to`，可能只寫了後半段。
fn resolve(from: &str, to: &str) -> String {
    let start = from.find("://").map_or(0, |at| at + 3);
    let host = from[start..].find(['/', '?', '#']).map_or(from.len(), |at| start + at);
    let path = from.split(['?', '#']).next().unwrap_or(from);
    match to {
        _ if to.starts_with("//") => format!("{}{to}", &from[..start.saturating_sub(2)]),
        _ if to.starts_with('/') => format!("{}{to}", &from[..host]),
        _ if to.contains("://") => to.into(),
        _ => format!("{}/{to}", path[..].rfind('/').filter(|at| *at >= start).map_or(&from[..host], |at| &path[..at])),
    }
}

/// 照玩家的遊戲的方式下載：只跟著轉到同一種協定的網址，http 轉到 https 就停了，也不認得 308。
fn fetch(url: &str, body: &mut Limited, cancel: &Cancel, progress: &dyn Fn(u64)) -> Result<io::Result<u64>, String> {
    let scheme = |url: &str| url.split(':').next().unwrap_or_default().to_ascii_lowercase();
    let mut from = url.to_owned();
    for _ in 0..20 {
        let result = download_here(&from, body, RESOURCE_LIMIT, progress, &|| cancel.is());
        let moved = result.as_ref().err().and_then(|e| e.get_ref()).and_then(|e| e.downcast_ref::<Moved>());
        let Some(moved) = moved else { return Ok(result) };
        let to = plain_url(&resolve(&from, &moved.to));
        if scheme(&to) != scheme(&from) || moved.status == 308 {
            return Err(format!("網站把這個網址轉到別的地方，遊戲不會跟過去，玩家下載不到。請改填：{to}"));
        }
        from = to;
    }
    Err("這個網址一直轉來轉去，下載不到。".into())
}

/// 下載一次，確認是玩家拿得到的資源包，並算出 SHA-1。只有使用者按「檢查」時才連線。
pub fn check_resource(url: &str, server: Format, cancel: &Cancel, progress: &dyn Fn(u64)) -> Result<Checked, String> {
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("網址要用 http:// 或 https:// 開頭，不能有空白。".into());
    }
    let mut body = Limited { bytes: Vec::new(), cancel };
    match fetch(&plain_url(url), &mut body, cancel, progress)? {
        _ if cancel.is() => return Err("已經取消。".into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err("這個網址沒有檔案（404）。".into()),
        Err(e) if body.bytes.len() as u64 >= RESOURCE_LIMIT - (1 << 16) => {
            return Err(format!("檔案超過 {} MB，玩家的遊戲收不下（{e}）。", RESOURCE_LIMIT >> 20));
        }
        Err(e) => return Err(format!("沒有下載到：{e}。")),
        Ok(_) => {}
    }
    let bytes = body.bytes;
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]).trim_start().to_ascii_lowercase();
    if head.starts_with("<!doctype") || head.starts_with("<html") || head.starts_with("<?xml") {
        return Err("這是一個網頁，不是檔案。請用「直接下載」的網址：在瀏覽器打開時會馬上開始下載的那一個。".into());
    }
    let mut zip = ZipArchive::new(io::Cursor::new(&bytes)).map_err(|_| "下載到的不是 zip 檔。".to_owned())?;
    let text = entry(&mut zip, META, META_LIMIT).map_err(|e| e.to_string())?.ok_or("這個 zip 裡沒有 pack.mcmeta，不是資源包，或多包了一層資料夾。")?;
    let (about, range) = read_meta(&text, server, NEW_RESOURCE).map_err(|reason| format!("{reason}。"))?;
    let sum = Sha1::digest(&bytes);
    let sha1: String = sum.iter().map(|b| format!("{b:02x}")).collect();
    // 內容不同就是另一個資源包，所以從雜湊算出識別碼。
    let id = format!("{}-{}-5{}-a{}-{}", &sha1[..8], &sha1[8..12], &sha1[13..16], &sha1[17..20], &sha1[20..32]);
    Ok(Checked { sha1, id, size: bytes.len() as u64, about, fits: range.map(|range| (range.from..=range.to).contains(&server)) })
}

struct Limited<'a> {
    bytes: Vec<u8>,
    cancel: &'a Cancel,
}

impl io::Write for Limited<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.cancel.is() {
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// 換成這個資源包要改哪些設定。`None` 是不用資源包：舊的 SHA-1 和識別碼一起清掉。
pub fn resource_settings(url: Option<(&str, &Checked)>) -> BTreeMap<String, String> {
    let (url, sha1, id) = url.map_or(("", "", ""), |(url, checked)| (url, checked.sha1.as_str(), checked.id.as_str()));
    [("resource-pack", plain_url(url).as_str()), ("resource-pack-sha1", sha1), ("resource-pack-id", id)].map(|(key, value)| (key.to_owned(), value.to_owned())).into()
}
