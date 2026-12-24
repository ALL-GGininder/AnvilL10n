//! 元件寫到 stderr 的內容存成 `logs/map-ui.log`、`logs/map-agent.log`，當掉之後才查得到原因。
//! `logs/agent.log` 是在 AnvilKit 裡叫 Claude Code 翻譯的經過，不含地圖的文字。

use std::fs::{self, File, OpenOptions};
use std::io::Write;

use windows_sys::Win32::System::SystemInformation::GetLocalTime;

use crate::Home;

/// 超過這個大小就換新的一份，只多留一份舊的。
const LIMIT: u64 = 1 << 20;

impl Home {
    pub fn logs(&self) -> std::path::PathBuf {
        self.path().join("logs")
    }

    /// 開啟 `logs/<名稱>.log` 並寫下啟動時間。寫不了就沒有記錄，不影響使用。
    pub fn open_log(&self, name: &str) -> Option<File> {
        let path = self.logs().join(format!("{name}.log"));
        fs::create_dir_all(self.logs()).ok()?;
        if fs::metadata(&path).is_ok_and(|log| log.len() > LIMIT) {
            // 另一個 Agent 正在寫時換不掉，下次再換。
            let _ = fs::rename(&path, path.with_extension("old.log"));
        }
        let mut log = OpenOptions::new().append(true).create(true).open(path).ok()?;
        // SAFETY: 只寫入這個區域變數。
        let now = unsafe {
            let mut now = std::mem::zeroed();
            GetLocalTime(&mut now);
            now
        };
        let (year, month, day, hour, minute, second) =
            (now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond);
        let id = std::process::id();
        writeln!(log, "== {year}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} 啟動（{id}）").ok()?;
        Some(log)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_two_files_at_most() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        let names = || {
            let mut names: Vec<_> = fs::read_dir(home.logs()).unwrap().map(|e| e.unwrap().file_name()).collect();
            names.sort();
            names
        };
        for _ in 0..3 {
            let mut log = home.open_log("map-ui").unwrap();
            log.write_all(&vec![b'x'; LIMIT as usize + 1]).unwrap();
        }
        assert_eq!(names(), ["map-ui.log", "map-ui.old.log"]);
        home.open_log("map-agent").unwrap();
        home.open_log("map-agent").unwrap();
        let text = fs::read_to_string(home.logs().join("map-agent.log")).unwrap();
        assert_eq!(text.lines().filter(|line| line.starts_with("== 20")).count(), 2, "{text}");
    }
}
