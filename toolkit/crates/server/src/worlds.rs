//! 一個伺服器裡的多個世界（計畫 6.8）。
//!
//! 有些設定每個世界各自一份（欄位表的 `world`），圖示也是。沒有在用的世界，設定放在
//! `worlds/<世界>.json`，圖示放在旁邊的 `.png`。切換只能在伺服器停止時做。

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::backup::{self, SIDES, folders};
use crate::check::{free, world_used};
use crate::console::Core;
use crate::fetch::Cancel;
use crate::folder::{Config, Folder, read_json, write_file, write_json};
use crate::keeper::world as current;
use crate::level::{self, Level};
use crate::properties::Properties;
use crate::settings::{is_secret, world_keys};
use crate::unpack::{self, plain_name};
use crate::{jar, upgrade};

const ROOM: u64 = 512 << 20;

fn refused(reason: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, reason.into())
}

/// 一個世界專屬的設定。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Own {
    #[serde(default)]
    settings: BTreeMap<String, String>,
    /// 記下來的時候有沒有圖示。
    #[serde(default)]
    icon: bool,
    /// 還沒產生的新世界，圖示沿用目前的。
    #[serde(default)]
    fresh: bool,
}

fn own_file(folder: &Folder, world: &str) -> PathBuf {
    folder.path().join("worlds").join(format!("{world}.json"))
}

fn own_icon(folder: &Folder, world: &str) -> PathBuf {
    folder.path().join("worlds").join(format!("{world}.png"))
}

/// 正在切換；做完就刪掉。看到它代表上次切到一半就停了。
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Switching {
    from: String,
    to: String,
}

fn switching_file(folder: &Folder) -> PathBuf {
    folder.path().join("switching.json")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct World {
    pub name: String,
    /// 正在使用。
    pub active: bool,
    /// 還沒產生：下次啟動時遊戲才會做。
    pub fresh: bool,
    pub level: Option<Level>,
    /// 讀不到 `level.dat` 的原因。
    pub problem: Option<String>,
}

/// 伺服器資料夾裡全部的世界，使用中的在最前面。不算大小，見 [`size`]。
pub fn list(folder: &Folder, config: &Config) -> Vec<World> {
    let files = folder.files(config);
    let active = current(folder, config);
    let mut names: Vec<String> = fs::read_dir(&files)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().join("level.dat").is_file())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    // 舊版 Paper 的另外兩個資料夾和主世界是同一個世界。
    let all = names.clone();
    names.retain(|name| {
        !SIDES.iter().any(|end| name.strip_suffix(end).is_some_and(|main| all.iter().any(|other| other == main)))
    });
    let saved = fs::read_dir(folder.path().join("worlds")).into_iter().flatten().flatten();
    let waiting = saved.filter_map(|entry| entry.file_name().into_string().ok()?.strip_suffix(".json").map(str::to_owned));
    for name in waiting.chain([active.clone()]) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let mut worlds: Vec<World> = names
        .into_iter()
        .map(|name| {
            let place = files.join(&name);
            let fresh = !place.join("level.dat").is_file();
            let read = (!fresh).then(|| level::read(&place));
            let (level, problem) = match read {
                Some(Ok(level)) => (Some(level), None),
                Some(Err(e)) => (None, Some(e.to_string())),
                None => (None, None),
            };
            World { active: name == active, fresh, level, problem, name }
        })
        .collect();
    worlds.sort_by(|a, b| b.active.cmp(&a.active).then_with(|| a.name.cmp(&b.name)));
    worlds
}

/// 世界占多少空間。檔案很多時要一點時間，可以取消。
pub fn size(files: &Path, config: &Config, world: &str, cancel: &Cancel) -> io::Result<u64> {
    let mut total = 0;
    let mut waiting = folders(files, config.core, world);
    while let Some(folder) = waiting.pop() {
        if cancel.is() {
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                waiting.push(entry.path());
            } else if kind.is_file() {
                total += entry.metadata()?.len();
            }
        }
    }
    Ok(total)
}

