//! 連結 Google 帳號（計畫 6.15）。只要求 `drive.file`：只看得到 AnvilKit 自己放上去的檔案。
//!
//! 用系統的瀏覽器登入，結果送回這台電腦的暫時連接埠。用戶端代碼由發佈的人在建置時提供，沒有提供的版本
//! 看不到這個選項，也不會連線到 Google。

use std::fmt;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, channel};
use std::thread::{self, sleep};
use std::time::{Duration, Instant};

use anvilkit_component::Home;
use anvilkit_component::download::Request;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::fetch::Cancel;
use crate::secret::{self, base64url, random};

pub const SCOPE: &str = "https://www.googleapis.com/auth/drive.file";
/// 使用者可以自己在這裡看到並移除 AnvilKit。
pub const PERMISSIONS: &str = "https://myaccount.google.com/connections";
/// 登入最多等這麼久。
pub const LOGIN: Duration = Duration::from_secs(300);
/// 回應最多讀這麼多；都是很短的 JSON。
const LIMIT: u64 = 1 << 20;

/// 沒有做到的原因。文字會給人看，也會寫進事件，所以不能有憑證或網址。
#[derive(Debug)]
pub enum Trouble {
    Cancelled,
    /// 還沒連結帳號。
    Unlinked,
    /// 使用者在 Google 那邊移除了，或太久沒有使用。
    Revoked,
    /// 在 Google 的頁面按了取消，或沒有勾選權限。
    Denied,
    /// 太久沒有完成登入。
    Late,
    Offline(String),
    /// Google 太忙，或用得太快。
    Busy,
    /// 雲端的空間不夠。
    Full,
    Missing,
    /// 內容和本機的不同，或 Google 沒有說內容是什麼。
    Mismatch,
    /// Google 專案的設定有問題，要由作者處理。
    Setup(String),
    Refused(u32, String),
    Disk(io::Error),
}

impl fmt::Display for Trouble {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => write!(f, "已經取消"),
            Self::Unlinked => write!(f, "還沒有連結 Google 帳號"),
            Self::Revoked => write!(f, "Google 的授權已經失效，請到「備份」重新連結"),
            Self::Denied => write!(f, "沒有得到你的同意。要連結的話，請再試一次並允許存取"),
            Self::Late => write!(f, "太久沒有完成登入，請再試一次"),
            Self::Offline(reason) => write!(f, "連不上 Google：{reason}"),
            Self::Busy => write!(f, "Google 現在太忙，稍後會再試"),
            Self::Full => write!(f, "Google 雲端硬碟的空間不夠"),
            Self::Missing => write!(f, "Google 雲端硬碟裡找不到這個檔案，可能被刪掉了，或是在另一個帳號裡"),
            Self::Mismatch => write!(f, "放到 Google 之後，內容和本機的不同，下次會重傳"),
            Self::Setup(code) => write!(f, "這一版 AnvilKit 的 Google 設定不能用（{code}），請告訴作者"),
            Self::Refused(status, code) if code.is_empty() => write!(f, "Google 沒有接受（{status}）"),
            Self::Refused(status, code) => write!(f, "Google 沒有接受（{status}，{code}）"),
            Self::Disk(e) if e.kind() == io::ErrorKind::StorageFull => write!(f, "這台電腦的磁碟空間不夠"),
            Self::Disk(e) => write!(f, "讀寫這台電腦的檔案時失敗（{e}）"),
        }
    }
}

impl std::error::Error for Trouble {}

impl Trouble {
    /// 對全部的備份都一樣，不必再試下一份。
    pub fn is_general(&self) -> bool {
        !matches!(self, Self::Missing | Self::Mismatch | Self::Disk(_) | Self::Refused(..))
    }
}

/// 這一版主程式用哪個 Google 專案，以及 Google 的網址。
#[derive(Clone)]
pub struct Google {
    id: String,
    secret: String,
    sign_in: String,
    tokens: String,
    pub(crate) api: String,
    /// 再試之前等多久的單位，以及一次上傳多少。
    pub pace: Duration,
    pub chunk: u32,
    fake: bool,
}

/// 測試與開發用：換成假的 Google。發佈版沒有。
#[cfg(debug_assertions)]
pub const GOOGLE_ENV: &str = "ANVILKIT_GOOGLE";

impl Google {
    /// 沒有用戶端代碼的版本是 `None`。
    pub fn provided() -> Option<Self> {
        #[cfg(debug_assertions)]
        if let Ok(site) = std::env::var(GOOGLE_ENV) {
            return (!site.is_empty()).then(|| Self::at(&site));
        }
        let id = option_env!("ANVILKIT_GOOGLE_ID").filter(|id| !id.is_empty())?;
        Some(Self::real(id, option_env!("ANVILKIT_GOOGLE_SECRET").unwrap_or_default()))
    }

