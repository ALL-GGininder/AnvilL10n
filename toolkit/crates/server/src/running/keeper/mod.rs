//! 保管程序：`anvilkit.exe server run <編號>`（計畫 4.1、4.2）。
//!
//! 一個伺服器一個，沒有視窗。它啟動 Java、收主控台的內容、送指令；視窗關掉後照樣執行。
//! **不自動強制結束 Java**：關閉太久時只說明，由使用者確認。
//!
//! 這個檔案是啟動、排隊的指令、重開與結束；其他依主題分檔，都是同一個 [`Keeper`] 的一部分。

mod content;
mod hearing;
mod people;
mod saving;
mod windows;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, TrySendError, channel, sync_channel};
use std::thread::{self, sleep};
use std::time::{Duration, Instant, SystemTime};

use anvilkit_component::{CREATE_NO_WINDOW, Home};
use serde::{Deserialize, Serialize};

use self::hearing::phrases;
use self::saving::due;
use self::windows::hear;
use crate::backup::{self, Saved};
use crate::console::{Core, Level, by_player, parse, plain};
use crate::deaths::{self, Death, Place, Sentences};
use crate::fetch::Cancel;
use crate::folder::{Config, Every, Folder, Place as Where, Servers, read_json, write_file, write_json};
use crate::journal::{self, now};
use crate::message::{Ask, PROTOCOL, Shown, State, Status, Tell, encode};
use crate::phrases::Phrases;
use crate::pipe::{self, Listener, Stream, read_line};
use crate::players::{self, Act, Kind, Lists};
use crate::power::{self, Power};
use crate::process::{Identity, detach, leave_first};
use crate::properties::Properties;
use crate::tray::{Choice, Tray};
use crate::trouble::{self, Trouble};
use crate::{cores, deliver, jar, java, lang, packs, schedule, settings, upgrade, worlds};

/// 主控台留多少；更早的看伺服器自己的 `logs/`。
const LINES: usize = 2_000;
const BYTES: usize = 4 << 20;
/// 一行最長多少位元組，超過的部分不顯示。
const WIDTH: usize = 8 << 10;
/// 一行最多讀多少位元組。線上的人很多時，名單的那一行比 [`WIDTH`] 長；這裡放得下 500 人。
const READ: usize = 32 << 10;
/// 啟用或停用資料包會重新載入全部的資料，所以久一點。
const RELOAD: Duration = Duration::from_secs(120);
/// 等指令的回覆多久；`save-all flush` 要把整個世界寫進磁碟，所以久一點。
const REPLY: Duration = Duration::from_secs(10);
const FLUSH: Duration = Duration::from_secs(180);
/// 不是這裡要求的關閉：等多久之後用 `list` 問一次，還會回答就是假的。真的在關閉時不會再處理指令。
const DOUBT: Duration = Duration::from_secs(3);
/// 逾時的指令最多記幾個，等它們晚到的回覆。
const LATE: usize = 32;
/// `save-on` 一直沒有回覆時，先連續試幾次，之後隔久一點。
const EAGER: usize = 6;
const PAUSE: Duration = Duration::from_secs(60);
/// 死亡的座標最多查幾次，隔多久再查。
const TRIES: u32 = 3;
const AGAIN: Duration = Duration::from_secs(5);
/// 多久看一次要不要自動備份，並更新備份的進度。
const LOOK: Duration = Duration::from_secs(1);
/// 當掉或啟動失敗時留下最後幾行。
const LAST: usize = 50;
/// 關閉多久之後才能強制結束。
const PATIENCE: Duration = Duration::from_secs(60);
/// 關閉花了這麼久以上的，關機時可能存不完：Windows 最多等 5 秒。
const SLOW: Duration = Duration::from_secs(3);
/// 關閉很慢的伺服器，有人在玩時多久存檔一次。伺服器自己是 5 分鐘。
const OFTEN: Duration = Duration::from_secs(60);
/// 主控台的內容一則最多幾行、多少位元組；要比管道的上限（1 MB）小很多。
const PAGE: usize = 64;
const PAGE_BYTES: usize = 256 << 10;
/// 一個視窗最多欠幾則；它不收的話就斷線，讓它重新連上來接。
const QUEUE: usize = 1_024;

/// 測試與開發用：比較短的等待時間（毫秒）。發佈版沒有。
#[cfg(debug_assertions)]
pub const PATIENCE_ENV: &str = "ANVILKIT_SERVER_PATIENCE";
/// 測試與開發用：三次重開各等多久、穩定多久重新計算（毫秒，用逗號分開）。
#[cfg(debug_assertions)]
pub const RESTART_ENV: &str = "ANVILKIT_SERVER_RESTART";

/// 測試與開發用：關閉很慢的伺服器多久存檔一次（毫秒）。
#[cfg(debug_assertions)]
pub const OFTEN_ENV: &str = "ANVILKIT_SERVER_OFTEN";

/// `stop.json`：上次關閉花了幾毫秒。Windows 要關機時先當成很慢，存完了才寫真正的時間。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Took {
    pub ms: u64,
}

/// `run.json`：正在執行的是哪一個 Java。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Running {
    pub java: Identity,
    /// 看過它失去控制。之後結束時，不知道是照常關閉還是被結束的。
    #[serde(default)]
    pub lost: bool,
}

