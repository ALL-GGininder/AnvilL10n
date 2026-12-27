//! 視窗和保管程序之間的具名管道（計畫 4.3）。
//!
//! 只有同一台電腦的同一位使用者能連。讀和寫可以同時進行，所以用重疊的 I/O：
//! 一般的 handle 在等著讀的時候，另一個執行緒寫不進去。

use std::ffi::c_void;
use std::io::{self, BufRead, Read, Write};
use std::mem::zeroed;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
    ERROR_PIPE_NOT_CONNECTED, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE, LocalFree, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
    SE_KERNEL_OBJECT,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, OWNER_SECURITY_INFORMATION, PSID, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile,
    SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT, WriteFile,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, INFINITE, OpenProcessToken, SetEvent, WaitForMultipleObjects,
};

const BUFFER: u32 = 1 << 16;
/// 一則訊息最長多少位元組；超過就當成壞掉的連線。
pub const LONGEST: usize = 1 << 20;

pub fn name(id: &str) -> String {
    format!(r"\\.\pipe\anvilkit-server-{id}")
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// 失敗時（傳回 0）換成系統的錯誤。
fn check(done: i32) -> io::Result<()> {
    if done == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

fn is(error: &io::Error, codes: &[u32]) -> bool {
    error.raw_os_error().is_some_and(|code| codes.contains(&(code as u32)))
}

fn owned(handle: *mut c_void) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: 剛開啟的有效 handle，只有這裡擁有。
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn event() -> io::Result<OwnedHandle> {
    // SAFETY: 兩個指標都可以是空的。
    owned(unsafe { CreateEventW(null(), 1, 0, null()) })
}

/// Windows 用 `LocalAlloc` 給的記憶體。
struct Local(*mut c_void);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: 只包裝系統剛給的指標，而且只還一次。
        unsafe { LocalFree(self.0) };
    }
}

fn sid_text(sid: PSID) -> io::Result<String> {
    let mut text = null_mut();
    // SAFETY: `sid` 由呼叫的一方保證有效；`text` 用完就還。
    unsafe {
        check(ConvertSidToStringSidW(sid, &mut text))?;
        let _text = Local(text.cast());
        let length = (0..).take_while(|at| *text.add(*at) != 0).count();
        Ok(String::from_utf16_lossy(std::slice::from_raw_parts(text, length)))
    }
}

/// 目前使用者的識別碼，例如 `S-1-5-21-…`。
fn me() -> io::Result<String> {
    let mut token = null_mut();
    // SAFETY: 目前程序的假 handle 不用關閉；`token` 由 `owned` 關閉。
    check(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) })?;
    let token = owned(token)?;
    // 用 u64 存放，位址才會對齊。
    let mut buffer = [0u64; 32];
    let mut length = 0;
    // SAFETY: 長度照緩衝區給；成功時開頭就是 `TOKEN_USER`，裡面的指標也指向這個緩衝區。
    unsafe {
        let size = size_of_val(&buffer) as u32;
        check(GetTokenInformation(token.as_raw_handle(), TokenUser, buffer.as_mut_ptr().cast(), size, &mut length))?;
        sid_text((*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid)
    }
}

/// 只有目前的使用者能用。
struct Security(Local);

impl Security {
    fn only_me() -> io::Result<Self> {
        let me = me()?;
        let text = wide(&format!("O:{me}D:P(A;;GA;;;{me})"));
        let mut made = null_mut();
        // SAFETY: 字串以 0 結尾；`made` 由 `Local` 歸還。
        check(unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(text.as_ptr(), SDDL_REVISION_1, &mut made, null_mut())
        })?;
        Ok(Self(Local(made)))
    }
}

// SAFETY: 建立之後只讀取。
unsafe impl Send for Security {}

struct Inner {
    pipe: OwnedHandle,
    closed: OwnedHandle,
}

impl Inner {
    fn new(pipe: OwnedHandle) -> io::Result<Self> {
        Ok(Self { pipe, closed: event()? })
    }

