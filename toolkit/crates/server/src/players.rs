//! 白名單、OP 和封鎖（計畫 6.7）。
//!
//! 新增都由伺服器執行：正版和離線模式的 UUID 不同，讓它自己查。停止時先記在 `pending.json`，
//! 啟動後送出。移除在停止時直接改檔案。程式的紀錄裡不寫 IP。

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::backup::retry;
use crate::check::world_used;
use crate::folder::{Config, Folder, read_json, write_file, write_json};
use crate::journal::{self, now};
use crate::keeper::world;
use crate::schedule::Local;
use crate::worlds::same_world;
use crate::{packs, settings};

pub const FILES: [&str; 4] = ["whitelist.json", "ops.json", "banned-players.json", "banned-ips.json"];
const REASON: usize = 200;

/// 要做的一件事。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "act", rename_all = "snake_case")]
pub enum Act {
    Allow { name: String },
    Disallow { name: String },
    Op { name: String },
    Deop { name: String },
    /// `until` 是 1970 年起的秒數；`None` 是一直封鎖。
    Ban { name: String, #[serde(default)] reason: String, #[serde(default)] until: Option<u64> },
    Pardon { name: String },
    /// `target` 是線上玩家的名稱，或 IPv4。
    BanIp { target: String, #[serde(default)] reason: String },
    PardonIp { ip: String },
    Kick { name: String, #[serde(default)] reason: String },
    /// 打開或關閉白名單。
    Gate { on: bool },
    /// 指令做不到，只能在啟動之前改檔案。
    Level { name: String, level: u8, bypass: bool },
}

/// 遊戲的名稱是 3～16 個英數字與底線，手機版的玩家前面多一個「.」。其他的可能變成選擇器或別的指令。
pub fn is_name(name: &str) -> bool {
    let plain = name.strip_prefix('.').unwrap_or(name);
    (3..=16).contains(&name.len()) && plain.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn is_ipv4(text: &str) -> bool {
    text.parse::<std::net::Ipv4Addr>().is_ok()
}

impl Act {
    /// 不能做的原因。
    pub fn check(&self) -> Result<(), String> {
        let (name, reason) = match self {
            Self::Allow { name } | Self::Disallow { name } | Self::Op { name } | Self::Deop { name } | Self::Pardon { name } => (Some(name), ""),
            Self::Ban { name, reason, .. } | Self::Kick { name, reason } => (Some(name), reason.as_str()),
            Self::Level { name, level, .. } => {
                if !(1..=4).contains(level) {
                    return Err("OP 的等級是 1 到 4。".into());
                }
                (Some(name), "")
            }
            Self::BanIp { target, reason } => {
                if target.contains(':') {
                    return Err("遊戲的指令不支援 IPv6 位址。".into());
                }
                if !is_ipv4(target) && !is_name(target) {
                    return Err("請填 IPv4 位址，或線上玩家的名稱。".into());
                }
                (None, reason.as_str())
            }
            Self::Gate { .. } => (None, ""),
            Self::PardonIp { ip } => {
                if ip.parse::<std::net::Ipv6Addr>().is_ok() {
                    return Err("這是 IPv6 位址，遊戲的指令不支援。請先停止伺服器，再按「解除」。".into());
                }
                if !is_ipv4(ip) {
                    return Err("請填 IPv4 位址。".into());
                }
                (None, "")
            }
        };
        if name.is_some_and(|name| !is_name(name)) {
            return Err("玩家名稱是 3 到 16 個英文字母、數字或底線，手機版的玩家前面多一個「.」。".into());
        }
        if reason.chars().count() > REASON || reason.chars().any(char::is_control) {
            return Err(format!("原因最多 {REASON} 個字，不能有換行。"));
        }
        Ok(())
    }

    /// 送給伺服器的指令，以及成功和失敗的句子。`Level` 沒有指令。
    pub fn command(&self) -> Option<(String, &'static [&'static str], &'static [&'static str])> {
        let with = |start: String, reason: &str| {
            // 遊戲會把 `@a`、`@e` 等換成玩家或生物的名稱，所以改用全形的。
            let reason = reason.trim().replace('@', "＠");
            if reason.is_empty() { start } else { format!("{start} {reason}") }
        };
        Some(match self {
            Self::Allow { name } => (format!("whitelist add {name}"), &["commands.whitelist.add.success"], &["commands.whitelist.add.failed"]),
            Self::Disallow { name } => (format!("whitelist remove {name}"), &["commands.whitelist.remove.success"], &["commands.whitelist.remove.failed"]),
            Self::Op { name } => (format!("op {name}"), &["commands.op.success"], &["commands.op.failed"]),
            Self::Deop { name } => (format!("deop {name}"), &["commands.deop.success"], &["commands.deop.failed"]),
            Self::Ban { name, reason, .. } => (with(format!("ban {name}"), reason), &["commands.ban.success"], &["commands.ban.failed"]),
            Self::Pardon { name } => (format!("pardon {name}"), &["commands.pardon.success"], &["commands.pardon.failed"]),
            Self::BanIp { target, reason } => {
                (with(format!("ban-ip {target}"), reason), &["commands.banip.success"], &["commands.banip.failed", "commands.banip.invalid"])
            }
            Self::PardonIp { ip } => (format!("pardon-ip {ip}"), &["commands.pardonip.success"], &["commands.pardonip.failed", "commands.pardonip.invalid"]),
            Self::Kick { name, reason } => (with(format!("kick {name}"), reason), &["commands.kick.success"], &["commands.kick.owner.failed"]),
            Self::Gate { on: true } => ("whitelist on".into(), &["commands.whitelist.enabled", "commands.whitelist.alreadyOn"], &[]),
            Self::Gate { on: false } => ("whitelist off".into(), &["commands.whitelist.disabled", "commands.whitelist.alreadyOff"], &[]),
            Self::Level { .. } => return None,
        })
    }

    /// 做到了的那一句說的是這一件事。`args` 是句子的參數，第一個是名稱或位址。
    pub fn answered(&self, args: &[&str]) -> bool {
        let first = args.first().copied().unwrap_or_default();
        match self {
            // 踢出時說的是顯示的名稱，可能有隊伍的前後綴。
            Self::Kick { name, .. } => first.to_ascii_lowercase().contains(&name.to_ascii_lowercase()),
            Self::PardonIp { ip } => first == ip,
            Self::BanIp { target, .. } => is_name(target) || first == target,
            Self::Gate { .. } => true,
            _ => first.eq_ignore_ascii_case(self.who()),
        }
    }

    /// 和誰有關；封鎖 IP 的不寫位址。
    pub fn who(&self) -> &str {
        match self {
            Self::Allow { name } | Self::Disallow { name } | Self::Op { name } | Self::Deop { name } | Self::Pardon { name }
            | Self::Ban { name, .. } | Self::Kick { name, .. } | Self::Level { name, .. } => name,
            Self::BanIp { target, .. } if is_name(target) => target,
            Self::BanIp { .. } | Self::PardonIp { .. } | Self::Gate { .. } => "",
        }
    }

    pub fn kind(&self) -> Kind {
        match self {
            Self::Allow { .. } => Kind::Allow,
            Self::Disallow { .. } => Kind::Disallow,
            Self::Op { .. } => Kind::Op,
            Self::Deop { .. } => Kind::Deop,
            Self::Ban { .. } => Kind::Ban,
            Self::Pardon { .. } => Kind::Pardon,
            Self::BanIp { .. } => Kind::BanIp,
            Self::PardonIp { .. } => Kind::PardonIp,
            Self::Kick { .. } => Kind::Kick,
            Self::Level { .. } => Kind::Level,
            Self::Gate { on: true } => Kind::GateOn,
            Self::Gate { on: false } => Kind::GateOff,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Allow,
    Disallow,
    Op,
    Deop,
    Ban,
    Pardon,
    BanIp,
    PardonIp,
    Kick,
    Level,
    GateOn,
    GateOff,
    /// 從物品產生器送東西給玩家。
    Deliver,
    #[serde(other)]
    Unknown,
}

/// 沒有做到的句子換成中文。
pub fn explain(key: &str) -> &'static str {
    match key {
        "argument.player.unknown" => "沒有這位玩家。請確認名稱有沒有打錯。",
        "argument.entity.notfound.player" | "argument.entity.notfound.entity" => "這位玩家現在不在線上。",
        "commands.whitelist.add.failed" => "已經在白名單裡了。",
        "commands.whitelist.remove.failed" => "本來就不在白名單裡。",
        "commands.op.failed" => "已經是 OP 了。",
        "commands.deop.failed" => "本來就不是 OP。",
        "commands.ban.failed" | "commands.banip.failed" => "已經封鎖了。",
        "commands.pardon.failed" | "commands.pardonip.failed" => "本來就沒有封鎖。",
        "commands.banip.invalid" | "commands.pardonip.invalid" => "位址不對，或這位玩家不在線上。",
        _ => "伺服器說沒有做到，原因請看主控台。",
    }
}

/// `history.jsonl` 的一筆。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Done {
    pub time: u64,
    pub act: Kind,
    #[serde(default)]
    pub who: String,
    /// 在 AnvilKit 做的；`false` 是在遊戲裡或主控台。
    pub here: bool,
    /// 沒有做到的原因；空的是做到了。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub problem: String,
}

pub fn history(folder: &Folder) -> PathBuf {
    folder.path().join("history.jsonl")
}

pub fn record(folder: &Folder, act: Kind, who: &str, here: bool, problem: &str) {
    let done = Done { time: now(), act, who: who.into(), here, problem: problem.into() };
    let _ = journal::append(&history(folder), &done);
}

/// 等下次啟動才做的事。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    #[serde(default)]
    pub acts: Vec<Act>,
    /// 等著啟用、停用的資料包。每個世界各自一份資料包，切換回去才做。
    #[serde(default)]
    pub packs: Vec<PackLater>,
    /// Paper 才有：哪個世界要換成什麼難度。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub difficulties: Vec<(String, String)>,
    /// 以前只記得下一個世界；讀到時移到 `difficulties`。
    #[serde(default, skip_serializing)]
    difficulty: Option<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackLater {
    /// 哪個世界的；空的是以前記的，當成目前的世界。
    #[serde(default)]
    world: String,
    #[serde(flatten)]
    act: packs::Act,
}

impl PackLater {
    fn is_for(&self, world: &str) -> bool {
        self.world.is_empty() || same_world(&self.world, world)
    }
}

fn pending_file(folder: &Folder) -> PathBuf {
    folder.path().join("pending.json")
}

fn read_pending(folder: &Folder) -> io::Result<Pending> {
    let mut all: Pending = read_json(&pending_file(folder))?.unwrap_or_default();
    all.difficulties.extend(all.difficulty.take());
    Ok(all)
}

fn all_pending(folder: &Folder) -> Pending {
    read_pending(folder).unwrap_or_default()
}

/// 改其中一種，其他的留著。視窗和保管程序是不同的程序，一次只讓一個改，才不會蓋掉對方剛改的。
pub fn change_pending(folder: &Folder, action: impl FnOnce(&mut Pending)) -> io::Result<()> {
    let _turn = folder.turn("pending.lock")?;
    let mut all = match retry(|| read_pending(folder)) {
        Ok(all) => all,
        // 內容壞了就重新開始記；只是暫時讀不到時不能用空的蓋掉。
        Err(e) if matches!(e.kind(), io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof) => Pending::default(),
        Err(e) => return Err(e),
    };
    action(&mut all);
    write_json(&pending_file(folder), &all)
}

pub fn pending(folder: &Folder) -> Vec<Act> {
    all_pending(folder).acts
}

pub fn set_pending(folder: &Folder, acts: Vec<Act>) -> io::Result<()> {
    change_pending(folder, |all| all.acts = acts)
}

/// 目前使用的世界。
fn current(folder: &Folder) -> String {
    folder.config().map(|config| world(folder, &config)).unwrap_or_default()
}

/// 目前這個世界的資料包等著做的。
pub fn pending_packs(folder: &Folder) -> Vec<packs::Act> {
    let world = current(folder);
    all_pending(folder).packs.into_iter().filter(|later| later.is_for(&world)).map(|later| later.act).collect()
}

/// 只改目前這個世界的，別的世界的留著。
pub fn change_pending_packs(folder: &Folder, action: impl FnOnce(&mut Vec<packs::Act>)) -> io::Result<()> {
    let world = current(folder);
    change_pending(folder, |all| {
        let (mine, others): (Vec<_>, Vec<_>) = std::mem::take(&mut all.packs).into_iter().partition(|later| later.is_for(&world));
        let mut acts = mine.into_iter().map(|later| later.act).collect();
        action(&mut acts);
        all.packs = others;
        all.packs.extend(acts.into_iter().map(|act| PackLater { world: world.clone(), act }));
    })
}

pub fn set_pending_packs(folder: &Folder, packs: Vec<packs::Act>) -> io::Result<()> {
    change_pending_packs(folder, |all| *all = packs)
}

/// Paper 把難度記在每個世界裡，已經有的世界不看 `server.properties`，所以改了之後要在下次啟動時送指令。
/// 傳回目前這個世界的。
pub fn pending_difficulty(folder: &Folder) -> Option<(String, String)> {
    let now = current(folder);
    all_pending(folder).difficulties.into_iter().find(|(world, _)| same_world(world, &now))
}

/// `None` 是目前這個世界的已經送出了。
pub fn set_pending_difficulty(folder: &Folder, difficulty: Option<(String, String)>) -> io::Result<()> {
    let now = difficulty.as_ref().map_or_else(|| current(folder), |(world, _)| world.clone());
    change_pending(folder, |all| {
        all.difficulties.retain(|(world, _)| !same_world(world, &now));
        all.difficulties.extend(difficulty);
    })
}

/// 世界刪掉了：之後同名的世界不是這一個。
pub fn forget_world(folder: &Folder, gone: &str) -> io::Result<()> {
    let all = all_pending(folder);
    let is_gone = |later: &PackLater| !later.world.is_empty() && later.is_for(gone);
    if !all.packs.iter().any(is_gone) && !all.difficulties.iter().any(|(world, _)| same_world(world, gone)) {
        return Ok(());
    }
    change_pending(folder, |all| {
        all.packs.retain(|later| !is_gone(later));
        all.difficulties.retain(|(world, _)| !same_world(world, gone));
    })
}

/// 限時封鎖的期限：哪一筆封鎖（[`Entry::ban`]）→ 1970 年起的秒數。
/// 剛封鎖、還沒在清單裡找到的，和以前的版本記的，只有名稱；由 [`match_bans`] 換掉。
pub type Timers = BTreeMap<String, u64>;

/// 沒有記過、內容壞了都是空的。錯誤是現在讀不到，這時不能用空的蓋掉。
pub fn read_timers(folder: &Folder) -> io::Result<Timers> {
    match read_json(&folder.path().join("bans.json")) {
        Err(e) if !matches!(e.kind(), io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof) => Err(e),
        timers => Ok(timers.ok().flatten().unwrap_or_default()),
    }
}

pub fn timers(folder: &Folder) -> Timers {
    read_timers(folder).unwrap_or_default()
}

pub fn set_timers(folder: &Folder, timers: &Timers) -> io::Result<()> {
    write_json(&folder.path().join("bans.json"), timers)
}

/// 名稱換成清單裡的那一筆，並拿掉已經不在清單裡的：解除之後又重新封鎖的，是另一筆。
/// 同名的有好幾筆時，用最晚封鎖的；分不出來的用大小寫相同的。
pub fn match_bans(timers: &mut Timers, banned: &[Entry]) {
    if timers.is_empty() {
        return;
    }
    let known: HashSet<String> = banned.iter().map(Entry::ban).collect();
    let find = |who: &str| {
        let same = banned.iter().filter(|entry| entry.name.eq_ignore_ascii_case(who));
        let when = |entry: &Entry| entry.created.as_deref().and_then(seconds);
        same.max_by_key(|entry| (when(entry), &entry.created, entry.name == who)).map(Entry::ban)
    };
    *timers = std::mem::take(timers)
        .into_iter()
        .filter_map(|(who, until)| Some((if known.contains(&who) { who } else { find(&who)? }, until)))
        .collect();
}

/// 清單檔裡壞掉的一筆。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Broken {
    pub file: String,
    /// 第幾筆，從 0 開始；`None` 是整個檔案都讀不懂。
    pub index: Option<usize>,
    /// 看得出是誰時才有。
    pub who: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub name: String,
    #[serde(skip)]
    pub uuid: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bypass: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// 封鎖到什麼時候（1970 年起的秒數）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<u64>,
    /// 什麼時候封鎖的，照檔案裡的寫法。只用來看有沒有重新封鎖過。
    #[serde(skip)]
    pub created: Option<String>,
    /// 檔案裡寫的期限：時間到了，遊戲自己就會放。
    #[serde(skip)]
    pub expires: Option<u64>,
}

impl Entry {
    fn new(row: &Value, name: &str) -> Self {
        let text = |key: &str| row.get(key).and_then(Value::as_str);
        let expires = text("expires").and_then(seconds);
        Self {
            name: name.into(),
            uuid: text("uuid").unwrap_or_default().to_lowercase(),
            level: row.get("level").and_then(Value::as_u64),
            bypass: row.get("bypassesPlayerLimit").and_then(Value::as_bool),
            reason: text("reason").map(str::to_owned),
            until: expires,
            created: text("created").map(str::to_owned),
            expires,
        }
    }

