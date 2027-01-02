//! 保管程序：`anvilkit.exe server run <編號>`（計畫 4.1、4.2）。
//!
//! 一個伺服器一個，沒有視窗。它啟動 Java、收主控台的內容、送指令；視窗關掉後照樣執行。
//! **不自動強制結束 Java**：關閉太久時只說明，由使用者確認。唯一的例外是伺服器已經當掉、
//! 也不再回答，Java 卻留著不結束，見 [`Keeper::end_dead`]。
//!
//! 這個檔案是啟動、排隊的指令、重開與結束；其他依主題分檔，都是同一個 [`Keeper`] 的一部分。

mod content;
mod hearing;
mod people;
mod saving;
mod windows;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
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
use crate::folder::{Config, Every, Folder, Place as Where, Servers, is_settled, read_json, write_file, write_json};
use crate::journal::{self, now};
use crate::message::{Ask, PROTOCOL, Shown, State, Status, Tell, encode};
use crate::phrases::Phrases;
use crate::pipe::{self, Listener, Stream, read_line};
use crate::players::{self, Act, Done, Kind, Lists, Timers};
use crate::power::{self, Power};
use crate::process::{Identity, detach, leave_first};
use crate::properties::Properties;
use crate::tray::{Choice, Tray};
use crate::trouble::{self, Trouble};
use crate::{check, cores, create, deliver, jar, java, lang, packs, schedule, settings, upgrade, worlds};

/// 主控台留多少；更早的看伺服器自己的 `logs/`。
const LINES: usize = 2_000;
const BYTES: usize = 4 << 20;
/// 一行最長多少位元組，超過的部分不顯示。
const WIDTH: usize = 8 << 10;
/// 一行最多讀多少位元組。線上的人很多時，名單的那一行比 [`WIDTH`] 長；這裡放得下 500 人。
const READ: usize = 32 << 10;
/// 每次存檔都會先說這一句，再說存好了。
const SAVING: &str = "commands.save.saving";
/// 同一次備份最多壓縮幾次：途中自動存檔被別人打開時要重新來過。
const TAKES: u32 = 3;
/// 取消之後最多再等這麼久。壓縮和上傳只在兩次讀寫之間看有沒有取消，磁碟沒有回應時會一直看不到。
const WIND_UP: Duration = Duration::from_secs(2);
/// 比這個長的（位元組）只可能是指令的回覆，不用當成系統訊息看：句子很多，每一句都比對會很慢。
const LONG: usize = 2_000;
/// 啟用或停用資料包會重新載入全部的資料，所以久一點。
const RELOAD: Duration = Duration::from_secs(120);
/// 等指令的回覆多久；`save-all flush` 要把整個世界寫進磁碟，所以久一點。
const REPLY: Duration = Duration::from_secs(10);
const FLUSH: Duration = Duration::from_secs(180);
/// 不是這裡要求的關閉：等多久之後用 `list` 問一次，還會回答就是假的。真的在關閉時不會再處理指令。
const DOUBT: Duration = Duration::from_secs(3);
/// 清單一次改變超過這麼多人時只記一筆，否則以前的紀錄會被擠掉。
const MANY: usize = 50;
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
/// 說了卡住太久之後，多久以內結束的才算。Paper 會先等 10 秒，再把世界存完。
const HANGING: Duration = Duration::from_secs(300);
/// 有人進來、斷線時，伺服器自己寫的固定句子，例如 `Alex[/127.0.0.1:50000] logged in with entity id 12 at (…)`。
/// 「誰加入了」「誰離開了」常常被外掛和模組改掉，這兩句改不掉。
const CAME: &str = "] logged in with entity id ";
const WENT: &str = " lost connection: ";
/// 伺服器真的開始關閉時一定會說的，不管是誰要求的。固定是英文，不在語言檔裡。
const CLOSING: &str = "Stopping server";
/// 存檔時發生錯誤，等級是 ERROR。之後不會再有人存檔。
const UNSAVED: &str = "Exception stopping the server";
/// 當掉的伺服器說存檔失敗之後，等多久還沒結束就幫它結束。Java 正常要 6 秒左右收尾。
const HELP: Duration = Duration::from_secs(10);
/// 關閉多久之後才能強制結束。
const PATIENCE: Duration = Duration::from_secs(60);
/// 還在啟動時就要停止的，要等它啟動完，所以等幾倍的時間：模組很多時常要好幾分鐘。
const SLOWLY: u32 = 5;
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
    /// 模組不相容時，Fabric 說的是哪幾個；資料包壞掉時是檔名。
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
    create::agreed(&fs::read(files.join("eula.txt")).unwrap_or_default())
}

