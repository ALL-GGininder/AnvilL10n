//! 只在這台電腦開的假 Google：登入、憑證、雲端硬碟。可以故意出錯。
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// 這幾個字不管在哪個檔案裡找到，都是洩漏。
pub const REFRESH: &str = "REFRESH-SECRET-1";
pub const ACCESS: &str = "ACCESS-SECRET-";
pub const SESSION: &str = "SESSION-SECRET-";

#[derive(Default, Clone)]
pub struct Item {
    pub name: String,
    pub mime: String,
    pub parents: Vec<String>,
    pub marks: BTreeMap<String, String>,
    pub bytes: Vec<u8>,
    pub trashed: bool,
}

#[derive(Default)]
pub struct State {
    pub items: BTreeMap<String, Item>,
    /// 還沒傳完的：（檔案的說明, 全部多大, 已經收到的）。
    pub sessions: BTreeMap<String, (Item, usize, Vec<u8>)>,
    pub challenge: String,
    pub scope: String,
    pub linked: bool,
    /// 現在有效的短期憑證是第幾個。
    pub token: u32,
    /// 每一次要求的「方法 路徑」。
    pub asked: Vec<String>,
    /// 登入的頁面要怎麼回：`deny`、`strange`（先來一個不是我們的）、`silent`、`unchecked`（不勾權限）。
    pub login: &'static str,
    /// 接下來幾次 API 要求回 503。
    pub busy: u32,
    /// 一直沒有這個項目可以用。
    pub full: bool,
    pub disabled: bool,
    /// 第幾段收到一半就斷線，之後正常。
    pub cut_piece: Option<u32>,
    pub pieces: u32,
    /// 收到幾段之後，續傳的網址就失效一次。
    pub expire_after: Option<u32>,
    /// 接下來幾個檔案的雜湊回錯的、或不回。
    pub wrong_sums: u32,
    pub no_sums: bool,
    /// 下載：第一次送到一半就斷線、內容是壞的。
    pub cut_download: bool,
    pub broken_download: bool,
    /// 每一段收完之後等一下，測試才來得及取消。
    pub slow: Duration,
    next: u32,
}

#[derive(Clone)]
pub struct FakeGoogle {
    pub url: String,
    state: Arc<Mutex<State>>,
}

