//! 用 Windows 內建的 WinHTTP 下載，會沿用系統的代理伺服器與憑證，也自動跟著轉址。

use std::ffi::c_void;
use std::io::{self, Write};
use std::ptr::{null, null_mut};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::time::Duration;

use windows_sys::Win32::Networking::WinHttp::*;

const TIMEOUT_MS: i32 = 30_000;
/// 多久看一次有沒有取消。
const LOOK: Duration = Duration::from_millis(100);

struct Handle(*mut c_void);

impl Handle {
    fn new(handle: *mut c_void) -> io::Result<Self> {
        if handle.is_null() { Err(last_error()) } else { Ok(Self(handle)) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: 只包裝剛建立成功的 handle，而且只關一次。
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn check(succeeded: i32) -> io::Result<()> {
    if succeeded == 0 { Err(last_error()) } else { Ok(()) }
}

/// WinHTTP 的錯誤碼不在系統的訊息表裡，直接顯示會是英文加亂碼。
fn last_error() -> io::Error {
    let error = io::Error::last_os_error();
    match error.raw_os_error().and_then(|code| u32::try_from(code).ok()) {
        Some(code @ 12000..=12999) => io::Error::other(explain(code)),
        _ => error,
    }
}

fn explain(code: u32) -> String {
    let reason = match code {
        ERROR_WINHTTP_TIMEOUT => "伺服器太久沒有回應",
        ERROR_WINHTTP_NAME_NOT_RESOLVED => "找不到伺服器，可能沒有連上網路",
        ERROR_WINHTTP_CANNOT_CONNECT => "連不上伺服器，可能被防火牆或代理伺服器擋住",
        ERROR_WINHTTP_CONNECTION_ERROR | ERROR_WINHTTP_INVALID_SERVER_RESPONSE => "連線中途斷掉",
        ERROR_WINHTTP_SECURE_FAILURE => "伺服器的安全憑證不能使用，請檢查電腦的日期與時間",
        ERROR_WINHTTP_INVALID_URL | ERROR_WINHTTP_UNRECOGNIZED_SCHEME => "網址不正確",
        ERROR_WINHTTP_AUTODETECTION_FAILED | ERROR_WINHTTP_UNABLE_TO_DOWNLOAD_SCRIPT => "讀不到系統的代理伺服器設定",
        _ => return format!("網路錯誤 {code}"),
    };
    format!("{reason}（{code}）")
}

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// 把 `url` 的內容寫進 `out`，每收到一段就回報累計的位元組。超過 `limit` 時停止。伺服器沒有這個檔案時是 `NotFound`。
pub fn download(url: &str, out: &mut impl Write, limit: u64, progress: &dyn Fn(u64)) -> io::Result<u64> {
    download_as("AnvilKit", url, out, limit, progress, &|| false)
}

/// 和 [`download`] 相同，`agent` 是向網站表明的身分。`stop` 是 `true` 時馬上停止，錯誤是 `Interrupted`。
///
/// WinHTTP 卡住時不會返回，也不能從別的執行緒安全地關掉它。所以連線在另一個執行緒做，
/// 要停止時不等它：它最晚在逾時後自己結束，收到的東西沒有人要。
pub fn download_as(
    agent: &str,
    url: &str,
    out: &mut impl Write,
    limit: u64,
    progress: &dyn Fn(u64),
    stop: &dyn Fn() -> bool,
) -> io::Result<u64> {
    begin(agent, url, true, out, limit, progress, stop)
}

/// 網站要轉到別的網址，見 [`download_here`]。
#[derive(Debug)]
pub struct Moved {
    pub status: u32,
    pub to: String,
}

impl std::fmt::Display for Moved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "網站轉到 {}（{}）", self.to, self.status)
    }
}

impl std::error::Error for Moved {}