    /// 是哪一筆封鎖。只看名稱會認錯人：離線模式的伺服器裡，大小寫不同就是別人；名稱也可能換過主人。
    /// 解除之後又重新封鎖的時間不同。電腦換了時區，遊戲寫的字會不同，所以比的是時間。
    pub fn ban(&self) -> String {
        let created = self.created.as_deref().unwrap_or_default();
        let created = seconds(created).map_or(created.to_owned(), |at| at.to_string());
        format!("{} {created}", self.uuid)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Lists {
    pub allowed: Vec<Entry>,
    pub ops: Vec<Entry>,
    pub banned: Vec<Entry>,
    pub banned_ips: Vec<Entry>,
    pub broken: Vec<Broken>,
    /// 有檔案被別的程式占著（例如防毒軟體），等一下就讀得到。
    #[serde(skip)]
    pub busy: bool,
}

/// 沒有這個檔案、還沒有內容是空的清單。`InvalidData` 是整個讀不懂，其他的錯誤是現在讀不到。
fn rows(path: &Path) -> io::Result<Vec<Value>> {
    let broken = |reason: String| Err(io::Error::new(io::ErrorKind::InvalidData, reason));
    let text = match fs::read(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        text => text?,
    };
    // 記事本可能在開頭加上 BOM，伺服器照樣讀得懂。
    let text = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&text);
    if text.is_empty() {
        return broken("檔案是空的".into());
    }
    match serde_json::from_slice(text) {
        Ok(Value::Array(rows)) => Ok(rows),
        Ok(_) => broken("內容不是清單".into()),
        Err(e) => broken(format!("格式壞了（第 {} 行）", e.line())),
    }
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36 && text.char_indices().all(|(at, c)| if [8, 13, 18, 23].contains(&at) { c == '-' } else { c.is_ascii_hexdigit() })
}

/// 給畫面用：檔案剛好被占著時再試幾次，才不會說成讀不懂，還要使用者換成空的。
pub fn read_patiently(folder: &Folder, config: &Config) -> Lists {
    for wait in [100, 300, 1_000] {
        let lists = read(folder, config);
        if !lists.busy {
            return lists;
        }
        sleep(Duration::from_millis(wait));
    }
    read(folder, config)
}

pub fn read(folder: &Folder, config: &Config) -> Lists {
    let files = folder.files(config);
    let mut lists = Lists::default();
    for file in FILES {
        let rows = match rows(&files.join(file)) {
            Ok(rows) => rows,
            Err(e) => {
                lists.busy |= e.kind() != io::ErrorKind::InvalidData;
                lists.broken.push(Broken { file: file.into(), index: None, who: String::new(), reason: e.to_string() });
                continue;
            }
        };
        let ips = file == "banned-ips.json";
        let mut seen = HashSet::new();
        let (mut entries, mut broken) = (vec![], vec![]);
        // 同一個人有好幾筆時，遊戲讀到後面的會蓋掉前面的，有作用的是最後一筆，所以從後面看。
        for (index, row) in rows.iter().enumerate().rev() {
            let text = |key: &str| row.get(key).and_then(Value::as_str);
            let name = text(if ips { "ip" } else { "name" });
            let id = if ips { name } else { text("uuid") };
            let problem = if !row.is_object() {
                Some("不是一筆資料")
            } else if id.is_none_or(|id| !ips && !is_uuid(id)) {
                Some(if ips { "沒有位址" } else { "沒有 UUID，或格式不對" })
            } else if name.is_none_or(str::is_empty) {
                Some("沒有名稱")
            } else if !seen.insert(id.unwrap_or_default().to_lowercase()) {
                Some("重複了，遊戲用的是後面的")
            } else {
                None
            };
            let name = name.unwrap_or_default();
            match problem {
                Some(reason) => broken.push(Broken { file: file.into(), index: Some(index), who: name.into(), reason: reason.into() }),
                None => entries.push(Entry::new(row, name)),
            }
        }
        entries.reverse();
        lists.broken.extend(broken.into_iter().rev());
        match file {
            "whitelist.json" => lists.allowed = entries,
            "ops.json" => lists.ops = entries,
            "banned-players.json" => lists.banned = entries,
            _ => lists.banned_ips = entries,
        }
    }
    let mut timers = timers(folder);
    match_bans(&mut timers, &lists.banned);
    if !timers.is_empty() {
        for entry in &mut lists.banned {
            entry.until = timers.get(&entry.ban()).copied().or(entry.until);
        }
    }
    lists
}

/// 改寫清單檔，一次只讓一個改。看不懂時不動，免得把整份清單弄丟。其他項目和不認得的欄位都原樣保留。
fn edit(folder: &Folder, path: &Path, action: impl FnOnce(&mut Vec<Value>)) -> io::Result<()> {
    let _turn = folder.turn("lists.lock")?;
    let mut rows = rows(path)?;
    let before = rows.clone();
    action(&mut rows);
    if rows == before { Ok(()) } else { write_json(path, &rows) }
}

/// 清單裡叫這個名稱的。離線模式的伺服器裡，只差大小寫的是別人，所以有完全相同的就只算那些。
fn named<'a>(rows: &[Value], key: &'a str, name: &'a str) -> impl Fn(&Value) -> bool + use<'a> {
    let exact = rows.iter().any(|row| row.get(key).and_then(Value::as_str) == Some(name));
    move |row| {
        let text = row.get(key).and_then(Value::as_str);
        text.is_some_and(|text| if exact { text == name } else { text.eq_ignore_ascii_case(name) })
    }
}

/// 不是由 AnvilKit 啟動的伺服器正在使用這些檔案。它只在啟動時讀一次，現在改了沒有用，
/// 之後還會被它記得的整份蓋掉。
fn outside(folder: &Folder, config: &Config) -> io::Result<()> {
    if world_used(&folder.files(config).join(world(folder, config))) {
        return Err(refused("伺服器正在 AnvilKit 外面執行，在這裡改沒有用。請在它的主控台做，或先停止它。"));
    }
    Ok(())
}

fn refused(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, reason)
}

/// 伺服器停止時做。移除直接改檔案，其他的記下來等啟動。傳回 `true` 是已經做好。
pub fn offline(folder: &Folder, config: &Config, act: &Act) -> io::Result<bool> {
    // 移除時只拿名稱去比對，不會放進指令，所以清單裡有的都可以移除。
    if !matches!(act, Act::Disallow { .. } | Act::Deop { .. } | Act::Pardon { .. } | Act::PardonIp { .. }) {
        act.check().map_err(|reason| refused(&reason))?;
    }
    outside(folder, config)?;
    let files = folder.files(config);
    let removed = |file: &str, key: &str, name: &str| {
        edit(folder, &files.join(file), |rows| {
            let gone = named(rows, key, name);
            rows.retain(|row| !gone(row));
        })
    };
    let done = match act {
        Act::Disallow { name } => removed("whitelist.json", "name", name).map(|()| true),
        Act::Deop { name } => removed("ops.json", "name", name).map(|()| true),
        Act::Pardon { name } => {
            let mut timers = timers(folder);
            if timers.remove(&name.to_lowercase()).is_some() {
                set_timers(folder, &timers)?;
            }
            removed("banned-players.json", "name", name).map(|()| true)
        }
        Act::PardonIp { ip } => removed("banned-ips.json", "ip", ip).map(|()| true),
        Act::Level { .. } => apply_level(folder, config, act).map(|()| true),
        Act::Gate { on } => settings::set(folder, config, "white-list", if *on { "true" } else { "false" }).map(|()| true),
        Act::Kick { .. } => return Err(refused("伺服器沒有在執行。")),
        // 剛啟動時不會有人在線上，查不到名稱的位址，記下來也永遠做不到。
        Act::BanIp { target, .. } if !is_ipv4(target) => {
            return Err(refused("伺服器停止時只能填 IPv4 位址。要用玩家的名稱，請等他在線上時再封鎖。"));
        }
        Act::Allow { .. } | Act::Op { .. } | Act::Ban { .. } | Act::BanIp { .. } => Ok(false),
    }?;
    change_pending(folder, |all| {
        // 前後相反的不必都送：後面的算數。和 `named` 一樣，先找大小寫相同的。
        let exact = all.acts.iter().any(|other| undoes(act, other, |a, b| a == b));
        all.acts.retain(|other| !undoes(act, other, if exact { |a, b| a == b } else { str::eq_ignore_ascii_case }));
        if !done && !all.acts.contains(act) {
            all.acts.push(act.clone());
        }
    })?;
    if done {
        record(folder, act.kind(), act.who(), true, "");
    }
    Ok(done)
}

/// `new` 做了之後，還沒送出的 `old` 就沒有意義了。
fn undoes(new: &Act, old: &Act, same: fn(&str, &str) -> bool) -> bool {
    match (new, old) {
        (Act::Disallow { name: a }, Act::Allow { name: b })
        | (Act::Deop { name: a }, Act::Op { name: b } | Act::Level { name: b, .. })
        | (Act::Pardon { name: a } | Act::Ban { name: a, .. }, Act::Ban { name: b, .. }) => same(a, b),
        (Act::PardonIp { ip: a }, Act::BanIp { target: b, .. }) => same(a, b),
        _ => false,
    }
}

/// 改 OP 的等級。只能在伺服器停止時做；它執行時不會重讀這個檔案。
fn apply_level(folder: &Folder, config: &Config, act: &Act) -> io::Result<()> {
    let Act::Level { name, level, bypass } = act else { return Ok(()) };
    let mut found = false;
    edit(folder, &folder.files(config).join("ops.json"), |rows| {
        let wanted = named(rows, "name", name);
        for row in rows.iter_mut().filter(|row| wanted(row)) {
            if let Value::Object(row) = row {
                row.insert("level".into(), Value::from(*level));
                row.insert("bypassesPlayerLimit".into(), Value::from(*bypass));
                found = true;
            }
        }
    })?;
    if found { Ok(()) } else { Err(io::Error::new(io::ErrorKind::NotFound, "這位玩家不是 OP")) }
}

/// 啟動之前：等著改的 OP 等級寫進檔案，其餘的傳回去由保管程序送，封鎖排在最前面。
pub fn before_start(folder: &Folder, config: &Config) -> Vec<Act> {
    let (levels, mut others): (Vec<Act>, Vec<Act>) =
        pending(folder).into_iter().partition(|act| matches!(act, Act::Level { .. }));
    let mut finished = Vec::new();
    for act in &levels {
        // 剛新增、還沒送出的 OP 要等它真的是 OP 之後，下次啟動再改。
        let result = apply_level(folder, config, act);
        let reason = result.as_ref().err().map(ToString::to_string).unwrap_or_default();
        if result.is_err() && others.iter().any(|other| matches!(other, Act::Op { name } if name.eq_ignore_ascii_case(act.who()))) {
            others.push(act.clone());
        } else {
            record(folder, Kind::Level, act.who(), true, &reason);
            finished.push(act);
        }
    }
    let rank = |act: &Act| match act {
        Act::Ban { .. } | Act::BanIp { .. } => 0,
        Act::Level { .. } => 2,
        _ => 1,
    };
    others.sort_by_key(rank);
    let _ = change_pending(folder, |all| {
        all.acts.retain(|act| !finished.contains(&act));
        all.acts.sort_by_key(rank);
    });
    others.retain(|act| !matches!(act, Act::Level { .. }));
    others
}

/// 遊戲寫的時間，例如 `2026-12-25 20:00:00 +0800`；`forever` 是 `None`。
fn seconds(text: &str) -> Option<u64> {
    let (date, rest) = text.split_once(' ')?;
    let (time, zone) = rest.split_once(' ')?;
    let numbers = |text: &str, by: char| text.split(by).map(|part| part.parse::<u32>().ok()).collect::<Option<Vec<_>>>();
    let ([year, month, day], [hour, minute, second]) = (numbers(date, '-')?[..].try_into().ok()?, numbers(time, ':')?[..].try_into().ok()?);
    let (sign, zone) = match zone.as_bytes().first()? {
        b'+' => (1, &zone[1..]),
        b'-' => (-1, &zone[1..]),
        _ => return None,
    };
    let zone = i64::from(zone.parse::<i32>().ok()?);
    let offset = sign * (zone / 100 * 3_600 + zone % 100 * 60);
    let local = Local { year: i64::from(year), month, day, hour, minute };
    u64::try_from(local.days() * 86_400 + i64::from(hour) * 3_600 + i64::from(minute) * 60 + i64::from(second) - offset).ok()
}

/// 寫成遊戲看得懂的時間，用世界標準時間。
fn stamp(seconds: u64) -> String {
    let (day, rest) = ((seconds / 86_400) as i64, seconds % 86_400);
    let (year, month, date) = Local::date(day);
    format!("{year:04}-{month:02}-{date:02} {:02}:{:02}:{:02} +0000", rest / 3_600, rest / 60 % 60, rest % 60)
}

/// 伺服器停止之後，把期限寫進封鎖檔：不用 AnvilKit 啟動時，到期也會解除。已經過期的直接拿掉。
pub fn write_expiry(folder: &Folder, config: &Config) -> io::Result<()> {
    let (mut timers, now) = (retry(|| read_timers(folder))?, now());
    if timers.is_empty() {
        return Ok(());
    }
    let entry = |row: &Value| Entry::new(row, row.get("name").and_then(Value::as_str).unwrap_or_default());
    edit(folder, &folder.files(config).join("banned-players.json"), |rows| {
        match_bans(&mut timers, &rows.iter().map(entry).collect::<Vec<_>>());
        rows.retain_mut(|row| {
            match (timers.get(&entry(row).ban()).copied(), row) {
                (Some(until), _) if until <= now => false,
                (Some(until), Value::Object(row)) => {
                    row.insert("expires".into(), Value::from(stamp(until)));
                    true
                }
                _ => true,
            }
        });
    })?;
    timers.retain(|_, until| *until > now);
    set_timers(folder, &timers)
}

/// 修復清單檔：先複製一份原檔，再拿掉指定的幾筆。`None` 是整個檔案都讀不懂，改成空的清單。
/// 只在使用者按了之後才做：空掉的封鎖清單會讓不該進來的人進來。
pub fn repair(folder: &Folder, config: &Config, file: &str, remove: Option<&[usize]>) -> io::Result<PathBuf> {
    if !FILES.contains(&file) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    outside(folder, config)?;
    // 畫面上的是之前讀的。檔案在外面改過之後，同樣的第幾筆可能是好的，整個檔案也可能已經讀得懂。
    let lists = read_patiently(folder, config);
    let broken: Vec<Option<usize>> = lists.broken.into_iter().filter(|broken| broken.file == file).map(|broken| broken.index).collect();
    let still = remove.map_or(broken.contains(&None), |remove| remove.iter().all(|index| broken.contains(&Some(*index))));
    if lists.busy || !still {
        return Err(io::Error::other("檔案在外面改過，沒有動它。請看現在的內容再決定"));
    }
    let path = folder.files(config).join(file);
    let copy = (1..1_000)
        .map(|number| path.with_file_name(format!("{file}.原檔-{number}")))
        .find(|copy| !copy.exists())
        .ok_or(io::ErrorKind::AlreadyExists)?;
    fs::copy(&path, &copy)?;
    match remove {
        None => write_file(&path, b"[]\n")?,
        Some(remove) => edit(folder, &path, |rows| {
            let mut index = 0;
            rows.retain(|_| {
                index += 1;
                !remove.contains(&(index - 1))
            });
        })?,
    }
    Ok(copy)
}

impl Lists {
    /// 和 [`FILES`] 的順序相同。
    fn each(&mut self) -> [&mut Vec<Entry>; 4] {
        [&mut self.allowed, &mut self.ops, &mut self.banned, &mut self.banned_ips]
    }