    /// 開始一次讀、寫或等待連線，做完才回來。`close()` 會讓它馬上失敗。
    fn run(&self, start: impl FnOnce(*mut c_void, *mut OVERLAPPED) -> i32) -> io::Result<u32> {
        let done = event()?;
        // SAFETY: 全部是 0 的結構是有效的初值。
        let mut over: OVERLAPPED = unsafe { zeroed() };
        over.hEvent = done.as_raw_handle();
        let pipe = self.pipe.as_raw_handle();
        let mut count = 0;
        // SAFETY: `over` 和呼叫的一方給的緩衝區，都活到這次動作結束；沒做完就先取消，再等它真的停下來。
        unsafe {
            if start(pipe, &mut over) == 0 {
                let error = io::Error::last_os_error();
                if !is(&error, &[ERROR_IO_PENDING]) {
                    return Err(error);
                }
                let both = [done.as_raw_handle(), self.closed.as_raw_handle()];
                if WaitForMultipleObjects(2, both.as_ptr(), 0, INFINITE) != WAIT_OBJECT_0 {
                    CancelIoEx(pipe, &over);
                    GetOverlappedResult(pipe, &over, &mut count, 1);
                    return Err(io::ErrorKind::ConnectionAborted.into());
                }
            }
            check(GetOverlappedResult(pipe, &over, &mut count, 1))?;
        }
        Ok(count)
    }
}

/// 一條連線。複製出來的是同一條，可以一個執行緒讀、另一個寫。
#[derive(Clone)]
pub struct Stream(Arc<Inner>);

impl Stream {
    /// 連到保管程序。它可能剛啟動，所以在 `limit` 之內會再試。
    pub fn connect(name: &str, limit: Duration) -> io::Result<Self> {
        let path = wide(name);
        let start = Instant::now();
        let pipe = loop {
            // 只讓對方知道我是誰，不能用我的身分做事。
            let flags = FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION;
            // SAFETY: 字串以 0 結尾，其他指標可以是空的。
            let opened = owned(unsafe {
                CreateFileW(path.as_ptr(), GENERIC_READ | GENERIC_WRITE, 0, null(), OPEN_EXISTING, flags, null_mut())
            });
            match opened {
                Ok(pipe) => break pipe,
                Err(error) => {
                    let wait = error.kind() == io::ErrorKind::NotFound || is(&error, &[ERROR_PIPE_BUSY]);
                    if !wait || start.elapsed() >= limit {
                        return Err(error);
                    }
                    sleep(Duration::from_millis(20));
                }
            }
        };
        if owner(&pipe)? != me()? {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "這個管道是別的使用者建立的"));
        }
        Ok(Self(Arc::new(Inner::new(pipe)?)))
    }

    /// 斷線；正在等著讀寫的執行緒會馬上回來。
    pub fn close(&self) {
        // SAFETY: handle 還開著。
        unsafe { SetEvent(self.0.closed.as_raw_handle()) };
    }
}

/// 管道是誰建立的。
fn owner(pipe: &OwnedHandle) -> io::Result<String> {
    let (mut sid, mut made) = (null_mut(), null_mut());
    // SAFETY: `sid` 指向 `made` 裡面，用完才還。
    unsafe {
        let code = GetSecurityInfo(
            pipe.as_raw_handle(),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut sid,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut made,
        );
        if code != 0 {
            return Err(io::Error::from_raw_os_error(code as i32));
        }
        let _made = Local(made);
        sid_text(sid)
    }
}

impl Read for &Stream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let length = u32::try_from(buffer.len()).unwrap_or(u32::MAX);
        // SAFETY: `run` 在做完或取消之後才回來，緩衝區一直都在。
        let read = self.0.run(|pipe, over| unsafe { ReadFile(pipe, buffer.as_mut_ptr(), length, null_mut(), over) });
        match read {
            // 對方關掉了。
            Err(error) if is(&error, &[ERROR_BROKEN_PIPE, ERROR_PIPE_NOT_CONNECTED]) => Ok(0),
            other => other.map(|count| count as usize),
        }
    }
}

impl Write for &Stream {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let length = u32::try_from(buffer.len()).unwrap_or(u32::MAX);
        // SAFETY: 同上。
        let wrote = self.0.run(|pipe, over| unsafe { WriteFile(pipe, buffer.as_ptr(), length, null_mut(), over) });
        wrote.map(|count| count as usize)
    }

    /// 寫的時候就已經交給系統了。不用 `FlushFileBuffers`：它會等到對方讀完。
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// 等別人連進來。
pub struct Listener {
    name: Vec<u16>,
    security: Security,
    next: Inner,
}

impl Listener {
    /// 同名的管道已經存在時失敗，不會變成別人的第二個入口。
    pub fn bind(name: &str) -> io::Result<Self> {
        let (name, security) = (wide(name), Security::only_me()?);
        let next = Inner::new(create(&name, &security, FILE_FLAG_FIRST_PIPE_INSTANCE)?)?;
        Ok(Self { name, security, next })
    }

