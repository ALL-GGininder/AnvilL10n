//! 模組（Fabric 的 `mods`）和外掛（Paper 的 `plugins`）。
//!
//! 只讀裡面的說明檔，**AnvilKit 自己不執行它們**，也不代為下載。只能在伺服器停止時改。

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read, Seek};
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;
use zip::ZipArchive;

use crate::console::Core;
use crate::folder::{Config, Folder};
use crate::lang::entry;
use crate::unpack::plain_name;

const OFF: &str = ".disabled";
const LIMIT: u64 = 4 << 20;
/// 一個模組最多看幾個別名和幾個前置。
const MANY: usize = 1_000;
/// 包在裡面的模組最多看幾層。
const DEPTH: usize = 5;

fn refused(reason: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, reason.into())
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Addon {
    /// 檔名，包含 `.disabled`。
    pub file: String,
    pub enabled: bool,
    pub id: String,
    pub name: String,
    pub version: String,
    /// 需要的遊戲版本，照它自己寫的。
    pub game: String,
    /// 只能裝在玩家的電腦，伺服器用不到。
    pub client_only: bool,
    /// 需要、但是沒有裝的（或停用的）其他模組。
    pub missing: Vec<String>,
    pub problem: Option<String>,
}

fn place(folder: &Folder, config: &Config) -> io::Result<PathBuf> {
    let name = match config.core {
        Core::Vanilla => return Err(refused("原版不能裝模組或外掛。")),
        Core::Fabric => "mods",
        Core::Paper => "plugins",
    };
    Ok(folder.files(config).join(name))
}

/// `fabric.mod.json` 有時不照規矩：加了註解，或在字串裡直接換行。整理成一般的 JSON。
fn tidy(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    let (mut quoted, mut escaped) = (false, false);
    while let Some(c) = chars.next() {
        if quoted {
            if c.is_control() {
                out.push(' ');
                continue;
            }
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                quoted = false;
            }
            out.push(c);
            continue;
        }
        match (c, chars.peek()) {
            ('/', Some('/')) => {
                chars.by_ref().find(|c| *c == '\n');
            }
            ('/', Some('*')) => {
                chars.next();
                let mut last = ' ';
                chars.by_ref().find(|c| {
                    let end = last == '*' && *c == '/';
                    last = *c;
                    end
                });
            }
            _ => {
                quoted = c == '"';
                out.push(c);
            }
        }
    }
    out
}

fn words(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(all)) => all.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" 或 "),
        _ => String::new(),
    }
}

fn open(path: &Path) -> Result<ZipArchive<File>, String> {
    File::open(path).map_err(|e| e.to_string()).and_then(|file| ZipArchive::new(file).map_err(|_| "檔案壞了，不是 jar".into()))
}

/// 讀一個 Fabric 模組，另外傳回它需要哪些模組。
fn read_mod(path: &Path) -> Result<(Addon, Vec<String>), String> {
    let mut zip = open(path)?;
    let Some(text) = entry(&mut zip, "fabric.mod.json", LIMIT).map_err(|e| e.to_string())? else {
        let forge = ["META-INF/mods.toml", "META-INF/neoforge.mods.toml"].iter().any(|name| zip.by_name(name).is_ok());
        let quilt = zip.by_name("quilt.mod.json").is_ok();
        let plugin = zip.by_name("plugin.yml").is_ok() || zip.by_name("paper-plugin.yml").is_ok();
        return Err(if forge { "這是給 Forge 或 NeoForge 的模組" } else if quilt { "這是給 Quilt 的模組" } else if plugin { "這是 Paper 的外掛，不是模組" } else { "裡面沒有 fabric.mod.json，不是 Fabric 模組" }.into());
    };
    let about: Value = serde_json::from_str(&tidy(&String::from_utf8_lossy(&text))).map_err(|_| "fabric.mod.json 的格式壞了")?;
    let id = about["id"].as_str().filter(|id| !id.is_empty()).ok_or("fabric.mod.json 沒有 id")?.to_owned();
    let depends = about["depends"].as_object();
    let own = ["minecraft", "java", "fabricloader", "fabric-loader"];
    let needs = depends
        .into_iter()
        .flat_map(|all| all.keys())
        .filter(|key| !own.contains(&key.as_str()))
        .take(MANY)
        .cloned()
        .collect();
    let addon = Addon {
        name: about["name"].as_str().unwrap_or(&id).chars().take(100).collect(),
        version: about["version"].as_str().unwrap_or_default().chars().take(50).collect(),
        game: words(depends.and_then(|all| all.get("minecraft"))),
        client_only: about["environment"] == "client",
        id,
        ..Addon::default()
    };
    Ok((addon, needs))
}