/// `events.jsonl` 的一筆。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Happened {
    pub time: u64,
    pub what: What,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    /// 啟動失敗的原因。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trouble: Option<Trouble>,
    /// 模組不相容時，Fabric 說的是哪幾個。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mods: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    /// 沒有啟動，原因在 `detail`。
    Refused,
    Started,
    Ready,
    Stopped,
    /// 還沒存完檔就結束了，例如 Windows 關機或停電。
    CutShort,
    /// 失去控制之後自己結束了，不知道有沒有存完檔，例如玩家輸入了 `/stop`。
    LostEnded,
    /// 還沒啟動完成就結束了。
    Failed,
    Crashed,
    Killed,
    /// 備份好了；`detail` 是檔名。
    BackedUp,
    BackupFailed,
    /// 上次還原到一半就中斷了，已經放回原來的世界。
    RestoreUndone,
    /// 讀不懂備份的紀錄，已經重新開始記。
    RecordsReset,
    /// 備份好了，但是沒有放上雲端。
    CloudFailed,
    /// 停止時記下來的玩家管理，啟動後沒有做到。
    ActFailed,
    /// 不再自動重開，原因在 `detail`。
    GaveUp,
    #[serde(other)]
    Unknown,
}

pub fn note(folder: &Folder, what: What, detail: &str) {
    write(folder, what, detail, None, vec![]);
}

fn write(folder: &Folder, what: What, detail: &str, trouble: Option<Trouble>, mods: Vec<String>) {
    // 寫不進去時（例如磁碟滿了）伺服器照樣要能執行。
    let _ = journal::append(&folder.events(), &Happened { time: now(), what, detail: detail.into(), trouble, mods });
}

/// 使用者有沒有同意 EULA。只看，不寫。
pub fn eula(files: &std::path::Path) -> bool {
    let text = fs::read_to_string(files.join("eula.txt")).unwrap_or_default();
    text.lines().filter_map(|line| line.split_once('=')).any(|(key, value)| {
        key.trim() == "eula" && value.trim().eq_ignore_ascii_case("true")
    })
}

/// 執行到伺服器停止為止。錯誤是給人看的原因，也會寫進事件。`tray` 是要不要放工作列的圖示。
pub fn run(home: &Home, id: &str, tray: bool) -> Result<(), String> {
    leave_first();
    let folder = Servers::new(home).folder(id).ok_or("沒有這個伺服器。")?;
    let config = folder.config().map_err(|e| e.to_string())?;
    let _lock = claim(&folder)?;
    // 視窗平常會先看過；直接啟動時也要記下來，因為等一下就會蓋掉。
    left_over(&folder);
    let result = Keeper::start(home, folder.clone(), config, tray).and_then(Keeper::work);
    if let Err(reason) = &result {
        note(&folder, What::Refused, reason);
    }
    result
}

/// 沒有保管程序時，上次的 Java 還在的話是哪一個。要先獨占這個伺服器的資料夾。
pub(crate) fn left_over(folder: &Folder) -> Option<Identity> {
    // 讀不懂的 `run.json` 認不出是哪個程序，不能亂結束別的程式。
    let running = match read_json::<Running>(&folder.run_file()) {
        Ok(None) => return None,
        Ok(Some(running)) if running.java.alive() => {
            if !running.lost {
                let _ = write_json(&folder.run_file(), &Running { lost: true, ..running });
            }
            return Some(running.java);
        }
        left => left.ok().flatten(),
    };
    // 正常結束時保管程序會拿掉它，還在就是兩個都不見了。刪不掉時不記，否則每看一次就多一筆。
    if fs::remove_file(folder.run_file()).is_ok()
        && let Some(running) = running
        && !end_is_noted(folder)
    {
        note(folder, if running.lost { What::LostEnded } else { What::CutShort }, "");
    }
    None
}

/// 最近一次執行已經記下怎麼結束的，只是 `run.json` 沒有刪掉。
fn end_is_noted(folder: &Folder) -> bool {
    use What::{Crashed, CutShort, Failed, Killed, LostEnded, Ready, Started, Stopped};
    let events: Vec<Happened> = journal::read(&folder.events());
    let last = events.iter().rev().map(|event| event.what).find(|what| {
        matches!(what, Started | Ready | Stopped | CutShort | LostEnded | Failed | Crashed | Killed)
    });
    last.is_some_and(|what| !matches!(what, Started | Ready))
}

/// 強制結束失去控制的 Java。`false` 是沒有失去控制。
pub(crate) fn end_lost(folder: &Folder) -> io::Result<bool> {
    let Some(java) = left_over(folder) else { return Ok(false) };
    if java.end()? {
        note(folder, What::Killed, "");
        // 刪不掉也沒關係：已經記下怎麼結束的，下次看到時不會再記。
        let _ = fs::remove_file(folder.run_file());
    }
    Ok(true)
}

/// 視窗查看狀態時會碰到這個檔案一下，所以試幾次才算真的有另一個。
fn claim(folder: &Folder) -> Result<fs::File, String> {
    for _ in 0..10 {
        match folder.lock() {
            Ok(Some(lock)) => return Ok(lock),
            Ok(None) => sleep(Duration::from_millis(30)),
            Err(e) => return Err(format!("不能使用這個伺服器的資料夾（{e}）。")),
        }
    }
    Err("這個伺服器已經在執行。".into())
}

