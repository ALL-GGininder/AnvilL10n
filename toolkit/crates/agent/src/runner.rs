//! 背景執行：啟動 `claude -p`，一段接一段，直到這個階段做完。

use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use anvilkit_component::{Home, Kind, Task};
use serde::Serialize;

use crate::claude::{self, BACKGROUND, NO_MEMORY, limits, write_config};
use crate::events::{Ending, Event, Reader, Reason, Trouble, without_result};
use crate::job::Job;
use crate::prompts;
use crate::{BUSY, Order, Turn, folder};

/// 多久沒有任何事件就當成卡住。
const SILENCE: Duration = Duration::from_secs(600);
/// 停止後最多等多久，讓程序結束、檔案放開。
const END_LIMIT: Duration = Duration::from_secs(5);
/// `stderr` 只留最後這麼多。
const KEEP: usize = 8 << 10;

/// 正在翻譯的情形。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Active {
    pub kind: Kind,
    /// 專案資料夾的名稱。
    pub workspace: String,
    pub task: Task,
    /// 已經交回、檢查合格的筆數。
    pub accepted: usize,
    /// 服務忙碌，正在等待重試。
    pub retrying: bool,
}

/// 上一次的結果。`serial` 每次不同，介面才知道是不是看過了。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    pub serial: u64,
    pub kind: Kind,
    pub workspace: String,
    pub task: Task,
    pub accepted: usize,
    pub outcome: Outcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Outcome {
    Done,
    Stopped,
    /// 翻其他文字時又有名稱要先處理。
    Back,
    /// 一整段都沒有交回合格的譯文；再試也只是多用額度。
    NoProgress,
    Failed { reason: Reason, message: String },
}

#[derive(Default)]
struct Now {
    active: Option<Active>,
    last: Option<Report>,
    serial: u64,
    stop: bool,
    /// 正在執行的 `claude`。
    job: Option<Arc<Job>>,
}

#[derive(Default)]
struct Shared {
    now: Mutex<Now>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct Runner {
    home: Home,
    /// 主程式的位置，`mcp.json` 要寫。
    server: PathBuf,
    silence: Duration,
    shared: Arc<Shared>,
}

impl Runner {
    pub fn new(home: Home, server: PathBuf) -> Self {
        Self { home, server, silence: SILENCE, shared: Arc::default() }
    }

    /// 測試用：縮短「沒有回應」的時間。
    pub fn with_silence(self, silence: Duration) -> Self {
        Self { silence, ..self }
    }

    pub fn state(&self) -> (Option<Active>, Option<Report>) {
        let now = self.shared.lock();
        (now.active.clone(), now.last.clone())
    }

    /// 開始翻一個階段，馬上回來；經過用 `state` 看。錯誤是給人看的原因。
    pub fn start(&self, program: PathBuf, order: Order) -> Result<(), String> {
        let task = order.task.ok_or("沒有指定要翻的階段")?;
        let mut now = self.shared.lock();
        if now.active.is_some() {
            return Err(BUSY.into());
        }
        let turn = Turn::take(&self.home)?;
        write_config(&self.home, &self.server, &order)?;
        let workspace = order.at.file_name().unwrap_or_default().to_string_lossy().into_owned();
        now.active = Some(Active { kind: order.kind, workspace, task, accepted: 0, retrying: false });
        now.stop = false;
        drop(now);
        let work = Work {
            program,
            folder: folder(&self.home),
            server: format!("anvilkit-{}", order.kind.name()),
            log: self.home.open_log("agent"),
            silence: self.silence,
            shared: self.shared.clone(),
            order,
            task,
        };
        thread::spawn(move || work.run(turn));
        Ok(())
    }

    /// 停止，並等到程序結束、檔案都放開。沒有在執行時馬上回來。
    pub fn stop(&self) -> Result<(), String> {
        let mut now = self.shared.lock();
        now.stop = true;
        if let Some(job) = &now.job {
            job.end();
        }
        let (now, late) = self
            .shared
            .changed
            .wait_timeout_while(now, END_LIMIT + Duration::from_secs(1), |now| now.active.is_some())
            .unwrap_or_else(PoisonError::into_inner);
        drop(now);
        if late.timed_out() { Err("Claude Code 沒有在 5 秒內結束。請稍候再試一次。".into()) } else { Ok(()) }
    }
}

struct Work {
    program: PathBuf,
    folder: PathBuf,
    /// MCP 伺服器的名稱。
    server: String,
    order: Order,
    task: Task,
    log: Option<File>,
    silence: Duration,
    shared: Arc<Shared>,
}

/// 一段執行的結果。
enum Segment {
    /// 離開了要做的階段；內容是新的階段。
    Left(String),
    Ended(Ending),
    Stopped,
}

impl Work {
    fn run(mut self, turn: Turn) {
        let outcome = self.work();
        self.note(&format!("結束：{}", serde_json::to_value(&outcome).unwrap_or_default()["kind"]));
        // 先放開 lock，看到「結束」的人才能馬上再開始。
        drop(turn);
        let mut now = self.shared.lock();
        now.serial += 1;
        now.job = None;
        if let Some(Active { kind, workspace, task, accepted, .. }) = now.active.take() {
            now.last = Some(Report { serial: now.serial, kind, workspace, task, accepted, outcome });
        }
        self.shared.changed.notify_all();
    }

