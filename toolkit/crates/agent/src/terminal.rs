//! 終端機：在畫面裡和 Claude 對話，或登入。只執行這兩種固定的程式，不是一般的命令列。

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use anvilkit_component::{Home, Kind};
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde::Serialize;

use crate::claude::{NO_MEMORY, limits, write_config};
use crate::job::Job;
use crate::{Order, Turn, folder};

/// 太小時 Claude Code 會畫不出來。
const SMALLEST: (u16, u16) = (20, 5);
const END_LIMIT: Duration = Duration::from_secs(5);

/// 送到畫面的內容。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Screen {
    Text { text: String },
    /// 程式結束了，之後不能再輸入。
    Ended,
}

/// 開著的終端機在做什麼。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Opened {
    /// 在登入；否則是和 Claude 對話。
    pub login: bool,
    /// 對話時，是哪一種專案。
    pub kind: Option<Kind>,
}

struct Open {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    job: Arc<Job>,
    opened: Opened,
}

#[derive(Default)]
struct Shared {
    open: Mutex<Option<Open>>,
    changed: Condvar,
}

/// 同時只開一個。
pub struct Terminal {
    home: Home,
    server: PathBuf,
    shared: Arc<Shared>,
}

impl Terminal {
    pub fn new(home: Home, server: PathBuf) -> Self {
        Self { home, server, shared: Arc::default() }
    }

    pub fn state(&self) -> Option<Opened> {
        self.shared.open.lock().unwrap_or_else(PoisonError::into_inner).as_ref().map(|open| open.opened)
    }

    /// `order` 是要翻的專案；沒有時是登入。`show` 會在別的執行緒呼叫，最後一定是 `Ended`。
    pub fn open(
        &self,
        program: &Path,
        order: Option<Order>,
        columns: u16,
        rows: u16,
        show: impl Fn(Screen) + Send + Sync + 'static,
    ) -> Result<(), String> {
        let mut open = self.shared.open.lock().unwrap_or_else(PoisonError::into_inner);
        if open.is_some() {
            return Err("終端機已經開著了。".into());
        }
        let opened = Opened { login: order.is_none(), kind: order.as_ref().map(|order| order.kind) };
        let folder = folder(&self.home);
        std::fs::create_dir_all(&folder).map_err(|e| format!("不能建立 {}（{e}）。", folder.display()))?;
        // 登入不會用到專案，不必等別人翻完。
        let turn = order.is_some().then(|| Turn::take(&self.home)).transpose()?;
        let args = match &order {
            Some(order) => {
                write_config(&self.home, &self.server, order)?;
                limits(order)
            }
            None => vec!["auth".into(), "login".into()],
        };
        let failed = |e: &dyn std::fmt::Display| format!("終端機開不起來（{e}）。請改用背景翻譯，或連接其他 Agent。");
        let pair = native_pty_system().openpty(size(columns, rows)).map_err(|e| failed(&e))?;
        let mut command = CommandBuilder::new(program);
        command.args(args);
        command.cwd(&folder);
        command.env(NO_MEMORY.0, NO_MEMORY.1);
        let mut child = pair.slave.spawn_command(command).map_err(|e| failed(&e))?;
        drop(pair.slave);
        let job = Job::new().and_then(|job| child.process_id().map_or(Ok(()), |id| job.adopt(id)).map(|()| Arc::new(job)));
        let ready = job.map_err(|e| failed(&e)).and_then(|job| {
            let reader = pair.master.try_clone_reader().map_err(|e| failed(&e))?;
            Ok((job, reader, pair.master.take_writer().map_err(|e| failed(&e))?))
        });
        let (job, reader, writer) = match ready {
            Ok(ready) => ready,
            Err(reason) => {
                let _ = child.kill();
                return Err(reason);
            }
        };
        *open = Some(Open { master: pair.master, writer, job: job.clone(), opened });
        drop(open);

        let show = Arc::new(show);
        let output = {
            let show = show.clone();
            thread::spawn(move || copy(reader, |text| show(Screen::Text { text })))
        };
        let shared = self.shared.clone();
        thread::spawn(move || {
            let _ = child.wait();
            job.end();
            job.wait(END_LIMIT);
            // 關掉虛擬的主控台，讀的那一邊才會結束。
            let closed = shared.open.lock().unwrap_or_else(PoisonError::into_inner).take();
            drop(closed);
            let _ = output.join();
            drop(turn);
            shared.changed.notify_all();
            show(Screen::Ended);
        });
        Ok(())
    }

    /// 使用者打的字。
    pub fn write(&self, text: &str) -> Result<(), String> {
        let mut open = self.shared.open.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(open) = open.as_mut() else { return Err("終端機已經關閉了。".into()) };
        open.writer.write_all(text.as_bytes()).and_then(|()| open.writer.flush()).map_err(|e| e.to_string())
    }

    pub fn resize(&self, columns: u16, rows: u16) -> Result<(), String> {
        let open = self.shared.open.lock().unwrap_or_else(PoisonError::into_inner);
        open.as_ref().map_or(Ok(()), |open| open.master.resize(size(columns, rows)).map_err(|e| e.to_string()))
    }

    /// 關閉，並等到程序結束。沒有開著時馬上回來。
    pub fn close(&self) -> Result<(), String> {
        let open = self.shared.open.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(open) = open.as_ref() {
            open.job.end();
        }
        let limit = END_LIMIT + Duration::from_secs(1);
        let waited = self.shared.changed.wait_timeout_while(open, limit, |open| open.is_some());
        let (open, late) = waited.unwrap_or_else(PoisonError::into_inner);
        drop(open);
        if late.timed_out() { Err("終端機沒有在 5 秒內關閉。請稍候再試一次。".into()) } else { Ok(()) }
    }
}

fn size(columns: u16, rows: u16) -> PtySize {
    PtySize { cols: columns.max(SMALLEST.0), rows: rows.max(SMALLEST.1), pixel_width: 0, pixel_height: 0 }
}

/// 轉成文字送出去；一個字被切成兩次讀到時，等讀完整再送。
fn copy(mut from: impl Read, show: impl Fn(String)) {
    let mut left = Vec::new();
    let mut part = [0; 8192];
    while let Ok(length @ 1..) = from.read(&mut part) {
        left.extend_from_slice(&part[..length]);
        let whole = match std::str::from_utf8(&left) {
            Ok(_) => left.len(),
            // 結尾不完整的字先留著；中間真的壞掉的就換成「�」。
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            Err(_) => left.len(),
        };
        if whole > 0 {
            show(String::from_utf8_lossy(&left[..whole]).into_owned());
            left.drain(..whole);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// 每次只讀一點點。
    struct Slow<'a>(&'a [u8], usize);

    impl Read for Slow<'_> {
        fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
            let length = self.1.min(self.0.len());
            into[..length].copy_from_slice(&self.0[..length]);
            self.0 = &self.0[length..];
            Ok(length)
        }
    }

    #[test]
    fn characters_are_never_cut_in_half() {
        let text = "海風小鎮 🗺 done";
        for step in 1..8 {
            let shown = RefCell::new(Vec::new());
            copy(Slow(text.as_bytes(), step), |part| shown.borrow_mut().push(part));
            assert_eq!(shown.borrow().concat(), text, "一次讀 {step} 個位元組");
            assert!(shown.borrow().iter().all(|part| !part.contains('\u{fffd}')));
        }
    }
}
