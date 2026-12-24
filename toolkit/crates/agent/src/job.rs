//! Job Object：`claude` 和它開的程序放在一起，隨時可以一次結束；主程式不見了，它們也會跟著結束。

use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command};
use std::ptr::null;
use std::thread::sleep;
use std::time::{Duration, Instant};

use anvilkit_component::CREATE_NO_WINDOW;
use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicAccountingInformation,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::Threading::{
    CREATE_SUSPENDED, OpenProcess, OpenThread, PROCESS_SET_QUOTA, PROCESS_TERMINATE, ResumeThread, THREAD_SUSPEND_RESUME,
};

pub struct Job(OwnedHandle);

/// 失敗時（傳回 0）換成系統的錯誤。
fn check(done: i32) -> io::Result<()> {
    if done == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

fn owned(handle: *mut std::ffi::c_void) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: 剛開啟的有效 handle，只有這裡擁有。
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

impl Job {
    pub fn new() -> io::Result<Self> {
        // SAFETY: 兩個指標都可以是空的。
        let job = Self(owned(unsafe { CreateJobObjectW(null(), null()) })?);
        // SAFETY: 全部是數字，零是合法的初始值。
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: 指標與大小都來自同一個區域變數。
        check(unsafe {
            SetInformationJobObject(
                job.0.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        })?;
        Ok(job)
    }

    /// 先停住再放進來，它才來不及在外面開別的程序。
    pub fn spawn(command: &mut Command) -> io::Result<(Child, Self)> {
        let job = Self::new()?;
        let mut child = command.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED).spawn()?;
        // SAFETY: 兩個 handle 都還開著。
        let ready = check(unsafe { AssignProcessToJobObject(job.0.as_raw_handle(), child.as_raw_handle()) })
            .and_then(|()| resume(child.id()));
        if let Err(e) = ready {
            let _ = child.kill();
            return Err(e);
        }
        Ok((child, job))
    }

    /// 已經在執行的程序（終端機）。
    pub fn adopt(&self, id: u32) -> io::Result<()> {
        // SAFETY: 只傳數字。
        let process = owned(unsafe { OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, id) })?;
        // SAFETY: 兩個 handle 都還開著。
        check(unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), process.as_raw_handle()) })
    }

    /// 裡面還有幾個程序。
    fn count(&self) -> u32 {
        // SAFETY: 全部是數字，零是合法的初始值。
        let mut now: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { zeroed() };
        // SAFETY: 指標與大小都來自同一個區域變數；不需要實際的長度。
        let done = unsafe {
            QueryInformationJobObject(
                self.0.as_raw_handle(),
                JobObjectBasicAccountingInformation,
                (&raw mut now).cast(),
                size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                std::ptr::null_mut(),
            )
        };
        if done == 0 { 0 } else { now.ActiveProcesses }
    }

    /// 馬上結束全部的程序。
    pub fn end(&self) {
        // SAFETY: handle 還開著。已經都結束時失敗也沒關係。
        unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) };
    }

    /// 等全部的程序真的不見，檔案才放得開。時間到了還在就回傳 `false`。
    pub fn wait(&self, limit: Duration) -> bool {
        let start = Instant::now();
        while self.count() > 0 {
            if start.elapsed() > limit {
                return false;
            }
            sleep(Duration::from_millis(20));
        }
        true
    }
}

/// 讓用 `CREATE_SUSPENDED` 啟動的程序開始執行。它這時只有一個執行緒。
fn resume(process: u32) -> io::Result<()> {
    // SAFETY: 只傳數字。
    let all = owned(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) })?;
    // SAFETY: 全部是數字，零是合法的初始值。
    let mut entry: THREADENTRY32 = unsafe { zeroed() };
    entry.dwSize = size_of::<THREADENTRY32>() as u32;
    // SAFETY: `entry` 的大小已經填好，handle 還開著。
    let mut more = unsafe { Thread32First(all.as_raw_handle(), &mut entry) };
    while more != 0 {
        if entry.th32OwnerProcessID == process {
            // SAFETY: 只傳數字。
            let thread = owned(unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) })?;
            // SAFETY: handle 還開著。
            let before = unsafe { ResumeThread(thread.as_raw_handle()) };
            return if before == u32::MAX { Err(io::Error::last_os_error()) } else { Ok(()) };
        }
        // SAFETY: 同上。
        more = unsafe { Thread32Next(all.as_raw_handle(), &mut entry) };
    }
    Err(io::Error::other("找不到剛啟動的程序"))
}