    /// 真的 Google，用這個用戶端代碼。
    pub fn real(id: &str, secret: &str) -> Self {
        Self {
            id: id.into(),
            secret: secret.into(),
            sign_in: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            tokens: "https://oauth2.googleapis.com".into(),
            api: "https://www.googleapis.com".into(),
            pace: Duration::from_secs(1),
            chunk: 32 << 20,
            fake: false,
        }
    }

    /// 假的 Google 在 `site`；等的時間和每次上傳的大小都縮小。
    pub fn at(site: &str) -> Self {
        Self {
            id: "fake-client".into(),
            secret: "fake-secret".into(),
            sign_in: format!("{site}/auth"),
            tokens: site.into(),
            api: site.into(),
            pace: Duration::from_millis(5),
            chunk: 256 << 10,
            fake: true,
        }
    }

    /// 開啟登入的頁面。
    pub fn browse(&self, url: &str) -> io::Result<()> {
        if self.fake {
            // 測試時不打開真的瀏覽器：假的 Google 會直接轉回來。
            let url = url.to_owned();
            thread::spawn(move || _ = Request::new("GET", &url).send(&[]));
            return Ok(());
        }
        browse(url)
    }

    /// 送一張表單，收 JSON。
    fn form(&self, url: &str, fields: &[(&str, &str)]) -> Result<Value, Trouble> {
        let body: Vec<String> = fields.iter().map(|(name, value)| format!("{name}={}", encode(value))).collect();
        let request = Request {
            headers: &[("Content-Type", "application/x-www-form-urlencoded")],
            follow: false,
            ..Request::new("POST", url)
        };
        let reply = request.send(body.join("&").as_bytes()).map_err(offline)?;
        let mut text = Vec::new();
        reply.copy(&mut text, LIMIT, &|_| Ok(())).map_err(offline)?;
        let answer: Value = serde_json::from_slice(&text).unwrap_or_default();
        match reply.status {
            200 => Ok(answer),
            429 | 500..=599 => Err(Trouble::Busy),
            status => Err(match code(answer["error"].as_str()) {
                code if code == "invalid_grant" => Trouble::Revoked,
                code if ["invalid_client", "deleted_client", "unauthorized_client", "redirect_uri_mismatch"].contains(&code.as_str()) => {
                    Trouble::Setup(code)
                }
                code => Trouble::Refused(status, code),
            }),
        }
    }
}

/// 只留代碼會用到的字，才不會把別的內容寫進紀錄。
pub(crate) fn code(text: Option<&str>) -> String {
    text.unwrap_or_default().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(60).collect()
}

pub(crate) fn offline(e: io::Error) -> Trouble {
    if crate::backup::is_cancelled(&e) { Trouble::Cancelled } else { Trouble::Offline(e.to_string()) }
}

