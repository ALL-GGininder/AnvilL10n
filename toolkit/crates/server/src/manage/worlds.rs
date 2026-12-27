//! 一個伺服器裡的多個世界（計畫 6.8）。
//!
//! 有些設定每個世界各自一份（欄位表的 `world`），圖示也是。沒有在用的世界，設定放在
//! `worlds/<世界>.json`，圖示放在旁邊的 `.png`。切換只能在伺服器停止時做。

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

use crate::backup::{self, SIDES, folders};
use crate::check::{free, world_used};
use crate::console::Core;
use crate::fetch::Cancel;
use crate::folder::{Config, Folder, read_json, write_file, write_json};
use crate::journal::now;
use crate::keeper::world as current;
use crate::level::{self, Level};
use crate::properties::Properties;
use crate::settings::{is_secret, world_keys};
use crate::unpack::{self, Fresh, plain_name};
use crate::{jar, paths, upgrade};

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
    /// 什麼時候按「建立新的世界」做的；更早的備份是以前同名的另一個世界。
    #[serde(default)]
    since: u64,
}

/// 是不是同一個世界。Windows 的資料夾不分大小寫，`/` 和 `\\` 也相同。
pub fn same_world(one: &str, two: &str) -> bool {
    let plain = |name: &str| {
        let parts = name.split(['/', '\\']).filter(|part| !part.is_empty() && *part != ".");
        parts.map(str::to_lowercase).collect::<Vec<_>>()
    };
    plain(one) == plain(two)
}

/// 使用中的世界。設定檔讀不到時是錯誤，不能猜是 `world`：接下來可能要刪掉它、備份它，或把它換掉。
/// 只是要顯示時用 `keeper::world`。
pub fn in_use(folder: &Folder, config: &Config) -> io::Result<String> {
    let path = properties_file(folder, config);
    let text = backup::retry(|| match fs::read(&path) {
        // 還沒有設定檔時，遊戲會用 `world`。
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(vec![]),
        read => read,
    });
    let text = text.map_err(|e| io::Error::other(format!("讀不到 server.properties，不知道使用中的是哪一個世界：{e}")))?;
    Ok(Properties::parse(&text).get("level-name").filter(|name| !name.is_empty()).unwrap_or("world").into())
}

/// 刪除 Paper 的世界時，三個資料夾先收在一起：`<世界>-刪除-<時間>`。
const DELETING: &str = "-刪除-";

/// `placing.json`：正在放進去的 Paper 世界。
#[derive(Serialize, Deserialize)]
struct Placing {
    name: String,
}

fn placing_file(folder: &Folder) -> PathBuf {
    folder.path().join("placing.json")
}

/// 改世界之前先整理上次做到一半就被結束的。要先獨占這個伺服器的資料夾。
pub fn tidy(folder: &Folder, config: &Config) -> io::Result<()> {
    backup::tidy(folder, config)?;
    let files = folder.files(config);
    undo_import(folder, &files);
    undo_delete(&files);
    Ok(())
}

/// 加入 Paper 的世界時，地獄和終界先放好，主世界還沒有：把它們拿掉，否則清單會多出兩個假的世界，
/// 也不能再用同一個名稱。這是複製出來的，原來的還在。
fn undo_import(folder: &Folder, files: &Path) {
    let marked = placing_file(folder);
    let Ok(Some(Placing { name })) = read_json(&marked) else { return };
    if plain_name(&name) && !level::there(&files.join(&name)) {
        for place in SIDES.iter().map(|end| files.join(format!("{name}{end}"))) {
            if place.exists() && backup::retry(|| fs::remove_dir_all(&place)).is_err() {
                return;
            }
        }
    }
    let _ = fs::remove_file(marked);
}

