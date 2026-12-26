//! 保管程序：`anvilkit.exe server run <編號>`（計畫 4.1、4.2）。
//!
//! 一個伺服器一個，沒有視窗。它啟動 Java、收主控台的內容、送指令；視窗關掉後照樣執行。
//! **不自動強制結束 Java**：關閉太久時只說明，由使用者確認。

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, TrySendError, channel, sync_channel};
use std::thread::{self, JoinHandle, sleep};
use std::time::{Duration, Instant, SystemTime};

use anvilkit_component::{CREATE_NO_WINDOW, Home};
use serde::{Deserialize, Serialize};

use crate::backup::{self, Saved};
use crate::console::{Core, Level, parse, plain};
use crate::deaths::{self, Death, Place, Sentences};
use crate::fetch::Cancel;
use crate::folder::{Config, Folder, Servers, write_file, write_json};
use crate::journal::{self, now};
use crate::message::{Ask, PROTOCOL, Shown, State, Status, Tell, encode};
use crate::phrases::Phrases;
use crate::pipe::{self, Listener, Stream, read_line};
use crate::players::{self, Act, Kind, Lists};
use crate::power::{self, Power};
use crate::process::{Identity, detach};
use crate::properties::Properties;
use crate::tray::{Choice, KEEPING, Tray};
use crate::trouble::{self, Trouble};
use crate::{cores, deliver, jar, java, lang, packs, schedule, settings, upgrade, uploader, worlds};

/// 主控台留多少；更早的看伺服器自己的 `logs/`。
const LINES: usize = 2_000;
const BYTES: usize = 4 << 20;
/// 一行最長多少位元組，超過的部分不顯示。
const WIDTH: usize = 8 << 10;
/// 啟用或停用資料包會重新載入全部的資料，所以久一點。
const RELOAD: Duration = Duration::from_secs(120);
/// 等指令的回覆多久；`save-all flush` 要把整個世界寫進磁碟，所以久一點。
const REPLY: Duration = Duration::from_secs(10);
const FLUSH: Duration = Duration::from_secs(180);
/// 死亡的座標最多查幾次，隔多久再查。
const TRIES: u32 = 3;
const AGAIN: Duration = Duration::from_secs(5);
/// 多久看一次要不要自動備份，並更新備份的進度。
const LOOK: Duration = Duration::from_secs(1);
/// 當掉或啟動失敗時留下最後幾行。
const LAST: usize = 50;
/// 關閉多久之後才能強制結束。
const PATIENCE: Duration = Duration::from_secs(60);
/// 一個視窗最多欠幾則；它不收的話就斷線，讓它重新連上來接。
const QUEUE: usize = 1_024;

/// 測試與開發用：比較短的等待時間（毫秒）。發佈版沒有。
#[cfg(debug_assertions)]
pub const PATIENCE_ENV: &str = "ANVILKIT_SERVER_PATIENCE";
/// 測試與開發用：三次重開各等多久、穩定多久重新計算（毫秒，用逗號分開）。
#[cfg(debug_assertions)]
pub const RESTART_ENV: &str = "ANVILKIT_SERVER_RESTART";

/// `run.json`：正在執行的是哪一個 Java。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Running {
    pub java: Identity,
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
    /// 還沒啟動完成就結束了。
    Failed,
    Crashed,
    Killed,
    /// 備份好了；`detail` 是檔名。
    BackedUp,
    BackupFailed,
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
    let folder = Servers::new(home).folder(id).ok_or("沒有這個伺服器。")?;
    let config = folder.config().map_err(|e| e.to_string())?;
    let _lock = claim(&folder)?;
    let result = Keeper::start(home, folder.clone(), config, tray).map(Keeper::work);
    if let Err(reason) = &result {
        note(&folder, What::Refused, reason);
    }
    result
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