fn decode(text: &str) -> String {
    let (bytes, mut out, mut at) = (text.as_bytes(), Vec::new(), 0);
    while at < bytes.len() {
        if bytes[at] == b'%' {
            out.push(u8::from_str_radix(&text[at + 1..at + 3], 16).unwrap());
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

fn pairs(text: &str) -> BTreeMap<String, String> {
    text.split('&').filter_map(|pair| pair.split_once('=')).map(|(name, value)| (name.into(), decode(value))).collect()
}

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

struct Asked {
    method: String,
    path: String,
    query: BTreeMap<String, String>,
    headers: BTreeMap<String, String>,
}

type Answer = (u32, Vec<(&'static str, String)>, Vec<u8>);

fn error(status: u32, reason: &str) -> Answer {
    (status, vec![], json!({ "error": { "code": status, "errors": [{ "reason": reason }] } }).to_string().into_bytes())
}

fn good(body: Value) -> Answer {
    (200, vec![], body.to_string().into_bytes())
}

impl FakeGoogle {
    pub fn open() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let state = State { scope: "https://www.googleapis.com/auth/drive.file".into(), ..State::default() };
        let site = Self { url: format!("http://{}", listener.local_addr().unwrap()), state: Arc::new(Mutex::new(state)) };
        let mine = site.clone();
        thread::spawn(move || {
            for stream in listener.incoming().map_while(Result::ok) {
                let site = mine.clone();
                thread::spawn(move || site.serve(&stream));
            }
        });
        site
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 雲端裡的 zip：（名稱, 在不在垃圾桶）。
    pub fn zips(&self) -> Vec<(String, bool)> {
        let state = self.state();
        state.items.values().filter(|item| item.mime.is_empty()).map(|item| (item.name.clone(), item.trashed)).collect()
    }

    pub fn count(&self, start: &str) -> usize {
        self.state().asked.iter().filter(|asked| asked.starts_with(start)).count()
    }

    fn serve(&self, stream: &TcpStream) {
        let mut input = BufReader::new(stream);
        let mut first = String::new();
        let _ = input.read_line(&mut first);
        let mut words = first.split(' ');
        let (method, target) = (words.next().unwrap_or_default().to_owned(), words.next().unwrap_or_default().to_owned());
        let mut headers = BTreeMap::new();
        for line in (&mut input).lines().map_while(Result::ok).take_while(|line| !line.is_empty()) {
            if let Some((name, value)) = line.split_once(':') {
                headers.insert(name.to_lowercase(), value.trim().to_owned());
            }
        }
        let (path, query) = target.split_once('?').unwrap_or((&target, ""));
        let asked = Asked { method, path: path.into(), query: pairs(query), headers };
        self.state().asked.push(format!("{} {}", asked.method, asked.path));
        let size: usize = asked.headers.get("content-length").and_then(|size| size.parse().ok()).unwrap_or(0);
        // 傳到一半斷線：只收一半就關掉。
        let cut = asked.method == "PUT" && size > 0 && {
            let mut state = self.state();
            state.pieces += 1;
            state.cut_piece == Some(state.pieces)
        };
        let mut body = vec![0; if cut { size / 2 } else { size }];
        if input.read_exact(&mut body).is_err() {
            return;
        }
        if cut {
            // 收到的那一半算數，照 256 KB 對齊。
            body.truncate(body.len() / (256 << 10) * (256 << 10));
            self.piece(&asked, body);
            return;
        }
        let Some((status, headers, body)) = self.answer(&asked, body) else { return };
        let mut head = format!("HTTP/1.1 {status} X\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
        for (name, value) in headers {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        let mut out = stream;
        let half = {
            let mut state = self.state();
            asked.query.contains_key("alt") && std::mem::take(&mut state.cut_download)
        };
        let shown = if half { &body[..body.len() / 2] } else { &body[..] };
        let _ = out.write_all(format!("{head}\r\n").as_bytes()).and_then(|()| out.write_all(shown));
    }

    fn answer(&self, asked: &Asked, body: Vec<u8>) -> Option<Answer> {
        let (method, path) = (asked.method.as_str(), asked.path.as_str());
        match (method, path) {
            ("GET", "/auth") => return self.sign_in(asked),
            ("POST", "/token") => return Some(self.token(&pairs(&String::from_utf8(body).unwrap()))),
            ("POST", "/revoke") => {
                let mut state = self.state();
                let known = pairs(&String::from_utf8(body).unwrap())["token"] == REFRESH && state.linked;
                state.linked = false;
                return Some(if known { good(json!({})) } else { (400, vec![], br#"{"error":"invalid_token"}"#.to_vec()) });
            }
            ("PUT", _) => {
                let slow = self.state().slow;
                let answer = self.piece(asked, body);
                thread::sleep(slow);
                return Some(answer);
            }
            _ => {}
        }
        let mut state = self.state();
        if state.busy > 0 {
            state.busy -= 1;
            return Some(error(503, "backendError"));
        }
        let bearer = format!("Bearer {ACCESS}{}", state.token);
        if !state.linked || asked.headers.get("authorization") != Some(&bearer) {
            return Some(error(401, "authError"));
        }
        if state.disabled {
            return Some(error(403, "accessNotConfigured"));
        }
        let read = |body: &[u8]| serde_json::from_slice::<Value>(body).unwrap();
        Some(match (method, path) {
            ("GET", "/drive/v3/about") => good(json!({ "user": { "displayName": "測試 使用者", "emailAddress": "someone@example.com" } })),
            ("GET", "/drive/v3/files") => {
                let query = &asked.query["q"];
                assert!(query.starts_with("trashed=false"), "{query}");
                let marks: Vec<(String, String)> = query
                    .split("appProperties has { key='")
                    .skip(1)
                    .map(|part| {
                        let words: Vec<&str> = part.split('\'').collect();
                        (words[0].into(), words[2].into())
                    })
                    .collect();
                let found = state.items.iter().find(|(_, item)| !item.trashed && marks.iter().all(|(key, value)| item.marks.get(key) == Some(value)));
                good(json!({ "files": found.map(|(id, _)| json!([{ "id": id }])).unwrap_or(json!([])) }))
            }
            ("POST", "/drive/v3/files") => {
                state.next += 1;
                let id = format!("folder-{}", state.next);
                let item = item(&read(&body));
                state.items.insert(id.clone(), item);
                good(json!({ "id": id }))
            }
            ("POST", "/upload/drive/v3/files") => {
                if state.full {
                    return Some(error(403, "storageQuotaExceeded"));
                }
                state.next += 1;
                let name = format!("{SESSION}{}", state.next);
                let size = asked.headers["x-upload-content-length"].parse().unwrap();
                state.sessions.insert(name.clone(), (item(&read(&body)), size, vec![]));
                (200, vec![("Location", format!("{}/upload/{name}", self.url))], vec![])
            }
            (_, path) => {
                let id = path.strip_prefix("/drive/v3/files/").unwrap_or_default().to_owned();
                let (no_sums, broken) = (state.no_sums, state.broken_download);
                let wrong = state.wrong_sums > 0 && asked.query.get("fields").is_some_and(|fields| fields.contains("sha256"));
                let Some(item) = state.items.get_mut(&id) else { return Some(error(404, "notFound")) };
                if method == "PATCH" {
                    item.trashed = read(&body)["trashed"].as_bool().unwrap();
                    return Some(good(json!({ "id": id })));
                }
                if asked.query.contains_key("alt") {
                    let start = asked.headers.get("range").map(|range| range["bytes=".len()..range.len() - 1].parse::<usize>().unwrap());
                    let mut bytes = item.bytes[start.unwrap_or(0)..].to_vec();
                    if broken {
                        bytes[0] ^= 0xff;
                    }
                    return Some((if start.is_some() { 206 } else { 200 }, vec![], bytes));
                }
                let mut about = json!({ "trashed": item.trashed });
                if !no_sums {
                    about["sha256Checksum"] = json!(if wrong { hex(b"other") } else { hex(&item.bytes) });
                }
                if wrong {
                    state.wrong_sums -= 1;
                }
                good(about)
            }
        })
    }

    fn sign_in(&self, asked: &Asked) -> Option<Answer> {
        let mut state = self.state();
        let query = &asked.query;
        assert_eq!((query["code_challenge_method"].as_str(), query["response_type"].as_str()), ("S256", "code"));
        assert!(query["redirect_uri"].starts_with("http://127.0.0.1:"));
        assert_eq!(query["scope"], "https://www.googleapis.com/auth/drive.file", "只能要求這一個權限");
        state.challenge = query["code_challenge"].clone();
        let back = |rest: String| Some((302, vec![("Location", format!("{}/?{rest}", query["redirect_uri"]))], vec![]));
        let theirs = &query["state"];
        match state.login {
            "silent" => Some(good(json!({}))),
            "deny" => back(format!("error=access_denied&state={theirs}")),
            "strange" => {
                state.login = "";
                let url = query["redirect_uri"].clone();
                let (host, theirs) = (url["http://".len()..].to_owned(), theirs.clone());
                // 先來不相干的：沒有內容的連線、別的網址、別人的 `state`；之後才是真的。
                thread::spawn(move || {
                    let _idle = TcpStream::connect(&host).unwrap();
                    let get = |path: &str| {
                        let mut stream = TcpStream::connect(&host).unwrap();
                        stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes()).unwrap();
                        let mut text = String::new();
                        stream.read_to_string(&mut text).unwrap();
                        text
                    };
                    assert!(get("/favicon.ico").contains("404"));
                    let text = get("/?state=bad&code=stolen");
                    assert!(text.contains("400") && text.contains("再按一次"), "{text}");
                    get(&format!("/?state={theirs}&code=good%2Fcode"));
                });
                Some(good(json!({})))
            }
            _ => back(format!("state={theirs}&code=good%2Fcode&scope=x")),
        }
    }

    fn token(&self, form: &BTreeMap<String, String>) -> Answer {
        let mut state = self.state();
        let refuse = |what: &str| (400, vec![], json!({ "error": what, "error_description": REFRESH }).to_string().into_bytes());
        if form["client_id"] != "fake-client" || form["client_secret"] != "fake-secret" {
            return refuse("invalid_client");
        }
        if form["grant_type"] == "refresh_token" {
            if !state.linked || form["refresh_token"] != REFRESH {
                return refuse("invalid_grant");
            }
        } else {
            let verifier = Sha256::digest(form["code_verifier"].as_bytes());
            if form["code"] != "good/code" || anvilkit_server::secret::base64url(&verifier) != state.challenge {
                return refuse("invalid_grant");
            }
            state.linked = true;
        }
        state.token += 1;
        let scope = if state.login == "unchecked" { String::new() } else { state.scope.clone() };
        good(json!({ "access_token": format!("{ACCESS}{}", state.token), "expires_in": 3_600, "refresh_token": REFRESH, "scope": scope, "token_type": "Bearer" }))
    }

    /// 收一段。沒有內容的是在問收到哪裡。
    fn piece(&self, asked: &Asked, body: Vec<u8>) -> Answer {
        let mut state = self.state();
        let name = asked.path.strip_prefix("/upload/").unwrap().to_owned();
        if state.expire_after.is_some_and(|after| state.pieces >= after) {
            state.expire_after = None;
            state.sessions.remove(&name);
        }
        let Some((item, size, have)) = state.sessions.get_mut(&name) else { return error(404, "notFound") };
        let range = asked.headers["content-range"].strip_prefix("bytes ").unwrap().to_owned();
        if !range.starts_with('*') {
            let start: usize = range.split('-').next().unwrap().parse().unwrap();
            assert_eq!(start, have.len(), "要從收到的下一個位元組開始");
            have.extend(body);
        }
        if have.len() < *size {
            let headers = if have.is_empty() { vec![] } else { vec![("Range", format!("bytes=0-{}", have.len() - 1))] };
            return (308, headers, vec![]);
        }
        let made = Item { bytes: std::mem::take(have), ..item.clone() };
        state.sessions.remove(&name);
        state.next += 1;
        let id = format!("file-{:03}", state.next);
        state.items.insert(id.clone(), made);
        good(json!({ "id": id }))
    }
}

fn item(about: &Value) -> Item {
    let marks = about["appProperties"].as_object().unwrap().iter().map(|(key, value)| (key.clone(), value.as_str().unwrap().to_owned()));
    Item {
        name: about["name"].as_str().unwrap().into(),
        mime: about["mimeType"].as_str().unwrap_or_default().into(),
        parents: about["parents"].as_array().into_iter().flatten().map(|id| id.as_str().unwrap().to_owned()).collect(),
        marks: marks.collect(),
        ..Item::default()
    }
}