/// 執行到伺服器停止為止。錯誤是給人看的原因，也會寫進事件。`tray` 是要不要放工作列的圖示。
pub fn run(home: &Home, id: &str, tray: bool) -> Result<(), String> {
    leave_first();
    let folder = Servers::new(home).folder(id).ok_or("沒有這個伺服器。")?;
    let config = folder.config().map_err(|e| e.to_string())?;
    let _lock = claim(&folder)?;
    // 視窗平常會先看過；直接啟動時也要看：上次怎麼結束的要記下來，還在執行的不能再開一個。
    let result = match left_over(&folder) {
        Ok(None) => Keeper::start(home, folder.clone(), config, tray).and_then(Keeper::work),
        Ok(Some(_)) => Err("上次的伺服器還在執行，只是背景程序不見了。請先在遊戲裡輸入 /stop，或在總覽按「強制結束」。".into()),
        Err(e) => Err(format!("不能確認上次的伺服器停了沒有（{e}）。請稍後再試。")),
    };
    if let Err(reason) = &result {
        note(&folder, What::Refused, reason);
    }
    result
}

/// 沒有保管程序時，上次的 Java 還在的話是哪一個。要先獨占這個伺服器的資料夾。
pub(crate) fn left_over(folder: &Folder) -> io::Result<Option<Identity>> {
    let path = folder.run_file();
    let mut tries = 0;
    let left = loop {
        match read_json::<Running>(&path) {
            // 讀不懂的認不出是哪個程序，不能亂結束別的程式。
            Err(e) if matches!(e.kind(), io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof) => {
                let _ = fs::remove_file(&path);
                return Ok(None);
            }
            // 防毒或備份軟體剛好開著它。不能當成沒有，Java 可能還在執行。
            Err(_) if tries < 50 => {
                tries += 1;
                sleep(Duration::from_millis(10));
            }
            Err(e) => return Err(e),
            Ok(None) => return Ok(None),
            Ok(Some(left)) => break left,
        }
    };
    if left.java.alive() {
        if !left.lost {
            let _ = write_json(&path, &Running { lost: true, ..left });
        }
        return Ok(Some(left.java));
    }
    // 正常結束時保管程序會拿掉它，還在就是兩個都突然不見了。刪不掉時不記，否則每看一次就多一筆。
    if fs::remove_file(&path).is_ok() && !end_is_noted(folder) {
        match left.lost {
            true if stopped_alone(folder) => note(folder, What::Stopped, "背景程序不見之後，在遊戲裡停止的"),
            true => note(folder, What::LostEnded, ""),
            false => note(folder, What::CutShort, ""),
        }
    }
    Ok(None)
}

/// 從伺服器自己的紀錄看，它是不是正常關閉的：最後說了要關閉，而且沒有當掉。
fn stopped_alone(folder: &Folder) -> bool {
    const TAIL: u64 = 64 << 10;
    let Ok(config) = folder.config() else { return false };
    let read = || {
        let mut log = fs::File::open(folder.files(&config).join("logs/latest.log"))?;
        let size = log.metadata()?.len();
        log.seek(SeekFrom::Start(size.saturating_sub(TAIL)))?;
        let mut text = vec![];
        log.read_to_end(&mut text)?;
        Ok::<_, io::Error>(text)
    };
    let text = read().unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    // 每一種伺服器寫進檔案的開頭都和原版的主控台相同。整句相符才算，玩家打的字才混不進來。
    let said = |sentence: &str| text.lines().any(|line| parse(Core::Vanilla, line).is_some_and(|line| line.text == sentence));
    said(CLOSING) && !said(trouble::DYING) && !said(UNSAVED)
}