/// 指令的結果。
enum Reply {
    Good,
    /// 哪一種沒做到（語言檔的鍵）。
    Bad(&'static str),
    /// 等太久沒有收到確認。
    Silence,
}

/// 不管哪一種指令都可能出現的錯誤。
const TROUBLES: [&str; 5] = [
    "argument.player.unknown",
    "argument.entity.notfound.player",
    "argument.entity.notfound.entity",
    "command.unknown.command",
    "command.unknown.argument",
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
    cancel: Cancel,
    /// 百分之幾。
    percent: Arc<AtomicU8>,
    packing: Option<JoinHandle<()>>,
    /// 做完了沒有，以及原因；`None` 是還在做。
    result: Option<Result<String, String>>,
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
    saving: Option<Saving>,
    /// 正在放上雲端。
    sending: Option<(Cancel, JoinHandle<()>)>,
    not_in_cloud: usize,
    /// 上次開始上傳到 Google 的時間；沒有放好的，每隔一小時再試。
    uploaded: Instant,
    autosave_off: bool,
    /// 上次看要不要自動備份，以及上次重送 `save-on` 是什麼時候。
    looked: Instant,
    /// 這次執行已經記過有玩家進來。
    dirty: bool,
    /// 備份收好之後才送 `stop`。
    stop_after: bool,
    /// 玩家的清單，和四個檔案最後改過的時間。
    lists: Lists,
    touched: [Option<SystemTime>; 4],
    revision: u64,
    /// 剛剛由這裡做的，看到檔案改變時才知道不是在遊戲裡做的。
    mine: Vec<(Kind, String, Instant)>,
    timers: BTreeMap<String, u64>,
    waiting_acts: Vec<Act>,
    sentences: Sentences,
    /// 等著查座標的死亡，最早的在前。
    dying: VecDeque<Dying>,
    death_count: u64,
    phrases: Phrases,
    /// 這個保管程序的編號；重開 Java 之後主控台接著編號，所以不變。
    run: u64,
    java: Identity,
    input: Sender<String>,
    /// 第幾次啟動 Java。
    round: u32,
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

fn patience() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(short) = std::env::var(PATIENCE_ENV).ok().and_then(|text| text.parse().ok()) {
        return Duration::from_millis(short);
    }
    PATIENCE
}

/// 啟動 Java，並開始收它的輸出。第一次啟動和重開都走這裡，所以沒有同意 EULA 就不可能執行 Java。
fn launch(
    home: &Home, folder: &Folder, config: &Config, round: u32, tell: &SyncSender<Event>,
) -> Result<(Identity, Sender<String>), String> {
    let files = folder.files(config);
    if !eula(&files) {
        return Err("還沒有同意 Minecraft 的 EULA。".into());
    }
    let about = jar::about(&folder.game_jar(config)).map_err(|e| format!("不能使用伺服器的 jar（{e}）。"))?;
    let java = java::find(home, &about.java, config.java.as_deref())
        .ok_or_else(|| format!("找不到 Java {}。", about.java.major_version))?;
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
    let _ = write_json(&folder.run_file(), &Running { java: identity });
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
        if !eula(&folder.files(&config)) {
            return Err("還沒有同意 Minecraft 的 EULA。".into());
        }
        let mut listener = Listener::bind(&pipe::name(&folder.id))
            .map_err(|e| format!("不能建立和視窗溝通的管道（{e}）。"))?;
        let phrases = phrases(&folder, &folder.game_jar(&config));
        worlds::sweep(&folder, &config);
        catch_up(&folder, &config);
        let waiting_acts = players::before_start(&folder, &config);

        // 有上限：伺服器輸出太快時讓它等一下，不會一直占用記憶體。
        let (tell, events) = sync_channel(4_096);
        let own = tell.clone();
        let (java, input) = launch(home, &folder, &config, 0, &tell)?;
        // 圖示放不上去時，伺服器照樣要能執行。
        let chosen = tell.clone();
        let tray = tray.then(|| {
            let tip = tip(&config.name, State::Starting);
            Tray::show(&folder.id, &tip, KEEPING, move |choice| _ = chosen.send(Event::Chosen(choice))).ok()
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
            saving: None,
            sending: None,
            not_in_cloud: 0,
            uploaded: Instant::now(),
            autosave_off: false,
            looked: Instant::now(),
            dirty: false,
            stop_after: false,
            lists: Lists::default(),
            touched: [None; 4],
            revision: 0,
            mine: vec![],
            timers: BTreeMap::new(),
            waiting_acts,
            sentences: Sentences::new(&phrases),
            dying: VecDeque::new(),
            death_count: 0,
            phrases,
            run: java.started,
            java,
            input,
            round: 0,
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
        keeper.upload();
        Ok(keeper)
    }

    /// 等待的時間到了，或使用者說現在就重開。
    fn relaunch(&mut self) -> Result<(), String> {
        self.again = None;
        self.round += 1;
        // 等待的時候可能改過設定。
        self.config = self.folder.config().map_err(|e| e.to_string())?;
        worlds::sweep(&self.folder, &self.config);
        self.waiting_acts = players::before_start(&self.folder, &self.config);
        (self.java, self.input) = launch(&self.home, &self.folder, &self.config, self.round, &self.tell)?;
        (self.closing, self.stuck, self.killed, self.autosave_off) = (None, false, false, false);
        (self.ready, self.dirty, self.stop_after) = (None, false, false);
        self.become_(State::Starting);
        Ok(())
    }

    fn stay_awake(&mut self) {
        self.power.set(power::wanted(self.config.awake, self.state, self.players.len()));
    }

    fn work(mut self) {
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
                Err(RecvTimeoutError::Disconnected) => break,
            }
            self.tick();
            if self.closing.is_some_and(|since| since.elapsed() >= self.patience) && !self.stuck {
                self.stuck = true;
                self.announce();
            }
            // Java 結束後再等最後的輸出；它開的程式可能還占著，所以最多等 2 秒。
            if let Some((code, at)) = ended
                && (silent == 2 || at.elapsed() > Duration::from_secs(2))
            {
                (silent, ended) = (0, None);
                if !self.ended(code) {
                    return self.leave();
                }
            }
            if self.state == State::Waiting {
                match self.again {
                    // 使用者說不要重開。
                    None => return self.leave(),
                    Some(at) if at <= Instant::now() => {
                        if let Err(reason) = self.relaunch() {
                            note(&self.folder, What::GaveUp, &reason);
                            return self.leave();
                        }
                    }
                    Some(_) => {}
                }
            }
        }
    }

    /// 每隔一下就看的事：指令等太久、該自動備份了、重送 `save-on`。
    fn tick(&mut self) {
        if let Some((order, _)) = self.waiting.take_if(|(order, since)| since.elapsed() >= order.limit) {
            self.replied(order.goal, Reply::Silence);
        }
        if self.waiting.is_none()
            && let Some(order) = self.orders.pop_front()
        {
            // 送不出去時，等一下就會當成沒有收到確認。
            let _ = self.say(&order.command);
            self.waiting = Some((order, Instant::now()));
        }
        if self.looked.elapsed() < LOOK {
            return;
        }
        self.looked = Instant::now();
        self.watch_lists();
        self.expire();
        self.look_for_places();
        if self.uploaded.elapsed() > Duration::from_secs(3_600) {
            self.upload();
        }
        if self.saving.is_some() {
            self.announce();
        } else if self.state == State::Running {
            if self.autosave_off {
                self.order_save_on();
            } else if due(&self.folder, &self.config, self.dirty) {
                let _ = self.back_up(false);
            }
        }
    }

    /// 在遊戲裡或主控台改過白名單、OP、封鎖時，記下來並通知視窗。
    fn watch_lists(&mut self) {
        let touched = players::touched(&self.folder, &self.config);
        if touched == self.touched {
            return;
        }
        let lists = players::read(&self.folder, &self.config);
        self.mine.retain(|(.., at)| at.elapsed() < Duration::from_secs(10));
        // 第一次只是讀進來。
        if self.revision > 0 {
            for (act, who) in players::changes(&self.lists, &lists) {
                let same = |(kind, name, _): &(Kind, String, Instant)| *kind == act && (name.is_empty() || name.eq_ignore_ascii_case(&who));
                match self.mine.iter().position(same) {
                    Some(at) => _ = self.mine.remove(at),
                    None => players::record(&self.folder, act, &who, false, ""),
                }
            }
        }
        (self.lists, self.touched) = (lists, touched);
        self.revision += 1;
        self.announce();
    }