/// 新的世界能不能叫這個名稱。
fn check_name(folder: &Folder, config: &Config, name: &str) -> io::Result<()> {
    if !plain_name(name) || name.starts_with('.') {
        return Err(refused("這個名稱不能當資料夾。不能有 \\ / : * ? \" < > |，結尾也不能是句點或空白。"));
    }
    let lower = name.to_lowercase();
    let taken = fs::read_dir(folder.files(config)).into_iter().flatten().flatten().any(|entry| {
        // Windows 不分大小寫；另外兩個是舊版 Paper 會用到的名稱。
        let other = entry.file_name().to_string_lossy().to_lowercase();
        other == lower || SIDES.iter().any(|end| other == format!("{lower}{end}"))
    });
    if taken || list(folder, config).iter().any(|world| world.name.to_lowercase() == lower) {
        return Err(refused("已經有同名的世界或資料夾。"));
    }
    Ok(())
}

fn properties_file(folder: &Folder, config: &Config) -> PathBuf {
    folder.files(config).join("server.properties")
}

/// 切換到哪一步。測試用它在每一步注入錯誤。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Marked,
    Saved,
    Icon,
    Switched,
}

/// 換成另一個世界。呼叫的一方要已經獨占 `run.lock`。
pub fn switch(
    folder: &Folder, config: &Config, to: &str, step: &dyn Fn(Stage) -> io::Result<()>,
) -> io::Result<()> {
    recover(folder, config)?;
    let from = current(folder, config);
    if from == to {
        return Ok(());
    }
    if !list(folder, config).iter().any(|world| world.name == to) {
        return Err(io::Error::new(io::ErrorKind::NotFound, "找不到這個世界。"));
    }
    write_json(&switching_file(folder), &Switching { from: from.clone(), to: to.into() })?;
    let result = (|| {
        step(Stage::Marked)?;
        keep_own(folder, config, &from)?;
        step(Stage::Saved)?;
        put_icon(folder, config, to)?;
        step(Stage::Icon)?;
        // 最後才改設定檔：改名是一次完成的，它決定到底切過去了沒有。
        let path = properties_file(folder, config);
        let mut properties = Properties::parse(&fs::read(&path)?);
        for (key, value) in read_own(folder, to).settings {
            properties.set(&key, &value);
        }
        properties.set("level-name", to);
        write_file(&path, &properties.to_bytes())?;
        step(Stage::Switched)
    })();
    // 不管成不成功，都整理成其中一邊的樣子。
    let settled = recover(folder, config);
    result.and(settled)
}

/// 上次切到一半：看設定檔停在哪一個世界，把圖示換成那一個的。
pub fn recover(folder: &Folder, config: &Config) -> io::Result<()> {
    let Some(marked) = read_json::<Switching>(&switching_file(folder)).ok().flatten() else { return Ok(()) };
    let now = current(folder, config);
    if (now == marked.from || now == marked.to) && own_file(folder, &now).is_file() {
        put_icon(folder, config, &now)?;
    }
    fs::remove_file(switching_file(folder))
}

fn read_own(folder: &Folder, world: &str) -> Own {
    read_json(&own_file(folder, world)).ok().flatten().unwrap_or_default()
}

/// 把目前的設定和圖示記到這個世界名下。
fn keep_own(folder: &Folder, config: &Config, world: &str) -> io::Result<()> {
    let properties = Properties::parse(&fs::read(properties_file(folder, config))?);
    let settings = world_keys()
        .filter(|key| !is_secret(key))
        .filter_map(|key| properties.get(key).map(|value| (key.to_owned(), value.to_owned())))
        .collect();
    let icon = folder.files(config).join("server-icon.png");
    let has = icon.is_file();
    if has {
        write_file(&own_icon(folder, world), &fs::read(&icon)?)?;
    }
    write_json(&own_file(folder, world), &Own { settings, icon: has, fresh: false })
}

