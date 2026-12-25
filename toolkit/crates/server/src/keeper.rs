//! 保管程序：`anvilkit.exe server run <編號>`（計畫 4.1、4.2）。
//!
//! 一個伺服器一個，沒有視窗。它啟動 Java、收主控台的內容、送指令；視窗關掉後照樣執行。
//! **不自動強制結束 Java**：關閉太久時只說明，由使用者確認。

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, TrySendError, channel, sync_channel};
use std::thread::{self, sleep};
use std::time::{Duration, Instant};

use anvilkit_component::{CREATE_NO_WINDOW, Home};
use serde::{Deserialize, Serialize};

use crate::console::{Core, Level, parse, plain};
use crate::folder::{Config, Folder, SERVER_JAR, Servers, write_file, write_json};
use crate::journal::{self, now};
use crate::message::{Ask, PROTOCOL, Shown, State, Status, Tell, encode};
use crate::phrases::Phrases;
use crate::pipe::{self, Listener, Stream, read_line};
use crate::process::{Identity, detach};
use crate::tray::{Choice, Tray};
use crate::trouble::{self, Trouble};
use crate::{jar, java, lang};

/// 主控台留多少；更早的看伺服器自己的 `logs/`。
const LINES: usize = 2_000;
const BYTES: usize = 4 << 20;
/// 一行最長多少位元組，超過的部分不顯示。
const WIDTH: usize = 8 << 10;
/// 當掉或啟動失敗時留下最後幾行。
const LAST: usize = 50;
/// 關閉多久之後才能強制結束。
const PATIENCE: Duration = Duration::from_secs(60);
/// 一個視窗最多欠幾則；它不收的話就斷線，讓它重新連上來接。
const QUEUE: usize = 1_024;

/// 測試與開發用：比較短的等待時間（毫秒）。發佈版沒有。
#[cfg(debug_assertions)]
pub const PATIENCE_ENV: &str = "ANVILKIT_SERVER_PATIENCE";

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
    #[serde(other)]
    Unknown,
}

pub fn note(folder: &Folder, what: What, detail: &str) {
    write(folder, what, detail, None);
}