    /// 有人死了：先記在這裡，查到座標（或查不到）再寫進紀錄。
    fn died(&mut self, text: &str) -> bool {
        let Some((key, args)) = self.sentences.read(text, &self.players) else { return false };
        let player = args[0].clone();
        // 前一次還沒查到，現在查到的會是這一次的位置，所以前一次的座標留空。
        while let Some(at) = self.dying.iter().position(|dying| dying.death.player == player) {
            if let Some(old) = self.dying.remove(at) {
                self.bury(old.death);
            }
        }
        let death = Death { time: now(), player, key, args, text: text.into(), place: None };
        self.dying.push_back(Dying { death, tries: 0, next: Instant::now() });
        self.look_for_places();
        true
    }

    fn look_for_places(&mut self) {
        let asked = |goal: &Goal, player: &str| matches!(goal, Goal::Place(name) if name == player);
        let mut orders = vec![];
        for dying in self.dying.iter_mut().filter(|dying| dying.next <= Instant::now()) {
            let name = &dying.death.player;
            let waiting = self.waiting.as_ref().is_some_and(|(order, _)| asked(&order.goal, name));
            if waiting || self.orders.iter().any(|order| asked(&order.goal, name)) {
                continue;
            }
            dying.tries += 1;
            dying.next = Instant::now() + AGAIN;
            orders.push(Order {
                command: format!("data get entity {name} LastDeathLocation"),
                good: &["commands.data.entity.query"],
                bad: &["commands.data.get.unknown"],
                limit: REPLY,
                goal: Goal::Place(name.clone()),
            });
        }
        self.orders.extend(orders);
    }

    /// 查座標有結果了。`found` 是查到的位置。
    fn located(&mut self, player: &str, found: Option<Place>, gone: bool) {
        let Some(at) = self.dying.iter().position(|dying| dying.death.player == player) else { return };
        // 死亡畫面上可能還查不到，重生後再試。離線了就不必再查。
        if found.is_none() && !gone && self.dying[at].tries < TRIES {
            return;
        }
        if let Some(mut dying) = self.dying.remove(at) {
            dying.death.place = found;
            self.bury(dying.death);
        }
    }

    fn bury(&mut self, death: Death) {
        let _ = journal::append(&deaths::file(&self.folder), &death);
        self.death_count += 1;
        self.announce();
    }

    /// 限時封鎖到期了。
    fn expire(&mut self) {
        if self.state != State::Running {
            return;
        }
        let now = now();
        let over: Vec<String> = self.timers.iter().filter(|(_, until)| **until <= now).map(|(name, _)| name.clone()).collect();
        for name in over {
            // 沒有收到確認時，等一下再試。
            self.timers.insert(name.clone(), now + 30);
            self.act(Act::Pardon { name }, None, false);
        }
    }

    fn act(&mut self, act: Act, asked: Option<(u64, u64)>, waited: bool) {
        let Some((command, good, bad)) = act.command() else { return };
        self.orders.push_back(Order { command, good, bad, limit: REPLY, goal: Goal::Player { act, asked, waited } });
    }

    /// 回答之前收到的要求。
    fn reply_to(&mut self, asked: Option<(u64, u64)>, problem: Option<&str>) {
        if let Some((window, id)) = asked
            && let Some(window) = self.windows.get_mut(&window)
        {
            window.send(encode(&Tell::Answer { id, error: problem.map(str::to_owned) }));
        }
    }

    /// Paper：把設定裡改過的難度送給這個世界的三個維度。
    fn set_difficulty(&mut self) {
        let Some((world, difficulty)) = players::pending_difficulty(&self.folder) else { return };
        let plain = !difficulty.is_empty() && difficulty.bytes().all(|b| b.is_ascii_alphanumeric());
        // 切換到別的世界時先留著，等切換回來。
        if world != self::world(&self.folder, &self.config) || !plain {
            return;
        }
        for dimension in ["overworld", "the_nether", "the_end"] {
            self.orders.push_back(Order {
                command: format!("execute in minecraft:{dimension} run difficulty {difficulty}"),
                good: &["commands.difficulty.success", "commands.difficulty.failure"],
                bad: &[],
                limit: REPLY,
                goal: Goal::Difficulty { last: dimension == "the_end" },
            });
        }
    }

    fn look_at_packs(&mut self, asked: Option<(u64, u64)>) {
        self.orders.push_back(Order {
            command: "datapack list enabled".into(),
            good: &["commands.datapack.list.enabled.success", "commands.datapack.list.enabled.none"],
            bad: &[],
            limit: REPLY,
            goal: Goal::Packs(asked),
        });
    }

    fn change_pack(&mut self, act: packs::Act, asked: Option<(u64, u64)>, waited: bool) {
        if matches!(act, packs::Act::Enable { .. }) {
            // 剛放進資料夾的，伺服器要先重新看一次才認得；列出清單時它會重看。
            self.look_at_packs(None);
        }
        let mut rest = act.commands();
        let command = rest.remove(0);
        let goal = Goal::Pack { act, rest, asked, waited, undoing: None };
        self.orders.push_back(Order { command, good: packs::GOOD, bad: packs::BAD, limit: RELOAD, goal });
    }

