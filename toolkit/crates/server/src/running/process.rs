//! 認出、啟動和結束別的程序。

use std::io;
use std::mem::zeroed;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::path::Path;
use std::process::Child;
use std::ptr::null;

use anvilkit_component::CREATE_NO_WINDOW;
use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{FILETIME, WAIT_TIMEOUT};
use windows_sys::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CreateProcessW, GetCurrentProcess, GetExitCodeProcess, GetProcessTimes, OpenProcess,
    PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, STARTUPINFOW,
    SetProcessShutdownParameters, TerminateProcess, WaitForSingleObject,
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
    /// 這個程序自己。
    pub fn own() -> io::Result<Self> {
        // SAFETY: 目前程序的假 handle 一直有效，不必關。
        Ok(Self { id: std::process::id(), started: started(unsafe { GetCurrentProcess() })? })
    }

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

    /// 只看，不能結束它。
    pub fn look(self) -> Option<OwnedHandle> {
        self.open(0)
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

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// 用 [`detach`] 啟動的程序。放掉它不會結束程序。
pub struct Detached(OwnedHandle);

impl Detached {
    /// 還在執行時是 `None`，結束了是結束代碼。
    pub fn code(&self) -> io::Result<Option<u32>> {
        // SAFETY: handle 還開著。
        if unsafe { WaitForSingleObject(self.0.as_raw_handle(), 0) } == WAIT_TIMEOUT {
            return Ok(None);
        }
        let mut code = 0;
        // SAFETY: 同上，只寫入區域變數。
        if unsafe { GetExitCodeProcess(self.0.as_raw_handle(), &mut code) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Some(code))
    }
}

/// 登出或關機時，讓 Windows 最先通知這個程序，等它做完（最多 5 秒）才輪到別的程式。
/// 不這樣做的話，Java 和保管程序同時收到通知，不到 1 秒就被結束，來不及存檔。
/// 由這個程序啟動的程式不會繼承，還是平常的順序。
pub fn leave_first() {
    // 給一般程式用的最前面；預設是 0x280。
    const FIRST: u32 = 0x3FF;
    // SAFETY: 只改這個程序自己的順序；失敗時照平常的順序。
    unsafe { SetProcessShutdownParameters(FIRST, 0) };
}

/// 啟動一個不會跟著目前程式結束的程序。`args` 不能有空白或引號。
///
/// 從終端機或別的工具開啟 AnvilKit 時，可能被放在「一起結束」的 Job 裡，所以先要求離開；
/// 那個 Job 不允許時，再用一般的方式啟動。
///
/// 不用標準函式庫：它一定會讓新的程序繼承目前開著的檔案和管道，視窗關掉之後還會一直占著。
pub fn detach(exe: &Path, args: &[&str]) -> io::Result<Detached> {
    if args.iter().any(|arg| arg.is_empty() || arg.contains([' ', '\t', '"'])) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let path: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
    // 路徑裡不可能有引號。
    let rest: String = args.iter().map(|arg| format!(" {arg}")).collect();
    let (open, close) = (wide("\""), wide(&format!("\"{rest}\0")));
    let line = [open, exe.as_os_str().encode_wide().collect(), close].concat();
    let spawn = |flags| {
        // CreateProcessW 會改寫這一段，所以每次都用新的。
        let mut line = line.clone();
        // SAFETY: 全部是 0 的結構是有效的初值，字串都以 0 結尾；兩個 handle 都由 `OwnedHandle` 關閉。
        unsafe {
            let mut start: STARTUPINFOW = zeroed();
            start.cb = size_of::<STARTUPINFOW>() as u32;
            let mut made: PROCESS_INFORMATION = zeroed();
            let (no, none) = (null(), null());
            let flags = CREATE_NO_WINDOW | flags;
            if CreateProcessW(path.as_ptr(), line.as_mut_ptr(), no, no, 0, flags, none, null(), &start, &mut made) == 0 {
                return Err(io::Error::last_os_error());
            }
            drop(OwnedHandle::from_raw_handle(made.hThread));
            Ok(Detached(OwnedHandle::from_raw_handle(made.hProcess)))
        }
    };
    match spawn(CREATE_BREAKAWAY_FROM_JOB) {
        Err(e) if e.raw_os_error() == Some(ACCESS_DENIED) => spawn(0),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use std::process::{Command, Stdio};
    use std::time::Instant;

    use super::*;

    fn sleeper() -> Child {
        Command::new("ping").args(["-n", "60", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap()
    }

    #[test]
    fn a_detached_process_reports_its_code() {
        let cmd = std::path::PathBuf::from(std::env::var_os("ComSpec").unwrap());
        let child = detach(&cmd, &["/c", "exit", "3"]).unwrap();
        let start = Instant::now();
        let code = loop {
            if let Some(code) = child.code().unwrap() {
                break code;
            }
            assert!(start.elapsed().as_secs() < 10);
        };
        assert_eq!(code, 3);
        assert!(detach(&cmd, &["a b"]).is_err() && detach(&cmd, &["a\"b"]).is_err() && detach(&cmd, &[""]).is_err());
        assert!(detach(Path::new("C:/沒有 這個.exe"), &[]).is_err());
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