    pub fn accept(&mut self) -> io::Result<Stream> {
        loop {
            // SAFETY: `run` 在做完之後才回來。
            match self.next.run(|pipe, over| unsafe { ConnectNamedPipe(pipe, over) }) {
                Ok(_) => break,
                Err(error) if is(&error, &[ERROR_PIPE_CONNECTED]) => break,
                // 剛連上就離開了：重設之後再等下一個。
                Err(error) if is(&error, &[ERROR_NO_DATA]) => {
                    // SAFETY: handle 還開著。
                    check(unsafe { DisconnectNamedPipe(self.next.pipe.as_raw_handle()) })?;
                }
                Err(error) => return Err(error),
            }
        }
        let next = Inner::new(create(&self.name, &self.security, 0)?)?;
        Ok(Stream(Arc::new(std::mem::replace(&mut self.next, next))))
    }
}

fn create(name: &[u16], security: &Security, first: u32) -> io::Result<OwnedHandle> {
    let security = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: security.0.0,
        bInheritHandle: 0,
    };
    let mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
    let access = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | first;
    // SAFETY: 名稱以 0 結尾，`security` 活得比呼叫久。
    owned(unsafe {
        CreateNamedPipeW(name.as_ptr(), access, mode, PIPE_UNLIMITED_INSTANCES, BUFFER, BUFFER, 0, &security)
    })
}

/// 讀一行（不含換行）。連線正常結束時是 `None`；太長或不是 UTF-8 時是錯誤。
pub fn read_line(input: &mut impl BufRead) -> io::Result<Option<String>> {
    let mut line = Vec::new();
    input.take(LONGEST as u64 + 1).read_until(b'\n', &mut line)?;
    if line.is_empty() {
        return Ok(None);
    }
    if line.pop_if(|last| *last == b'\n').is_none() {
        let reason = if line.len() > LONGEST { "訊息太長" } else { "訊息沒有寫完" };
        return Err(io::Error::new(io::ErrorKind::InvalidData, reason));
    }
    String::from_utf8(line).map(Some).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "訊息不是 UTF-8"))
}

#[cfg(test)]
mod tests {
    use std::io::BufReader;
    use std::sync::mpsc::channel;
    use std::thread;

    use windows_sys::Win32::Security::Authorization::ConvertSecurityDescriptorToStringSecurityDescriptorW;
    use windows_sys::Win32::Security::DACL_SECURITY_INFORMATION;

    use super::*;

    const SOON: Duration = Duration::from_secs(5);

    fn unique(test: &str) -> String {
        name(&format!("test-{}-{test}", std::process::id()))
    }

    fn pair(test: &str) -> (Stream, Stream) {
        let name = unique(test);
        let mut listener = Listener::bind(&name).unwrap();
        let client = thread::spawn(move || Stream::connect(&name, SOON).unwrap());
        (listener.accept().unwrap(), client.join().unwrap())
    }

    #[test]
    fn both_sides_talk_at_the_same_time() {
        let (server, client) = pair("talk");
        let lines = 2_000;
        let echo = thread::spawn(move || {
            let mut input = BufReader::new(&server);
            while let Some(line) = read_line(&mut input).unwrap() {
                (&server).write_all(format!("{line}\n").as_bytes()).unwrap();
            }
        });
        let writer = client.clone();
        let sent = thread::spawn(move || {
            for at in 0..lines {
                (&writer).write_all(format!("第 {at} 行 {}\n", "x".repeat(200)).as_bytes()).unwrap();
            }
        });
        let mut input = BufReader::new(&client);
        for at in 0..lines {
            let line = read_line(&mut input).unwrap().unwrap();
            assert!(line.starts_with(&format!("第 {at} 行 ")), "{line}");
        }
        sent.join().unwrap();
        drop(input);
        drop(client);
        echo.join().unwrap();
    }

    #[test]
    fn a_name_is_used_once() {
        let name = unique("once");
        let first = Listener::bind(&name).unwrap();
        assert!(Listener::bind(&name).is_err());
        drop(first);
        Listener::bind(&name).unwrap();
    }