fn put_icon(folder: &Folder, config: &Config, world: &str) -> io::Result<()> {
    // 沒有紀錄，或是剛建立的新世界：沿用目前的圖示。
    let Some(own) = read_json::<Own>(&own_file(folder, world))?.filter(|own| !own.fresh) else { return Ok(()) };
    let icon = folder.files(config).join("server-icon.png");
    if own.icon {
        write_file(&icon, &fs::read(own_icon(folder, world))?)
    } else {
        match fs::remove_file(icon) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

/// 建立新世界的選擇；`settings` 只能是世界專屬的欄位。遊戲在下次啟動時才會產生。
pub fn create(folder: &Folder, config: &Config, name: &str, settings: BTreeMap<String, String>) -> io::Result<()> {
    check_name(folder, config, name)?;
    if let Some(other) = settings.keys().find(|key| !world_keys().any(|known| known == *key)) {
        return Err(refused(format!("「{other}」不是世界的設定。")));
    }
    if settings.values().any(|value| value.chars().any(|c| c.is_control() && c != '\t')) {
        return Err(refused("設定裡不能有換行。"));
    }
    write_json(&own_file(folder, name), &Own { settings, icon: false, fresh: true })
}

/// 從資料夾或 zip 加入世界。**複製**，原來的不動。
pub fn import(
    folder: &Folder, config: &Config, from: &Path, name: &str, cancel: &Cancel, progress: &dyn Fn(u64, u64),
) -> io::Result<()> {
    check_name(folder, config, name)?;
    let files = folder.files(config);
    let half = HalfWay(files.join(format!(".anvilkit-restore-import-{}", crate::journal::now())));
    let unpacked = half.0.join("world");
    // 舊版 Paper 的另外兩個資料夾，有就一起加入。
    let mut sides: Vec<&str> = Vec::new();
    let paper = config.core == Core::Paper;
    if from.is_dir() {
        // 選到世界外面那一層（例如下載的資料夾）時，裡面只有一個世界就用它。
        let from = find_world(from)?;
        if world_used(&from) {
            return Err(refused("這個世界正被遊戲或伺服器使用，請先關閉。"));
        }
        let own_name = from.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let beside = |end: &str| from.with_file_name(format!("{own_name}{end}"));
        sides.extend(SIDES.iter().filter(|end| beside(end).join("level.dat").is_file()));
        only_paper(paper, &sides)?;
        // 種類是 Paper 時，大小本來就會算進旁邊的兩個。
        let total = size(from.parent().unwrap_or(&from), config, &own_name, cancel)?;
        if free(&files)? < total + ROOM {
            return Err(io::ErrorKind::StorageFull.into());
        }
        let mut done = 0;
        copy(&from, &unpacked, cancel, &mut done, total, progress)?;
        for end in &sides {
            copy(&beside(end), &half.0.join(format!("world{end}")), cancel, &mut done, total, progress)?;
        }
    } else {
        let (mut archive, entries) = unpack::open(from)?;
        let total: u64 = entries.iter().map(|entry| entry.size).sum();
        if free(&files)? < total + ROOM {
            return Err(io::ErrorKind::StorageFull.into());
        }
        // 世界可能在最外層，也可能在一兩層資料夾裡。
        let (prefix, found) = only_world(&entries)?;
        only_paper(paper, &found)?;
        unpack::extract(&mut archive, &entries, &prefix, &unpacked, cancel, &|done| progress(done, total))?;
        for end in &found {
            let mut prefix = prefix.clone();
            if let Some(last) = prefix.last_mut() {
                last.push_str(end);
            }
            unpack::extract(&mut archive, &entries, &prefix, &half.0.join(format!("world{end}")), cancel, &|done| progress(done, total))?;
        }
        sides = found;
    }
    let level = level::read(&unpacked)?;
    let server = jar::about(&folder.game_jar(config))?;
    if level.data_version.is_some_and(|version| version > server.world) {
        let version = level.version.unwrap_or_else(|| "比較新的版本".into());
        return Err(refused(format!("這個世界是 {version} 存的，比伺服器的 {} 新，不能使用。", server.version)));
    }
    // 沒有寫的欄位沿用目前的；模式和難度照世界自己的，伺服器啟動時才不會改掉它。
    let mut settings = BTreeMap::new();
    let pick = |names: [&str; 4], at: Option<i64>| at.and_then(|at| names.get(usize::try_from(at).ok()?).map(|name| (*name).to_owned()));
    settings.extend(pick(["survival", "creative", "adventure", "spectator"], level.mode).map(|mode| ("gamemode".into(), mode)));
    settings.extend(pick(["peaceful", "easy", "normal", "hard"], level.difficulty).map(|value| ("difficulty".into(), value)));
    settings.extend(level.hardcore.map(|value| ("hardcore".into(), value.to_string())));
    // 主世界最後才放進去：中途失敗時清單裡不會出現缺了地獄和終界的世界。
    let mut placed: Vec<PathBuf> = Vec::new();
    for end in sides.iter().copied().chain([""]) {
        let to = files.join(format!("{name}{end}"));
        let _ = fs::remove_file(half.0.join(format!("world{end}")).join("session.lock"));
        if let Err(e) = fs::rename(half.0.join(format!("world{end}")), &to) {
            for (at, placed) in placed.iter().enumerate() {
                let _ = fs::rename(placed, half.0.join(format!("back{at}")));
            }
            return Err(e);
        }
        placed.push(to);
    }
    write_json(&own_file(folder, name), &Own { settings, icon: false, fresh: true })
}

/// 還沒加入的世界：哪個版本、有沒有附資源包。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Peek {
    pub level: Level,
    /// 世界裡有 `resources.zip`：單人遊戲會自動使用，伺服器不會。
    pub resources: bool,
}

pub fn peek(path: &Path) -> io::Result<Peek> {
    if path.is_dir() {
        let world = find_world(path)?;
        return Ok(Peek { level: level::read(&world)?, resources: world.join("resources.zip").is_file() });
    }
    let (mut zip, entries) = unpack::open(path)?;
    let (folder, _) = only_world(&entries)?;
    let own = |entry: &&unpack::Entry, name: &str| !entry.folder && entry.path.split_last().is_some_and(|(last, before)| last == name && before == folder);
    let level = entries.iter().find(|entry| own(entry, "level.dat")).ok_or(io::ErrorKind::NotFound)?;
    let mut bytes = Vec::new();
    io::Read::read_to_end(&mut io::Read::take(zip.by_index(level.index)?, 32 << 20), &mut bytes)?;
    Ok(Peek { level: level::parse(&bytes)?, resources: entries.iter().any(|entry| own(&entry, "resources.zip")) })
}

/// zip 裡唯一的世界在哪個資料夾，以及旁邊有沒有舊版 Paper 的另外兩個。
fn only_world(entries: &[unpack::Entry]) -> io::Result<(Vec<String>, Vec<&'static str>)> {
    let levels = entries.iter().filter(|entry| !entry.folder && entry.path.last().is_some_and(|last| last == "level.dat"));
    let places: Vec<&[String]> = levels.map(|entry| &entry.path[..entry.path.len() - 1]).collect();
    let side = |place: &[String], end: &str| -> Option<Vec<String>> {
        let (last, before) = place.split_last()?;
        Some([before, &[format!("{last}{end}")]].concat())
    };
    let is_side = |place: &[String]| SIDES.iter().any(|end| places.iter().any(|main| side(main, end).as_deref() == Some(place)));
    let mut mains = places.iter().filter(|place| !is_side(place));
    let (Some(main), None) = (mains.next(), mains.next()) else {
        return Err(refused("裡面要剛好有一個世界（level.dat）。"));
    };
    let sides = SIDES.into_iter().filter(|end| side(main, end).is_some_and(|side| places.contains(&&side[..]))).collect();
    Ok((main.to_vec(), sides))
}

fn only_paper(paper: bool, sides: &[&str]) -> io::Result<()> {
    if paper || sides.is_empty() {
        return Ok(());
    }
    Err(refused("這是 Paper 的世界：地獄和終界在旁邊另外的資料夾，原版和 Fabric 讀不到。請加入到 Paper 的伺服器。"))
}

fn find_world(folder: &Path) -> io::Result<PathBuf> {
    if folder.join("level.dat").is_file() {
        return Ok(folder.into());
    }
    let all: Vec<PathBuf> = fs::read_dir(folder)?.flatten().map(|entry| entry.path()).filter(|path| path.join("level.dat").is_file()).collect();
    let is_side = |path: &PathBuf| SIDES.iter().any(|end| all.iter().any(|main| path.as_os_str() == format!("{}{end}", main.display()).as_str()));
    let mut inside = all.iter().filter(|path| !is_side(path));
    match (inside.next(), inside.next()) {
        (Some(only), None) => Ok(only.clone()),
        (None, _) => Err(refused("這個資料夾裡沒有世界（level.dat）。")),
        _ => Err(refused("這個資料夾裡有好幾個世界，請選其中一個。")),
    }
}

fn copy(from: &Path, to: &Path, cancel: &Cancel, done: &mut u64, total: u64, progress: &dyn Fn(u64, u64)) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        if cancel.is() {
            return Err(io::Error::new(io::ErrorKind::ConnectionAborted, "已經取消"));
        }
        let entry = entry?;
        let (kind, target) = (entry.file_type()?, to.join(entry.file_name()));
        if kind.is_symlink() {
            return Err(refused("世界裡有連結，不能使用。"));
        }
        if kind.is_dir() {
            copy(&entry.path(), &target, cancel, done, total, progress)?;
        } else {
            *done += fs::copy(entry.path(), target)?;
            progress(*done, total);
        }
    }
    Ok(())
}