/// 用預設的瀏覽器開啟。
pub fn browse(url: &str) -> io::Result<()> {
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (open, url) = (wide("open"), wide(url));
    // SAFETY: 字串都以 0 結尾，活得比呼叫久。
    let done = unsafe { ShellExecuteW(null_mut(), open.as_ptr(), url.as_ptr(), null(), null(), SW_SHOWNORMAL) };
    // 照說明，大於 32 才是成功。
    if done as usize > 32 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// 網址裡的文字，照 RFC 3986。
pub fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let (mut out, mut at) = (Vec::new(), 0);
    while at < bytes.len() {
        let pair = bytes.get(at + 1..at + 3).and_then(|two| u8::from_str_radix(std::str::from_utf8(two).ok()?, 16).ok());
        match (bytes[at], pair) {
            (b'%', Some(byte)) => {
                out.push(byte);
                at += 2;
            }
            (b'+', _) => out.push(b' '),
            (byte, _) => out.push(byte),
        }
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 連結的帳號，加密後放在 `google.bin`；全部的伺服器共用。故意沒有 `Debug`。
#[derive(Clone, Serialize, Deserialize)]
struct Stored {
    /// 用哪個用戶端代碼連結的。換了專案時，舊的不能用。
    client: String,
    refresh: String,
    email: String,
    name: String,
    #[serde(default)]
    revoked: bool,
}

/// 給畫面看的。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Account {
    pub email: String,
    pub name: String,
    /// 授權已經失效，要重新連結。
    pub revoked: bool,
}

fn file(home: &Home) -> PathBuf {
    home.path().join("google.bin")
}

fn stored(home: &Home) -> Option<Stored> {
    secret::load(&file(home))
}

pub fn account(home: &Home, google: &Google) -> Option<Account> {
    stored(home).map(|stored| Account {
        revoked: stored.revoked || stored.client != google.id,
        email: stored.email,
        name: stored.name,
    })
}

/// 用存著的授權換一個短時間的憑證，傳回它和還能用多久。
pub(crate) fn access(home: &Home, google: &Google) -> Result<(String, Duration), Trouble> {
    let stored = stored(home).ok_or(Trouble::Unlinked)?;
    if stored.revoked || stored.client != google.id {
        return Err(Trouble::Revoked);
    }
    let fields = [
        ("client_id", google.id.as_str()),
        ("client_secret", &google.secret),
        ("refresh_token", &stored.refresh),
        ("grant_type", "refresh_token"),
    ];
    let answer = google.form(&format!("{}/token", google.tokens), &fields).inspect_err(|e| {
        if matches!(e, Trouble::Revoked) {
            let _ = secret::store(&file(home), &Stored { revoked: true, ..stored.clone() });
        }
    })?;
    token(&answer)
}

fn token(answer: &Value) -> Result<(String, Duration), Trouble> {
    let token = answer["access_token"].as_str().ok_or_else(|| Trouble::Refused(200, "no_token".into()))?;
    Ok((token.into(), Duration::from_secs(answer["expires_in"].as_u64().unwrap_or(3_000))))
}

/// 登入並記住帳號。`open` 用來開啟瀏覽器。`limit` 之內沒有完成就放棄。
pub fn link(
    home: &Home, google: &Google, open: &dyn Fn(&str) -> io::Result<()>, cancel: &Cancel, limit: Duration,
) -> Result<Account, Trouble> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(no_port)?;
    let back = format!("http://{}", listener.local_addr().map_err(no_port)?);
    let (state, verifier) = (random().map_err(Trouble::Disk)?, random().map_err(Trouble::Disk)?);
    let challenge = base64url(&Sha256::digest(verifier.as_bytes()));
    let query = [
        ("client_id", google.id.as_str()),
        ("redirect_uri", &back),
        ("response_type", "code"),
        ("scope", SCOPE),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
        ("state", &state),
        ("prompt", "select_account"),
    ];
    let query: Vec<String> = query.iter().map(|(name, value)| format!("{name}={}", encode(value))).collect();
    let door = Door::open(listener)?;
    open(&format!("{}?{}", google.sign_in, query.join("&"))).map_err(|e| Trouble::Offline(format!("不能開啟瀏覽器（{e}）")))?;

    let deadline = Instant::now() + limit;
    let (code, visitor) = loop {
        cancel.check().map_err(|_| Trouble::Cancelled)?;
        if Instant::now() > deadline {
            return Err(Trouble::Late);
        }
        let Ok(visit) = door.visits.recv_timeout(Duration::from_millis(100)) else { continue };
        match visit.get("state") {
            Some(theirs) if theirs == state => {}
            // 別的程式也連得到這個連接埠。不是這次登入的就不理它，繼續等真的。
            Some(_) => {
                visit.say(400, "這不是這一次登入的頁面", "請回到 AnvilKit，再按一次「連結 Google 帳號」。");
                continue;
            }
            None => {
                visit.say(404, "這裡沒有東西", "請回到 AnvilKit。");
                continue;
            }
        }
        match (visit.get("code"), visit.get("error")) {
            (Some(code), None) => break (code, visit),
            (_, error) => {
                visit.say(200, "沒有連結", "你沒有同意。可以關掉這個分頁，回到 AnvilKit。");
                return Err(match error.as_deref() {
                    Some("access_denied") | None => Trouble::Denied,
                    other => Trouble::Refused(200, self::code(other)),
                });
            }
        }
    };
    let done = finish(home, google, &code, &verifier, &back);
    match &done {
        Ok(_) => visitor.say(200, "連結好了", "可以關掉這個分頁，回到 AnvilKit。"),
        Err(e) => visitor.say(200, "沒有連結成功", &format!("{e}。請回到 AnvilKit。")),
    }
    done
}

fn no_port(e: io::Error) -> Trouble {
    Trouble::Offline(format!("這台電腦沒有可以用的連接埠，收不到登入的結果（{e}）"))
}

fn finish(home: &Home, google: &Google, code: &str, verifier: &str, back: &str) -> Result<Account, Trouble> {
    let fields = [
        ("client_id", google.id.as_str()),
        ("client_secret", &google.secret),
        ("code", code),
        ("code_verifier", verifier),
        ("grant_type", "authorization_code"),
        ("redirect_uri", back),
    ];
    let answer = google.form(&format!("{}/token", google.tokens), &fields).map_err(|e| match e {
        // 登入的代碼只能用一次，而且很快就過期。
        Trouble::Revoked => Trouble::Late,
        other => other,
    })?;
    // 使用者可以只登入、不勾權限。
    if !answer["scope"].as_str().is_some_and(|scope| scope.split(' ').any(|one| one == SCOPE)) {
        return Err(Trouble::Denied);
    }
    let (token, _) = token(&answer)?;
    let refresh = answer["refresh_token"].as_str().ok_or_else(|| Trouble::Refused(200, "no_refresh_token".into()))?;
    let user = crate::drive::about(google, &token)?;
    let text = |name: &str| user[name].as_str().unwrap_or_default().chars().filter(|c| !c.is_control()).take(200).collect::<String>();
    let stored = Stored {
        client: google.id.clone(),
        refresh: refresh.into(),
        email: text("emailAddress"),
        name: text("displayName"),
        revoked: false,
    };
    secret::store(&file(home), &stored).map_err(Trouble::Disk)?;
    Ok(Account { email: stored.email, name: stored.name, revoked: false })
}