    /// 資料包的指令有結果了。
    fn packed(
        &mut self, act: packs::Act, mut rest: Vec<String>, asked: Option<(u64, u64)>, waited: bool,
        undoing: Option<&'static str>, reply: &Reply,
    ) {
        let next = |command: String, rest: Vec<String>, undoing| Order {
            command,
            good: packs::GOOD,
            bad: packs::BAD,
            limit: RELOAD,
            goal: Goal::Pack { act: act.clone(), rest, asked, waited, undoing },
        };
        let problem = match (undoing, reply) {
            (Some(reason), _) => reason,
            (None, Reply::Good) if !rest.is_empty() => {
                let command = rest.remove(0);
                self.orders.push_front(next(command, rest, None));
                return;
            }
            (None, Reply::Good) => "",
            // 停止時放進去的，伺服器啟動時會自己啟用：等著要做的已經達成了。
            (None, Reply::Bad("commands.datapack.enable.failed" | "commands.datapack.disable.failed")) if waited => "",
            (None, Reply::Bad(key)) => explain_pack(key),
            (None, Reply::Silence) => "沒有收到伺服器的確認，請看清單有沒有改變。",
        };
        // 調整順序時已經停用、卻排不進去：照原來的方式再啟用。
        if undoing.is_none() && !problem.is_empty() && matches!(act, packs::Act::Move { .. }) && rest.is_empty() {
            let command = packs::Act::Enable { name: act.name().into() }.commands().remove(0);
            self.orders.push_front(next(command, vec![], Some(problem)));
            return;
        }
        if waited {
            let left = players::pending_packs(&self.folder).into_iter().filter(|other| *other != act).collect();
            let _ = players::set_pending_packs(&self.folder, left);
            if !problem.is_empty() {
                note(&self.folder, What::ActFailed, &format!("資料包 {}：{problem}", act.name()));
            }
        }
        self.reply_to(asked, (!problem.is_empty()).then_some(problem));
        // 不管成不成功，都把伺服器真正的狀態告訴視窗。
        self.look_at_packs(None);
    }

    fn deliver(&mut self, command: &str, version: &str, to: Option<&str>, asked: (u64, u64)) -> Result<(), String> {
        if self.state != State::Running {
            return Err("伺服器還沒啟動完成，或正在關閉。".into());
        }
        if version != self.config.version {
            return Err(format!("指令是 {version} 的，伺服器是 {}。請先把產生器換成同一個版本，檢查過再送。", self.config.version));
        }
        match to {
            Some(name) if !self.players.iter().any(|other| other == name) => return Err("這位玩家現在不在線上。".into()),
            None if self.players.is_empty() => return Err("現在沒有人在線上。".into()),
            _ => {}
        }
        let ready = deliver::prepare(command, to)?;
        let who = to.unwrap_or_default().to_owned();
        self.orders.push_back(Order { command: ready.command, good: ready.good, bad: ready.bad, limit: REPLY, goal: Goal::Deliver { who, asked } });
        Ok(())
    }

