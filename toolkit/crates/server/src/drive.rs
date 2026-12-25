//! Google 雲端硬碟裡的檔案：續傳、核對、下載和移到垃圾桶（計畫 6.15）。
//!
//! 每個檔案都記著 SHA-256 和伺服器的編號，所以傳到一半不見的、或重新連結之後，都認得出已經放好的。

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anvilkit_component::Home;
use anvilkit_component::download::{Reply, Request};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::backup::{Saved, sha256};
use crate::fetch::Cancel;
use crate::folder::{Folder, exclusive, part};
use crate::google::{Google, Trouble, access, code, encode, offline};
use crate::secret;

/// 雲端硬碟裡的資料夾名稱。
pub const FOLDER: &str = "AnvilKit 備份";
const FOLDER_TYPE: &str = "application/vnd.google-apps.folder";
const LIMIT: u64 = 1 << 20;
/// 傳完一段之後，Google 可能要整理一下才回答。
const PATIENCE_MS: i32 = 180_000;
/// 連續失敗幾次就先放棄，下次再接著傳。
const TRIES: u32 = 5;

pub struct Drive<'a> {
    home: &'a Home,
    google: Google,
    token: RefCell<Option<(String, Instant)>>,
}

/// 傳到一半的。續傳的網址等於憑證，所以加密後才存。
#[derive(Serialize, Deserialize)]
struct Session {
    url: String,
    sha256: String,
}

type Sessions = BTreeMap<String, Session>;

fn sessions(folder: &Folder) -> PathBuf {
    folder.path().join("uploads.bin")
}

/// 續傳到哪裡了。
enum At {
    Byte(u64),
    Done(String),
    /// 續傳的網址失效了，要從頭來。
    Gone,
}

/// 帳號的名稱和信箱。登入時用，這時還沒有存檔。
pub(crate) fn about(google: &Google, token: &str) -> Result<Value, Trouble> {
    let url = format!("{}/drive/v3/about?fields=user(displayName,emailAddress)", google.api);
    let bearer = format!("Bearer {token}");
    let request = Request { headers: &[("Authorization", &bearer)], follow: false, ..Request::new("GET", &url) };
    let mut answer = body(&understood(request.send(&[]).map_err(offline)?)?)?;
    Ok(answer["user"].take())
}

/// 不是成功時，換成說得出原因的錯誤。308 是續傳用的，由呼叫的人看。
fn understood(reply: Reply) -> Result<Reply, Trouble> {
    if matches!(reply.status, 200..=299 | 308) {
        return Ok(reply);
    }
    let answer = body(&reply).unwrap_or_default();
    let error = &answer["error"];
    let reason = code(error["errors"][0]["reason"].as_str().or(error["status"].as_str()));
    Err(match (reply.status, reason.as_str()) {
        (401, _) => Trouble::Revoked,
        (_, "storageQuotaExceeded") => Trouble::Full,
        (429 | 500..=599, _) | (_, "rateLimitExceeded" | "userRateLimitExceeded" | "dailyLimitExceeded") => Trouble::Busy,
        (_, "accessNotConfigured" | "SERVICE_DISABLED") => Trouble::Setup(reason),
        (404 | 410, _) => Trouble::Missing,
        (status, _) => Trouble::Refused(status, reason),
    })
}

fn body(reply: &Reply) -> Result<Value, Trouble> {
    let mut text = Vec::new();
    reply.copy(&mut text, LIMIT, &|_| Ok(())).map_err(offline)?;
    Ok(serde_json::from_slice(&text).unwrap_or_default())
}

fn id(answer: &Value) -> Result<String, Trouble> {
    answer["id"].as_str().map(str::to_owned).ok_or_else(|| Trouble::Refused(200, "no_id".into()))
}

/// 檔案的網址。編號是 Google 給的，照樣當成一般文字處理。
fn at(id: &str) -> String {
    format!("/drive/v3/files/{}", encode(id))
}

impl<'a> Drive<'a> {
    pub fn new(home: &'a Home, google: Google) -> Self {
        Self { home, google, token: RefCell::new(None) }
    }

    fn bearer(&self) -> Result<String, Trouble> {
        if let Some((token, until)) = &*self.token.borrow()
            && Instant::now() < *until
        {
            return Ok(token.clone());
        }
        let (token, lasts) = access(self.home, &self.google)?;
        let bearer = format!("Bearer {token}");
        // 提早一分鐘換，才不會用到一半過期。
        *self.token.borrow_mut() = Some((bearer.clone(), Instant::now() + lasts.saturating_sub(Duration::from_secs(60))));
        Ok(bearer)
    }