fn write(folder: &Folder, what: What, detail: &str, trouble: Option<Trouble>) {
    // 寫不進去時（例如磁碟滿了）伺服器照樣要能執行。
    let _ = journal::append(&folder.events(), &Happened { time: now(), what, detail: detail.into(), trouble });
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
    /// 標準輸出和錯誤輸出各送一次。
    Silent,
    Ended(Option<i32>),
    Joined(u64, Stream),
    Said(u64, String),
    Left(u64),
    /// 工作列的圖示。
    Chosen(Choice),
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
    folder: Folder,
    core: Core,
    phrases: Phrases,
    java: Identity,
    input: Sender<String>,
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

impl Keeper {
    fn start(home: &Home, folder: Folder, config: Config, tray: bool) -> Result<Self, String> {
        let files = folder.files(&config);
        // 全部的啟動都經過這裡，所以沒有同意 EULA 就不可能執行 Java。
        if !eula(&files) {
            return Err("還沒有同意 Minecraft 的 EULA。".into());
        }
        let about = jar::about(&folder.jar(&config)).map_err(|e| format!("不能使用伺服器的 jar（{e}）。"))?;
        let java = java::find(home, &about.java, config.java.as_deref())
            .ok_or_else(|| format!("找不到 Java {}。", about.java.major_version))?;
        let mut listener = Listener::bind(&pipe::name(&folder.id))
            .map_err(|e| format!("不能建立和視窗溝通的管道（{e}）。"))?;
        let phrases = phrases(&folder, &folder.jar(&config));

        let mut child = Command::new(&java)
            .arg(format!("-Xmx{}M", config.memory_mb))
            // Windows 預設用系統的編碼，中文會變成亂碼。
            .args(["-Dfile.encoding=UTF-8", "-Dstdin.encoding=UTF-8", "-Dstdout.encoding=UTF-8"])
            .args(["-Dstderr.encoding=UTF-8", "-jar", config.jar.as_deref().unwrap_or(SERVER_JAR), "--nogui"])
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
        note(&folder, What::Started, &config.version);

        // 有上限：伺服器輸出太快時讓它等一下，不會一直占用記憶體。
        let (tell, events) = sync_channel(4_096);
        for output in [child.stdout.take().map(boxed), child.stderr.take().map(boxed)].into_iter().flatten() {
            let tell = tell.clone();
            thread::spawn(move || listen(output, &tell));
        }
        let input = feed(child.stdin.take());
        // 圖示放不上去時，伺服器照樣要能執行。
        let chosen = tell.clone();
        let tray = tray.then(|| {
            let tip = tip(&config.name, State::Starting);
            Tray::show(&folder.id, &tip, move |choice| _ = chosen.send(Event::Chosen(choice))).ok()
        });
        let ended = tell.clone();
        thread::spawn(move || ended.send(Event::Ended(child.wait().ok().and_then(|status| status.code()))));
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

        Ok(Self {
            folder,
            core: config.core,
            phrases,
            java: identity,
            input,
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
            name: config.name,
            tray: tray.flatten(),
            reason: "",
        })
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
                            Event::Silent => silent += 1,
                            Event::Ended(code) => ended = Some((code, Instant::now())),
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
            if self.closing.is_some_and(|since| since.elapsed() >= self.patience) && !self.stuck {
                self.stuck = true;
                self.announce();
            }
            // Java 結束後再等最後的輸出；它開的程式可能還占著，所以最多等 2 秒。
            if let Some((code, at)) = ended
                && (silent == 2 || at.elapsed() > Duration::from_secs(2))
            {
                return self.finish(code);
            }
        }
    }

    fn finish(self, code: Option<i32>) {
        let code = code.map_or("沒有結束代碼".into(), |code| format!("結束代碼 {code}"));
        let what = match self.state {
            _ if self.killed => What::Killed,
            State::Stopping => What::Stopped,
            State::Starting => What::Failed,
            _ => What::Crashed,
        };
        let mut trouble = None;
        if matches!(what, What::Failed | What::Crashed) {
            let last: Vec<&str> = self.lines.iter().rev().take(LAST).map(|line| line.text.as_str()).collect();
            let last: Vec<&str> = last.into_iter().rev().collect();
            // 看不出原因時，畫面會附上這幾行。
            let _ = write_file(&self.folder.last_lines(), last.join("\n").as_bytes());
            trouble = (what == What::Failed).then(|| trouble::find(last));
        }
        write(&self.folder, what, if what == What::Stopped { self.reason } else { &code }, trouble);
        let _ = fs::remove_file(self.folder.run_file());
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
        if self.state == State::Starting && text.starts_with("Done (") {
            self.become_(State::Running);
            note(&self.folder, What::Ready, "");
            return;
        }
        if self.phrases.is("commands.stop.stopping", text).is_some() && self.state != State::Stopping {
            self.stopping();
            return;
        }
        for key in ["multiplayer.player.joined", "multiplayer.player.joined.renamed"] {
            if let Some(name) = self.phrases.is(key, text).and_then(|found| player(found.first()?)) {
                if !self.players.contains(&name) {
                    self.players.push(name);
                    self.announce();
                }
                return;
            }
        }
        if let Some(name) = self.phrases.is("multiplayer.player.left", text).and_then(|found| player(found.first()?)) {
            let before = self.players.len();
            self.players.retain(|other| *other != name);
            if self.players.len() != before {
                self.announce();
            }
        }
    }

    fn stopping(&mut self) {
        self.closing = Some(Instant::now());
        self.become_(State::Stopping);
    }

    fn become_(&mut self, state: State) {
        self.state = state;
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
        })
    }

    fn announce(&mut self) {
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
            let mine = self.java.started;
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
            Ask::Command { id, .. } | Ask::Kill { id, .. } if limited => {
                (id, Err("這個伺服器是另一個版本的 AnvilKit 開啟的，只能看狀態和停止。".into()))
            }
            Ask::Command { id, text } => (id, self.command(&text)),
            Ask::Kill { id, sure } => (id, self.kill(sure)),
            Ask::Hello { .. } => return None,
        };
        Some(vec![Tell::Answer { id, error: result.err() }])
    }

    fn stop(&mut self) -> Result<(), String> {
        if self.state != State::Stopping {
            self.say("stop")?;
            self.stopping();
        }
        Ok(())
    }

    fn command(&mut self, text: &str) -> Result<(), String> {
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

fn tip(name: &str, state: State) -> String {
    let state = match state {
        State::Starting => "啟動中",
        State::Stopping => "關閉中",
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
fn listen(output: Box<dyn Read + Send>, tell: &SyncSender<Event>) {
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
    let _ = tell.send(Event::Silent);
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
    let wanted = |key: &str| ["multiplayer.player.", "commands.", "death."].iter().any(|start| key.starts_with(start));
    let cache = folder.lang_file();
    let text = fs::read(&cache).or_else(|_| -> io::Result<Vec<u8>> {
        let text = lang::read(jar)?;
        let _ = write_file(&cache, &text);
        Ok(text)
    });
    // 讀不到時主控台照樣能用，只是看不出玩家。
    text.ok().and_then(|text| Phrases::read(&text, wanted).ok()).unwrap_or_default()
}