/// 找裡面的模組時還可以解開多少。內容是別人做的，不能讓很小的檔案花掉很多時間。
struct Room {
    bytes: u64,
    jars: usize,
}

/// 模組裡面還包著的模組（例如 Fabric API 的各個部分）和別名，也算裝了。包好幾層的也一樣。
fn provided(path: &Path) -> HashSet<String> {
    let mut all = HashSet::new();
    if let Ok(mut zip) = open(path) {
        look_inside(&mut zip, DEPTH, &mut Room { bytes: 256 << 20, jars: 1_000 }, &mut all);
    }
    all
}

fn look_inside<R: Read + Seek>(zip: &mut ZipArchive<R>, depth: usize, room: &mut Room, all: &mut HashSet<String>) {
    let Some(text) = spend(zip, "fabric.mod.json", LIMIT, room) else { return };
    let Ok(about) = serde_json::from_str::<Value>(&tidy(&String::from_utf8_lossy(&text))) else { return };
    let names = about["provides"].as_array().into_iter().flatten().take(MANY).chain([&about["id"]]);
    all.extend(names.filter_map(Value::as_str).map(str::to_lowercase));
    if depth == 0 {
        return;
    }
    let mut seen = HashSet::new();
    for jar in about["jars"].as_array().into_iter().flatten().filter_map(|jar| jar["file"].as_str()) {
        if !seen.insert(jar) {
            continue;
        }
        if room.jars == 0 {
            return;
        }
        room.jars -= 1;
        let Some(bytes) = spend(zip, jar, 64 << 20, room) else { continue };
        if let Ok(mut inner) = ZipArchive::new(io::Cursor::new(bytes)) {
            look_inside(&mut inner, depth - 1, room, all);
        }
    }
}

/// 解開一個檔案，從 `room` 扣掉用了多少。太大的也要扣：它一樣花了時間。
fn spend<R: Read + Seek>(zip: &mut ZipArchive<R>, name: &str, limit: u64, room: &mut Room) -> Option<Vec<u8>> {
    let limit = limit.min(room.bytes);
    let read = entry(zip, name, limit);
    room.bytes -= read.as_ref().map_or(limit, |bytes| bytes.as_ref().map_or(0, |bytes| bytes.len() as u64));
    read.ok().flatten()
}

/// `depend` 的清單：`[A, B]`（可以分成好幾行），或下面幾行的 `- A`。
fn depends(text: &str) -> Vec<String> {
    let bare = |line: &str| match line.find('#') {
        Some(at) if line[..at].is_empty() || line[..at].ends_with([' ', '\t']) => line[..at].trim_end().to_owned(),
        _ => line.trim_end().to_owned(),
    };
    let name = |one: &str| one.trim().trim_matches(['"', '\'']).to_owned();
    let mut lines =
        text.lines().map(bare).filter(|line| !line.is_empty()).skip_while(|line| !line.starts_with("depend:"));
    let first = lines.next().unwrap_or_default();
    let inside = first.strip_prefix("depend:").unwrap_or_default().trim();
    let all: Vec<String> = if let Some(start) = inside.strip_prefix('[') {
        let mut list = start.to_owned();
        while !list.contains(']') && list.len() < 1 << 16 {
            let Some(line) = lines.next() else { break };
            list.push(' ');
            list.push_str(&line);
        }
        list.split(']').next().unwrap_or_default().split(',').map(name).collect()
    } else {
        lines.map_while(|line| line.trim_start().strip_prefix("- ").map(name)).take(MANY).collect()
    };
    all.into_iter().filter(|one| !one.is_empty()).take(MANY).collect()
}