/// 和 [`download_as`] 相同，但是不跟著轉址：要轉時，錯誤裡是 [`Moved`]。
pub fn download_here(
    url: &str,
    out: &mut impl Write,
    limit: u64,
    progress: &dyn Fn(u64),
    stop: &dyn Fn() -> bool,
) -> io::Result<u64> {
    begin("AnvilKit", url, false, out, limit, progress, stop)
}

fn begin(
    agent: &str,
    url: &str,
    follow: bool,
    out: &mut impl Write,
    limit: u64,
    progress: &dyn Fn(u64),
    stop: &dyn Fn() -> bool,
) -> io::Result<u64> {
    let (send, parts) = sync_channel(4);
    let (agent, url) = (agent.to_owned(), url.to_owned());
    std::thread::Builder::new().spawn(move || {
        let end = receive(&agent, &url, follow, &send);
        let _ = send.send(end.map(|()| None));
    })?;
    collect(&parts, out, limit, progress, stop)
}

/// 收到的一段；`None` 是全部收完了。
type Part = io::Result<Option<Vec<u8>>>;

fn collect(
    parts: &Receiver<Part>,
    out: &mut impl Write,
    limit: u64,
    progress: &dyn Fn(u64),
    stop: &dyn Fn() -> bool,
) -> io::Result<u64> {
    let mut total = 0;
    loop {
        if stop() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let bytes = match parts.recv_timeout(LOOK) {
            Ok(Ok(Some(bytes))) => bytes,
            Ok(Ok(None)) => return Ok(total),
            Ok(Err(e)) => return Err(e),
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Err(io::Error::other("連線中途斷掉")),
        };
        total += bytes.len() as u64;
        if total > limit {
            return Err(io::Error::other("檔案比預期大"));
        }
        out.write_all(&bytes)?;
        progress(total);
    }
}

