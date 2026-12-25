//! 用 Windows 內建的 WinHTTP 下載和上傳，會沿用系統的代理伺服器與憑證。

use std::ffi::c_void;
use std::io::{self, Read, Write};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Networking::WinHttp::*;

const TIMEOUT_MS: i32 = 30_000;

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
    download_as("AnvilKit", url, out, limit, progress)
}

/// 和 [`download`] 相同，`agent` 是向網站表明的身分。
pub fn download_as(
    agent: &str, url: &str, out: &mut impl Write, limit: u64, progress: &dyn Fn(u64),
) -> io::Result<u64> {
    let reply = Request { agent, ..Request::new("GET", url) }.send(&[])?;
    match reply.status {
        200 => reply.copy(out, limit, &|total| {
            progress(total);
            Ok(())
        }),
        404 => Err(io::ErrorKind::NotFound.into()),
        status => Err(io::Error::other(format!("伺服器回應 {status}"))),
    }
}

/// 一次 HTTP 要求。
pub struct Request<'a> {
    pub agent: &'a str,
    pub method: &'a str,
    pub url: &'a str,
    pub headers: &'a [(&'a str, &'a str)],
    /// 跟著網站轉到別的網址。帶著憑證的要求不能跟，才不會把憑證送到別的地方。
    pub follow: bool,
    /// 送出之後最多等多久才有回應（毫秒）。
    pub patience_ms: i32,
}

/// 網站的回應；內容還沒有讀。
pub struct Reply {
    pub status: u32,
    // 照這個順序關掉：要求、連線、工作階段。
    request: Handle,
    _connection: Handle,
    _session: Handle,
}

impl<'a> Request<'a> {
    pub fn new(method: &'a str, url: &'a str) -> Self {
        Self { agent: "AnvilKit", method, url, headers: &[], follow: true, patience_ms: TIMEOUT_MS }
    }

    pub fn send(&self, body: &[u8]) -> io::Result<Reply> {
        let length = u32::try_from(body.len()).map_err(io::Error::other)?;
        self.send_from(&mut &body[..], length, &|_| Ok(()))
    }

    /// 內容從 `body` 一段一段讀，共 `length` 個位元組。`sent` 收到送出多少，傳回錯誤就停止。
    pub fn send_from(&self, body: &mut dyn Read, length: u32, sent: &dyn Fn(u64) -> io::Result<()>) -> io::Result<Reply> {
        // 換行會變成另一個標頭。
        if self.headers.iter().any(|(name, value)| [name, value].iter().any(|text| text.contains(['\r', '\n']))) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let url = wide(self.url);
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

            let agent = wide(self.agent);
            let session = Handle::new(WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0))?;
            check(WinHttpSetTimeouts(session.0, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS, self.patience_ms))?;
            let connection = Handle::new(WinHttpConnect(session.0, host.as_ptr(), parts.nPort, 0))?;
            let method = wide(self.method);
            let request = Handle::new(WinHttpOpenRequest(
                connection.0,
                method.as_ptr(),
                parts.lpszUrlPath,
                null(),
                null(),
                null(),
                secure,
            ))?;
            if !self.follow {
                let feature = WINHTTP_DISABLE_REDIRECTS;
                check(WinHttpSetOption(request.0, WINHTTP_OPTION_DISABLE_FEATURE, (&raw const feature).cast(), 4))?;
            }
            for (name, value) in self.headers {
                let line = wide(&format!("{name}: {value}"));
                check(WinHttpAddRequestHeaders(request.0, line.as_ptr(), u32::MAX, WINHTTP_ADDREQ_FLAG_ADD))?;
            }
            check(WinHttpSendRequest(request.0, null(), 0, null(), 0, length, 0))?;
            let mut buffer = vec![0u8; if length == 0 { 0 } else { 1 << 16 }];
            let mut total = 0;
            while total < length {
                let room = buffer.len().min((length - total) as usize);
                let read = body.read(&mut buffer[..room])?;
                if read == 0 {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                let mut done = 0;
                while done < read {
                    let mut wrote = 0;
                    check(WinHttpWriteData(request.0, buffer[done..read].as_ptr().cast(), (read - done) as u32, &mut wrote))?;
                    if wrote == 0 {
                        return Err(io::ErrorKind::WriteZero.into());
                    }
                    done += wrote as usize;
                }
                total += read as u32;
                sent(u64::from(total))?;
            }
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
            Ok(Reply { status, request, _connection: connection, _session: session })
        }
    }
}

impl Reply {
    /// 一個標頭的內容；沒有時是 `None`。
    pub fn header(&self, name: &str) -> Option<String> {
        let name = wide(name);
        let mut buffer = vec![0u16; 4_096];
        let mut size = (buffer.len() * 2) as u32;
        // SAFETY: `size` 是緩衝區的位元組數；成功時換成寫了多少，不含最後的 0。
        let found = unsafe {
            WinHttpQueryHeaders(self.request.0, WINHTTP_QUERY_CUSTOM, name.as_ptr(), buffer.as_mut_ptr().cast(), &mut size, null_mut())
        };
        (found != 0).then(|| String::from_utf16_lossy(&buffer[..size as usize / 2]))
    }

    /// 把內容寫進 `out`，超過 `limit` 時停止。`progress` 收到累計的位元組，傳回錯誤就停止。
    pub fn copy(&self, out: &mut impl Write, limit: u64, progress: &dyn Fn(u64) -> io::Result<()>) -> io::Result<u64> {
        // SAFETY: 只寫入這裡的變數，長度照實傳入。
        unsafe {
            // 網站說有多大；沒有說時是 `None`。
            let (mut length, mut size) = (0u64, 8u32);
            let told = WinHttpQueryHeaders(
                self.request.0,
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
                check(WinHttpReadData(self.request.0, buffer.as_mut_ptr().cast(), buffer.len() as u32, &mut read))?;
                if read == 0 {
                    // 中途斷線時 WinHTTP 不會報錯，只是提早結束。
                    if length.is_some_and(|length| total < length) {
                        return Err(io::Error::other("連線中途斷掉"));
                    }
                    return Ok(total);
                }
                total += u64::from(read);
                if total > limit {
                    return Err(io::Error::other("檔案比預期大"));
                }
                out.write_all(&buffer[..read as usize])?;
                progress(total)?;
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
}