struct HalfWay(PathBuf);

impl Drop for HalfWay {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 移到資源回收筒。正在使用的不能刪。`recycle` 平常是移到資源回收筒，測試時換成別的。
pub fn delete(folder: &Folder, config: &Config, world: &str, recycle: &dyn Fn(&Path) -> io::Result<()>) -> io::Result<()> {
    if current(folder, config) == world {
        return Err(refused("這個世界正在使用。請先切換到別的世界。"));
    }
    if !list(folder, config).iter().any(|other| other.name == world) {
        return Err(io::Error::new(io::ErrorKind::NotFound, "找不到這個世界。"));
    }
    let files = folder.files(config);
    let places: Vec<PathBuf> = folders(&files, config.core, world).into_iter().filter(|place| place.exists()).collect();
    match &places[..] {
        [] => {}
        [only] => recycle(only)?,
        // Paper 的三個資料夾要一起成功：先收進同一個資料夾，再整個移到資源回收筒。
        several => {
            let bundle = files.join(format!("{world}-刪除-{}", crate::journal::now()));
            fs::create_dir(&bundle)?;
            let inside = |place: &PathBuf| bundle.join(place.file_name().unwrap_or_default());
            let done = several.iter().try_for_each(|place| fs::rename(place, inside(place))).and_then(|()| recycle(&bundle));
            if let Err(e) = done {
                for place in several.iter().filter(|place| !place.exists()) {
                    let _ = fs::rename(inside(place), place);
                }
                // 只刪得掉空的：放不回去的話，裡面的世界還在。
                let _ = fs::remove_dir(&bundle);
                return Err(e);
            }
        }
    }
    for own in [own_file(folder, world), own_icon(folder, world)] {
        let _ = fs::remove_file(own);
    }
    Ok(())
}

/// 清掉加入到一半的資料夾，並整理好換到一半的檔案。
pub fn sweep(folder: &Folder, config: &Config) {
    let _ = upgrade::recover(folder);
    backup::sweep(folder, config, &backup::fallback());
    let _ = recover(folder, config);
}