    #[test]
    fn many_windows_can_connect() {
        let name = unique("many");
        let mut listener = Listener::bind(&name).unwrap();
        let (ready, wait) = channel();
        let server = thread::spawn(move || {
            let open: Vec<Stream> = (0..5).map(|_| listener.accept().unwrap()).collect();
            ready.send(()).unwrap();
            for (at, stream) in open.iter().enumerate() {
                (&mut &*stream).write_all(format!("{at}\n").as_bytes()).unwrap();
            }
            open
        });
        let clients: Vec<Stream> = (0..5).map(|_| Stream::connect(&name, SOON).unwrap()).collect();
        wait.recv().unwrap();
        for client in &clients {
            assert!(read_line(&mut BufReader::new(client)).unwrap().is_some());
        }
        server.join().unwrap();
    }

    /// 剛連上就離開的視窗，不能讓後面的連不進來。
    #[test]
    fn a_visitor_that_leaves_at_once_is_skipped() {
        let name = unique("leave");
        let mut listener = Listener::bind(&name).unwrap();
        drop(Stream::connect(&name, SOON).unwrap());
        let again = name.clone();
        let client = thread::spawn(move || {
            let client = Stream::connect(&again, SOON).unwrap();
            (&client).write_all(b"hi\n").unwrap();
            client
        });
        let mut heard = false;
        while !heard {
            let stream = listener.accept().unwrap();
            heard = read_line(&mut BufReader::new(&stream)).unwrap().is_some_and(|line| line == "hi");
        }
        client.join().unwrap();
    }

    #[test]
    fn closing_wakes_the_reader() {
        let (server, client) = pair("close");
        let reader = client.clone();
        let waiting = thread::spawn(move || read_line(&mut BufReader::new(&reader)));
        sleep(Duration::from_millis(50));
        client.close();
        assert!(waiting.join().unwrap().is_err());
        // 關掉之後才開始讀，也不會卡住。
        assert!(read_line(&mut BufReader::new(&client)).is_err());
        drop(server);
    }

    #[test]
    fn a_missing_keeper_is_reported_in_time() {
        let start = Instant::now();
        let error = Stream::connect(&unique("missing"), Duration::from_millis(100)).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn long_or_broken_messages_are_refused() {
        let line = |bytes: &[u8]| read_line(&mut BufReader::new(bytes));
        assert_eq!(line(b"").unwrap(), None);
        assert_eq!(line(b"a\nb").unwrap().unwrap(), "a");
        assert_eq!(line(b"\n").unwrap().unwrap(), "");
        assert!(line(b"a").is_err());
        assert!(line(b"\xff\n").is_err());
        let mut long = vec![b'x'; LONGEST];
        long.push(b'\n');
        assert_eq!(line(&long).unwrap().unwrap().len(), LONGEST);
        long.insert(0, b'x');
        assert!(line(&long).is_err());
    }

    /// 權限清單的文字，例如 `D:P(A;;FA;;;S-1-5-21-…)`。
    fn rules(descriptor: &Local) -> String {
        let mut text = null_mut();
        // SAFETY: `descriptor` 是系統給的；`text` 用完就還。
        unsafe {
            check(ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor.0,
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION,
                &mut text,
                null_mut(),
            ))
            .unwrap();
            let _text = Local(text.cast());
            let length = (0..).take_while(|at| *text.add(*at) != 0).count();
            String::from_utf16_lossy(std::slice::from_raw_parts(text, length))
        }
    }

    /// 權限清單裡只有自己；沒有系統、管理員或「所有人」。
    #[test]
    fn only_the_current_user_is_allowed() {
        let (_server, client) = pair("access");
        let me = me().unwrap();
        assert!(me.starts_with("S-1-"), "{me}");
        assert_eq!(owner(&client.0.pipe).unwrap(), me);
        // 管理員等內建帳號會寫成縮寫（例如 `LA`），所以預期的那一份也由系統轉成文字再比。
        let expected = wide(&format!("D:P(A;;FA;;;{me})"));
        let (mut found, mut only_me) = (null_mut(), null_mut());
        // SAFETY: 字串以 0 結尾；兩個都是系統給的指標，由 `Local` 歸還。
        let (found, only_me) = unsafe {
            let (pipe, what) = (client.0.pipe.as_raw_handle(), DACL_SECURITY_INFORMATION);
            let null = null_mut();
            assert_eq!(
                GetSecurityInfo(pipe, SE_KERNEL_OBJECT, what, null, null_mut(), null_mut(), null_mut(), &mut found),
                0
            );
            let found = Local(found);
            check(ConvertStringSecurityDescriptorToSecurityDescriptorW(
                expected.as_ptr(),
                SDDL_REVISION_1,
                &mut only_me,
                null_mut(),
            ))
            .unwrap();
            (found, Local(only_me))
        };
        assert_eq!(rules(&found), rules(&only_me));
    }
}
