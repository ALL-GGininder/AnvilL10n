//! 視窗這一邊：啟動保管程序、連上它，以及判斷沒有保管程序時的狀態。

use std::fs;
use std::io::{self, BufReader, Write};
use std::path::Path;
use std::sync::mpsc::{Receiver, sync_channel};
use std::thread::{self, sleep};
use std::time::{Duration, Instant};

use anvilkit_component::Home;

use crate::folder::{Folder, hold};
use crate::journal;
use crate::keeper::{Happened, What, cannot_end, left_over, needs, note};
use crate::message::{Ask, PROTOCOL, State, Status, Tell, encode};
use crate::pipe::{self, Stream, read_line};
use crate::process::{Identity, detach};

/// 保管程序在不在。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    Stopped,
    /// 有保管程序，可以連上去。
    Kept,
    /// Java 還在，保管程序不見了。
    Lost(Identity),
}

pub fn presence(folder: &Folder) -> io::Result<Presence> {
    // 只是看看，不建立資料夾：剛移到資源回收筒的不能又冒出來。
    let held = match hold(&folder.path().join("run.lock")) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Presence::Stopped),
        held => held?,
    };
    let Some(_lock) = held else { return Ok(Presence::Kept) };
    Ok(left_over(folder)?.map_or(Presence::Stopped, Presence::Lost))
}

/// 結束失去控制的 Java，並記下是使用者自己結束的，之後才不會說成關機或停電。
pub fn end_lost(folder: &Folder) -> Result<(), String> {
    let none = || String::from("這個伺服器沒有失去控制。");
    let _lock = folder.lock().map_err(|e| e.to_string())?.ok_or_else(none)?;
    let java = left_over(folder).map_err(|e| format!("不能確認是哪一個程序（{e}）。"))?.ok_or_else(none)?;
    if !java.end().map_err(cannot_end)? {
        // 剛好自己結束了：照自己結束的記。
        return left_over(folder).map(drop).map_err(|e| e.to_string());
    }
    // Windows 要一點時間才真的結束它。
    let begin = Instant::now();
    while java.alive() && begin.elapsed() < Duration::from_secs(3) {
        sleep(Duration::from_millis(20));
    }
    note(folder, What::Killed, "");
    let _ = fs::remove_file(folder.run_file());
    Ok(())
}

/// 用 `exe` 啟動保管程序，等到它回答狀態或說不能啟動。`args` 後面會接編號。
/// 管道一開始就有，但是 Java 啟動了、或正在補做備份時才會回答，所以只連得上還不算。
pub fn start(home: &Home, folder: &Folder, exe: &Path, args: &[&str], limit: Duration) -> Result<(), String> {
    // 第一次要複製 Java，可能很久，所以先做好，不算在 `limit` 裡。不能啟動的原因由保管程序說，才會記下來。
    if let Ok(config) = folder.config() {
        let _ = needs(home, folder, &config);
    }
    let since = journal::now();
    let args = [args, &[&folder.id]].concat();
    let child = detach(exe, &args).map_err(|e| format!("不能啟動背景程序（{e}）。"))?;
    let begin = Instant::now();
    let mut stopping = false;
    loop {
        // 每次只等一下：保管程序可能連上之後才發現不能啟動。
        if let Some(status) = glance(folder, Duration::from_millis(500)) {
            // 可能連上了正要結束的舊程序，這時自己開的那一個很快就會離開。
            stopping = status.state == State::Stopping;
            if !stopping || begin.elapsed() > Duration::from_secs(2) {
                return Ok(());
            }
        }
        if let Ok(Some(code)) = child.code() {
            let events = journal::read::<Happened>(&folder.events());
            // 事件只留最近的 1,000 筆，不能用筆數判斷哪些是新的。
            let refused = events.iter().rfind(|event| event.what == What::Refused && event.time >= since);
            return match refused {
                Some(event) => Err(event.detail.clone()),
                // 啟動了，但伺服器馬上就結束；原因在事件和主控台。
                None if code == 0 => Ok(()),
                None if stopping => Err("伺服器正在關閉。請等它停好，再按一次「啟動」。".into()),
                None => Err("這個伺服器已經在執行，或不能使用它的資料夾。".into()),
            };
        }
        // 程序還在，只是還沒準備好（例如備份的磁碟很久沒有回應）。說失敗的話，之後它又會自己開起來。
        if begin.elapsed() > limit {
            return Ok(());
        }
        sleep(Duration::from_millis(30));
    }
}

/// 看一眼現在的狀態，不收主控台。連不上時是 `None`。
pub fn glance(folder: &Folder, limit: Duration) -> Option<Status> {
    let (link, told) = Link::open(folder, 0, u64::MAX, limit).ok()?;
    let deadline = Instant::now() + limit;
    let status = loop {
        match told.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(Tell::State(status)) => break Some(status),
            Ok(_) => {}
            Err(_) => break None,
        }
    };
    link.close();
    status
}

/// 連上保管程序的一個視窗。
#[derive(Clone)]
pub struct Link(Stream);

impl Link {
    /// `run`、`after` 是上次收到哪裡，第一次都是 0。
    pub fn open(folder: &Folder, run: u64, after: u64, limit: Duration) -> io::Result<(Self, Receiver<Tell>)> {
        let stream = Stream::connect(&pipe::name(&folder.id), limit)?;
        let link = Self(stream.clone());
        let app = env!("CARGO_PKG_VERSION").into();
        link.send(&Ask::Hello { protocol: PROTOCOL, app, run, after })?;
        let (tell, told) = sync_channel(256);
        thread::spawn(move || {
            let mut input = BufReader::new(&stream);
            while let Ok(Some(line)) = read_line(&mut input) {
                // 新版的保管程序可能送出看不懂的訊息，跳過就好。
                if let Ok(message) = serde_json::from_str(&line)
                    && tell.send(message).is_err()
                {
                    break;
                }
            }
            stream.close();
        });
        Ok((link, told))
    }

    pub fn send(&self, ask: &Ask) -> io::Result<()> {
        (&self.0).write_all(encode(ask).as_bytes())
    }

    pub fn close(&self) {
        self.0.close();
    }
}
