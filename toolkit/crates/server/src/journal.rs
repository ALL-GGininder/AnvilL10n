//! 一行一筆的紀錄（`.jsonl`）：事件、操作紀錄、死亡紀錄。只留最近的 1,000 筆。

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Serialize, de::DeserializeOwned};

use crate::folder::write_file;

pub const KEEP: usize = 1_000;
/// 多出這麼多才整理一次，不必每寫一筆就重寫整個檔案。
const SLACK: usize = 200;

/// 1970 年起的秒數。
pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

pub fn append(path: &Path, entry: &impl Serialize) -> io::Result<()> {
    append_all(path, &[entry])
}

/// 一次加很多筆。一筆一筆加的話，防毒軟體每次都要重看剛改過的檔案，1,000 筆要十幾秒。
pub fn append_all(path: &Path, entries: &[impl Serialize]) -> io::Result<()> {
    let text = fs::read(path).or_else(|e| if e.kind() == io::ErrorKind::NotFound { Ok(vec![]) } else { Err(e) })?;
    let mut new = Vec::new();
    for entry in entries {
        serde_json::to_writer(&mut new, entry)?;
        new.push(b'\n');
    }
    let lines = text.iter().filter(|b| **b == b'\n').count();
    if lines + entries.len() > KEEP + SLACK {
        let whole = |text: &[u8]| -> Vec<Vec<u8>> {
            text.split_inclusive(|b| *b == b'\n').filter(|line| line.ends_with(b"\n")).map(<[u8]>::to_vec).collect()
        };
        let all = [whole(&text), whole(&new)].concat();
        return write_file(path, &all[all.len().saturating_sub(KEEP)..].concat());
    }
    // 上次寫到一半就當掉時，先換行，才不會把兩筆黏在一起。
    if text.last().is_some_and(|last| *last != b'\n') {
        new.insert(0, b'\n');
    }
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(&new)?;
    // 斷電時，還沒寫進磁碟的會變成一串 0。不常發生，所以馬上寫。
    file.sync_data()
}

/// 舊的在前，最多 1,000 筆。讀不懂的行跳過。
pub fn read<T: DeserializeOwned>(path: &Path) -> Vec<T> {
    let text = fs::read(path).unwrap_or_default();
    let mut all: Vec<T> = text.split(|b| *b == b'\n').filter_map(|line| serde_json::from_slice(line).ok()).collect();
    all.drain(..all.len().saturating_sub(KEEP));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_oldest_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.jsonl");
        assert!(read::<u32>(&path).is_empty());
        let total = (KEEP + SLACK + 50) as u32;
        // 前面的一次寫好，只有最後 100 筆一筆一筆加，測試才不會太慢。
        let first = total - 100;
        fs::write(&path, (0..first).map(|number| format!("{number}\n")).collect::<String>()).unwrap();
        for number in first..total {
            append(&path, &number).unwrap();
        }
        let all: Vec<u32> = read(&path);
        assert_eq!((all.len(), *all.last().unwrap()), (KEEP, total - 1));
        assert!(all.windows(2).all(|pair| pair[1] == pair[0] + 1));
        let lines = fs::read_to_string(&path).unwrap().lines().count();
        assert!(lines <= KEEP + SLACK, "{lines}");
    }

    #[test]
    fn many_can_be_added_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.jsonl");
        fs::write(&path, b"1\n2").unwrap();
        append_all(&path, &[3, 4]).unwrap();
        assert_eq!(read::<u32>(&path), [1, 2, 3, 4]);
        append_all(&path, &[0; 0]).unwrap();
        let all: Vec<u32> = (0..3_000).collect();
        append_all(&path, &all).unwrap();
        assert_eq!(read::<u32>(&path), all[all.len() - KEEP..]);
        assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), KEEP);
    }

    /// 斷電之後，最後幾筆可能是一串 0（在虛擬機切斷電源看到的）。
    #[test]
    fn zeros_after_a_power_cut_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.jsonl");
        fs::write(&path, [&b"1\n"[..], &[0; 90]].concat()).unwrap();
        assert_eq!(read::<u32>(&path), [1]);
        append(&path, &2).unwrap();
        assert_eq!(read::<u32>(&path), [1, 2]);
    }

    #[test]
    fn a_half_written_line_does_not_hide_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.jsonl");
        fs::write(&path, b"1\n2\n{\"a\":\xe4").unwrap();
        assert_eq!(read::<u32>(&path), [1, 2]);
        append(&path, &3).unwrap();
        assert_eq!(read::<u32>(&path), [1, 2, 3]);
    }
}
