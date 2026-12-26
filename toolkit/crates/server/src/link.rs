//! 視窗這一邊：啟動保管程序、連上它，以及判斷沒有保管程序時的狀態。

use std::fs;
use std::io::{self, BufReader, Write};
use std::path::Path;
use std::sync::mpsc::{Receiver, sync_channel};
use std::thread::{self, sleep};
use std::time::{Duration, Instant};

use anvilkit_component::Home;

use crate::folder::{Folder, read_json};
use crate::journal;
use crate::keeper::{Happened, Running, What, needs, note};
use crate::message::{Ask, PROTOCOL, Status, Tell, encode};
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
    let Some(_lock) = folder.lock()? else { return Ok(Presence::Kept) };
    // 讀不懂的 `run.json` 認不出是哪個程序，不能亂結束別的程式。
    match read_json::<Running>(&folder.run_file()) {
        Ok(Some(running)) if running.java.alive() => Ok(Presence::Lost(running.java)),
        Ok(None) => Ok(Presence::Stopped),
        left => {
            // 正常結束時保管程序會拿掉它，還在就是兩個都突然不見了。刪不掉時不記，否則每看一次就多一筆。
            if fs::remove_file(folder.run_file()).is_ok() && left.is_ok() {
                note(folder, What::CutShort, "");
            }
            Ok(Presence::Stopped)
        }
    }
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
    loop {
        // 每次只等一下：保管程序可能連上之後才發現不能啟動。
        if glance(folder, Duration::from_millis(500)).is_some() {
            return Ok(());
        }
        if let Ok(Some(code)) = child.code() {
            let events = journal::read::<Happened>(&folder.events());
            // 事件只留最近的 1,000 筆，不能用筆數判斷哪些是新的。
            let refused = events.iter().rfind(|event| event.what == What::Refused && event.time >= since);
            return match refused {
                Some(event) => Err(event.detail.clone()),
                // 啟動了，但伺服器馬上就結束；原因在事件和主控台。
                None if code == 0 => Ok(()),
                None => Err("這個伺服器已經在執行，或不能使用它的資料夾。".into()),
            };
        }
        if begin.elapsed() > limit {
            return Err("背景程序太久沒有回應。".into());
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