    /// 整個讀不懂的檔案沿用 `before` 的內容；第一次讀懂的只是讀進來，不算改變。
    /// 這樣 [`changes`] 才不會把壞掉的檔案當成每個人都被解除。
    pub fn carry_over(&mut self, before: &mut Self, known: &mut [bool; 4]) {
        let unreadable =
            FILES.map(|file| self.broken.iter().any(|broken| broken.file == file && broken.index.is_none()));
        for (at, (new, old)) in self.each().into_iter().zip(before.each()).enumerate() {
            if unreadable[at] {
                new.clone_from(old);
            } else if !std::mem::replace(&mut known[at], true) {
                old.clone_from(new);
            }
        }
    }
}

/// 從前後兩份清單看出改了什麼：在遊戲裡或主控台做的。
pub fn changes(before: &Lists, after: &Lists) -> Vec<(Kind, String)> {
    let mut found = Vec::new();
    for (old, new, added, removed) in [
        (&before.allowed, &after.allowed, Kind::Allow, Kind::Disallow),
        (&before.ops, &after.ops, Kind::Op, Kind::Deop),
        (&before.banned, &after.banned, Kind::Ban, Kind::Pardon),
        (&before.banned_ips, &after.banned_ips, Kind::BanIp, Kind::PardonIp),
    ] {
        let has = |list: &[Entry], name: &str| list.iter().any(|entry| entry.name == name);
        // 紀錄裡不寫 IP。
        let who = |entry: &Entry| if added == Kind::BanIp { String::new() } else { entry.name.clone() };
        found.extend(new.iter().filter(|entry| !has(old, &entry.name)).map(|entry| (added, who(entry))));
        found.extend(old.iter().filter(|entry| !has(new, &entry.name)).map(|entry| (removed, who(entry))));
        // 兩次之間解除過又重新封鎖：都在清單裡，但是封鎖的時間不同。
        // 同一個名稱可能有好幾筆（UUID 不同），和其中一筆相同就不是新的。
        let again = |entry: &&Entry| {
            let mut before = old.iter().filter(|other| other.name == entry.name).filter_map(|other| other.created.as_ref()).peekable();
            before.peek().is_some() && entry.created.as_ref().is_some_and(|now| before.all(|created| created != now))
        };
        found.extend(new.iter().filter(again).flat_map(|entry| [(removed, who(entry)), (added, who(entry))]));
    }
    found
}

/// 把文字裡的位址換成「…」，例如 `Alex[/192.168.0.3:50000] logged in`。寫進檔案之前用。
pub fn hide_addresses(text: &str) -> String {
    let is_part = |c: char| c.is_ascii_hexdigit() || matches!(c, '.' | ':');
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(is_part) {
        let (before, from) = rest.split_at(start);
        out += before;
        let end = from.find(|c| !is_part(c)).unwrap_or(from.len());
        let (word, after) = from.split_at(end);
        let bare = word.trim_matches(|c| matches!(c, ':' | '.'));
        let four = bare.split(':').next().is_some_and(is_ipv4);
        let six = bare.matches(':').count() >= 2 && bare.parse::<std::net::Ipv6Addr>().is_ok() || (word.contains("::") && word.parse::<std::net::Ipv6Addr>().is_ok());
        out += if four || six { "…" } else { word };
        rest = after;
    }
    out + rest
}

/// 畫面要顯示的其他欄位。
#[derive(Debug, Clone, Serialize)]
pub struct Overview {
    #[serde(flatten)]
    pub lists: Lists,
    pub pending: Vec<Act>,
    /// 白名單有沒有打開。
    pub whitelist: bool,
}

/// 這幾個檔案最後改過的時間；不同就重讀。
pub fn touched(folder: &Folder, config: &Config) -> [Option<std::time::SystemTime>; 4] {
    let files = folder.files(config);
    FILES.map(|file| fs::metadata(files.join(file)).and_then(|file| file.modified()).ok())
}

#[cfg(test)]
mod tests {
    use anvilkit_component::Home;

