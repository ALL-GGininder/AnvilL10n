//! 認出、啟動和結束別的程序。

use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};

use anvilkit_component::CREATE_NO_WINDOW;
use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{FILETIME, WAIT_TIMEOUT};
use windows_sys::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
};

const ACCESS_DENIED: i32 = 5;

/// 一個程序。編號會被重複使用，所以連開始的時間一起記。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub id: u32,
    pub started: u64,
}

fn started(process: RawHandle) -> io::Result<u64> {
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut created, mut a, mut b, mut c) = (zero, zero, zero, zero);
    // SAFETY: handle 由呼叫的一方保證有效，只寫入區域變數。
    if unsafe { GetProcessTimes(process, &mut created, &mut a, &mut b, &mut c) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime))
}

impl Identity {
    pub fn of(child: &Child) -> io::Result<Self> {
        Ok(Self { id: child.id(), started: started(child.as_raw_handle())? })
    }

    /// 還在執行，而且真的是同一個程序時，開啟它。
    fn open(self, access: u32) -> Option<OwnedHandle> {
        let access = access | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
        // SAFETY: 只傳數字。
        let process = unsafe { OpenProcess(access, 0, self.id) };
        if process.is_null() {
            return None;
        }
        // SAFETY: 剛開啟的有效 handle，只有這裡擁有。
        let process = unsafe { OwnedHandle::from_raw_handle(process) };
        // SAFETY: handle 還開著。
        let running = unsafe { WaitForSingleObject(process.as_raw_handle(), 0) } == WAIT_TIMEOUT;
        (running && started(process.as_raw_handle()).is_ok_and(|at| at == self.started)).then_some(process)
    }

    pub fn alive(self) -> bool {
        self.open(0).is_some()
    }

    /// 強制結束。已經不在，或編號換成別的程式時什麼都不做，傳回 `false`。
    pub fn end(self) -> io::Result<bool> {
        let Some(process) = self.open(PROCESS_TERMINATE) else { return Ok(false) };
        // SAFETY: handle 還開著。
        if unsafe { TerminateProcess(process.as_raw_handle(), 1) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(true)
    }
}

/// 啟動一個不會跟著目前程式結束的程序。
///
/// 從終端機或別的工具開啟 AnvilKit 時，可能被放在「一起結束」的 Job 裡，所以先要求離開；
/// 那個 Job 不允許時，再用一般的方式啟動。
pub fn detach(command: &mut Command) -> io::Result<Child> {
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    match command.creation_flags(CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB).spawn() {
        Err(e) if e.raw_os_error() == Some(ACCESS_DENIED) => command.creation_flags(CREATE_NO_WINDOW).spawn(),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sleeper() -> Child {
        let mut command = Command::new("ping");
        command.args(["-n", "60", "127.0.0.1"]);
        detach(&mut command).unwrap()
    }

    #[test]
    fn a_reused_number_is_not_the_same_process() {
        let mut child = sleeper();
        let real = Identity::of(&child).unwrap();
        let other = Identity { started: real.started + 1, ..real };
        assert!(real.alive() && !other.alive());
        assert!(!other.end().unwrap(), "不能結束別的程式");
        assert!(real.alive());
        assert!(real.end().unwrap());
        child.wait().unwrap();
        // handle 還開著時編號還查得到，但已經不算在執行。
        assert!(!real.alive() && !real.end().unwrap());
    }
}