enum Event {
    Output(Vec<u8>),
    /// 標準輸出和錯誤輸出各送一次。數字是第幾次啟動 Java：重開之後，舊的不算。
    Silent(u32),
    Ended(u32, Option<i32>),
    Joined(u64, Stream),
    Said(u64, String),
    Left(u64),
    /// 工作列的圖示。
    Chosen(Choice),
    /// 備份壓縮好了，或沒有做成。
    Packed(io::Result<Saved>),
    /// 放上雲端、刪掉舊的都做完了。
    Settled(usize, Option<String>),
}

/// 送給伺服器、要等回覆的指令。一次只等一個，才知道回覆是哪一個的。
struct Order {
    command: String,
    /// 做到了和沒做到的句子（語言檔的鍵）。
    good: &'static [&'static str],
    bad: &'static [&'static str],
    limit: Duration,
    goal: Goal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Goal {
    SaveOff,
    SaveAll,
    SaveOn,
    /// 備份之外多存的一次，見 [`Keeper::save_often`]。
    Save,
    /// 看有哪些人在線上。
    List,
    /// 換這個世界的難度；三個維度各送一次。
    Difficulty { last: bool },
    /// 查這位玩家死在哪裡。
    Place(String),
    /// 看啟用了哪些資料包。
    Packs(Option<(u64, u64)>),
    Pack {
        act: packs::Act,
        /// 後面還要送的指令。
        rest: Vec<String>,
        asked: Option<(u64, u64)>,
        waited: bool,
        /// 前一步沒做到，這是在放回原來的樣子；完成後回答這個原因。
        undoing: Option<&'static str>,
    },
    Deliver {
        who: String,
        asked: (u64, u64),
    },
    Player {
        act: Act,
        /// 哪個視窗的第幾個要求。
        asked: Option<(u64, u64)>,
        /// 停止時記下來、啟動後才送的。
        waited: bool,
    },
}

impl Goal {
    /// 「做到了」的句子裡有名稱時，要是這一個指令說的那一位。
    fn fits(&self, key: &str, args: &[&str]) -> bool {
        let has = |arg: Option<&&str>, name: &str| arg.is_some_and(|arg| arg.contains(name));
        match self {
            Self::Player { act, .. } => act.answered(args),
            Self::Pack { act, .. } => has(args.first(), act.name()),
            Self::Place(name) => has(args.first(), name),
            Self::Deliver { who, .. } if key == "commands.give.success.single" => has(args.last(), who),
            _ => true,
        }
    }
}