    use super::*;
    use crate::folder::Servers;

    const ID: &str = "00000000-0000-0000-0000-00000000000";

    fn setup() -> (tempfile::TempDir, Folder, Config) {
        let dir = tempfile::tempdir().unwrap();
        let folder = Servers::new(&Home::at(dir.path())).folder("a").unwrap();
        let config = Config::new("甲", "1.21.11");
        folder.save(&config).unwrap();
        fs::create_dir_all(folder.files(&config)).unwrap();
        (dir, folder, config)
    }

    fn put(folder: &Folder, config: &Config, file: &str, text: &str) {
        fs::write(folder.files(config).join(file), text).unwrap();
    }

    fn names(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.name.as_str()).collect()
    }

    /// P6-U4 第 3 條：奇怪的名稱不會變成別的指令。
    #[test]
    fn only_real_names_become_commands() {
        let mut bad: Vec<String> = [".", "..", ".a", "...", "..abc", ".a.b", "abc.", ".@a", ".a b", ".abc\nstop", ".\"abc\"", ".中文", ".abcdefghijklmnop", "", "ab", "a b", "@a", "@p", "-abc", "abc\nstop", "abc\r", "中文名字", "a,b,c", "a.b.c", "a:b:c", "\"abc\"", "abcdefghijklmnopq"].map(String::from).into();
        let mut seed = 3u32;
        for _ in 0..5_000 {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let c = char::from_u32((seed >> 8) % 0x3000).unwrap_or(' ');
            if !(c.is_ascii_alphanumeric() || c == '_') {
                bad.push(format!("abc{c}d"));
            }
        }
        for name in bad {
            for act in [Act::Allow { name: name.clone() }, Act::Op { name: name.clone() }, Act::Ban { name: name.clone(), reason: String::new(), until: None }, Act::Kick { name: name.clone(), reason: String::new() }] {
                assert!(act.check().is_err(), "{name:?}");
            }
        }
        let ban = |reason: &str| Act::Ban { name: "Alex_1".into(), reason: reason.into(), until: None };
        assert_eq!(ban("  太吵 ").command().unwrap().0, "ban Alex_1 太吵");
        assert!(ban("a\nstop").check().is_err() && ban(&"長".repeat(201)).check().is_err());
        for good in ["abc", "ABC_123", ".Steve", ".ab", ".abcdefghijklmno"] {
            let kick = Act::Kick { name: good.into(), reason: String::new() };
            assert_eq!((kick.check(), kick.command().unwrap().0), (Ok(()), format!("kick {good}")));
        }
        let ip = |target: &str| Act::BanIp { target: target.into(), reason: String::new() }.check();
        assert!(ip("1.2.3.4").is_ok() && ip("Alex").is_ok());
        assert!(ip("::1").unwrap_err().contains("IPv6"));
        assert!(ip("1.2.3").is_err() && ip("1.2.3.4 stop").is_err());
    }