/// 刪除到一半，或回收失敗又放不回去的，放回原位；要刪的話再按一次。原位已經有別的就不動。
fn undo_delete(files: &Path) {
    for entry in fs::read_dir(files).into_iter().flatten().flatten() {
        let (bundle, name) = (entry.path(), entry.file_name());
        let Some((world, time)) = name.to_str().and_then(|name| name.rsplit_once(DELETING)) else { continue };
        if time.is_empty() || !time.bytes().all(|b| b.is_ascii_digit()) || !bundle.is_dir() {
            continue;
        }
        for name in ["", SIDES[0], SIDES[1]].map(|end| format!("{world}{end}")) {
            let (from, to) = (bundle.join(&name), files.join(&name));
            if from.is_dir() && !to.exists() {
                let _ = backup::retry(|| fs::rename(&from, &to));
            }
        }
        // 只刪得掉空的。
        let _ = fs::remove_dir(bundle);
    }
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

/// `worlds` 裡有紀錄的世界。世界可以在下一層（`worlds/main`），紀錄也跟著在下一層。
fn recorded(folder: &Folder) -> Vec<String> {
    let (mut found, mut waiting) = (vec![], vec![(folder.path().join("worlds"), String::new())]);
    while let Some((place, before)) = waiting.pop() {
        for entry in fs::read_dir(place).into_iter().flatten().flatten() {
            let Ok(name) = entry.file_name().into_string() else { continue };
            if entry.path().is_dir() {
                waiting.push((entry.path(), format!("{before}{name}/")));
            } else if let Some(name) = name.strip_suffix(".json") {
                found.push(format!("{before}{name}"));
            }
        }
    }
    found
}

/// 全部世界的名稱，和磁碟上的寫法相同。
pub fn names(folder: &Folder, config: &Config) -> Vec<String> {
    let files = folder.files(config);
    let mut names: Vec<String> = fs::read_dir(&files)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| level::there(&entry.path()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    // 舊版 Paper 的另外兩個資料夾和主世界是同一個世界。別的種類要分開列，才切換得過去。
    if config.core == Core::Paper {
        let all = names.clone();
        names.retain(|name| {
            !SIDES.iter().any(|end| name.strip_suffix(end).is_some_and(|main| all.iter().any(|other| other == main)))
        });
    }
    for name in recorded(folder).into_iter().chain([current(folder, config)]) {
        if !names.iter().any(|other| same_world(other, &name)) {
            names.push(name);
        }
    }
    names
}

/// 清單裡的這個世界，用磁碟上的寫法。
fn find(folder: &Folder, config: &Config, world: &str) -> io::Result<String> {
    let found = names(folder, config).into_iter().find(|name| same_world(name, world));
    found.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "找不到這個世界。"))
}

/// 伺服器資料夾裡全部的世界，使用中的在最前面。不算大小，見 [`size`]。
pub fn list(folder: &Folder, config: &Config) -> Vec<World> {
    let files = folder.files(config);
    let active = current(folder, config);
    let mut worlds: Vec<World> = names(folder, config)
        .into_iter()
        .map(|name| {
            let place = files.join(&name);
            let fresh = !level::there(&place);
            let read = (!fresh).then(|| level::read_any(&place));
            let (level, problem) = match read {
                Some(Ok(level)) => (Some(level), None),
                Some(Err(e)) => (None, Some(e.to_string())),
                None => (None, None),
            };
            World { active: same_world(&name, &active), fresh, level, problem, name }
        })
        .collect();
    worlds.sort_by(|a, b| b.active.cmp(&a.active).then_with(|| a.name.cmp(&b.name)));
    worlds
}

/// 清單裡的世界占多少空間。檔案很多時要一點時間，可以取消。
pub fn size(folder: &Folder, config: &Config, world: &str, cancel: &Cancel) -> io::Result<u64> {
    measure(&folder.files(config), config, &find(folder, config, world)?, cancel)
}

