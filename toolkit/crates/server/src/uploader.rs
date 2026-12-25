//! 把備份上傳到 Google 的背景程序（計畫 6.15）：`anvilkit.exe server upload <編號>`。
//!
//! 和保管程序分開，所以上傳時伺服器可以照常停止、重開，視窗也可以關掉。一個伺服器同時只有一個；
//! 視窗用 `upload.json` 看進度，放一個 `upload.stop` 就是叫它停。停下來的，下次接著傳。

use std::cell::Cell;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, sleep};
use std::time::{Duration, Instant};

use anvilkit_component::Home;
use serde::{Deserialize, Serialize};

use crate::backup::{self, Remote, Saved};
use crate::drive::Drive;
use crate::fetch::Cancel;
use crate::folder::{Folder, Place, Servers, exclusive, read_json, write_json};
use crate::google::{Google, Trouble};
use crate::keeper::{What, note};
use crate::process::detach;
use crate::tray::{Choice, Tray, Words};

/// `upload.json`：做到哪裡，或上次為什麼沒有放好。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    pub file: String,
    pub done: u64,
    pub total: u64,
    /// 上次結束時的原因；全部放好了是 `None`。
    #[serde(default)]
    pub reason: Option<String>,
}

fn progress_file(folder: &Folder) -> PathBuf {
    folder.path().join("upload.json")
}

fn stop_file(folder: &Folder) -> PathBuf {
    folder.path().join("upload.stop")
}

/// 獨占上傳；已經有另一個在做時是 `None`。
fn claim(folder: &Folder, wait: Duration) -> io::Result<Option<File>> {
    match exclusive(&folder.path().join("upload.lock"), wait) {
        Ok(lock) => Ok(Some(lock)),
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(None),
        Err(e) => Err(e),
    }
}

/// 還沒放到雲端的有哪些。選「本機」時沒有。
pub fn waiting(folder: &Folder) -> Vec<Saved> {
    let cloudy = folder.config().is_ok_and(|config| config.backup.to != Place::Local);
    let all = backup::book(folder).saved.into_iter();
    all.filter(|saved| cloudy && !saved.stay && saved.cloud.is_none() && saved.google.is_none()).collect()
}

/// 正在上傳時是進度；沒有在上傳時只看 `reason`。
pub fn look(folder: &Folder) -> (bool, Progress) {
    let busy = folder.path().join("upload.lock").exists() && matches!(claim(folder, Duration::ZERO), Ok(None));
    (busy, read_json(&progress_file(folder)).ok().flatten().unwrap_or_default())
}

/// 選了 Google、而且有還沒放上去的，就用 `exe` 開始上傳。已經在做時，新的那一個會自己結束。
pub fn start(folder: &Folder, exe: &std::path::Path) -> io::Result<()> {
    if folder.config().is_ok_and(|config| config.backup.to == Place::Google) && !waiting(folder).is_empty() {
        detach(exe, &["server", "upload", &folder.id])?;
    }
    Ok(())
}

/// 叫它停下來，等到它真的停了。傳回 `false` 是太久沒有反應。
pub fn halt(folder: &Folder) -> bool {
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        if !look(folder).0 {
            let _ = fs::remove_file(stop_file(folder));
            return true;
        }
        if Instant::now() > deadline {
            return false;
        }
        let _ = fs::write(stop_file(folder), "");
        sleep(Duration::from_millis(100));
    }
}

/// 整個程序做的事：上傳到沒有剩下為止。`tray` 是要不要放工作列的圖示。
pub fn run(home: &Home, id: &str, tray: bool) -> Result<(), String> {
    let folder = Servers::new(home).folder(id).filter(|folder| folder.config().is_ok()).ok_or("沒有這個伺服器。")?;
    // 前一個可能正要結束，等它一下，才不會漏掉剛做好的這一份。
    let Some(_lock) = claim(&folder, Duration::from_secs(3)).map_err(|e| e.to_string())? else { return Ok(()) };
    let _ = fs::remove_file(stop_file(&folder));
    let name = folder.config().map(|config| config.name).unwrap_or_default();
    let cancel = Cancel::default();
    let tray = tray.then(|| {
        let mine = cancel.clone();
        let words = Words { stop: "停止上傳（下次接著傳）", leaving: None };
        Tray::show(&folder.id, &tip(&name, 0), words, move |choice| match choice {
            Choice::Open => _ = std::env::current_exe().and_then(|exe| detach(&exe, &[])),
            // 登出或關機時不拖時間，傳到哪裡都有記著。
            Choice::Stop | Choice::Leaving => mine.now(),
        })
        .ok()
    });
    let tray = Arc::new(Mutex::new(tray.flatten()));
    let (watched, stop, icon) = (cancel.clone(), stop_file(&folder), tray.clone());
    thread::spawn(move || {
        while !watched.is() && !stop.exists() {
            sleep(Duration::from_millis(200));
        }
        watched.now();
        // 網路沒有反應時，正在等的那一步不會馬上回來；傳到哪裡已經存好了，所以直接結束。
        sleep(Duration::from_secs(2));
        icon.lock().unwrap_or_else(PoisonError::into_inner).take();
        std::process::exit(0);
    });
    let percent = Cell::new(0);
    let report = |now: u64| {
        if percent.replace(now) != now
            && let Some(tray) = &*tray.lock().unwrap_or_else(PoisonError::into_inner)
        {
            tray.set_tip(&tip(&name, now));
        }
    };
    let google = Google::provided().ok_or("這一版沒有直接上傳到 Google 的功能。")?;
    let _ = work(home, &folder, google, &cancel, &report);
    tray.lock().unwrap_or_else(PoisonError::into_inner).take();
    Ok(())
}