/// 指令的結果。
#[derive(Clone, Copy)]
enum Reply {
    Good,
    /// 哪一種沒做到（語言檔的鍵）。
    Bad(&'static str),
    /// 等太久沒有收到確認。
    Silence,
}

const INTERRUPTED: &str = "伺服器在備份途中停止了";

/// 不管哪一種指令都可能出現的錯誤。寫錯的指令看最後一行，見 [`hearing::pointed`]。
const TROUBLES: [&str; 3] =
    ["argument.player.unknown", "argument.entity.notfound.player", "argument.entity.notfound.entity"];

/// 死亡訊息已經看到，還不知道在哪裡。
struct Dying {
    death: Death,
    /// 查過幾次，下一次什麼時候。
    tries: u32,
    next: Instant,
}

/// 正在進行的備份。
struct Saving {
    manual: bool,
    cancel: Cancel,
    /// 百分之幾。
    percent: Arc<AtomicU8>,
    /// 正在另一個執行緒壓縮。
    packing: bool,
    /// 補做切換走的世界，不影響使用中世界的排程。
    other: bool,
    /// 做完了沒有，以及原因；`None` 是還在做。
    result: Option<Result<String, String>>,
    /// 伺服器關閉或當掉才取消的，不是使用者取消的。
    interrupted: bool,
}

impl Saving {
    fn new(manual: bool) -> Self {
        Self {
            manual,
            cancel: Cancel::default(),
            percent: Arc::default(),
            packing: false,
            other: false,
            result: None,
            interrupted: false,
        }
    }
}

struct Window {
    stream: Stream,
    out: SyncSender<String>,
    /// 打過招呼之前什麼都不送。
    greeted: bool,
    /// 協定不同：只能看狀態和停止。
    limited: bool,
    /// 不再送東西給它。它離開之前送出的要求還是要做完。
    deaf: bool,
}

struct Keeper {
    home: Home,
    folder: Folder,
    config: Config,
    core: Core,
    tell: SyncSender<Event>,
    orders: VecDeque<Order>,
    waiting: Option<(Order, Instant)>,
    /// 等太久、已經回答「沒有收到確認」的，早送出的在前。它們的回覆可能晚一點才到。
    late: VecDeque<(Order, Instant)>,
    saving: Option<Saving>,
    /// 正在放上雲端，以及做完之後還要再做一次：途中又多了新的備份。
    sending: Option<Cancel>,
    send_again: bool,
    not_in_cloud: usize,
    autosave_off: bool,
    /// 使用者或別的工具自己停下了自動存檔。
    held: bool,
    /// 上次關閉很慢，要更常存檔；上次存檔的時間，以及之後有沒有人玩過。
    slow: bool,
    saved_at: Instant,
    played: bool,
    /// 上次看要不要自動備份，以及上次重送 `save-on` 是什麼時候。
    looked: Instant,
    /// 這次執行已經記過有玩家進來。
    dirty: bool,
    /// 有人進來過，但是紀錄寫不進去，等一下再寫。
    unwritten: bool,
    /// 上次自動備份失敗的時間。紀錄寫不進去時也要等下一次排定的時間。
    failed_at: u64,
    /// 名單在備份之前核對過了。
    counted: bool,
    /// 有人進來或離開，但是看不出是誰，要用 `list` 核對。
    recount: bool,
    /// 備份收好之後才送 `stop`。
    stop_after: bool,
    /// 真的送出 `stop` 了。主控台說要關閉的可能是假的，不能當成送過。
    asked: bool,
    /// 玩家的清單，和四個檔案最後改過的時間；`None` 是要重讀。
    lists: Lists,
    touched: Option<[Option<SystemTime>; 4]>,
    /// 哪幾個檔案讀懂過。
    known: [bool; 4],
    revision: u64,
    /// 剛剛由這裡做的，看到檔案改變時才知道不是在遊戲裡做的。
    mine: Vec<(Kind, String, Instant)>,
    timers: BTreeMap<String, u64>,
    /// 到期了卻解除不了、已經記過一次的。
    unlifted: BTreeSet<String>,
    /// `server.properties` 最後的內容和改過的時間：遊戲改白名單的開關時會蓋掉執行中存的設定。
    kept: BTreeMap<String, String>,
    kept_at: Option<SystemTime>,
    waiting_acts: Vec<Act>,
    sentences: Sentences,
    /// 等著查座標的死亡，最早的在前。
    dying: VecDeque<Dying>,
    death_count: u64,
    phrases: Phrases,
    /// 這個保管程序的編號；重開 Java 之後主控台接著編號，所以不變。
    run: u64,
    /// `None` 是還沒啟動，或已經結束了。
    java: Option<Identity>,
    input: Sender<String>,
    /// 第幾次啟動 Java，從 1 開始。
    round: u32,
    /// 正在補做錯過的備份，做完才啟動 Java。
    catching_up: bool,
    /// 還沒補做的世界。
    missed: VecDeque<String>,
    /// Java 不會再啟動了，等備份和雲端收好就離開。
    over: bool,
    /// Windows 要登出或關機。
    hurry: bool,
    /// 什麼時候取消了放上雲端。
    cancelled: Option<Instant>,
    /// 沒有啟動的原因。
    refused: Option<String>,
    /// 什麼時候重開；`None` 是沒有要重開。
    again: Option<Instant>,
    /// 連續重開過幾次，以及這一次什麼時候啟動完成。
    tries: usize,
    ready: Option<Instant>,
    power: Power,
    events: Receiver<Event>,
    windows: BTreeMap<u64, Window>,
    lines: VecDeque<Shown>,
    bytes: usize,
    /// 最後一行的編號，以及已經送給視窗的編號。
    number: u64,
    sent: u64,
    state: State,
    since: u64,
    /// 從什麼時候開始關閉。
    closing: Option<Instant>,
    stuck: bool,
    killed: bool,
    players: Vec<String>,
    patience: Duration,
    name: String,
    tray: Option<Tray>,
    /// 為什麼停止；空的是使用者要求的。
    reason: &'static str,
}

fn often() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(short) = std::env::var(OFTEN_ENV).ok().and_then(|text| text.parse().ok()) {
        return Duration::from_millis(short);
    }
    OFTEN
}

fn patience() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(short) = std::env::var(PATIENCE_ENV).ok().and_then(|text| text.parse().ok()) {
        return Duration::from_millis(short);
    }
    PATIENCE
}

/// 能不能啟動，以及用哪一個 Java。
pub(crate) fn needs(home: &Home, folder: &Folder, config: &Config) -> Result<PathBuf, String> {
    if !eula(&folder.files(config)) {
        return Err("還沒有同意 Minecraft 的 EULA。".into());
    }
    let about = jar::about(&folder.game_jar(config)).map_err(|e| format!("不能使用伺服器的 jar（{e}）。"))?;
    java::ready(home, &about.java, config.java.as_deref())
}

/// 啟動 Java，並開始收它的輸出。第一次啟動和重開都走這裡，所以沒有同意 EULA 就不可能執行 Java。
fn launch(
    home: &Home, folder: &Folder, config: &Config, round: u32, tell: &SyncSender<Event>,
) -> Result<(Identity, Sender<String>), String> {
    let files = folder.files(config);
    let java = needs(home, folder, config)?;
    let mut child = Command::new(&java)
        .arg(format!("-Xmx{}M", config.memory_mb))
        // Windows 預設用系統的編碼，中文會變成亂碼。
        .args(["-Dfile.encoding=UTF-8", "-Dstdin.encoding=UTF-8", "-Dstdout.encoding=UTF-8"])
        .arg("-Dstderr.encoding=UTF-8")
        .args(cores::arguments(folder, config).map_err(|e| format!("不能啟動：{e}。請到「設定」重新安裝。"))?)
        .current_dir(&files)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("不能執行 Java（{e}）：{}", java.display()))?;
    let identity = match Identity::of(&child) {
        Ok(identity) => identity,
        Err(e) => {
            let _ = child.kill();
            return Err(format!("不能確認 Java 有沒有啟動（{e}）。"));
        }
    };
    let _ = write_json(&folder.run_file(), &Running { java: identity, lost: false });
    let _ = settings::remember(folder, config);
    note(folder, What::Started, &config.version);
    for output in [child.stdout.take().map(boxed), child.stderr.take().map(boxed)].into_iter().flatten() {
        let tell = tell.clone();
        thread::spawn(move || listen(output, round, &tell));
    }
    let input = feed(child.stdin.take());
    let ended = tell.clone();
    thread::spawn(move || ended.send(Event::Ended(round, child.wait().ok().and_then(|status| status.code()))));
    Ok((identity, input))
}