/// `paper-plugin.yml` 的前置：`dependencies` 底下的 `server`、`bootstrap`，再下一層是名稱。
/// `required` 沒有寫就是一定要。
fn paper_depends(text: &str) -> Vec<String> {
    let mut above: Vec<(usize, String)> = vec![];
    let mut found: Vec<String> = vec![];
    for line in text.lines().filter(|line| !line.trim_start().starts_with('#')).take(MANY) {
        let Some((key, value)) = line.trim().split_once(':') else { continue };
        let indent = line.len() - line.trim_start().len();
        above.retain(|(other, _)| *other < indent);
        above.push((indent, key.trim().trim_matches(['"', '\'']).to_owned()));
        let path: Vec<&str> = above.iter().map(|(_, key)| key.as_str()).collect();
        let ["dependencies", "server" | "bootstrap", name, rest @ ..] = &path[..] else { continue };
        let optional = value.replace(' ', "").contains("required:false") || (rest == ["required"] && value.trim() == "false");
        if optional {
            found.retain(|other| other != name);
        } else if rest.is_empty() && !found.iter().any(|other| other == name) {
            found.push((*name).to_owned());
        }
    }
    found
}

/// 讀一個外掛的 `plugin.yml`。只看最外層的「鍵: 值」，不需要完整的 YAML。
fn read_plugin(path: &Path) -> Result<(Addon, Vec<String>), String> {
    let mut zip = open(path)?;
    let mut text = None;
    for name in ["paper-plugin.yml", "plugin.yml"] {
        if let Some(found) = entry(&mut zip, name, LIMIT).map_err(|e| e.to_string())? {
            text = Some((name, String::from_utf8_lossy(&found).trim_start_matches('\u{feff}').to_owned()));
            break;
        }
    }
    let Some((file, text)) = text else {
        let fabric = zip.by_name("fabric.mod.json").is_ok();
        let proxy = ["bungee.yml", "velocity-plugin.json"].iter().any(|name| zip.by_name(name).is_ok());
        return Err(if fabric { "這是 Fabric 的模組，不是外掛" } else if proxy { "這是給代理伺服器（BungeeCord、Velocity）的外掛" } else { "裡面沒有 plugin.yml，不是 Paper 外掛" }.into());
    };
    let value = |key: &str| {
        let line = text.lines().find_map(|line| line.strip_prefix(key)?.strip_prefix(':'))?.trim();
        let line = line.split(" #").next().unwrap_or(line).trim().trim_matches(['"', '\'']);
        (!line.is_empty()).then(|| line.chars().take(100).collect::<String>())
    };
    let name = value("name").ok_or("plugin.yml 沒有 name")?;
    let needs = if file == "paper-plugin.yml" { paper_depends(&text) } else { depends(&text) };
    let game = value("api-version").map(|version| format!("{version} 以上")).unwrap_or_default();
    Ok((Addon { id: name.clone(), name, version: value("version").unwrap_or_default(), game, ..Addon::default() }, needs))
}