/// 中斷連結：先向 Google 撤銷，再刪掉這台電腦上的。傳回 `false` 是沒有撤銷成功，要請使用者自己到 Google 移除。
pub fn unlink(home: &Home, google: &Google) -> io::Result<bool> {
    let Some(stored) = stored(home) else {
        // 解不開的（例如從別台電腦複製來的）也要刪掉。
        return fs::remove_file(file(home)).map(|()| false).or_else(gone);
    };
    let revoked = match google.form(&format!("{}/revoke", google.tokens), &[("token", &stored.refresh)]) {
        Ok(_) => true,
        // 本來就已經失效了。
        Err(Trouble::Refused(400, code)) => code == "invalid_token",
        Err(_) => false,
    };
    fs::remove_file(file(home)).map(|()| revoked).or_else(gone)
}

fn gone(e: io::Error) -> io::Result<bool> {
    if e.kind() == io::ErrorKind::NotFound { Ok(true) } else { Err(e) }
}

/// 等瀏覽器回來的連接埠。放掉時就關起來。
struct Door {
    visits: Receiver<Visit>,
    closed: Arc<AtomicBool>,
}

struct Visit {
    query: Vec<(String, String)>,
    stream: TcpStream,
}

impl Door {
    fn open(listener: TcpListener) -> Result<Self, Trouble> {
        listener.set_nonblocking(true).map_err(no_port)?;
        let closed = Arc::new(AtomicBool::new(false));
        let (send, visits) = channel();
        let mine = closed.clone();
        thread::spawn(move || {
            while !mine.load(Relaxed) {
                let Ok((stream, _)) = listener.accept() else {
                    sleep(Duration::from_millis(30));
                    continue;
                };
                // 瀏覽器可能先連上來占位置，不能讓它擋住真的那一個。
                let send = send.clone();
                thread::spawn(move || {
                    if let Some(visit) = Visit::read(stream) {
                        let _ = send.send(visit);
                    }
                });
            }
        });
        Ok(Self { visits, closed })
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        self.closed.store(true, Relaxed);
    }
}

impl Visit {
    fn read(stream: TcpStream) -> Option<Self> {
        stream.set_nonblocking(false).ok()?;
        stream.set_read_timeout(Some(Duration::from_secs(10))).ok()?;
        stream.set_write_timeout(Some(Duration::from_secs(5))).ok()?;
        let mut lines = BufReader::new((&stream).take(16 << 10));
        let mut first = String::new();
        lines.read_line(&mut first).ok()?;
        // 標頭要讀完，不然先關掉時瀏覽器收不到回答。
        let mut line = String::new();
        while lines.read_line(&mut line).is_ok_and(|read| read > 2) {
            line.clear();
        }
        let path = first.strip_prefix("GET ")?.split(' ').next()?;
        let query = path.split_once('?').map_or("", |(_, query)| query);
        let query = query.split('&').filter_map(|pair| pair.split_once('=')).map(|(name, value)| (decode(name), decode(value)));
        Some(Self { query: query.collect(), stream })
    }

    fn get(&self, name: &str) -> Option<String> {
        self.query.iter().find(|(key, _)| key == name).map(|(_, value)| value.clone())
    }

    /// 在瀏覽器裡說一句話。文字都是這裡寫的，不含網址裡的內容。
    fn say(&self, status: u32, title: &str, text: &str) {
        let body = format!(
            "<!DOCTYPE html><html lang=\"zh-Hant\"><meta charset=\"utf-8\"><title>AnvilKit</title>\
             <body style=\"font:18px/1.7 sans-serif;max-width:32em;margin:15vh auto;padding:0 1em\"><h1>{title}</h1><p>{text}</p></body></html>"
        );
        let head = format!(
            "HTTP/1.1 {status} OK\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = (&self.stream).write_all(head.as_bytes()).and_then(|()| (&self.stream).write_all(body.as_bytes()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_in_urls() {
        assert_eq!(encode("a b/中~"), "a%20b%2F%E4%B8%AD~");
        assert_eq!(decode("a%20b%2F%E4%B8%AD~+%zz%"), "a b/中~ %zz%");
        // RFC 7636 附錄 B 的例子。
        let challenge = base64url(&Sha256::digest(b"dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"));
        assert_eq!(challenge, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }
}