    /// 等第 `tries` 次再試的時間，一次比一次久；等的時候也能取消。
    fn rest(&self, tries: u32, cancel: &Cancel) -> Result<(), Trouble> {
        let until = Instant::now() + self.google.pace * 2u32.pow(tries.min(6));
        while Instant::now() < until {
            cancel.check().map_err(|_| Trouble::Cancelled)?;
            sleep(until.saturating_duration_since(Instant::now()).min(Duration::from_millis(100)));
        }
        cancel.check().map_err(|_| Trouble::Cancelled)
    }

    /// 送一次要求。憑證過期就換一個；太忙或斷線時隔一下再試。
    fn ask(&self, method: &str, path: &str, headers: &[(&str, &str)], send: Option<&Value>, cancel: &Cancel) -> Result<Reply, Trouble> {
        let url = format!("{}{path}", self.google.api);
        let send = send.map(Value::to_string).unwrap_or_default();
        let (mut tries, mut renewed) = (0, false);
        loop {
            let done = self.bearer().and_then(|bearer| {
                let mut all = vec![("Authorization", bearer.as_str())];
                all.extend(headers);
                if !send.is_empty() {
                    all.push(("Content-Type", "application/json; charset=UTF-8"));
                }
                let request = Request { headers: &all, follow: false, ..Request::new(method, &url) };
                match request.send(send.as_bytes()).map_err(offline)? {
                    // 還沒過期就不能用了：換一個新的再試一次。
                    reply if reply.status == 401 && !renewed => {
                        renewed = true;
                        *self.token.borrow_mut() = None;
                        Ok(None)
                    }
                    reply => understood(reply).map(Some),
                }
            });
            match done {
                Ok(Some(reply)) => return Ok(reply),
                Ok(None) => {}
                Err(Trouble::Busy | Trouble::Offline(_)) if tries + 1 < TRIES => {
                    self.rest(tries, cancel)?;
                    tries += 1;
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// 自己放的、有這些記號的檔案。
    fn find(&self, marks: &[(&str, &str)], cancel: &Cancel) -> Result<Option<String>, Trouble> {
        // 內容都是固定的字、伺服器編號或雜湊，沒有引號。
        let marks = marks.iter().map(|(key, value)| format!(" and appProperties has {{ key='{key}' and value='{value}' }}"));
        let query = format!("trashed=false{}", marks.collect::<String>());
        let path = format!("/drive/v3/files?spaces=drive&pageSize=1&orderBy=createdTime&fields=files(id)&q={}", encode(&query));
        let answer = body(&self.ask("GET", &path, &[], None, cancel)?)?;
        Ok(answer["files"][0]["id"].as_str().map(str::to_owned))
    }

    /// 放這個伺服器備份的資料夾；沒有就建立。
    fn place(&self, server: &str, name: &str, cancel: &Cancel) -> Result<String, Trouble> {
        // 兩個伺服器同時上傳時，才不會各建立一個。
        let _turn = exclusive(&self.home.path().join("google.lock"), Duration::from_secs(60)).map_err(Trouble::Disk)?;
        let make = |name: &str, mark: (&str, &str), parent: Option<&str>| {
            if let Some(found) = self.find(&[mark], cancel)? {
                return Ok(found);
            }
            let mut about = json!({ "name": name, "mimeType": FOLDER_TYPE, "appProperties": { mark.0: mark.1 } });
            if let Some(parent) = parent {
                about["parents"] = json!([parent]);
            }
            id(&body(&self.ask("POST", "/drive/v3/files?fields=id", &[], Some(&about), cancel)?)?)
        };
        let root = make(FOLDER, ("anvilkit_root", "1"), None)?;
        make(&format!("{name}（{server}）"), ("anvilkit_folder", server), Some(&root))
    }

    /// 雲端那一份是不是完整的：Google 自己算的 SHA-256 要和本機記的相同，也不在垃圾桶。
    pub fn is_whole(&self, id: &str, saved: &Saved, cancel: &Cancel) -> Result<bool, Trouble> {
        for tries in 0..3 {
            let answer = body(&self.ask("GET", &format!("{}?fields=sha256Checksum,trashed", at(id)), &[], None, cancel)?)?;
            if answer["trashed"].as_bool() == Some(true) {
                return Ok(false);
            }
            // 剛傳完時可能還沒算好。一直沒有就當成沒有傳完。
            match answer["sha256Checksum"].as_str() {
                Some(sum) => return Ok(sum.eq_ignore_ascii_case(&saved.sha256)),
                None => self.rest(tries, cancel)?,
            }
        }
        Ok(false)
    }

    /// 放一份備份上去並核對，傳回檔案編號。中斷過的接著傳。`progress` 收到已經送了多少。
    pub fn upload(
        &self, folder: &Folder, server: &str, saved: &Saved, cancel: &Cancel, progress: &dyn Fn(u64),
    ) -> Result<String, Trouble> {
        let from = saved.local.as_ref().ok_or_else(|| Trouble::Disk(io::ErrorKind::NotFound.into()))?;
        // 本機的壞了就不要放上去，不然每次都傳完才發現不同。
        if sha256(from, cancel).map_err(disk)? != saved.sha256 {
            return Err(Trouble::Disk(io::Error::new(io::ErrorKind::InvalidData, "這台電腦上的這一份備份壞了")));
        }
        let marks = [("anvilkit_sha256", saved.sha256.as_str()), ("anvilkit_server", &folder.id)];
        if let Some(found) = self.find(&marks, cancel)?
            && self.is_whole(&found, saved, cancel)?
        {
            forget(folder, &saved.file)?;
            return Ok(found);
        }
        for again in [true, false] {
            let made = self.push(folder, server, saved, from, cancel, progress)?;
            if self.is_whole(&made, saved, cancel)? {
                return Ok(made);
            }
            // 內容不對的那一份是剛剛放的，不留著。
            let _ = self.trash(&made, cancel);
            if !again {
                break;
            }
        }
        Err(Trouble::Mismatch)
    }

    fn push(
        &self, folder: &Folder, server: &str, saved: &Saved, from: &Path, cancel: &Cancel, progress: &dyn Fn(u64),
    ) -> Result<String, Trouble> {
        let mut file = File::open(from).map_err(Trouble::Disk)?;
        let known = secret::load::<Sessions>(&sessions(folder)).and_then(|mut all| all.remove(&saved.file));
        let mut session = known.filter(|session| session.sha256 == saved.sha256).map(|session| session.url);
        // `None` 是不知道傳到哪裡，要先問。
        let (mut next, mut tries, mut starts, mut best) = (None, 0, 0, 0);
        loop {
            cancel.check().map_err(|_| Trouble::Cancelled)?;
            let Some(url) = &session else {
                starts += 1;
                if starts > 3 {
                    return Err(Trouble::Busy);
                }
                session = Some(self.begin(folder, server, saved, cancel)?);
                next = Some(0);
                continue;
            };
            let done = match next {
                None => self.query(url, saved.size),
                Some(start) => self.piece(url, &mut file, start, saved.size, cancel, progress),
            };
            match done {
                Ok(At::Done(id)) => {
                    forget(folder, &saved.file)?;
                    return Ok(id);
                }
                Ok(At::Gone) => {
                    forget(folder, &saved.file)?;
                    (session, best) = (None, 0);
                }
                Ok(At::Byte(byte)) => {
                    // 有前進才算好了；一直停在同一個地方也要放棄。
                    if byte > best {
                        (best, tries) = (byte, 0);
                    } else if next.is_some() {
                        tries += 1;
                    }
                    if tries >= TRIES {
                        return Err(Trouble::Busy);
                    }
                    progress(byte);
                    next = Some(byte);
                }
                Err(e @ (Trouble::Busy | Trouble::Offline(_))) => {
                    tries += 1;
                    if tries >= TRIES {
                        return Err(e);
                    }
                    self.rest(tries, cancel)?;
                    next = None;
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// 開始一次新的續傳，記下它的網址。
    fn begin(&self, folder: &Folder, server: &str, saved: &Saved, cancel: &Cancel) -> Result<String, Trouble> {
        let about = json!({
            "name": saved.file,
            "parents": [self.place(&folder.id, server, cancel)?],
            "appProperties": { "anvilkit_sha256": saved.sha256, "anvilkit_server": folder.id },
        });
        let size = saved.size.to_string();
        let headers = [("X-Upload-Content-Type", "application/zip"), ("X-Upload-Content-Length", size.as_str())];
        let reply = self.ask("POST", "/upload/drive/v3/files?uploadType=resumable&fields=id", &headers, Some(&about), cancel)?;
        let url = reply.header("Location").ok_or_else(|| Trouble::Refused(reply.status, "no_location".into()))?;
        let mut all: Sessions = secret::load(&sessions(folder)).unwrap_or_default();
        all.insert(saved.file.clone(), Session { url: url.clone(), sha256: saved.sha256.clone() });
        secret::store(&sessions(folder), &all).map_err(Trouble::Disk)?;
        Ok(url)
    }

    fn query(&self, url: &str, total: u64) -> Result<At, Trouble> {
        let range = format!("bytes */{total}");
        let request = Request { headers: &[("Content-Range", &range)], follow: false, patience_ms: PATIENCE_MS, ..Request::new("PUT", url) };
        arrived(request.send(&[]).map_err(offline)?)
    }

    fn piece(&self, url: &str, file: &mut File, start: u64, total: u64, cancel: &Cancel, progress: &dyn Fn(u64)) -> Result<At, Trouble> {
        let length = u64::from(self.google.chunk).min(total.saturating_sub(start));
        if length == 0 {
            // 全部送了卻沒有說完成：問它。
            return self.query(url, total);
        }
        file.seek(SeekFrom::Start(start)).map_err(Trouble::Disk)?;
        let range = format!("bytes {start}-{}/{total}", start + length - 1);
        let request = Request { headers: &[("Content-Range", &range)], follow: false, patience_ms: PATIENCE_MS, ..Request::new("PUT", url) };
        let sent = |bytes: u64| {
            progress(start + bytes);
            cancel.check().map_err(|_| io::ErrorKind::Interrupted.into())
        };
        arrived(request.send_from(file, length as u32, &sent).map_err(offline)?)
    }

    /// 移到 Google 雲端硬碟的垃圾桶。已經不在也算做到。
    pub fn trash(&self, id: &str, cancel: &Cancel) -> Result<(), Trouble> {
        match self.ask("PATCH", &format!("{}?fields=id", at(id)), &[], Some(&json!({ "trashed": true })), cancel) {
            Ok(_) | Err(Trouble::Missing) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// 下載回來並核對；沒有做完或內容不同時，不留下檔案。中途斷線就從斷掉的地方接著下載。
    pub fn download(&self, id: &str, saved: &Saved, to: &Path, cancel: &Cancel, progress: &dyn Fn(u64)) -> Result<(), Trouble> {
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(Trouble::Disk)?;
        }
        let half = Half(part(to));
        let mut out = File::create(&half.0).map_err(Trouble::Disk)?;
        let mut tries = 0;
        loop {
            let have = out.metadata().map_err(Trouble::Disk)?.len();
            if have == saved.size {
                break;
            }
            let range = format!("bytes={have}-");
            let headers = [("Range", range.as_str())];
            let headers = if have == 0 { &[][..] } else { &headers[..] };
            let reply = self.ask("GET", &format!("{}?alt=media", at(id)), headers, None, cancel)?;
            if have > 0 && reply.status != 206 {
                // 它從頭給：從頭收。
                out.set_len(0).and_then(|()| out.rewind()).map_err(Trouble::Disk)?;
            }
            let start = if reply.status == 206 { have } else { 0 };
            let got = reply.copy(&mut out, saved.size - start, &|bytes| {
                progress(start + bytes);
                cancel.check().map_err(|_| io::ErrorKind::Interrupted.into())
            });
            match got {
                Ok(_) => break,
                Err(e) if e.kind() == io::ErrorKind::StorageFull => return Err(Trouble::Disk(e)),
                Err(e) => {
                    let e = offline(e);
                    tries += 1;
                    if tries >= TRIES || !matches!(e, Trouble::Offline(_)) {
                        return Err(e);
                    }
                    self.rest(tries, cancel)?;
                }
            }
        }
        out.sync_all().map_err(Trouble::Disk)?;
        drop(out);
        if sha256(&half.0, cancel).map_err(disk)? != saved.sha256 {
            return Err(Trouble::Mismatch);
        }
        fs::rename(&half.0, to).map_err(Trouble::Disk)
    }
}

fn disk(e: io::Error) -> Trouble {
    if crate::backup::is_cancelled(&e) { Trouble::Cancelled } else { Trouble::Disk(e) }
}

fn arrived(reply: Reply) -> Result<At, Trouble> {
    match understood(reply) {
        Ok(reply) if reply.status == 308 => {
            // 沒有 `Range` 是一個位元組都還沒收到。
            let last = reply.header("Range").and_then(|range| range.rsplit('-').next()?.trim().parse::<u64>().ok());
            Ok(At::Byte(last.map_or(0, |last| last + 1)))
        }
        Ok(reply) => id(&body(&reply)?).map(At::Done),
        Err(Trouble::Missing) => Ok(At::Gone),
        Err(e) => Err(e),
    }
}

fn forget(folder: &Folder, file: &str) -> Result<(), Trouble> {
    let mut all: Sessions = secret::load(&sessions(folder)).unwrap_or_default();
    if all.remove(file).is_none() {
        return Ok(());
    }
    let done = if all.is_empty() { fs::remove_file(sessions(folder)) } else { secret::store(&sessions(folder), &all) };
    done.map_err(Trouble::Disk)
}

struct Half(PathBuf);

impl Drop for Half {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