fn tip(name: &str, percent: u64) -> String {
    let name: String = name.chars().take(60).collect();
    format!("正在上傳「{name}」的備份：{percent}%")
}

/// 只在 Google 的那一份下載回本機的備份資料夾，核對過才傳回位置。
pub fn bring(
    home: &Home, folder: &Folder, google: Google, saved: &Saved, cancel: &Cancel, progress: &dyn Fn(u64, u64),
) -> Result<PathBuf, Trouble> {
    let id = saved.google.as_deref().ok_or(Trouble::Missing)?;
    let plan = folder.config().map_err(|e| Trouble::Disk(io::Error::other(e)))?.backup;
    let to = backup::local_folder(folder, &plan, &backup::fallback()).join(&saved.file);
    if to.exists() {
        // 這個名稱是我們自己取的，但內容不同：可能是使用者改過的，不能蓋掉。
        return Err(Trouble::Disk(io::ErrorKind::AlreadyExists.into()));
    }
    Drive::new(home, google).download(id, saved, &to, cancel, &|done| progress(done, saved.size))?;
    let entry = |book: &mut backup::Book| {
        if let Some(entry) = book.saved.iter_mut().find(|entry| entry.file == saved.file) {
            entry.local = Some(to.clone());
        }
    };
    backup::change(folder, entry).map_err(Trouble::Disk)?;
    Ok(to)
}

struct Cloud<'a>(&'a Drive<'a>, &'a Cancel);

impl Remote for Cloud<'_> {
    /// 問不到時是 `None`，本機的就先留著。
    fn is_whole(&self, id: &str, saved: &Saved) -> Option<bool> {
        match self.0.is_whole(id, saved, self.1) {
            Err(Trouble::Missing) => Some(false),
            other => other.ok(),
        }
    }

    fn trash(&self, id: &str) -> bool {
        self.0.trash(id, self.1).is_ok()
    }
}

/// 把還沒放上去的都放上去，再照份數清掉舊的。`percent` 收到目前這一份的百分比。
pub fn work(home: &Home, folder: &Folder, google: Google, cancel: &Cancel, percent: &dyn Fn(u64)) -> Result<(), Trouble> {
    let before = look(folder).1.reason;
    let drive = Drive::new(home, google);
    // 試過而沒有放好的，這一次不再試。
    let mut failed = HashSet::new();
    let mut result = Ok(());
    // 每一份做完都重讀，才會看到剛做好的，也才知道使用者改了位置。
    while let Ok(config) = folder.config() {
        let next = waiting(folder).into_iter().find(|saved| !failed.contains(&saved.file));
        let Some(saved) = next.filter(|_| config.backup.to == Place::Google) else { break };
        let told = Cell::new(None::<Instant>);
        let progress = |done: u64| {
            percent(done * 100 / saved.size.max(1));
            if told.get().is_none_or(|told| told.elapsed() >= Duration::from_secs(1)) {
                told.set(Some(Instant::now()));
                let now = Progress { file: saved.file.clone(), done, total: saved.size, reason: None };
                let _ = write_json(&progress_file(folder), &now);
            }
        };
        progress(0);
        let done = drive.upload(folder, &config.name, &saved, cancel, &progress).and_then(|id| {
            let entry = |book: &mut backup::Book| {
                if let Some(entry) = book.saved.iter_mut().find(|entry| entry.file == saved.file) {
                    entry.google = Some(id);
                }
            };
            backup::change(folder, entry).map_err(Trouble::Disk)
        });
        if let Err(e) = done {
            let general = e.is_general();
            result = Err(e);
            if general {
                break;
            }
            failed.insert(saved.file);
        } else if let Ok(config) = folder.config() {
            let _ = backup::prune_with(folder, &config.backup, Some(&Cloud(&drive, cancel)));
        }
    }
    let reason = result.as_ref().err().map(ToString::to_string);
    // 每次都是同一個原因時只記一次，才不會把事件洗掉。
    if let Err(e) = &result
        && !matches!(e, Trouble::Cancelled)
        && reason != before
    {
        note(folder, What::CloudFailed, reason.as_deref().unwrap_or_default());
    }
    let _ = write_json(&progress_file(folder), &Progress { reason, ..Progress::default() });
    result
}