/// 當掉後各等多久再重開，以及穩定執行多久之後重新計算。
fn restarts() -> ([Duration; 3], Duration) {
    #[cfg(debug_assertions)]
    if let Ok(text) = std::env::var(RESTART_ENV) {
        let all: Vec<Duration> = text.split(',').filter_map(|part| part.parse().ok().map(Duration::from_millis)).collect();
        if let [one, two, three, stable] = all[..] {
            return ([one, two, three], stable);
        }
    }
    ([10, 60, 300].map(Duration::from_secs), Duration::from_secs(3_600))
}

impl Keeper {
    fn start(home: &Home, folder: Folder, config: Config, tray: bool) -> Result<Self, String> {
        // 先看一次，才不會為了啟動不了的伺服器做備份。真正啟動時 `launch` 會再看。
        needs(home, &folder, &config)?;
        let mut listener = Listener::bind(&pipe::name(&folder.id))
            .map_err(|e| format!("不能建立和視窗溝通的管道（{e}）。"))?;
        // 還原或換版本做到一半的先整理好，才會讀到對的語言檔。
        worlds::sweep(&folder, &config).map_err(|e| format!("{e}。"))?;
        let phrases = phrases(&folder, &folder.game_jar(&config));

        // 有上限：伺服器輸出太快時讓它等一下，不會一直占用記憶體。
        let (tell, events) = sync_channel(4_096);
        let own = tell.clone();
        // 圖示放不上去時，伺服器照樣要能執行。
        let chosen = tell.clone();
        let tray = tray.then(|| {
            let tip = tip(&config.name, State::Starting);
            Tray::show(&folder.id, &config.name, &tip, move |choice| _ = chosen.send(Event::Chosen(choice))).ok()
        });
        thread::spawn(move || {
            for number in 0.. {
                let Ok(stream) = listener.accept() else { break };
                if tell.send(Event::Joined(number, stream.clone())).is_err() {
                    break;
                }
                let tell = tell.clone();
                thread::spawn(move || hear(number, &stream, &tell));
            }
        });

        let mut keeper = Self {
            home: home.clone(),
            folder,
            core: config.core,
            tell: own,
            orders: VecDeque::new(),
            waiting: None,
            late: VecDeque::new(),
            saving: None,
            sending: None,
            send_again: false,
            not_in_cloud: 0,
            autosave_off: false,
            held: false,
            slow: false,
            saved_at: Instant::now(),
            played: false,
            looked: Instant::now(),
            dirty: false,
            unwritten: false,
            failed_at: 0,
            counted: false,
            recount: false,
            stop_after: false,
            asked: false,
            lists: Lists::default(),
            touched: None,
            known: [false; 4],
            revision: 0,
            mine: vec![],
            timers: BTreeMap::new(),
            unlifted: BTreeSet::new(),
            kept: BTreeMap::new(),
            kept_at: None,
            waiting_acts: vec![],
            sentences: Sentences::new(&phrases),
            dying: VecDeque::new(),
            death_count: 0,
            phrases,
            run: Identity::own().map_err(|e| format!("不能使用背景程序（{e}）。"))?.started,
            java: None,
            // 還沒有 Java，送進去的會說不收。
            input: channel().0,
            round: 0,
            catching_up: false,
            missed: VecDeque::new(),
            over: false,
            hurry: false,
            cancelled: None,
            refused: None,
            again: None,
            tries: 0,
            ready: None,
            power: Power::default(),
            events,
            windows: BTreeMap::new(),
            lines: VecDeque::new(),
            bytes: 0,
            number: 0,
            sent: 0,
            state: State::Starting,
            since: now(),
            closing: None,
            stuck: false,
            killed: false,
            players: vec![],
            patience: patience(),
            name: config.name.clone(),
            config,
            tray: tray.flatten(),
            reason: "",
        };
        keeper.stay_awake();
        keeper.missed = keeper.missed();
        if keeper.make_up() {
            // 視窗已經連得上，可以看進度，也可以停止。
            keeper.catching_up = true;
        } else {
            keeper.boot()?;
        }
        Ok(keeper)
    }

    /// 等待的時間到了，或使用者說現在就重開。
    fn relaunch(&mut self) -> Result<(), String> {
        self.again = None;
        // 等待的時候可能改過設定。
        self.config = self.folder.config().map_err(|e| e.to_string())?;
        worlds::sweep(&self.folder, &self.config).map_err(|e| format!("{e}。"))?;
        self.boot()
    }