    /// 玩家管理的指令有結果了。
    fn acted(&mut self, act: Act, asked: Option<(u64, u64)>, waited: bool, reply: &Reply) {
        let problem = match reply {
            Reply::Good => "",
            Reply::Bad(key) => players::explain(key),
            // 指令送出去了，但不知道結果；以伺服器的檔案為準。
            Reply::Silence => "沒有收到伺服器的確認，請看清單有沒有改變。",
        };
        if matches!(reply, Reply::Good) {
            self.mine.push((act.kind(), act.who().into(), Instant::now()));
            let before = self.timers.clone();
            match &act {
                Act::Ban { name, until: Some(until), .. } => _ = self.timers.insert(name.to_lowercase(), *until),
                Act::Ban { name, .. } | Act::Pardon { name } => _ = self.timers.remove(&name.to_lowercase()),
                _ => {}
            }
            if self.timers != before {
                let _ = players::set_timers(&self.folder, &self.timers);
                // 期限不在遊戲的檔案裡，所以要自己通知視窗。
                self.touched = [None; 4];
            }
        }
        players::record(&self.folder, act.kind(), act.who(), true, problem);
        if waited {
            // 有結果的就不必再送；沒有收到確認的下次啟動再試。
            if !matches!(reply, Reply::Silence) {
                let left = players::pending(&self.folder).into_iter().filter(|other| *other != act).collect();
                let _ = players::set_pending(&self.folder, left);
            }
            if !problem.is_empty() {
                note(&self.folder, What::ActFailed, &format!("{}：{problem}", act.who()));
            }
            self.revision += 1;
            self.announce();
        }
        self.reply_to(asked, (!problem.is_empty()).then_some(problem));
        self.looked = Instant::now().checked_sub(LOOK).unwrap_or(self.looked);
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

    /// 這一次的 Java 結束了。傳回 `true` 是正在等著重開。
    fn ended(&mut self, code: Option<i32>) -> bool {
        for dying in std::mem::take(&mut self.dying) {
            self.bury(dying.death);
        }
        // 期限寫進遊戲的檔案，之後不用 AnvilKit 啟動也會到期。
        let _ = players::write_expiry(&self.folder, &self.config);
        // 備份做到一半就停下來，等它收好自己的檔案；已經做好的繼續放上雲端。
        if let Some(saving) = self.saving.take() {
            saving.cancel.now();
            if let Some(packing) = saving.packing {
                let _ = packing.join();
                self.still_dirty();
            }
            if saving.result.is_none() {
                note(&self.folder, What::BackupFailed, "伺服器在備份途中停止了");
            }
        }
        if let Some((cancel, sending)) = self.sending.take() {
            if !self.reason.is_empty() {
                // Windows 要關機了，下次再放。
                cancel.now();
            }
            let _ = sending.join();
        }
        let code = code.map_or("沒有結束代碼".into(), |code| format!("結束代碼 {code}"));
        let what = match self.state {
            _ if self.killed => What::Killed,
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
        write(&self.folder, what, if what == What::Stopped { self.reason } else { &code }, trouble, mods);
        let _ = fs::remove_file(self.folder.run_file());
        // 還在等回覆的要求不會有結果了。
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
        let Some(wait) = self.next_try(what, trouble) else { return false };
        self.again = Some(Instant::now() + wait);
        self.become_(State::Waiting);
        true
    }

    fn leave(self) {
        // 送完最後的內容再離開：放掉佇列，等寫的執行緒把剩下的寫完。
        let windows = self.windows.into_values().map(|window| window.stream).collect::<Vec<_>>();
        if !windows.is_empty() {
            sleep(Duration::from_millis(200));
        }
    }

    fn output(&mut self, line: &[u8]) {
        let line = String::from_utf8_lossy(line);
        let line = plain(line.trim_end_matches('\r'));
        let parsed = parse(self.core, &line);
        let level = parsed.as_ref().map(|line| line.level);
        if let Some(line) = parsed.filter(|line| line.level == Level::Info) {
            let text = line.text.to_owned();
            self.understand(&text);
        }
        self.number += 1;
        self.bytes += line.len();
        self.lines.push_back(Shown { number: self.number, level, text: line.into_owned() });
        while self.lines.len() > LINES || self.bytes > BYTES {
            let Some(old) = self.lines.pop_front() else { break };
            self.bytes -= old.text.len();
        }
    }

    /// 從系統訊息看狀態。聊天以 `<`、`[` 或 `* ` 開頭，而且要整句相符，所以玩家假裝不了。
    fn understand(&mut self, text: &str) {
        if let Some((order, _)) = &self.waiting {
            let said = |keys: &[&'static str]| keys.iter().copied().find(|key| self.phrases.is(key, text).is_some());
            let reply = match said(order.good) {
                Some(_) => Some(Reply::Good),
                None => said(order.bad).or_else(|| said(&TROUBLES)).map(Reply::Bad),
            };
            // 指令寫錯時的種類很多，但最後一行一定指出錯在哪裡：「…<--[HERE]」。
            let pointed = || self.phrases.text("command.context.here").is_some_and(|here| !here.is_empty() && text.ends_with(here));
            let reply = reply.or_else(|| pointed().then_some(Reply::Bad("command.unknown.argument")));
            if let Some(reply) = reply {
                let goal = order.goal.clone();
                if goal == Goal::List {
                    self.online(text);
                }
                if let Goal::Packs(_) = &goal
                    && let Some(args) = self.phrases.is("commands.datapack.list.enabled.success", text)
                {
                    let enabled = args.last().map(|list| packs::names(list)).unwrap_or_default();
                    self.broadcast(&encode(&Tell::Packs { enabled }), false);
                }
                if let Goal::Place(player) = &goal {
                    let found = self.phrases.is("commands.data.entity.query", text).and_then(|args| deaths::place(args.last()?));
                    let gone = matches!(reply, Reply::Bad("argument.entity.notfound.entity" | "argument.entity.notfound.player"));
                    self.located(&player.clone(), found, gone);
                }
                self.waiting = None;
                self.replied(goal, reply);
                return;
            }
        }
        if self.state == State::Starting && text.starts_with("Done (") {
            self.become_(State::Running);
            note(&self.folder, What::Ready, "");
            self.ready = Some(Instant::now());
            // 接回來的、或在啟動途中就進來的人，用清單核對一次。
            self.orders.push_back(Order { command: "list".into(), good: &["commands.list.players"], bad: &[], limit: REPLY, goal: Goal::List });
            self.timers = players::timers(&self.folder);
            for act in std::mem::take(&mut self.waiting_acts) {
                self.act(act, None, true);
            }
            for act in players::pending_packs(&self.folder) {
                self.change_pack(act, None, true);
            }
            self.set_difficulty();
            if self.config.previous.take().is_some() {
                // 舊的檔案刪不掉也沒關係，只是多占空間。
                let _ = upgrade::settled(&self.folder);
            }
            return;
        }
        if self.phrases.is("commands.stop.stopping", text).is_some() && self.state != State::Stopping {
            self.stopping();
            return;
        }
        for key in ["multiplayer.player.joined", "multiplayer.player.joined.renamed"] {
            if let Some(name) = self.phrases.is(key, text).and_then(|found| player(found.first()?)) {
                if !std::mem::replace(&mut self.dirty, true) {
                    let _ = backup::change(&self.folder, |book| book.dirty = true);
                }
                if !self.players.contains(&name) {
                    self.players.push(name);
                    self.announce();
                }
                return;
            }
        }
        if self.died(text) {
            return;
        }
        if let Some(name) = self.phrases.is("multiplayer.player.left", text).and_then(|found| player(found.first()?)) {
            let before = self.players.len();
            self.players.retain(|other| *other != name);
            if self.players.len() != before {
                self.announce();
            }
        }
    }

    /// `list` 的回覆：最後一個參數是逗號分開的名稱。
    fn online(&mut self, text: &str) {
        let Some(found) = self.phrases.is("commands.list.players", text) else { return };
        let names: Vec<String> = found.last().map(|all| all.split(", ").filter_map(|name| player(&name)).collect()).unwrap_or_default();
        if names != self.players {
            self.players = names;
            self.announce();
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
        }
        self.announce();
    }

    fn status(&self) -> Tell {
        Tell::State(Status {
            state: self.state,
            since: self.since,
            stuck: self.stuck,
            players: self.players.clone(),
            saving: self.saving.as_ref().map(|saving| saving.percent.load(Relaxed)),
            autosave_off: self.autosave_off,
            not_in_cloud: self.not_in_cloud,
            lists: self.revision,
            deaths: self.death_count,
            again: self.again.map_or(0, |at| now() + at.saturating_duration_since(Instant::now()).as_secs()),
        })
    }

    fn announce(&mut self) {
        // 有人進來或離開也會走到這裡。
        self.stay_awake();
        let text = encode(&self.status());
        self.broadcast(&text, true);
    }

    /// 送出還沒送過的行。
    fn broadcast_lines(&mut self) {
        let sent = std::mem::replace(&mut self.sent, self.number);
        if sent == self.number {
            return;
        }
        let lines: Vec<Shown> = self.lines.iter().filter(|line| line.number > sent).cloned().collect();
        // 一則訊息有長度上限，所以分批。
        for lines in lines.chunks(64) {
            self.broadcast(&encode(&Tell::Lines { lines: lines.to_vec() }), false);
        }
    }

    fn broadcast(&mut self, text: &str, limited: bool) {
        for window in self.windows.values_mut().filter(|window| window.greeted && (limited || !window.limited)) {
            window.send(text.into());
        }
    }

    fn visit(&mut self, event: Event) {
        match event {
            Event::Joined(number, stream) => {
                let (out, queue) = sync_channel::<String>(QUEUE);
                let writer = stream.clone();
                thread::spawn(move || {
                    for text in queue {
                        if (&writer).write_all(text.as_bytes()).is_err() {
                            break;
                        }
                    }
                });
                self.windows.insert(number, Window { stream, out, greeted: false, limited: false, deaf: false });
            }
            Event::Left(number) => _ = self.windows.remove(&number),
            // 沒有視窗可以說明，所以做不到就算了：伺服器正在結束。
            Event::Chosen(Choice::Stop) => _ = self.stop(),
            Event::Chosen(Choice::Leaving) => {
                if self.state != State::Stopping {
                    self.reason = "Windows 要登出或關機";
                }
                let _ = self.stop();
            }
            Event::Packed(result) => {
                self.still_dirty();
                if let Some(saving) = &mut self.saving {
                    saving.packing = None;
                    saving.result = Some(match result {
                        Ok(saved) => Ok(saved.file),
                        Err(e) if backup::is_cancelled(&e) => Err("取消了".into()),
                        Err(e) if e.kind() == io::ErrorKind::StorageFull => Err("放備份的磁碟空間不夠".into()),
                        Err(e) => Err(e.to_string()),
                    });
                    self.order_save_on();
                }
            }
            Event::Settled(left, reason) => {
                self.sending = None;
                self.not_in_cloud = left;
                if let Some(reason) = reason {
                    note(&self.folder, What::CloudFailed, &reason);
                }
                self.announce();
            }
            Event::Chosen(Choice::Open) => {
                if let Ok(exe) = std::env::current_exe() {
                    let _ = detach(&exe, &[]);
                }
            }
            Event::Said(number, text) => {
                let answers = serde_json::from_str::<Ask>(&text).ok().and_then(|ask| self.answer(number, ask));
                match (answers, self.windows.get_mut(&number)) {
                    (Some(answers), Some(window)) => answers.iter().for_each(|answer| window.send(encode(answer))),
                    // 不照規矩的連線直接關掉，後面說的都不算。
                    (None, Some(window)) => {
                        window.stream.close();
                        self.windows.remove(&number);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// `None` 是不照規矩，要關掉這條連線。
    fn answer(&mut self, number: u64, ask: Ask) -> Option<Vec<Tell>> {
        let window = self.windows.get_mut(&number)?;
        if let Ask::Hello { protocol, run, after, .. } = ask {
            if std::mem::replace(&mut window.greeted, true) {
                return None;
            }
            window.limited = protocol != PROTOCOL;
            let limited = window.limited;
            let mine = self.run;
            let app = env!("CARGO_PKG_VERSION").into();
            let mut answers = vec![Tell::Hello { protocol: PROTOCOL, app, run: mine }, self.status()];
            if !limited {
                // 最大的數字是「不要主控台」，只看一眼狀態時用。
                let after = if run == mine || after == u64::MAX { after } else { 0 };
                let lines: Vec<Shown> = self.lines.iter().filter(|line| line.number > after).cloned().collect();
                answers.extend(lines.chunks(64).map(|lines| Tell::Lines { lines: lines.to_vec() }));
            }
            return Some(answers);
        }
        if !window.greeted {
            return None;
        }
        let limited = window.limited;
        let (id, result) = match ask {
            Ask::State { id } => return Some(vec![self.status(), Tell::Answer { id, error: None }]),
            Ask::Stop { id } => (id, self.stop()),
            Ask::Command { id, .. } | Ask::Kill { id, .. } | Ask::Backup { id } | Ask::CancelBackup { id } | Ask::Player { id, .. } | Ask::Restart { id }
            | Ask::Packs { id } | Ask::Pack { id, .. } | Ask::Deliver { id, .. }
                if limited =>
            {
                (id, Err("這個伺服器是另一個版本的 AnvilKit 開啟的，只能看狀態和停止。".into()))
            }
            Ask::Command { id, text } => (id, self.command(&text)),
            Ask::Kill { id, sure } => (id, self.kill(sure)),
            Ask::Backup { id } => (id, self.back_up(true)),
            Ask::Packs { id } | Ask::Pack { id, .. } if self.state != State::Running => (id, Err("伺服器還沒啟動完成，或正在關閉。".into())),
            Ask::Packs { id } => {
                self.look_at_packs(Some((number, id)));
                return Some(vec![]);
            }
            Ask::Pack { id, act } => match act.check() {
                Ok(()) => {
                    self.change_pack(act, Some((number, id)), false);
                    return Some(vec![]);
                }
                Err(reason) => (id, Err(reason)),
            },
            Ask::Deliver { id, command, version, to } => match self.deliver(&command, &version, to.as_deref(), (number, id)) {
                Ok(()) => return Some(vec![]),
                Err(reason) => (id, Err(reason)),
            },
            Ask::Restart { id } => match &mut self.again {
                Some(at) => {
                    *at = Instant::now();
                    (id, Ok(()))
                }
                None => (id, Err("伺服器沒有在等著重開。".into())),
            },
            Ask::Player { id, act } => match self.can_act(&act) {
                Ok(()) => {
                    // 伺服器回覆之後才回答，見 `acted`。
                    self.act(act, Some((number, id)), false);
                    return Some(vec![]);
                }
                Err(reason) => (id, Err(reason)),
            },
            Ask::CancelBackup { id } => {
                if let Some(saving) = &self.saving {
                    saving.cancel.now();
                }
                (id, Ok(()))
            }
            Ask::Hello { .. } => return None,
        };
        Some(vec![Tell::Answer { id, error: result.err() }])
    }

    fn stop(&mut self) -> Result<(), String> {
        if self.state == State::Stopping {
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
        } else {
            self.say("stop")?;
        }
        self.stopping();
        Ok(())
    }

    fn can_act(&self, act: &Act) -> Result<(), String> {
        act.check()?;
        if self.state != State::Running {
            return Err("伺服器還沒啟動完成，或正在關閉。".into());
        }
        if act.command().is_none() {
            return Err("OP 的等級要在伺服器停止時才能改。".into());
        }
        Ok(())
    }

    /// 執行中備份：停下自動存檔 → 全部寫進磁碟 → 壓縮 → 恢復自動存檔。
    fn back_up(&mut self, manual: bool) -> Result<(), String> {
        if self.state != State::Running {
            return Err("伺服器執行中才能這樣備份。".into());
        }
        if self.saving.is_some() {
            return Err("正在備份，請等它完成。".into());
        }
        // 沒有語言檔就認不出回覆，不能確定自動存檔有沒有恢復。
        if !self.phrases.has("commands.save.success") {
            return Err("讀不到遊戲的語言檔，不能在執行中備份。請先停止伺服器再備份。".into());
        }
        self.saving = Some(Saving { manual, cancel: Cancel::default(), percent: Arc::default(), packing: None, result: None });
        self.orders.push_back(Order {
            command: "save-off".into(),
            good: &["commands.save.disabled", "commands.save.alreadyOff"],
            bad: &[],
            limit: REPLY,
            goal: Goal::SaveOff,
        });
        self.announce();
        Ok(())
    }

    fn order_save_on(&mut self) {
        self.orders.push_back(Order {
            command: "save-on".into(),
            good: &["commands.save.enabled", "commands.save.alreadyOn"],
            bad: &[],
            limit: REPLY,
            goal: Goal::SaveOn,
        });
    }

    fn replied(&mut self, goal: Goal, reply: Reply) {
        let goal = match goal {
            Goal::List => return,
            Goal::Difficulty { last } => {
                // 沒有收到回覆就留著，下次啟動再送。
                if last && matches!(reply, Reply::Good) {
                    let _ = players::set_pending_difficulty(&self.folder, None);
                }
                return;
            }
            // 有回覆的在 `understand` 處理過了；這裡只剩沒有回覆的。
            Goal::Place(player) => {
                if matches!(reply, Reply::Silence) {
                    self.located(&player, None, false);
                }
                return;
            }
            Goal::Player { act, asked, waited } => return self.acted(act, asked, waited, &reply),
            Goal::Packs(asked) => {
                let problem = matches!(reply, Reply::Silence).then_some("沒有收到伺服器的回答。");
                return self.reply_to(asked, problem);
            }
            Goal::Pack { act, rest, asked, waited, undoing } => return self.packed(act, rest, asked, waited, undoing, &reply),
            Goal::Deliver { who, asked } => {
                let problem = match &reply {
                    Reply::Good => "",
                    Reply::Bad(key) => deliver::explain(key),
                    Reply::Silence => "沒有收到伺服器的確認，請到遊戲裡或主控台看看。",
                };
                players::record(&self.folder, Kind::Deliver, &who, true, problem);
                return self.reply_to(Some(asked), (!problem.is_empty()).then_some(problem));
            }
            other => other,
        };
        let Some(saving) = &mut self.saving else {
            // 備份之外只會重送 `save-on`。
            if goal == Goal::SaveOn && matches!(reply, Reply::Good) {
                self.autosave_off = false;
                self.announce();
            }
            return;
        };
        let stopped = saving.cancel.is();
        match (goal, reply) {
            (Goal::SaveOff, Reply::Good) if !stopped => self.orders.push_back(Order {
                command: "save-all flush".into(),
                good: &["commands.save.success"],
                bad: &["commands.save.failed"],
                limit: FLUSH,
                goal: Goal::SaveAll,
            }),
            (Goal::SaveAll, Reply::Good) if !stopped => self.pack(),
            (Goal::SaveOff | Goal::SaveAll, reply) => {
                saving.result = Some(Err(match reply {
                    _ if stopped => "取消了".into(),
                    Reply::Bad(_) => "伺服器說沒有存檔成功，磁碟空間可能不夠".into(),
                    _ => "伺服器沒有確認存檔".into(),
                }));
                self.order_save_on();
            }
            (Goal::SaveOn, reply) => {
                self.autosave_off = !matches!(reply, Reply::Good);
                self.saved();
            }
            _ => {}
        }
    }

    /// 在另一個執行緒壓縮，主控台照常收。
    fn pack(&mut self) {
        let Some(saving) = &mut self.saving else { return };
        let (folder, config, tell) = (self.folder.clone(), self.config.clone(), self.tell.clone());
        let (manual, cancel, percent) = (saving.manual, saving.cancel.clone(), saving.percent.clone());
        // 還在線上的人會繼續改變世界；沒有人時，下一位進來才算。
        self.dirty = !self.players.is_empty();
        saving.packing = Some(thread::spawn(move || {
            let world = world(&folder, &config);
            let progress = |done: u64, total: u64| percent.store((done * 100 / total.max(1)) as u8, Relaxed);
            let result = backup::save(&folder, &config, &world, manual, false, &backup::fallback(), &cancel, &progress);
            let _ = tell.send(Event::Packed(result));
        }));
    }

    /// 做完的備份會清掉「有人玩過」的記號。壓縮時還在線上、途中進來過的人沒有算進去，所以要補記。
    fn still_dirty(&self) {
        if self.dirty {
            let _ = backup::change(&self.folder, |book| book.dirty = true);
        }
    }

    /// 自動存檔恢復之後：記下結果，再放上雲端、刪掉舊的。
    fn saved(&mut self) {
        let Some(saving) = self.saving.take() else { return };
        match saving.result {
            Some(Ok(file)) => {
                note(&self.folder, What::BackedUp, &file);
                self.settle();
            }
            Some(Err(reason)) => {
                // 自動備份失敗時，等下一次排定的時間，不要一直重試。
                if !saving.manual {
                    let _ = backup::change(&self.folder, |book| book.last = now());
                }
                note(&self.folder, What::BackupFailed, &reason);
            }
            None => {}
        }
        if std::mem::take(&mut self.stop_after) {
            let _ = self.say("stop");
            self.closing = Some(Instant::now());
        }
        self.announce();
    }

    /// 選了 Google 時，交給另一個程序上傳，伺服器停止或重開都不影響它。
    fn upload(&mut self) {
        self.uploaded = Instant::now();
        let done = std::env::current_exe().and_then(|exe| uploader::start(&self.folder, &exe));
        if let Err(e) = done {
            note(&self.folder, What::CloudFailed, &format!("不能開始上傳（{e}）"));
        }
    }

    fn settle(&mut self) {
        self.upload();
        if self.sending.is_some() {
            return;
        }
        let (folder, plan, tell) = (self.folder.clone(), self.config.backup.clone(), self.tell.clone());
        let cancel = Cancel::default();
        let mine = cancel.clone();
        let work = thread::spawn(move || {
            let (left, reason) = backup::send(&folder, &plan, &mine);
            let _ = backup::prune(&folder, &plan);
            let _ = tell.send(Event::Settled(left, reason));
        });
        self.sending = Some((cancel, work));
    }

    fn command(&mut self, text: &str) -> Result<(), String> {
        if self.state == State::Waiting {
            return Err("伺服器當掉了，正在等著重開。".into());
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
        if text == "stop" { self.stop() } else { self.say(text) }
    }

    fn say(&self, line: &str) -> Result<(), String> {
        self.input.send(format!("{line}\n")).map_err(|_| "伺服器已經不收指令了。".into())
    }

    fn kill(&mut self, sure: bool) -> Result<(), String> {
        if !sure || !self.stuck {
            return Err("先等伺服器自己關閉。".into());
        }
        self.killed = true;
        self.java.end().map(|_| ()).map_err(|e| format!("沒有結束（{e}）。"))
    }
}

impl Window {
    fn send(&mut self, text: String) {
        if self.deaf {
            return;
        }
        match self.out.try_send(text) {
            Ok(()) => {}
            // 視窗沒有在收：斷線，讓它重新連上來接著收。
            Err(TrySendError::Full(_)) => {
                self.deaf = true;
                self.stream.close();
            }
            // 視窗已經離開。它送出的還沒讀完，所以不關。
            Err(TrySendError::Disconnected(_)) => self.deaf = true,
        }
    }
}

/// 目前使用的世界。
pub fn world(folder: &Folder, config: &Config) -> String {
    let text = fs::read(folder.files(config).join("server.properties")).unwrap_or_default();
    let properties = Properties::parse(&text);
    properties.get("level-name").filter(|name| !name.is_empty()).unwrap_or("world").into()
}

/// 該自動備份了，而且上次備份之後有人進來過。`played`：這次執行中有人進來過，檔案寫不進去時也算。
fn due(folder: &Folder, config: &Config, played: bool) -> bool {
    let book = backup::book(folder);
    let now = now();
    // 時鐘往回調過：從現在重新算，否則要等很久才會再備份。
    if book.last > now {
        let _ = backup::change(folder, |book| book.last = now);
        return false;
    }
    (played || book.dirty) && schedule::due(&config.backup, book.last, now)
}

/// 上次停止之後錯過了自動備份，就在啟動之前補做。做不成也照樣啟動，並記下原因。
fn catch_up(folder: &Folder, config: &Config) {
    if !due(folder, config, false) {
        return;
    }
    let (world, cancel) = (world(folder, config), Cancel::default());
    if !folder.files(config).join(&world).join("level.dat").exists() {
        return;
    }
    match backup::save(folder, config, &world, false, false, &backup::fallback(), &cancel, &|_, _| {}) {
        Ok(saved) => {
            note(folder, What::BackedUp, &saved.file);
            backup::send(folder, &config.backup, &cancel);
            let _ = backup::prune(folder, &config.backup);
        }
        Err(e) => note(folder, What::BackupFailed, &e.to_string()),
    }
}

fn explain_pack(key: &str) -> &'static str {
    match key {
        "commands.datapack.enable.failed" => "已經啟用了。",
        "commands.datapack.disable.failed" => "本來就沒有啟用。",
        "commands.datapack.unknown" => "伺服器找不到這個資料包，內容可能有錯。",
        "commands.datapack.enable.failed.no_flags" => "這個資料包需要世界在建立時就打開的實驗功能。",
        "commands.datapack.disable.failed.feature" => "世界需要這個資料包，不能停用。",
        _ => "伺服器說沒有做到，原因請看主控台。",
    }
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

/// 只接受合法的玩家名稱。
fn player(name: &&str) -> Option<String> {
    let valid = (1..=16).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    valid.then(|| (*name).to_owned())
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
        line.extend(&part[..part.len().min(WIDTH.saturating_sub(line.len()))]);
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

fn hear(number: u64, stream: &Stream, tell: &SyncSender<Event>) {
    let mut input = BufReader::new(stream);
    while let Ok(Some(line)) = read_line(&mut input) {
        if tell.send(Event::Said(number, line)).is_err() {
            return;
        }
    }
    stream.close();
    let _ = tell.send(Event::Left(number));
}

/// 語言檔從 `server.jar` 讀一次就存起來，之後不必再打開幾十 MB 的 jar。
fn phrases(folder: &Folder, jar: &std::path::Path) -> Phrases {
    let wanted = |key: &str| ["multiplayer.player.", "commands.", "command.", "argument.", "death."].iter().any(|start| key.starts_with(start));
    let cache = folder.lang_file();
    let text = fs::read(&cache).or_else(|_| -> io::Result<Vec<u8>> {
        let text = lang::read(jar)?;
        let _ = write_file(&cache, &text);
        Ok(text)
    });
    // 讀不到時主控台照樣能用，只是看不出玩家。
    text.ok().and_then(|text| Phrases::read(&text, wanted).ok()).unwrap_or_default()
}