/// 連線並把內容一段一段送出去。沒有人收時就停止。
fn receive(agent: &str, url: &str, follow: bool, send: &SyncSender<Part>) -> io::Result<()> {
    let url = wide(url);
    // SAFETY: 字串都以 0 結尾，而且活得比呼叫久；緩衝區的長度照實傳入；handle 由 Handle 關閉。
    unsafe {
        let mut parts = URL_COMPONENTS {
            dwStructSize: size_of::<URL_COMPONENTS>() as u32,
            dwHostNameLength: u32::MAX,
            dwUrlPathLength: u32::MAX,
            ..Default::default()
        };
        check(WinHttpCrackUrl(url.as_ptr(), 0, 0, &mut parts))?;
        let host = std::slice::from_raw_parts(parts.lpszHostName, parts.dwHostNameLength as usize);
        let host: Vec<u16> = host.iter().copied().chain([0]).collect();
        let secure = if parts.nScheme == WINHTTP_INTERNET_SCHEME_HTTPS { WINHTTP_FLAG_SECURE } else { 0 };

        let agent = wide(agent);
        let session = Handle::new(WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0))?;
        check(WinHttpSetTimeouts(session.0, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS))?;
        let connection = Handle::new(WinHttpConnect(session.0, host.as_ptr(), parts.nPort, 0))?;
        let get = wide("GET");
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            get.as_ptr(),
            parts.lpszUrlPath,
            null(),
            null(),
            null(),
            secure,
        ))?;
        if !follow {
            let never = WINHTTP_DISABLE_REDIRECTS;
            check(WinHttpSetOption(request.0, WINHTTP_OPTION_DISABLE_FEATURE, (&raw const never).cast(), 4))?;
        }
        check(WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0))?;
        check(WinHttpReceiveResponse(request.0, null_mut()))?;

        let (mut status, mut size) = (0u32, 4u32);
        check(WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&raw mut status).cast(),
            &mut size,
            null_mut(),
        ))?;
        if status == 404 {
            return Err(io::ErrorKind::NotFound.into());
        }
        if !follow && matches!(status, 300..=303 | 307 | 308) {
            // 第一次只問有多長（位元組）。
            let mut size = 0u32;
            WinHttpQueryHeaders(request.0, WINHTTP_QUERY_LOCATION, null(), null_mut(), &mut size, null_mut());
            let mut to = vec![0u16; size as usize / 2 + 1];
            let mut size = (to.len() * 2) as u32;
            check(WinHttpQueryHeaders(request.0, WINHTTP_QUERY_LOCATION, null(), to.as_mut_ptr().cast(), &mut size, null_mut()))?;
            to.truncate(size as usize / 2);
            return Err(io::Error::other(Moved { status, to: String::from_utf16_lossy(&to) }));
        }
        if status != 200 {
            return Err(io::Error::other(format!("伺服器回應 {status}")));
        }
        // 網站說有多大；沒有說時是 `None`。
        let (mut length, mut size) = (0u64, 8u32);
        let told = WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER64,
            null(),
            (&raw mut length).cast(),
            &mut size,
            null_mut(),
        );
        let length = (told != 0).then_some(length);
        let mut buffer = vec![0u8; 1 << 16];
        let mut total = 0;
        loop {
            let mut read = 0;
            check(WinHttpReadData(request.0, buffer.as_mut_ptr().cast(), buffer.len() as u32, &mut read))?;
            if read == 0 {
                // 中途斷線時 WinHTTP 不會報錯，只是提早結束。
                if length.is_some_and(|length| total < length) {
                    return Err(io::Error::other("連線中途斷掉"));
                }
                return Ok(());
            }
            total += u64::from(read);
            if send.send(Ok(Some(buffer[..read as usize].to_vec()))).is_err() {
                return Ok(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 系統的訊息表沒有這些代碼，直接顯示會是英文。
    #[test]
    fn every_reason_is_readable() {
        for (code, expected) in [
            (12002, "太久沒有回應"),
            (12007, "找不到伺服器"),
            (12029, "連不上伺服器"),
            (12030, "中途斷掉"),
            (12175, "安全憑證"),
        ] {
            let text = explain(code);
            assert!(text.contains(expected) && text.contains(&code.to_string()), "{text}");
        }
        assert_eq!(explain(12999), "網路錯誤 12999");
    }

    /// 只連到這台電腦：網站斷在任何地方、回答的開頭被弄壞時，不能把不完整的當成下載好了。
    #[test]
    fn broken_answers_are_never_a_finished_download() {
        use std::io::Read;
        let site = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/a", site.local_addr().unwrap());
        let body: Vec<u8> = (0..100_000u32).map(|at| (at % 251) as u8).collect();
        let mut seed = 20_261_226u64;
        let mut next = move |below: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % below
        };
        for round in 0..150 {
            // 一種先說有多大，一種分段送。
            let mut answer = if round % 2 == 0 {
                [format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).as_bytes(), &body].concat()
            } else {
                let mut all = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
                for part in body.chunks(30_000) {
                    all.extend(format!("{:x}\r\n", part.len()).bytes().chain(part.iter().copied()).chain(*b"\r\n"));
                }
                all.extend(b"0\r\n\r\n");
                all
            };
            let (all, kind) = (answer.len(), if round < 2 { 3 } else { next(3) });
            match kind {
                0 => answer.truncate(next(all - 5)),
                1 => answer.truncate(next(80)),
                2 => answer[next(60)] = next(256) as u8,
                _ => {}
            }
            let mut out = Vec::new();
            let result = std::thread::scope(|scope| {
                scope.spawn(|| {
                    let (mut stream, _) = site.accept().unwrap();
                    let _ = stream.read(&mut [0; 4_096]);
                    let _ = stream.write_all(&answer);
                    let _ = stream.shutdown(std::net::Shutdown::Write);
                    let _ = stream.read(&mut [0; 16]);
                });
                download(&url, &mut out, 1 << 20, &|_| {})
            });
            assert!(kind != 3 || (result.is_ok() && out == body), "{result:?}");
            assert!(kind == 2 || kind == 3 || result.is_err(), "第 {round} 次：只有 {} 就算下載好了", out.len());
        }
    }
}