    /// 第 6 條：其他項目和不認得的欄位都不變。
    #[test]
    fn changing_a_level_touches_one_entry() {
        let (_dir, folder, config) = setup();
        put(&folder, &config, "ops.json", &format!(r#"[{{"uuid":"{ID}1","name":"Alex","level":4,"bypassesPlayerLimit":false,"mood":"好"}},{{"uuid":"{ID}2","name":"Steve","level":4,"extra":[1]}}]"#));
        assert!(offline(&folder, &config, &Act::Level { name: "alex".into(), level: 2, bypass: true }).unwrap());
        let rows: Value = serde_json::from_slice(&fs::read(folder.files(&config).join("ops.json")).unwrap()).unwrap();
        assert_eq!(rows, serde_json::json!([
            {"uuid": format!("{ID}1"), "name": "Alex", "level": 2, "bypassesPlayerLimit": true, "mood": "好"},
            {"uuid": format!("{ID}2"), "name": "Steve", "level": 4, "extra": [1]},
        ]));
        assert!(offline(&folder, &config, &Act::Level { name: "Nobody".into(), level: 2, bypass: false }).is_err());
        assert!(offline(&folder, &config, &Act::Level { name: "Alex".into(), level: 5, bypass: false }).is_err());
    }

    /// 第 7 條。
    #[test]
    fn broken_files_are_described_and_only_fixed_on_request() {
        let (_dir, folder, config) = setup();
        let row = |id: &str, name: &str| format!(r#"{{"uuid":"{ID}{id}","name":"{name}"}}"#);
        // 同一個人有兩筆時，遊戲用後面的，所以重複的是前面那一筆。
        let text = format!(r#"[{},{},{{"name":"NoId"}},{},5,{{"uuid":"x","name":"Bad"}}]"#, row("1", "Alex"), row("2", "Steve"), row("1", "Alex"));
        put(&folder, &config, "whitelist.json", &text);
        put(&folder, &config, "ops.json", "");
        put(&folder, &config, "banned-players.json", "[{");
        put(&folder, &config, "banned-ips.json", "{}");
        let lists = read(&folder, &config);
        assert_eq!(names(&lists.allowed), ["Steve", "Alex"]);
        let found: Vec<(&str, Option<usize>)> = lists.broken.iter().map(|broken| (broken.file.as_str(), broken.index)).collect();
        assert_eq!(found, [("whitelist.json", Some(0)), ("whitelist.json", Some(2)), ("whitelist.json", Some(4)), ("whitelist.json", Some(5)), ("ops.json", None), ("banned-players.json", None), ("banned-ips.json", None)]);
        assert_eq!(fs::read_to_string(folder.files(&config).join("whitelist.json")).unwrap(), text, "看的時候不改");
        assert!(offline(&folder, &config, &Act::Pardon { name: "Alex".into() }).is_err(), "讀不懂時不能改寫");
        assert_eq!(fs::read_to_string(folder.files(&config).join("banned-players.json")).unwrap(), "[{");

        let copy = repair(&folder, &config, "whitelist.json", Some(&[0, 2, 4, 5])).unwrap();
        assert_eq!(fs::read_to_string(copy).unwrap(), text);
        let copy = repair(&folder, &config, "banned-players.json", None).unwrap();
        assert_eq!(fs::read_to_string(copy).unwrap(), "[{");
        repair(&folder, &config, "ops.json", None).unwrap();
        repair(&folder, &config, "banned-ips.json", None).unwrap();
        let lists = read(&folder, &config);
        assert!(lists.broken.is_empty());
        assert_eq!(names(&lists.allowed), ["Steve", "Alex"]);
        assert!(repair(&folder, &config, "../server.json", None).is_err());
    }

    /// 遊戲用的是後面的那一筆：畫面要和它相同，移除重複的之後也不能悄悄換成另一筆。
    #[test]
    fn the_last_of_two_entries_counts() {
        let (_dir, folder, config) = setup();
        let row = |more: &str| format!(r#"{{"uuid":"{ID}a","name":"Alex",{more}}}"#);
        put(&folder, &config, "ops.json", &format!("[{},{}]", row(r#""level":4"#), row(r#""level":1"#)));
        put(&folder, &config, "banned-players.json", &format!("[{},{}]", row(r#""expires":"2020-01-01 00:00:00 +0800""#), row(r#""expires":"forever""#).replace("0a", "0A")));
        put(&folder, &config, "banned-ips.json", r#"[{"ip":"1.2.3.4","reason":"舊的"},{"ip":"1.2.3.4","reason":"新的"}]"#);
        for _ in 0..2 {
            let lists = read(&folder, &config);
            assert_eq!((lists.ops.len(), lists.ops[0].level, lists.banned[0].until), (1, Some(1), None));
            assert_eq!(lists.banned_ips[0].reason.as_deref(), Some("新的"));
            for file in lists.broken {
                assert_eq!(file.index, Some(0));
                repair(&folder, &config, &file.file, Some(&[0])).unwrap();
            }
        }
        assert!(read(&folder, &config).broken.is_empty());
    }

    /// 畫面還是舊的，使用者已經用記事本改好了：好的那幾筆不能被當成壞的刪掉。
    #[test]
    fn files_fixed_by_hand_are_left_alone() {
        let (_dir, folder, config) = setup();
        let row = |id: &str, name: &str| format!(r#"{{"uuid":"{ID}{id}","name":"{name}"}}"#);
        let good = format!("[{},{}]", row("1", "Alex"), row("2", "Steve"));
        for remove in [Some(&[0][..]), None] {
            put(&folder, &config, "banned-players.json", &good);
            assert!(repair(&folder, &config, "banned-players.json", remove).is_err());
            assert_eq!(fs::read_to_string(folder.files(&config).join("banned-players.json")).unwrap(), good);
        }
        assert_eq!(fs::read_dir(folder.files(&config)).unwrap().count(), 1, "沒有動它，也不留副本");
    }

    /// 停止時：移除直接改檔案；新增等啟動，封鎖排在最前面；相反的互相抵銷。
    #[test]
    fn changes_wait_for_the_next_start() {
        let (_dir, folder, config) = setup();
        put(&folder, &config, "whitelist.json", &format!(r#"[{{"uuid":"{ID}1","name":"Alex"}},{{"uuid":"{ID}2","name":"Steve"}}]"#));
        assert!(offline(&folder, &config, &Act::Disallow { name: "ALEX".into() }).unwrap());
        assert_eq!(names(&read(&folder, &config).allowed), ["Steve"]);
        let name = |name: &str| name.to_owned();
        for act in [Act::Allow { name: name("New") }, Act::Op { name: name("New") }, Act::Allow { name: name("Gone") }, Act::Disallow { name: name("Gone") }, Act::Allow { name: name("New") }] {
            offline(&folder, &config, &act).unwrap();
        }
        offline(&folder, &config, &Act::Ban { name: name("Rude"), reason: name("吵"), until: Some(5) }).unwrap();
        assert!(offline(&folder, &config, &Act::Kick { name: name("New"), reason: String::new() }).is_err());
        let first = before_start(&folder, &config);
        assert_eq!(first, [Act::Ban { name: name("Rude"), reason: name("吵"), until: Some(5) }, Act::Allow { name: name("New") }, Act::Op { name: name("New") }]);
        assert_eq!(pending(&folder), first, "送出成功之前都留著");
    }

    /// 離線模式的伺服器裡，只差大小寫的是別人。
    #[test]
    fn only_the_chosen_person_is_changed() {
        let (_dir, folder, config) = setup();
        let rows = format!(r#"[{{"uuid":"{ID}1","name":"Steve","level":4}},{{"uuid":"{ID}2","name":"steve","level":4}}]"#);
        let name = || "steve".to_owned();
        for (file, act) in [("whitelist.json", Act::Disallow { name: name() }), ("ops.json", Act::Deop { name: name() }), ("banned-players.json", Act::Pardon { name: name() })] {
            put(&folder, &config, file, &rows);
            assert!(offline(&folder, &config, &act).unwrap());
            let left: Value = serde_json::from_slice(&fs::read(folder.files(&config).join(file)).unwrap()).unwrap();
            assert_eq!(left, serde_json::json!([{"uuid": format!("{ID}1"), "name": "Steve", "level": 4}]), "{file}");
        }
        put(&folder, &config, "ops.json", &rows);
        offline(&folder, &config, &Act::Level { name: name(), level: 1, bypass: false }).unwrap();
        assert_eq!(read(&folder, &config).ops.iter().map(|entry| entry.level).collect::<Vec<_>>(), [Some(4), Some(1)]);
        // 還沒送出的也一樣。
        for name in ["Alex", "alex"] {
            offline(&folder, &config, &Act::Allow { name: name.into() }).unwrap();
        }
        offline(&folder, &config, &Act::Disallow { name: "alex".into() }).unwrap();
        assert_eq!(pending(&folder), [Act::Allow { name: "Alex".into() }]);
    }

    /// 清單裡有的，停止時都要移除得掉：手機版的玩家、IPv6，以及別的工具寫的奇怪名稱。
    #[test]
    fn everything_in_the_lists_can_be_removed() {
        let (_dir, folder, config) = setup();
        for name in [".Steve", "名字 有 空白", "@a"] {
            put(&folder, &config, "ops.json", &format!(r#"[{{"uuid":"{ID}1","name":"{name}"}}]"#));
            assert!(offline(&folder, &config, &Act::Deop { name: name.into() }).unwrap());
            assert!(read(&folder, &config).ops.is_empty(), "{name}");
        }
        let ip = "fe80:0:0:0:1c2d:3e4f:5a6b:7c8d";
        let act = Act::PardonIp { ip: ip.into() };
        put(&folder, &config, "banned-ips.json", &format!(r#"[{{"ip":"{ip}"}},{{"ip":"1.2.3.4"}}]"#));
        assert!(act.check().unwrap_err().contains("停止伺服器"), "執行中的指令打不了冒號");
        assert!(offline(&folder, &config, &act).unwrap());
        assert_eq!(names(&read(&folder, &config).banned_ips), ["1.2.3.4"]);
        // 停止時用名稱封鎖 IP 永遠做不到，不能說記下來了。
        let by = |target: &str| offline(&folder, &config, &Act::BanIp { target: target.into(), reason: String::new() });
        assert!(by("Alex").unwrap_err().to_string().contains("在線上"));
        assert!(!by("10.0.0.5").unwrap());
    }

    /// 兩個視窗，或很快地按兩列：兩個都要真的做到。
    #[test]
    fn changes_made_at_the_same_time_are_both_done() {
        let (_dir, folder, config) = setup();
        for _ in 0..15 {
            put(&folder, &config, "ops.json", &format!(r#"[{{"uuid":"{ID}1","name":"Alex"}},{{"uuid":"{ID}2","name":"Steve"}},{{"uuid":"{ID}3","name":"Zed"}}]"#));
            std::thread::scope(|scope| {
                for name in ["Alex", "Zed"] {
                    let act = Act::Deop { name: name.into() };
                    let (folder, config) = (&folder, &config);
                    scope.spawn(move || offline(folder, config, &act).unwrap());
                }
            });
            assert_eq!(names(&read(&folder, &config).ops), ["Steve"]);
        }
    }

    /// 用自己的 start.bat 開著時，改檔案沒有用，不能說做好了。
    #[test]
    fn a_server_opened_elsewhere_is_left_alone() {
        let (_dir, folder, config) = setup();
        let text = format!(r#"[{{"uuid":"{ID}1","name":"Alex"}},5]"#);
        put(&folder, &config, "ops.json", &text);
        fs::create_dir_all(folder.files(&config).join("world")).unwrap();
        let lock = fs::File::create(folder.files(&config).join("world/session.lock")).unwrap();
        lock.lock().unwrap();
        for act in [Act::Deop { name: "Alex".into() }, Act::Op { name: "Steve".into() }, Act::Gate { on: true }] {
            assert!(offline(&folder, &config, &act).unwrap_err().to_string().contains("外面執行"), "{act:?}");
        }
        assert!(repair(&folder, &config, "ops.json", Some(&[1])).is_err());
        assert_eq!(fs::read_to_string(folder.files(&config).join("ops.json")).unwrap(), text);
        assert!(pending(&folder).is_empty());
        lock.unlock().unwrap();
        assert!(offline(&folder, &config, &Act::Deop { name: "Alex".into() }).unwrap());
    }

    /// 第 5 條的一部分：停止之後，期限寫進遊戲看得懂的欄位。
    #[test]
    fn time_limits_are_written_for_the_game() {
        let (_dir, folder, config) = setup();
        put(&folder, &config, "banned-players.json", &format!(r#"[{{"uuid":"{ID}1","name":"Alex","expires":"forever","reason":"x"}},{{"uuid":"{ID}2","name":"Steve","expires":"forever"}},{{"uuid":"{ID}3","name":"Zed","expires":"forever"}}]"#));
        let later = now() + 3_600;
        set_timers(&folder, &[("alex".to_owned(), later), ("steve".to_owned(), now() - 5)].into()).unwrap();
        write_expiry(&folder, &config).unwrap();
        let lists = read(&folder, &config);
        assert_eq!(names(&lists.banned), ["Alex", "Zed"]);
        assert_eq!((lists.banned[0].until, lists.banned[1].until), (Some(later), None));
        assert_eq!(timers(&folder).len(), 1);
        assert_eq!(seconds(&stamp(later)), Some(later));
        assert_eq!(seconds("2026-12-25 20:00:00 +0800"), seconds("2026-12-25 12:00:00 +0000"));
        assert_eq!((seconds("forever"), seconds(""), seconds("a b c")), (None, None, None));
    }

    /// 大小寫不同（離線模式）和名稱換過主人的都是別人，永久封鎖不能跟著到期。
    #[test]
    fn a_time_limit_belongs_to_one_ban() {
        let (_dir, folder, config) = setup();
        let row = |id: u8, name: &str, created: &str| format!(r#"{{"uuid":"{ID}{id}","name":"{name}","created":"2026-12-27 0{created}:00:00 +0800","expires":"forever"}}"#);
        let write = |rows: &[String]| put(&folder, &config, "banned-players.json", &format!("[{}]", rows.join(",")));
        let end = |who: &str, until: u64| {
            set_timers(&folder, &[(who.to_owned(), until)].into()).unwrap();
            write_expiry(&folder, &config).unwrap();
            let lists = read(&folder, &config);
            lists.banned.iter().map(|entry| (entry.name.clone(), entry.until)).collect::<Vec<_>>()
        };
        let (over, later) = (now() - 5, now() + 3_600);
        let name = |name: &str| (name.to_owned(), None);
        // 以前的版本只記小寫的名稱：最晚封鎖的那一筆才是限時的。
        for rows in [[row(1, "Steve", "1"), row(2, "steve", "2")], [row(2, "steve", "2"), row(1, "Steve", "1")]] {
            write(&rows);
            assert_eq!(end("steve", over), [name("Steve")]);
        }
        write(&[row(1, "Steve", "1"), row(2, "Steve", "2")]);
        assert_eq!(end("steve", later), [name("Steve"), ("Steve".into(), Some(later))]);
        // 之後都認得是哪一筆：在別的地方解除、又重新封鎖的不算。
        let saved = timers(&folder);
        write(&[row(1, "Steve", "1"), row(2, "Steve", "3")]);
        assert_eq!(read(&folder, &config).banned.iter().filter(|entry| entry.until.is_some()).count(), 0);
        // 電腦換了時區，遊戲寫的字不同，還是同一筆。
        write(&[row(1, "Steve", "1"), row(2, "Steve", "2").replace("2026-12-27 02:00:00 +0800", "2026-12-26 19:00:00 +0100")]);
        assert_eq!(read(&folder, &config).banned[1].until, Some(later));
        assert_eq!(timers(&folder), saved);
    }

    /// 第 9 條。
    #[test]
    fn addresses_are_hidden() {
        for (text, expected) in [
            ("Alex[/192.168.0.3:50000] logged in at (1.5, 64.0, -3.25)", "Alex[/…] logged in at (1.5, 64.0, -3.25)"),
            ("Banned IP 10.0.0.1: 吵", "Banned IP … 吵"),
            ("Alex[/[0:0:0:0:0:0:0:1]:50000] x", "Alex[/[…]:50000] x"),
            ("[12:34:56] 1.21.11 ::1 abc dead:beef", "[12:34:56] 1.21.11 … abc dead:beef"),
            ("沒有位址", "沒有位址"),
        ] {
            assert_eq!(hide_addresses(text), expected);
        }
    }

    #[test]
    fn differences_do_not_name_addresses() {
        let list = |names: &[&str]| names.iter().map(|name| Entry { name: (*name).into(), ..Entry::default() }).collect::<Vec<_>>();
        let before = Lists { ops: list(&["Alex"]), ..Lists::default() };
        let after = Lists { ops: list(&["Steve"]), banned_ips: list(&["1.2.3.4"]), ..Lists::default() };
        assert_eq!(changes(&before, &after), [(Kind::Op, "Steve".into()), (Kind::Deop, "Alex".into()), (Kind::BanIp, String::new())]);
    }

    /// 改過線上模式的伺服器，同一個名稱可能有兩個 UUID，各有各的封鎖時間。
    #[test]
    fn two_bans_with_the_same_name_are_not_a_new_ban() {
        let ban = |created: &str| Entry { name: "Alex".into(), created: Some(created.into()), ..Entry::default() };
        let before = Lists { banned: vec![ban("1"), ban("2")], ..Lists::default() };
        assert_eq!(changes(&before, &before.clone()), []);
        let after = Lists { banned: vec![ban("1"), ban("3")], ..Lists::default() };
        assert_eq!(changes(&before, &after), [(Kind::Pardon, "Alex".into()), (Kind::Ban, "Alex".into())]);
    }

    /// 視窗記下 OP 的等級或難度時，保管程序可能正在劃掉送好的：兩邊的都要留著。
    #[test]
    fn waiting_changes_made_at_the_same_time_are_all_kept() {
        let (_dir, folder, _) = setup();
        std::thread::scope(|scope| {
            scope.spawn(|| (0..40).for_each(|number| set_pending(&folder, vec![Act::Op { name: format!("p{number}") }]).unwrap()));
            scope.spawn(|| (0..40).for_each(|number| {
                set_pending_packs(&folder, vec![crate::packs::Act::Enable { name: number.to_string() }]).unwrap();
                assert_eq!(pending_packs(&folder), [crate::packs::Act::Enable { name: number.to_string() }]);
            }));
            for number in 0..40 {
                let wanted = Some(("world".to_owned(), number.to_string()));
                set_pending_difficulty(&folder, wanted.clone()).unwrap();
                assert_eq!(pending_difficulty(&folder), wanted);
            }
        });
        assert_eq!(pending(&folder), [Act::Op { name: "p39".into() }]);
        // 各自加上、劃掉自己的那一件。
        std::thread::scope(|scope| {
            for thread in 0..4 {
                let folder = &folder;
                scope.spawn(move || (0..15).for_each(|number| {
                    let act = Act::Op { name: format!("q{thread}_{number}") };
                    change_pending(folder, |all| all.acts.push(act.clone())).unwrap();
                    if number > 0 {
                        change_pending(folder, |all| all.acts.retain(|other| *other != act)).unwrap();
                    }
                }));
            }
        });
        assert_eq!(pending(&folder).len(), 5);
    }
}