/// 全部的模組或外掛，照名稱排。
pub fn list(folder: &Folder, config: &Config) -> io::Result<Vec<Addon>> {
    let mut all: Vec<(Addon, Vec<String>)> = Vec::new();
    let mut has: HashSet<String> = HashSet::new();
    for item in fs::read_dir(place(folder, config)?).into_iter().flatten().flatten() {
        let Ok(file) = item.file_name().into_string() else { continue };
        let lower = file.to_lowercase();
        let enabled = lower.ends_with(".jar");
        if !item.path().is_file() || !(enabled || lower.ends_with(&format!(".jar{OFF}"))) {
            continue;
        }
        let read = if config.core == Core::Fabric { read_mod(&item.path()) } else { read_plugin(&item.path()) };
        match read {
            Ok((addon, needs)) => {
                if enabled {
                    has.insert(addon.id.to_lowercase());
                    if config.core == Core::Fabric {
                        has.extend(provided(&item.path()));
                    }
                }
                all.push((Addon { file, enabled, ..addon }, needs));
            }
            Err(reason) => all.push((Addon { name: file.clone(), file, enabled, problem: Some(reason), ..Addon::default() }, vec![])),
        }
    }
    let mut found: Vec<Addon> = all
        .into_iter()
        .map(|(addon, needs)| {
            // 停用的不必管它缺什麼。`fabric` 是 Fabric API 以前的名稱。
            let there = |id: &String| {
                let id = id.to_lowercase();
                has.contains(&id) || (id == "fabric" && has.contains("fabric-api"))
            };
            let missing = if addon.enabled { needs.into_iter().filter(|id| !there(id)).collect() } else { vec![] };
            Addon { missing, ..addon }
        })
        .collect();
    found.sort_by_key(|addon| (addon.name.to_lowercase(), addon.file.clone()));
    Ok(found)
}

/// 改的時候伺服器不能啟動，別的視窗也不能同時換版本。
fn hold(folder: &Folder) -> io::Result<File> {
    folder.lock()?.ok_or_else(|| refused("請先停止伺服器"))
}

/// 複製一個 jar 進來。原來的不動。
pub fn add(folder: &Folder, config: &Config, from: &Path) -> io::Result<()> {
    let _lock = hold(folder)?;
    let into = place(folder, config)?;
    let name = from.file_name().and_then(|name| name.to_str()).filter(|name| plain_name(name) && name.to_lowercase().ends_with(".jar"));
    // 只有小寫的 `.jar` 會載入。
    let name = name.map(|name| name[..name.len() - 4].to_owned() + ".jar").ok_or_else(|| refused("請選 jar 檔。"))?;
    let read = if config.core == Core::Fabric { read_mod(from) } else { read_plugin(from) };
    read.map_err(|reason| refused(format!("不能加入「{name}」：{reason}。")))?;
    let to = into.join(&name);
    if to.exists() || into.join(format!("{name}{OFF}")).exists() {
        return Err(refused(format!("已經有「{name}」了。要換新版的話，請先移除舊的。")));
    }
    fs::create_dir_all(&into)?;
    let part = crate::folder::part(&to);
    fs::copy(from, &part).and_then(|_| fs::rename(&part, &to)).inspect_err(|_| _ = fs::remove_file(&part))
}

fn existing(folder: &Folder, config: &Config, file: &str) -> io::Result<PathBuf> {
    let path = place(folder, config)?.join(file);
    let lower = file.to_lowercase();
    let ours = plain_name(file) && (lower.ends_with(".jar") || lower.ends_with(&format!(".jar{OFF}")));
    if ours && path.is_file() { Ok(path) } else { Err(io::Error::new(io::ErrorKind::NotFound, "找不到這個檔案。")) }
}

/// 停用是改名成 `.jar.disabled`，伺服器就不會載入。
pub fn toggle(folder: &Folder, config: &Config, file: &str, on: bool) -> io::Result<()> {
    let _lock = hold(folder)?;
    let path = existing(folder, config, file)?;
    let to = match (file.len().checked_sub(OFF.len()).filter(|_| file.to_lowercase().ends_with(OFF)), on) {
        (Some(end), true) => path.with_file_name(&file[..end]),
        (None, false) => path.with_file_name(format!("{file}{OFF}")),
        _ => return Ok(()),
    };
    if to.exists() {
        return Err(refused("已經有同名的檔案。"));
    }
    fs::rename(path, to)
}

/// 移到資源回收筒。
pub fn remove(folder: &Folder, config: &Config, file: &str, recycle: &dyn Fn(&Path) -> io::Result<()>) -> io::Result<()> {
    let _lock = hold(folder)?;
    recycle(&existing(folder, config, file)?)
}
