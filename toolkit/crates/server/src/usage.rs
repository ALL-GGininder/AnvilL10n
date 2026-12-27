//! Java 程序用了多少 CPU 和記憶體。只有畫面正在看時才查。
//!
//! 這是整個 Java 程序的用量，和工作管理員相同；看不到 Java 內部的堆積用了多少。

use std::io;
use std::mem::zeroed;
use std::os::windows::io::AsRawHandle;

use serde::Serialize;
use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2};
use windows_sys::Win32::System::Threading::GetProcessTimes;

use crate::process::Identity;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Usage {
    /// 啟動到現在用掉的 CPU 時間（毫秒），全部的核心加起來。畫面用兩次的差算百分比。
    pub cpu_ms: u64,
    /// 私人工作集，和工作管理員的「記憶體」相同（位元組）。
    pub memory: u64,
    /// 有幾個邏輯處理器。
    pub cores: u32,
}

/// 已經結束、或編號換成別的程式時是 `NotFound`。
pub fn read(java: Identity) -> io::Result<Usage> {
    let process = java.look().ok_or(io::ErrorKind::NotFound)?;
    let handle = process.as_raw_handle();
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut a, mut b, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: handle 還開著，只寫入區域變數；大小已經填好。
    let memory = unsafe {
        if GetProcessTimes(handle, &mut a, &mut b, &mut kernel, &mut user) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut memory: PROCESS_MEMORY_COUNTERS_EX2 = zeroed();
        memory.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
        if K32GetProcessMemoryInfo(handle, (&raw mut memory).cast(), memory.cb) == 0 {
            return Err(io::Error::last_os_error());
        }
        memory
    };
    let ticks = |time: FILETIME| u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
    Ok(Usage {
        cpu_ms: (ticks(kernel) + ticks(user)) / 10_000,
        // 比較舊的 Windows 不會填這一欄。
        memory: if memory.PrivateWorkingSetSize > 0 { memory.PrivateWorkingSetSize } else { memory.WorkingSetSize } as u64,
        cores: std::thread::available_parallelism().map_or(1, |cores| cores.get() as u32),
    })
}

#[cfg(test)]
mod tests {
    use std::process::{Command, Stdio};

    use super::*;

    #[test]
    fn a_running_process_has_usage() {
        let mut child = Command::new("ping").args(["-n", "30", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap();
        let identity = Identity::of(&child).unwrap();
        // 剛開的程序還沒有載入多少東西；電腦很忙時要等久一點。
        let begin = std::time::Instant::now();
        let mut usage = read(identity).unwrap();
        while usage.memory <= 100_000 && begin.elapsed().as_secs() < 20 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            usage = read(identity).unwrap();
        }
        assert!(usage.memory > 100_000 && usage.memory < 1 << 30 && usage.cores > 0, "{usage:?}");
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(read(identity).unwrap_err().kind(), io::ErrorKind::NotFound);
    }
}