fn measure(files: &Path, config: &Config, world: &str, cancel: &Cancel) -> io::Result<u64> {
    let mut total = 0;
    let mut waiting: Vec<PathBuf> = folders(files, config.core, world).iter().map(|folder| paths::exact(folder)).collect();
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

/// 伺服器自己要用的資料夾和檔案，現在可能還沒有。
const TAKEN: [&str; 30] = [
    "anvilkit-new.jar",
    "banned-ips.json",
    "banned-players.json",
    "bukkit.yml",
    "bundler",
    "cache",
    "commands.yml",
    "config",
    "crash-reports",
    "debug",
    "defaultconfigs",
    "eula.txt",
    "help.yml",
    "libraries",
    "logs",
    "mods",
    "ops.json",
    "permissions.yml",
    "plugins",
    "resourcepacks",
    "server-icon.png",
    "server-new.jar",
    "server.jar",
    "server.properties",
    "spigot.yml",
    "usercache.json",
    "usernamecache.json",
    "version_history.json",
    "versions",
    "whitelist.json",
];

/// 新的世界能不能叫這個名稱。
fn check_name(folder: &Folder, config: &Config, name: &str) -> io::Result<()> {
    if !plain_name(name) || name.starts_with('.') {
        return Err(refused("這個名稱不能當資料夾。不能有 \\ / : * ? \" < > |，結尾也不能是句點或空白。"));
    }
    let lower = name.to_lowercase();
    if TAKEN.contains(&lower.as_str()) {
        return Err(refused("伺服器自己要用這個名稱，請換一個。"));
    }
    if SIDES.iter().any(|end| lower.ends_with(end)) {
        return Err(refused("結尾不能是 _nether 或 _the_end：Paper 會把它當成另一個世界的地獄或終界。"));
    }
    let taken = fs::read_dir(folder.files(config)).into_iter().flatten().flatten().any(|entry| {
        // Windows 不分大小寫；另外兩個是舊版 Paper 會用到的名稱。
        let other = entry.file_name().to_string_lossy().to_lowercase();
        other == lower || SIDES.iter().any(|end| other == format!("{lower}{end}"))
    });
    if taken || names(folder, config).iter().any(|world| same_world(world, name)) {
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
    Saved,
    Marked,
    Icon,
    Switched,
}

/// 換成另一個世界。呼叫的一方要已經獨占 `run.lock`。
pub fn switch(
    folder: &Folder, config: &Config, to: &str, step: &dyn Fn(Stage) -> io::Result<()>,
) -> io::Result<()> {
    tidy(folder, config)?;
    recover(folder, config)?;
    let from = in_use(folder, config)?;
    if same_world(&from, to) {
        return Ok(());
    }
    // 設定用世界的名稱存檔，指到外面時會寫到別的地方，甚至蓋掉 `server.json`。
    if Path::new(&from).components().any(|part| !matches!(part, Component::Normal(_) | Component::CurDir)) {
        return Err(refused(format!("目前的世界「{from}」放在伺服器的資料夾外面，不能從這裡切換。")));
    }
    let to = &find(folder, config, to)?;
    // 先記下現在的樣子，才寫記號：看到記號時，紀錄一定是這一次的，不會放回以前的圖示。
    keep_own(folder, config, &from)?;
    backup::change(folder, |book| {
        book.follow(&from);
        // 這個世界還有沒備份的改變，切換走之後也要記得。
        if book.dirty && !book.waiting.iter().any(|world| same_world(world, &from)) {
            book.waiting.push(from.clone());
        }
    })?;
    step(Stage::Saved)?;
    write_json(&switching_file(folder), &Switching { from: from.clone(), to: to.clone() })?;
    let result = (|| {
        step(Stage::Marked)?;
        put_icon(folder, config, to)?;
        step(Stage::Icon)?;
        // 最後才改設定檔：改名是一次完成的，它決定到底切過去了沒有。
        let path = properties_file(folder, config);
        let mut properties = Properties::parse(&crate::settings::load(folder, config)?);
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

/// 上次切到一半：看設定檔停在哪一個世界，把圖示和「有沒有改變」換成那一個的。
pub fn recover(folder: &Folder, config: &Config) -> io::Result<()> {
    let Some(marked) = read_json::<Switching>(&switching_file(folder)).ok().flatten() else { return Ok(()) };
    let now = in_use(folder, config)?;
    let switched = same_world(&now, &marked.to);
    if (switched || same_world(&now, &marked.from)) && own_file(folder, &now).is_file() {
        put_icon(folder, config, &now)?;
    }
    if switched {
        backup::change(folder, |book| {
            (book.dirty, book.changed) = (false, None);
            book.follow(&now);
        })?;
    }
    fs::remove_file(switching_file(folder))
}

fn read_own(folder: &Folder, world: &str) -> Own {
    read_json(&own_file(folder, world)).ok().flatten().unwrap_or_default()
}

/// 把目前的設定和圖示記到這個世界名下。
fn keep_own(folder: &Folder, config: &Config, world: &str) -> io::Result<()> {
    let properties = Properties::parse(&crate::settings::load(folder, config)?);
    let settings = world_keys()
        .filter(|key| !is_secret(key))
        .filter_map(|key| properties.get(key).map(|value| (key.to_owned(), value.to_owned())))
        .collect();
    let icon = folder.files(config).join("server-icon.png");
    let has = icon.is_file();
    if has {
        write_file(&own_icon(folder, world), &fs::read(&icon)?)?;
    }
    write_json(&own_file(folder, world), &Own { settings, icon: has, fresh: false, since: read_own(folder, world).since })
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
    write_json(&own_file(folder, name), &Own { settings, icon: false, fresh: true, since: now() })
}

/// 使用中的世界不見了：備份過，現在卻沒有。這時啟動的話，遊戲會產生全新的世界。
pub fn missing(folder: &Folder, config: &Config) -> Option<String> {
    let world = in_use(folder, config).ok()?;
    let since = read_own(folder, &world).since;
    let known = |saved: &backup::Saved| same_world(&saved.world, &world) && saved.time >= since;
    let lost = !level::there(&folder.files(config).join(&world)) && backup::book(folder).saved.iter().any(known);
    lost.then_some(world)
}

/// 從資料夾或 zip 加入世界。**複製**，原來的不動。
pub fn import(
    folder: &Folder, config: &Config, from: &Path, name: &str, cancel: &Cancel, progress: &dyn Fn(u64, u64),
) -> io::Result<()> {
    let files = folder.files(config);
    tidy(folder, config)?;
    check_name(folder, config, name)?;
    let half = HalfWay(files.join(format!(".anvilkit-restore-import-{}", now())));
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
        let total = measure(from.parent().unwrap_or(&from), config, &own_name, cancel)?;
        if free(&files)? < total + ROOM {
            return Err(io::ErrorKind::StorageFull.into());
        }
        let mut done = 0;
        let mut fresh = Fresh::default();
        copy(&paths::exact(&from), &paths::exact(&unpacked), &mut fresh, cancel, &mut done, total, progress)?;
        for end in &sides {
            let (from, to) = (beside(end), half.0.join(format!("world{end}")));
            copy(&paths::exact(&from), &paths::exact(&to), &mut fresh, cancel, &mut done, total, progress)?;
        }
        fresh.finish()?;
        if measure(&half.0, config, "world", cancel)? != done {
            return Err(io::Error::other("複製的途中有檔案不見了"));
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
    let level = level::read_any(&unpacked)?;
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
    let marked = placing_file(folder);
    if !sides.is_empty() {
        write_json(&marked, &Placing { name: name.into() })?;
    }
    let mut placed: Vec<PathBuf> = Vec::new();
    for end in sides.iter().copied().chain([""]) {
        let to = files.join(format!("{name}{end}"));
        let _ = fs::remove_file(half.0.join(format!("world{end}")).join("session.lock"));
        if let Err(e) = fs::rename(half.0.join(format!("world{end}")), &to) {
            let back = placed.iter().enumerate().filter(|(at, placed)| fs::rename(placed, half.0.join(format!("back{at}"))).is_ok()).count();
            // 沒有全部收回來的話留著記號，下次再整理。
            if back == placed.len() {
                let _ = fs::remove_file(&marked);
            }
            return Err(e);
        }
        placed.push(to);
    }
    let _ = fs::remove_file(marked);
    write_json(&own_file(folder, name), &Own { settings, icon: false, fresh: true, since: 0 })
}

/// 下次啟動會把這個世界升級，而且還沒有升級之前的備份。換版本時只備份了當時使用中的世界。
/// 剛加入、還沒玩過的不算：加入時是複製，原來的還在。
pub fn will_upgrade(folder: &Folder, config: &Config, world: &str) -> bool {
    let place = folder.files(config).join(world);
    let time = |path: PathBuf| fs::metadata(path).and_then(|file| file.modified()).ok();
    let added = time(own_file(folder, world)).filter(|_| read_own(folder, world).fresh);
    let changed = level::FILES.iter().find_map(|name| time(place.join(name)));
    let old = || level::read_any(&place).ok()?.data_version;
    let new = || jar::about(&folder.game_jar(config)).ok();
    if added >= changed.max(Some(UNIX_EPOCH)) || !old().zip(new()).is_some_and(|(old, new)| old < new.world) {
        return false;
    }
    let changed = changed.and_then(|at| at.duration_since(UNIX_EPOCH).ok()).map_or(u64::MAX, |at| at.as_secs());
    let there = |saved: &backup::Saved| {
        saved.google.is_some() || [&saved.local, &saved.cloud].into_iter().flatten().any(|path| path.is_file())
    };
    let book = backup::book(folder);
    book.dirty || !book.saved.iter().any(|saved| same_world(&saved.world, world) && saved.time >= changed && there(saved))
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
    zip.by_index(level.index)?.take(32 << 20).read_to_end(&mut bytes)?;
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

fn copy(
    from: &Path, to: &Path, fresh: &mut Fresh, cancel: &Cancel, done: &mut u64, total: u64, progress: &dyn Fn(u64, u64),
) -> io::Result<()> {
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
            copy(&entry.path(), &target, fresh, cancel, done, total, progress)?;
        } else {
            let (file, size) = copy_file(&entry.path(), &target)?;
            fresh.add(file)?;
            *done += size;
            progress(*done, total);
        }
    }
    Ok(())
}

/// 只複製內容：唯讀也一起複製過來的話，伺服器就寫不進去。
fn copy_file(from: &Path, to: &Path) -> io::Result<(File, u64)> {
    let (mut from, mut to) = (File::open(from)?, File::create_new(to)?);
    let (mut buffer, mut size) = (vec![0; 1 << 18], 0);
    loop {
        let read = from.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        to.write_all(&buffer[..read])?;
        size += read as u64;
    }
    Ok((to, size))
}

struct HalfWay(PathBuf);

impl Drop for HalfWay {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 移到資源回收筒。正在使用的不能刪。`recycle` 平常是移到資源回收筒，測試時換成別的。
pub fn delete(folder: &Folder, config: &Config, world: &str, recycle: &dyn Fn(&Path) -> io::Result<()>) -> io::Result<()> {
    let files = folder.files(config);
    tidy(folder, config)?;
    let active = in_use(folder, config)?;
    if same_world(&active, world) {
        return Err(refused("這個世界正在使用。請先切換到別的世界。"));
    }
    let world = &find(folder, config, world)?;
    let places: Vec<PathBuf> = folders(&files, config.core, world).into_iter().filter(|place| place.exists()).collect();
    // 名稱不同也可能是同一個：Paper 的「B_nether」算在「B」裡，`level-name` 也可能是連結的名稱。
    let used = folders(&files, config.core, &active);
    if places.iter().any(|place| used.iter().any(|used| paths::same(place, used))) {
        return Err(refused(format!("這裡面有正在使用的世界「{active}」。請先切換到別的世界。")));
    }
    if backup::any_inside(folder, &places) {
        return Err(refused("備份放在這個世界的資料夾裡，刪掉會一起不見。請先到「備份」頁換一個位置，再把備份的檔案移出來。"));
    }
    match &places[..] {
        [] => {}
        [only] => recycle(only)?,
        // Paper 的三個資料夾要一起成功：先收進同一個資料夾，再整個移到資源回收筒。
        several => {
            let bundle = files.join(format!("{world}{DELETING}{}", now()));
            fs::create_dir(&bundle)?;
            let inside = |place: &PathBuf| bundle.join(place.file_name().unwrap_or_default());
            let done = several.iter().try_for_each(|place| fs::rename(place, inside(place))).and_then(|()| recycle(&bundle));
            if let Err(e) = done {
                // 防毒軟體可能正在看剛搬過去的檔案，所以多試幾次。
                undo_delete(&files);
                if bundle.exists() {
                    let bundle = bundle.file_name().unwrap_or_default().to_string_lossy();
                    return Err(io::Error::other(format!("{e}；現在也放不回原位，檔案在伺服器資料夾的「{bundle}」裡，重新打開「世界」頁時會再試一次")));
                }
                return Err(e);
            }
        }
    }
    for own in [own_file(folder, world), own_icon(folder, world)] {
        let _ = fs::remove_file(own);
    }
    // 之後同名的新世界不是這一個。
    let _ = backup::change(folder, |book| book.waiting.retain(|other| !same_world(other, world)));
    let _ = crate::players::forget_world(folder, world);
    Ok(())
}

/// 啟動之前整理：先把還原到一半的世界放好，再整理換到一半的版本，最後清掉加入到一半的資料夾。
/// 世界或伺服器的檔案放不好時是錯誤，不能啟動：可能會產生全新的世界，或用新的版本打開舊的世界。
pub fn sweep(folder: &Folder, config: &Config) -> io::Result<()> {
    backup::sweep(folder, config, &backup::fallback())?;
    upgrade::recover(folder).map_err(|e| io::Error::new(e.kind(), format!("上次換到一半的檔案整理不好（{e}）")))?;
    let _ = recover(folder, config);
    let _ = tidy(folder, config);
    if let Ok(now) = in_use(folder, config) {
        let _ = backup::change(folder, |book| book.follow(&now));
    }
    Ok(())
}
