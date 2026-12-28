//! 查詢程序樹與記憶體（Windows）。

use std::mem;
use std::thread::sleep;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE, WAIT_TIMEOUT};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: 只包裝剛開啟成功的 handle，而且只關一次。
        unsafe { CloseHandle(self.0) };
    }
}

#[derive(Debug, Clone)]
pub struct Process {
    pub id: u32,
    parent: u32,
    pub name: String,
}

fn all() -> Vec<Process> {
    let mut found = Vec::new();
    // SAFETY: 結構的大小已填入 dwSize，快照 handle 由 Handle 關閉。
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return found;
        }
        let snapshot = Handle(snapshot);
        let mut entry: PROCESSENTRY32W = mem::zeroed();
        entry.dwSize = mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot.0, &mut entry);
        while more != 0 {
            let end = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            found.push(Process {
                id: entry.th32ProcessID,
                parent: entry.th32ParentProcessID,
                name: String::from_utf16_lossy(&entry.szExeFile[..end]),
            });
            more = Process32NextW(snapshot.0, &mut entry);
        }
    }
    found
}

/// 是誰啟動它的。
pub fn parent(id: u32) -> Option<u32> {
    all().into_iter().find(|process| process.id == id).map(|process| process.parent)
}

/// 什麼時候開始的。已經結束，或是沒有權限看的系統程序時是 `None`。
fn started(id: u32) -> Option<u64> {
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut created, mut a, mut b, mut c) = (zero, zero, zero, zero);
    // SAFETY: 只寫入區域變數；handle 由 Handle 關閉。
    let read = unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        !handle.is_null() && GetProcessTimes(Handle(handle).0, &mut created, &mut a, &mut b, &mut c) != 0
    };
    read.then_some(u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime))
}

/// `root` 底下的所有程序，不含自己。
pub fn descendants(root: u32) -> Vec<Process> {
    tree(root, &all(), started)
}

/// 編號會重複使用：開機時就在的 `winlogon.exe`，記著的可能是別的程序現在用的編號。
/// 所以比它早開始的，不是它開的。
fn tree(root: u32, all: &[Process], started: impl Fn(u32) -> Option<u64>) -> Vec<Process> {
    let mut found: Vec<Process> = Vec::new();
    let mut parents = vec![(root, started(root))];
    while let Some((parent, begun)) = parents.pop() {
        for process in all.iter().filter(|p| p.parent == parent && p.id != root) {
            let time = started(process.id);
            if time.is_some() && time >= begun && found.iter().all(|f| f.id != process.id) {
                parents.push((process.id, time));
                found.push(process.clone());
            }
        }
    }
    found
}

/// 位元組。
#[derive(Debug, Clone, Copy, Default)]
pub struct Memory {
    /// 工作集：實際占用的實體記憶體，和別的程序共用的部分會重複計算。
    pub working_set: u64,
    /// 私人工作集：工作管理員「記憶體」欄顯示的數字。
    pub private: u64,
}

impl std::ops::AddAssign for Memory {
    fn add_assign(&mut self, other: Self) {
        self.working_set += other.working_set;
        self.private += other.private;
    }
}

pub fn memory(id: u32) -> Option<Memory> {
    // SAFETY: cb 是實際傳入的結構大小；handle 由 Handle 關閉。
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        if handle.is_null() {
            return None;
        }
        let handle = Handle(handle);
        let mut counters: PROCESS_MEMORY_COUNTERS_EX2 = mem::zeroed();
        let size = mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
        let pointer = (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>();
        (GetProcessMemoryInfo(handle.0, pointer, size) != 0).then_some(Memory {
            working_set: counters.WorkingSetSize as u64,
            private: counters.PrivateWorkingSetSize as u64,
        })
    }
}

pub fn is_running(id: u32) -> bool {
    // SAFETY: 只查詢狀態；handle 由 Handle 關閉。
    unsafe {
        let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, id);
        !handle.is_null() && WaitForSingleObject(Handle(handle).0, 0) == WAIT_TIMEOUT
    }
}

/// 每 50 毫秒檢查一次；條件成立時回傳花了多久。
pub fn wait_until(limit: Duration, mut done: impl FnMut() -> bool) -> Option<Duration> {
    let start = Instant::now();
    loop {
        if done() {
            return Some(start.elapsed());
        }
        if start.elapsed() >= limit {
            return None;
        }
        sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_process_with_a_reused_parent_is_not_a_child() {
        let all = [(20, 10, "a"), (30, 20, "b"), (40, 20, "winlogon"), (50, 40, "dwm"), (60, 10, "gone")]
            .map(|(id, parent, name)| Process { id, parent, name: name.into() });
        let times = |id| {
            [(10, 100), (20, 110), (30, 120), (40, 5), (50, 6)]
                .iter()
                .find(|(one, _)| *one == id)
                .map(|(_, time)| *time)
        };
        let found: Vec<u32> = tree(10, &all, times).iter().map(|process| process.id).collect();
        assert_eq!(found, [20, 30]);
    }
}