    fn boot(&mut self) -> Result<(), String> {
        self.round += 1;
        self.waiting_acts = players::before_start(&self.folder, &self.config);
        let (java, input) = launch(&self.home, &self.folder, &self.config, self.round, &self.tell)?;
        (self.java, self.input) = (Some(java), input);
        (self.closing, self.stuck, self.killed, self.autosave_off) = (None, false, false, false);
        (self.ready, self.dirty, self.stop_after, self.asked) = (None, false, false, false);
        (self.held, self.played, self.saved_at) = (false, false, Instant::now());
        let took: Option<Took> = read_json(&self.folder.stop_file()).ok().flatten();
        self.slow = took.is_some_and(|took| u128::from(took.ms) >= SLOW.as_millis());
        self.become_(State::Starting);
        Ok(())
    }

    fn stay_awake(&mut self) {
        self.power.set(power::wanted(self.config.awake, self.state, self.players.len()));
    }

    /// 做到可以離開為止。錯誤是沒有啟動的原因。
    fn work(mut self) -> Result<(), String> {
        let mut silent = 0;
        let mut ended: Option<(Option<i32>, Instant)> = None;
        loop {
            match self.events.recv_timeout(Duration::from_millis(200)) {
                Ok(event) => {
                    // 一次處理一批，主控台的內容才能合在一起送。
                    let more: Vec<Event> = self.events.try_iter().take(500).collect();
                    for event in std::iter::once(event).chain(more) {
                        match event {
                            Event::Output(line) => self.output(&line),
                            Event::Silent(round) => silent += u32::from(round == self.round),
                            Event::Ended(round, code) if round == self.round => ended = Some((code, Instant::now())),
                            Event::Ended(..) => {}
                            other => {
                                // 新的視窗會自己收到前面的，先把這一批送給原本的。
                                self.broadcast_lines();
                                self.visit(other);
                            }
                        }
                    }
                    self.broadcast_lines();
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
            self.tick();
            if self.closing.is_some_and(|since| since.elapsed() >= self.patience) && !self.stuck {
                self.stuck = true;
                self.announce();
            }
            // Java 結束後再等最後的輸出；它開的程式可能還占著，所以最多等 2 秒。
            if let Some((code, at)) = ended
                && (silent == 2 || at.elapsed() > Duration::from_secs(2))
                && self.stop_packing()
            {
                (silent, ended) = (0, None);
                self.ended(code);
            }
            if self.catching_up && self.saving.is_none() && (self.state == State::Stopping || !self.make_up()) {
                self.catching_up = false;
                if self.state == State::Stopping {
                    note(&self.folder, What::Stopped, self.reason);
                    self.finish();
                } else if let Err(reason) = self.boot() {
                    self.refused = Some(reason);
                    self.finish();
                }
            }
            if self.state == State::Waiting && !self.over {
                match self.again {
                    // 使用者說不要重開。
                    None => self.finish(),
                    Some(at) if at <= Instant::now() => {
                        if let Err(reason) = self.relaunch() {
                            note(&self.folder, What::GaveUp, &reason);
                            self.finish();
                        }
                    }
                    Some(_) => {}
                }
            }
            if self.over && self.settled() {
                let refused = self.refused.take();
                self.leave();
                return refused.map_or(Ok(()), Err);
            }
        }
    }

    /// 不會再啟動 Java 了。還在放上雲端的繼續做；Windows 要關機、或沒有啟動成功時，下次再放。
    fn finish(&mut self) {
        self.over = true;
        (self.closing, self.stuck) = (None, false);
        if self.hurry || self.refused.is_some() {
            self.cancel_sending();
        }
        if self.settled() {
            return;
        }
        self.become_(State::Stopping);
    }

    /// 每隔一下就看的事：指令等太久、該自動備份了、重送 `save-on`。
    fn tick(&mut self) {
        if let Some((order, since)) = self.waiting.take_if(|(order, since)| since.elapsed() >= order.limit) {
            let goal = order.goal.clone();
            if self.late.len() == LATE {
                self.late.pop_front();
            }
            self.late.push_back((order, since));
            self.replied(goal, Reply::Silence);
        }
        if self.waiting.is_none()
            && let Some(order) = self.orders.pop_front()
        {
            if matches!(order.goal, Goal::Player { act: Act::Gate { .. }, .. }) {
                self.keep_settings();
            }
            // 送不出去時，等一下就會當成沒有收到確認。
            let _ = self.say(&order.command);
            self.waiting = Some((order, Instant::now()));
        }
        if self.looked.elapsed() < LOOK {
            return;
        }
        self.looked = Instant::now();
        self.watch_lists();
        self.watch_settings();
        self.expire();
        self.look_for_places();
        if self.unwritten {
            self.remember_change();
        }
        let doubtful = self.state == State::Stopping
            && !self.asked
            && !self.stop_after
            && self.closing.is_some_and(|since| since.elapsed() >= DOUBT);
        if doubtful || std::mem::take(&mut self.recount) {
            self.look_at_players();
        }
        if self.saving.is_some() {
            self.announce();
        } else if self.state == State::Running {
            if self.autosave_off {
                // 還在等上一次的回覆時不再送，否則別的指令要排很久。
                if self.queued(&Goal::SaveOn) {
                    return;
                }
                let mut sent = self.late.iter().filter(|(order, _)| order.goal == Goal::SaveOn);
                if sent.clone().count() < EAGER || sent.next_back().is_some_and(|(_, at)| at.elapsed() >= PAUSE) {
                    self.order_save_on();
                }
            } else if due(&self.folder, &self.config, self.failed_at)
                && let Err(reason) = self.back_up(false)
            {
                // 等下一次排定的時間，不要每秒都試。
                self.postpone();
                note(&self.folder, What::BackupFailed, &reason);
            } else {
                self.save_often();
            }
        }
    }

    /// 停止、當掉或啟動失敗之後，要不要重開，多久以後。
    fn next_try(&mut self, what: What, trouble: Option<Trouble>) -> Option<Duration> {
        if !self.config.restart {
            return None;
        }
        let (waits, stable) = restarts();
        if self.ready.is_some_and(|ready| ready.elapsed() >= stable) {
            self.tries = 0;
        }
        match what {
            What::Crashed => {}
            // 重開的途中啟動失敗：再試也不會好的就停下來，還可能弄壞世界。
            What::Failed if self.tries > 0 => {
                use Trouble::{Eula, Java, Mods, Port, WorldBroken, WorldNewer};
                if matches!(trouble, Some(Eula | Java | Mods | Port | WorldBroken | WorldNewer)) {
                    note(&self.folder, What::GaveUp, "這種問題再試也不會好");
                    return None;
                }
            }
            _ => return None,
        }
        let Some(wait) = waits.get(self.tries) else {
            note(&self.folder, What::GaveUp, "一小時內已經重開 3 次");
            return None;
        };
        self.tries += 1;
        Some(*wait)
    }

    /// 這一次的 Java 結束了：等著重開，或準備離開。備份已經沒有在壓縮。
    fn ended(&mut self, code: Option<i32>) {
        self.java = None;
        for dying in std::mem::take(&mut self.dying) {
            self.bury(dying.death);
        }
        // 期限寫進遊戲的檔案，之後不用 AnvilKit 啟動也會到期。
        let _ = players::write_expiry(&self.folder, &self.config);
        // 還沒開始壓縮的就不做了；已經做好的照常記下來，放上雲端。
        if let Some(saving) = &mut self.saving {
            saving.interrupted = true;
            saving.result.get_or_insert_with(|| Err(INTERRUPTED.into()));
            self.saved();
        }
        let orderly = code == Some(0);
        let code = code.map_or("沒有結束代碼".into(), |code| format!("結束代碼 {code}"));
        let what = match self.state {
            _ if self.killed => What::Killed,
            // Windows 不等它存完就結束了 Java。
            State::Stopping if self.hurry && !orderly => What::CutShort,
            State::Stopping => What::Stopped,
            State::Starting => What::Failed,
            _ => What::Crashed,
        };
        let (mut trouble, mut mods) = (None, vec![]);
        if matches!(what, What::Failed | What::Crashed) {
            let last: Vec<&str> = self.lines.iter().rev().take(LAST).map(|line| line.text.as_str()).collect();
            let last: Vec<&str> = last.into_iter().rev().collect();
            // 看不出原因時，畫面會附上這幾行。
            let _ = write_file(&self.folder.last_lines(), players::hide_addresses(&last.join("\n")).as_bytes());
            if what == What::Failed {
                let found = trouble::find(last.iter().copied());
                if found == Trouble::Mods {
                    mods = trouble::blamed(last);
                }
                trouble = Some(found);
            }
        }
        write(&self.folder, what, if matches!(what, What::Stopped | What::CutShort) { self.reason } else { &code }, trouble, mods);
        let _ = fs::remove_file(self.folder.run_file());
        // 沒有啟動完成的，花的時間不是在存檔。不是正常結束的，只能證明至少要這麼久。
        if let Some(took) = self.closing.map(|since| since.elapsed())
            && self.ready.is_some()
            && matches!(what, What::Stopped | What::Killed)
            && (orderly || took >= SLOW)
        {
            self.took(took);
        }
        // 還在等回覆的要求不會有結果了。
        self.late.clear();
        let left = self.waiting.take().map(|(order, _)| order).into_iter().chain(std::mem::take(&mut self.orders));
        for order in left.collect::<Vec<_>>() {
            let asked = match order.goal {
                Goal::Player { asked, .. } | Goal::Pack { asked, .. } | Goal::Packs(asked) => asked,
                Goal::Deliver { asked, .. } => Some(asked),
                _ => None,
            };
            self.reply_to(asked, Some("伺服器停止了，沒有收到結果。"));
        }
        self.players.clear();
        match self.next_try(what, trouble) {
            Some(wait) => {
                self.again = Some(Instant::now() + wait);
                (self.closing, self.stuck) = (None, false);
                self.become_(State::Waiting);
            }
            None => self.finish(),
        }
    }

    fn took(&self, time: Duration) {
        let _ = write_json(&self.folder.stop_file(), &Took { ms: time.as_millis() as u64 });
    }

    fn leave(self) {
        // 送完最後的內容再離開：放掉佇列，等寫的執行緒把剩下的寫完。
        let windows = self.windows.into_values().map(|window| window.stream).collect::<Vec<_>>();
        if !windows.is_empty() {
            sleep(Duration::from_millis(200));
        }
    }

    fn stopping(&mut self) {
        self.closing = Some(Instant::now());
        self.become_(State::Stopping);
    }

    fn become_(&mut self, state: State) {
        self.state = state;
        self.stay_awake();
        self.since = now();
        if let Some(tray) = &self.tray {
            tray.set_tip(&tip(&self.name, state));
            // 正在關閉時不改：啟動到一半就要關的，還是要等它啟動完。
            if state != State::Stopping {
                tray.set_starting(state == State::Starting);
            }
        }
        self.announce();
    }

    fn stop(&mut self) -> Result<(), String> {
        if self.over {
            // 只剩雲端還沒放好：不等了，下次啟動再放。
            self.cancel_sending();
            return Ok(());
        }
        if self.asked || self.stop_after {
            return Ok(());
        }
        if self.state == State::Waiting {
            self.again = None;
            note(&self.folder, What::Stopped, "不要重開");
            return Ok(());
        }
        // 先取消備份、恢復自動存檔，再關閉。
        if let Some(saving) = &self.saving {
            saving.cancel.now();
            self.stop_after = true;
        }
        if self.catching_up {
            // 還沒有 Java，備份收好就離開。
            self.become_(State::Stopping);
            return Ok(());
        }
        if !self.stop_after {
            self.say("stop")?;
            self.asked = true;
        }
        self.stopping();
        Ok(())
    }

    /// 這種指令已經在等回覆，或還在排隊。
    fn queued(&self, goal: &Goal) -> bool {
        self.waiting.iter().map(|(order, _)| order).chain(&self.orders).any(|order| order.goal == *goal)
    }

    fn command(&mut self, text: &str) -> Result<(), String> {
        if self.state == State::Waiting {
            return Err("伺服器當掉了，正在等著重開。".into());
        }
        if self.java.is_none() {
            return Err("伺服器沒有在執行。".into());
        }
        let text = text.trim();
        let text = text.strip_prefix('/').unwrap_or(text);
        if text.is_empty() {
            return Err("沒有指令。".into());
        }
        // 一個欄位只能執行一個指令。
        if text.chars().any(char::is_control) {
            return Err("指令裡不能有換行或控制字元。".into());
        }
        if text.starts_with("whitelist ") {
            self.keep_settings();
        }
        if text == "stop" { self.stop() } else { self.say(text) }
    }

    fn say(&self, line: &str) -> Result<(), String> {
        self.input.send(format!("{line}\n")).map_err(|_| "伺服器已經不收指令了。".into())
    }

    fn kill(&mut self, sure: bool) -> Result<(), String> {
        let Some(java) = self.java.filter(|_| sure && self.stuck) else {
            return Err("先等伺服器自己關閉。".into());
        };
        self.killed = true;
        java.end().map(|_| ()).map_err(|e| format!("沒有結束（{e}）。"))
    }
}

/// 目前使用的世界。
pub fn world(folder: &Folder, config: &Config) -> String {
    let text = fs::read(folder.files(config).join("server.properties")).unwrap_or_default();
    let properties = Properties::parse(&text);
    properties.get("level-name").filter(|name| !name.is_empty()).unwrap_or("world").into()
}

fn tip(name: &str, state: State) -> String {
    let state = match state {
        State::Starting => "啟動中",
        State::Stopping => "關閉中",
        State::Waiting => "當掉了，等一下重開",
        _ => "執行中",
    };
    // 說明最長 127 個字，名稱太長時留下狀態。
    let name: String = name.chars().take(80).collect();
    format!("Minecraft 伺服器「{name}」：{state}")
}

fn boxed(output: impl Read + Send + 'static) -> Box<dyn Read + Send> {
    Box::new(output)
}

/// 一行一行讀。太長的行只留前面，後面的丟掉。
fn listen(output: Box<dyn Read + Send>, round: u32, tell: &SyncSender<Event>) {
    let mut output = BufReader::new(output);
    let mut line = Vec::new();
    loop {
        let Ok(buffer) = output.fill_buf() else { break };
        if buffer.is_empty() {
            break;
        }
        let end = buffer.iter().position(|b| *b == b'\n');
        let part = &buffer[..end.unwrap_or(buffer.len())];
        line.extend(&part[..part.len().min(READ.saturating_sub(line.len()))]);
        let used = part.len() + usize::from(end.is_some());
        output.consume(used);
        if end.is_some() && tell.send(Event::Output(std::mem::take(&mut line))).is_err() {
            return;
        }
    }
    if !line.is_empty() {
        let _ = tell.send(Event::Output(line));
    }
    let _ = tell.send(Event::Silent(round));
}

/// 伺服器沒有在讀的時候，寫入會卡住，所以另外開一個執行緒。
fn feed(input: Option<impl Write + Send + 'static>) -> Sender<String> {
    let (send, queue) = channel::<String>();
    thread::spawn(move || {
        let Some(mut input) = input else { return };
        for line in queue {
            if input.write_all(line.as_bytes()).and_then(|()| input.flush()).is_err() {
                break;
            }
        }
    });
    send
}