    fn work(&mut self) -> Outcome {
        self.note(&format!("開始：{}", self.task.stage()));
        loop {
            let before = self.accepted();
            let segment = match self.segment() {
                Ok(segment) => segment,
                Err(trouble) => Segment::Ended(Ending::Failed(trouble)),
            };
            match segment {
                Segment::Stopped => return Outcome::Stopped,
                Segment::Left(stage) => {
                    let done = self.task == Task::Names || stage == "done";
                    return if done { Outcome::Done } else { Outcome::Back };
                }
                // 每一段至少多一筆合格的譯文才接續，所以一定會結束。
                Segment::Ended(Ending::Turns | Ending::Finished) if self.accepted() > before => self.note("接續"),
                Segment::Ended(Ending::Turns | Ending::Finished) => return Outcome::NoProgress,
                Segment::Ended(Ending::Failed(trouble)) => {
                    self.note(&format!("錯誤：{:?}", trouble.reason));
                    return Outcome::Failed { reason: trouble.reason, message: trouble.message() };
                }
            }
        }
    }

    fn accepted(&self) -> usize {
        self.shared.lock().active.as_ref().map_or(0, |active| active.accepted)
    }

    /// 只寫事件的種類和工具名稱，不寫地圖的文字，也不寫 `claude` 說的話。
    fn note(&mut self, line: &str) {
        if let Some(log) = &mut self.log {
            let _ = writeln!(log, "{line}");
        }
    }

    /// 全新的一次對話。
    fn segment(&mut self) -> Result<Segment, Trouble> {
        let mut command = claude::command(&self.program);
        command.args(BACKGROUND).args(limits(&self.order)).current_dir(&self.folder).env(NO_MEMORY.0, NO_MEMORY.1);
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let (mut child, job) = {
            // 拿著鎖啟動：停止之後不會又開起來，停止時也一定看得到它。
            let mut now = self.shared.lock();
            if now.stop {
                return Ok(Segment::Stopped);
            }
            let (child, job) = Job::spawn(&mut command).map_err(|e| cannot_run(&self.program, &e))?;
            let job = Arc::new(job);
            now.job = Some(job.clone());
            (child, job)
        };
        let prompt = prompts::background(self.order.kind, self.task);
        let mut stdin = child.stdin.take().expect("已設定 piped");
        // 它沒讀就結束時會失敗，原因看後面的結果。
        let _ = stdin.write_all(prompt.as_bytes());
        drop(stdin);
        let stdout = child.stdout.take().expect("已設定 piped");
        let (send, lines) = channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).split(b'\n').map_while(Result::ok) {
                if send.send(line).is_err() {
                    break;
                }
            }
        });
        let stderr = child.stderr.take().expect("已設定 piped");
        let said = thread::spawn(move || tail(stderr));

        let mut reader = Reader::default();
        let segment = loop {
            let events = match lines.recv_timeout(self.silence) {
                Ok(line) => reader.read(&line, &self.server),
                Err(RecvTimeoutError::Timeout) => break Some(Segment::Ended(Ending::Failed(Trouble::new(Reason::Silent, "")))),
                Err(RecvTimeoutError::Disconnected) => break None,
            };
            if let Some(segment) = events.into_iter().find_map(|event| self.follow(event)) {
                break Some(segment);
            }
        };
        job.end();
        let _ = child.wait();
        let gone = job.wait(END_LIMIT);
        let said = said.join().unwrap_or_default();
        self.shared.lock().job = None;
        if self.shared.lock().stop {
            return Ok(Segment::Stopped);
        }
        if !gone {
            return Err(Trouble::new(Reason::Other, "程序沒有在 5 秒內結束"));
        }
        segment.ok_or_else(|| without_result(&said))
    }

    /// 記下經過；要結束這一段時回傳結果。
    fn follow(&mut self, event: Event) -> Option<Segment> {
        let retrying = event == Event::Retrying;
        if let Some(active) = &mut self.shared.lock().active {
            active.retrying = retrying;
            if let Event::Answer { accepted, .. } = &event {
                active.accepted += accepted;
            }
        }
        match event {
            Event::Answer { tool, stage, accepted } => {
                self.note(&format!("{tool}：收下 {accepted}，階段 {}", stage.as_deref().unwrap_or("沒有")));
                let working = ["next_batch", "submit_translations"].contains(&tool.as_str());
                stage.filter(|stage| working && stage != self.task.stage()).map(Segment::Left)
            }
            Event::Retrying => {
                self.note("等待重試");
                None
            }
            Event::Offline => Some(Segment::Ended(Ending::Failed(Trouble::new(Reason::Offline, "")))),
            Event::Ended(ending) => Some(Segment::Ended(ending)),
            Event::Other => None,
        }
    }
}

fn cannot_run(program: &Path, error: &std::io::Error) -> Trouble {
    Trouble::new(Reason::Crashed, format!("不能執行 {}（{error}）", program.display()))
}

/// 讀到結束，只留最後的一段。
fn tail(mut from: impl Read) -> String {
    let mut kept = VecDeque::new();
    let mut part = [0; 4096];
    while let Ok(length @ 1..) = from.read(&mut part) {
        kept.extend(&part[..length]);
        kept.drain(..kept.len().saturating_sub(KEEP));
    }
    String::from_utf8_lossy(kept.make_contiguous()).into_owned()
}