/// 結束不了 Java 的原因。
pub(crate) fn cannot_end(error: io::Error) -> String {
    if error.kind() == io::ErrorKind::PermissionDenied {
        return "沒有結束：這個伺服器是用系統管理員身分開的。請用系統管理員身分開啟 AnvilKit 再試。".into();
    }
    format!("沒有結束（{error}）。")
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
    /// 第幾次的備份壓縮好了，或沒有做成。
    Packed(u32, io::Result<Saved>),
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
    /// 重新載入完了，從清單看真的換了沒有。
    Packed {
        act: packs::Act,
        asked: Option<(u64, u64)>,
        waited: bool,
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
    fn is_about_players(&self) -> bool {
        matches!(self, Self::Player { .. } | Self::Deliver { .. } | Self::Place(_))
    }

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

/// 對象是玩家的指令都可能出現的錯誤。寫錯的指令看最後一行，見 [`pointed`]。
const TROUBLES: [&str; 3] =
    ["argument.player.unknown", "argument.entity.notfound.player", "argument.entity.notfound.entity"];

/// 遊戲改了這幾項之後，會把整份設定寫回去。
const REWRITES: [&str; 4] = [
    "commands.whitelist.enabled",
    "commands.whitelist.disabled",
    "commands.setidletimeout.success",
    "commands.setidletimeout.success.disabled",
];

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
    /// 第幾次壓縮。不等了的那一次可能很久之後才做完，不能算到後面的。
    number: u32,
    cancel: Cancel,
    /// 什麼時候取消的。
    cancelled: Option<Instant>,
    /// 百分之幾。
    percent: Arc<AtomicU8>,
    /// 正在另一個執行緒壓縮。
    packing: bool,
    /// 自動存檔確定停下了；這之後又被別人打開的話，這一份可能前後不一致，要重新來過。
    off: bool,
    disturbed: bool,
    takes: u32,
    /// 自動存檔本來就是使用者或別的工具停下的，做完不能打開它。
    keep_off: bool,
    /// 伺服器說開始存檔了。還沒說就先說存好了，是別人要求的那一次。
    began: bool,
    /// 補做切換走的世界，不影響使用中世界的排程。
    other: bool,
    /// 做完了沒有，以及原因；`None` 是還在做。
    result: Option<Result<String, String>>,
    /// 伺服器關閉或當掉才取消的，不是使用者取消的。
    interrupted: bool,
    /// 有檔案正被別的程式占著，等一下可能就好了。
    busy: bool,
}

impl Saving {
    fn new(manual: bool) -> Self {
        Self {
            manual,
            number: 0,
            cancel: Cancel::default(),
            cancelled: None,
            percent: Arc::default(),
            packing: false,
            off: false,
            disturbed: false,
            takes: 0,
            keep_off: false,
            began: false,
            other: false,
            result: None,
            interrupted: false,
            busy: false,
        }
    }

    /// 不要這一份了。
    fn drop_it(&mut self) {
        self.disturbed = false;
        self.cancel.now();
        self.cancelled.get_or_insert_with(Instant::now);
    }

    /// 伺服器要關閉或已經當掉，所以不要了。
    fn interrupt(&mut self) {
        self.interrupted = true;
        self.drop_it();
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
    /// 這次執行用的世界。
    world: String,
    core: Core,
    tell: SyncSender<Event>,
    orders: VecDeque<Order>,
    waiting: Option<(Order, Instant)>,
    /// 等太久、已經回答「沒有收到確認」的，早送出的在前。它們的回覆可能晚一點才到。
    late: VecDeque<(Order, Instant)>,
    saving: Option<Saving>,
    /// 壓縮過幾次。
    packs: u32,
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
    /// 有檔案被占著而沒有備份成功：什麼時候再試，以及已經試過幾次。
    soon: Option<Instant>,
    busy: u32,
    /// 名單在備份之前核對過了。
    counted: bool,
    /// 有人進來或離開，但是看不出是誰，要用 `list` 核對。
    recount: bool,
    /// 看連線紀錄，誰這時應該在（或不在）線上。過一下名單還不是這樣，就要核對。
    expected: Vec<(String, bool, Instant)>,
    /// 真的要求停止了，也送出了 `stop`。主控台說要關閉的可能是假的，不能當成送過。
    asked: bool,
    /// 玩家的清單，和四個檔案最後改過的時間；`None` 是要重讀。
    lists: Lists,
    touched: Option<[Option<SystemTime>; 4]>,
    /// 哪幾個檔案讀懂過。
    known: [bool; 4],
    revision: u64,
    /// 剛剛由這裡做的，看到檔案改變時才知道不是在遊戲裡做的。
    mine: Vec<(Kind, String, Instant)>,
    /// 限時封鎖的期限，和檔案裡的；`None` 是還沒讀到，這時不能寫，否則會蓋掉以前的。
    timers: Timers,
    timers_saved: Option<Timers>,
    /// 到期的封鎖送過解除，下一次什麼時候再試。
    lifting: BTreeMap<String, u64>,
    /// 到期了卻解除不了、已經記過一次的。
    unlifted: BTreeSet<String>,
    /// 執行中存的設定，遊戲可能會蓋掉。
    kept: settings::Kept,
    waiting_acts: Vec<Act>,
    /// 伺服器最近一次說啟用了哪些資料包。
    enabled: Vec<String>,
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
    /// 這次啟動之前，主控台最後一行的編號；看原因時不看以前的。
    before: u64,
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
    /// 要求停止時還在啟動，而且還沒啟動完。這段時間不算關閉花的時間。
    early: bool,
    stuck: bool,
    killed: bool,
    /// 說了當掉的那一句；還會回答的話就不是真的。
    broken: bool,
    /// 什麼時候說存檔失敗了。
    unsaved: Option<Instant>,
    /// 什麼時候說卡住太久了。
    hung: Option<Instant>,
    /// 當掉之後什麼時候問的，還沒有回答。
    probed: Option<Instant>,
    /// 當掉之後沒有自己結束，由這裡結束了。
    helped: bool,
    /// 最後一次有輸出。
    spoke: Instant,
    /// 當掉之後 Java 一共寫了多少位元組，什麼時候看的，以及最後一次變多。
    wrote: Option<(u64, Instant, Instant)>,
    players: Vec<String>,
    patience: Duration,
    name: String,
    tray: Option<Tray>,
    /// 為什麼停止；空的是使用者要求的，或主控台已經說是誰。
    reason: &'static str,
}

impl Keeper {
    fn start(home: &Home, folder: Folder, config: Config, tray: bool) -> Result<Self, String> {
        // 先看一次，才不會為了啟動不了的伺服器做備份。真正啟動時 `launch` 會再看。
        needs(home, &folder, &config)?;
        let mut listener = Listener::bind(&pipe::name(&folder.id))
            .map_err(|e| format!("不能建立和視窗溝通的管道（{e}）。"))?;
        // 還原或換版本做到一半的先整理好，才會讀到對的語言檔。
        worlds::sweep(&folder, &config).map_err(|e| format!("{e}。"))?;
        // 不知道是哪一個世界就不啟動：啟動之前可能要先備份它。
        let world = worlds::in_use(&folder, &config).map_err(|e| format!("{e}。"))?;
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
            world,
            core: config.core,
            tell: own,
            orders: VecDeque::new(),
            waiting: None,
            late: VecDeque::new(),
            saving: None,
            packs: 0,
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
            soon: None,
            busy: 0,
            counted: false,
            recount: false,
            expected: vec![],
            asked: false,
            lists: Lists::default(),
            touched: None,
            known: [false; 4],
            revision: 0,
            mine: vec![],
            timers: Timers::new(),
            timers_saved: None,
            lifting: BTreeMap::new(),
            unlifted: BTreeSet::new(),
            kept: settings::Kept::default(),
            waiting_acts: vec![],
            enabled: vec![],
            sentences: Sentences::new(&phrases),
            dying: VecDeque::new(),
            death_count: 0,
            phrases,
            run: Identity::own().map_err(|e| format!("不能使用背景程序（{e}）。"))?.started,
            java: None,
            // 還沒有 Java，送進去的會說不收。
            input: channel().0,
            round: 0,
            before: 0,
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
            early: false,
            stuck: false,
            killed: false,
            broken: false,
            hung: None,
            unsaved: None,
            probed: None,
            helped: false,
            spoke: Instant::now(),
            wrote: None,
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
        // 沒有人在看的時候，不能讓遊戲產生全新的世界。
        if let Some(world) = worlds::missing(&self.folder, &self.config) {
            return Err(format!("找不到世界「{world}」，現在重開會產生全新的世界"));
        }
        self.boot()
    }

    fn boot(&mut self) -> Result<(), String> {
        self.world = worlds::in_use(&self.folder, &self.config).map_err(|e| format!("{e}。"))?;
        self.round += 1;
        self.before = self.number;
        self.kept = settings::Kept::start(&self.folder, &self.config);
        self.waiting_acts = players::before_start(&self.folder, &self.config);
        let (java, input) = launch(&self.home, &self.folder, &self.config, self.round, &self.tell)?;
        (self.java, self.input) = (Some(java), input);
        (self.closing, self.stuck, self.killed, self.autosave_off) = (None, false, false, false);
        (self.ready, self.dirty, self.asked, self.reason) = (None, false, false, "");
        (self.held, self.played, self.saved_at) = (false, false, Instant::now());
        (self.broken, self.unsaved, self.probed, self.helped, self.early) = (false, None, None, false, false);
        (self.hung, self.wrote) = (None, None);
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
            self.end_dead();
            self.give_up_packing();
            let patience = if self.early { self.patience * SLOWLY } else { self.patience };
            if self.closing.is_some_and(|since| since.elapsed() >= patience) && !self.stuck {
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

    /// 伺服器當掉之後，Java 可能一直留著（真的 1.20.6 和 26.4.1，記憶體爆掉時）：世界不會再存，
    /// 也不會重開。說了存檔失敗，或開了自動重開、很久沒有動靜時，幫它結束。
    /// 物品名稱裡有換行時，玩家做得出假的一行，但是做不到讓伺服器不回答，所以一定要問過。
    fn end_dead(&mut self) {
        let dead = self.state == State::Stopping && !self.killed && !self.helped && (self.broken || self.unsaved.is_some());
        let Some(java) = self.java.filter(|_| dead) else { return };
        let wrote = self.still_writing(java);
        let past = |at: Option<Instant>, wait: Duration| at.is_some_and(|at| at.elapsed() >= wait);
        let wait = HELP.min(self.patience);
        // 大的世界可能存很久都沒有輸出：還在寫磁碟就是還在存，不能結束它。
        let quiet = past(self.closing, self.patience) && past(Some(self.spoke.max(wrote)), self.patience);
        let failed = past(self.unsaved, wait) && past(Some(wrote), wait);
        let wanted = failed || (self.broken && self.config.restart && !self.asked && quiet);
        if wanted && past(self.probed, wait) {
            // 只試一次；結束不了的話，之後由使用者按「強制結束」，那時會說原因。
            self.helped = java.end().is_ok_and(|ended| ended);
            self.probed = None;
        }
    }

    /// Java 最後一次寫磁碟是什麼時候；第一次看的時候算剛剛才寫。
    fn still_writing(&mut self, java: Identity) -> Instant {
        let now = Instant::now();
        let (count, seen, last) = self.wrote.unwrap_or((0, now, now));
        if self.wrote.is_some() && seen.elapsed() < LOOK.min(self.patience / 10) {
            return last;
        }
        let total = java.written();
        let last = if total == count { last } else { now };
        self.wrote = Some((total, now, last));
        last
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
                self.keep_settings(false);
            }
            if let Some(saving) = self.saving.as_mut().filter(|_| order.goal == Goal::SaveAll) {
                saving.began = false;
            }
            // 送不出去時，等一下就會當成沒有收到確認。
            let _ = self.say(&self.full(&order.command));
            self.waiting = Some((order, Instant::now()));
        }
        if self.looked.elapsed() < LOOK {
            return;
        }
        self.looked = Instant::now();
        self.keep_timers();
        self.watch_lists();
        self.watch_settings();
        self.expire();
        self.look_for_places();
        if self.unwritten {
            self.remember_change();
        }
        let (settled, waiting): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.expected).into_iter().partition(|(.., at)| at.elapsed() >= LOOK);
        self.expected = waiting;
        self.recount |= settled.iter().any(|(name, here, _)| self.players.contains(name) != *here);
        let doubtful =
            self.state == State::Stopping && !self.asked && self.closing.is_some_and(|since| since.elapsed() >= DOUBT);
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
            } else if (due(&self.folder, &self.config, self.failed_at) || self.soon.take_if(|at| *at <= Instant::now()).is_some())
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
        // 要停止時剛好當掉的，也不再重開。
        if !self.config.restart || self.asked || self.killed {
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
                use Trouble::{Address, Eula, Java, Mods, Pack, Port, WorldBroken, WorldNewer};
                if matches!(trouble, Some(Address | Eula | Java | Mods | Pack | Port | WorldBroken | WorldNewer)) {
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
        // 期限寫進遊戲的檔案，之後不用 AnvilKit 啟動也會到期。重開之後再從檔案讀。
        self.keep_timers();
        let _ = players::write_expiry(&self.folder, &self.config);
        (self.timers, self.timers_saved) = (Timers::new(), None);
        self.lifting.clear();
        // 還沒開始壓縮的就不做了；已經做好的照常記下來，放上雲端。
        if let Some(saving) = &mut self.saving {
            saving.interrupted = true;
            saving.result.get_or_insert_with(|| Err(INTERRUPTED.into()));
            self.saved();
        }
        let orderly = code == Some(0) && self.unsaved.is_none();
        // 很久以前說的和這次無關，也可能是玩家用物品名稱做出來的假的一行。
        let hung = !self.asked && self.ready.is_some() && self.hung.is_some_and(|at| at.elapsed() < HANGING);
        let code = match code {
            _ if self.helped => "沒有自己結束，已經幫它結束".into(),
            _ if self.killed && self.broken => "沒有自己結束，由你強制結束".into(),
            Some(code) => format!("結束代碼 {code}"),
            None => "沒有結束代碼".into(),
        };
        // 啟動失敗時常有同一句，但是那時還沒有東西要存。
        let unsaved = self.unsaved.is_some() && self.ready.is_some();
        let code = if unsaved { format!("存檔時發生錯誤，最後的改變可能沒有存到；{code}") } else { code };
        let what = match self.state {
            // 當掉之後常常還會存檔，結束代碼也可能是 0。
            _ if self.broken => if self.ready.is_some() { What::Crashed } else { What::Failed },
            _ if self.killed => What::Killed,
            // Paper 卡住時照平常的方式關閉，看起來像有人停止它。
            _ if hung => What::Crashed,
            // 還沒存完就結束了：Windows 不等它，或是存檔途中當掉。
            State::Stopping if !orderly => What::CutShort,
            State::Stopping => What::Stopped,
            State::Starting => What::Failed,
            _ => What::Crashed,
        };
        let (mut trouble, mut mods) = (None, vec![]);
        if matches!(what, What::Failed | What::Crashed) {
            let all = self.lines.iter().filter(|line| line.number > self.before);
            let all: Vec<&str> = all.map(|line| line.text.as_str()).collect();
            let end = all.len().saturating_sub(LAST);
            // 當掉的那一句後面常有幾十行堆疊，從它的前面一點開始，才看得到原因。
            let died = all.iter().position(|line| {
                (self.broken && line.ends_with(trouble::DYING)) || (hung && trouble::HUNG.iter().any(|said| line.ends_with(said)))
            });
            let from = died.map_or(end, |at| end.min(at.saturating_sub(10)));
            let last = &all[from..all.len().min(from + LAST)];
            // 看不出原因時，畫面會附上這幾行。
            let _ = write_file(&self.folder.last_lines(), players::hide_addresses(&last.join("\n")).as_bytes());
            if what == What::Failed {
                let mut found = trouble::explain(last, &all);
                if found.0 == Trouble::Unknown {
                    found = trouble::explain(&all[end..], &all);
                }
                // 世界被占用時是 Windows 說的句子，會跟著語言改變，所以直接看它是不是還被別人占著。
                if found.0 == Trouble::Unknown && check::world_used(&self.folder.files(&self.config).join(&self.world)) {
                    found.0 = Trouble::WorldUsed;
                }
                (trouble, mods) = (Some(found.0), found.1);
            } else {
                // 記憶體不夠也會卡住，那才是原因。
                trouble = trouble::memory(last).or(hung.then_some(Trouble::Hung));
            }
        }
        let detail = match what {
            What::Stopped => self.reason,
            What::CutShort if !self.reason.is_empty() => self.reason,
            _ => &code,
        };
        write(&self.folder, what, detail, trouble, mods);
        let _ = fs::remove_file(self.folder.run_file());
        // 沒有啟動完成的，花的時間不是在存檔。不是正常結束的，只能證明至少要這麼久。
        if let Some(took) = self.closing.map(|since| since.elapsed())
            && self.ready.is_some()
            && !self.early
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
                Goal::Player { asked, .. } | Goal::Pack { asked, .. } | Goal::Packed { asked, .. } | Goal::Packs(asked) => asked,
                Goal::Deliver { asked, .. } => Some(asked),
                _ => None,
            };
            self.reply_to(asked, Some("伺服器停止了，沒有收到結果。"));
        }
        self.players.clear();
        self.expected.clear();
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

    /// 不是這裡要求的關閉。世界要開始存檔了，這時壓縮的備份不可靠。
    fn closing_itself(&mut self) {
        if let Some(saving) = &mut self.saving {
            saving.interrupt();
        }
        self.stopping();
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
        if self.asked {
            return Ok(());
        }
        if self.state == State::Waiting {
            self.again = None;
            note(&self.folder, What::Stopped, "不要重開");
            return Ok(());
        }
        if !self.hurry {
            self.reason = "";
        }
        self.asked = true;
        if let Some(saving) = &mut self.saving {
            saving.interrupt();
        }
        if self.catching_up {
            // 還沒有 Java，備份收好就離開。
            self.become_(State::Stopping);
            return Ok(());
        }
        // 先恢復自動存檔，再關閉。備份反正不要了，不等它收好：磁碟沒有回應時，伺服器會一直不知道要關閉。
        // 伺服器照順序執行，所以也不必等前一個指令的回覆。送不進去（外掛關掉了 Java 的輸入）也算關閉中，
        // 等太久時才能強制結束。
        if self.saving.as_ref().is_some_and(|saving| !saving.keep_off) || self.autosave_off {
            let _ = self.say("save-on");
        }
        let _ = self.say("stop");
        self.early = self.state == State::Starting;
        // 還沒開始壓縮，或只差恢復自動存檔的，現在就有結果了。
        if let Some(saving) = self.saving.as_mut().filter(|saving| !saving.packing) {
            saving.result.get_or_insert_with(|| Err(INTERRUPTED.into()));
            self.saved();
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
        let bare = text.strip_prefix("minecraft:").unwrap_or(text);
        // 這幾個會讓正在做的備份不完整。
        if self.saving.is_some() && ["save-all", "save-off", "save-on"].contains(&bare.split(' ').next().unwrap_or_default()) {
            return Err("正在備份，這個指令會讓備份不完整。請等備份做完再送，或先取消備份。".into());
        }
        // 這兩個會讓遊戲改寫設定檔，先看使用者剛才存了什麼。
        if ["whitelist ", "setidletimeout "].iter().any(|start| bare.starts_with(start)) {
            self.keep_settings(false);
        }
        if text == "stop" { self.stop() } else { self.say(text) }
    }

    /// 外掛可以蓋掉同名的指令（例如 EssentialsX 的 `ban`、`list`），回答的句子就不是遊戲的。
    /// Paper 替原版的每個指令多留一個 `minecraft:` 開頭的，外掛蓋不掉。
    fn full(&self, command: &str) -> String {
        if self.core == Core::Paper { format!("minecraft:{command}") } else { command.into() }
    }

    fn say(&self, line: &str) -> Result<(), String> {
        self.input.send(format!("{line}\n")).map_err(|_| "伺服器已經不收指令了。".into())
    }

    fn kill(&mut self, sure: bool) -> Result<(), String> {
        let Some(java) = self.java.filter(|_| sure && self.stuck) else {
            return Err("先等伺服器自己關閉。".into());
        };
        // 結束不了的話，之後自己停好時不能說是強制結束的。
        self.killed = java.end().map_err(cannot_end)?;
        Ok(())
    }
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
    let files = folder.files(config);
    if !files.is_dir() {
        return Err(format!("找不到伺服器的資料夾「{}」。", files.display()));
    }
    if !eula(&files) {
        return Err("還沒有同意 Minecraft 的 EULA。".into());
    }
    let about = jar::about(&folder.game_jar(config))
        .map_err(|e| format!("不能使用伺服器的 jar（{e}）。請到「總覽」按「重新下載」。"))?;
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
        .args(cores::arguments(folder, config).map_err(|e| format!("不能啟動：{e}。請到「總覽」按「重新下載」。"))?)
        .current_dir(&files)
        // 它比指令列優先，會蓋掉在「設定」選的記憶體。
        .env_remove("_JAVA_OPTIONS")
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
