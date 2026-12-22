//! 透過 WebView2 的遠端偵錯連線操作 release 版的視窗，程式本身不必留測試用的後門。

use std::error::Error;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use tungstenite::{Message, WebSocket};

use crate::proc::wait_until;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// 啟動主程式時加上這個環境變數。連接埠是 0：由系統挑一個沒人用的。
pub const ENABLE: (&str, &str) = ("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", "--remote-debugging-port=0");

pub struct Page {
    socket: WebSocket<TcpStream>,
    next_id: u64,
    /// 主控台的錯誤、沒有接住的例外、瀏覽器回報的錯誤（包含 CSP）。
    pub errors: Vec<String>,
}

impl Page {
    /// `webview` 是 WebView2 的資料夾；連接埠寫在裡面的 `DevToolsActivePort`。
    pub fn connect(webview: &Path) -> Result<Self> {
        let file = webview.join("EBWebView").join("DevToolsActivePort");
        let mut found = None;
        wait_until(Duration::from_secs(20), || {
            found = find_page(&file);
            found.is_some()
        });
        let (port, path) = found.ok_or("20 秒內沒有等到視窗的偵錯連線")?;
        let stream = TcpStream::connect(("127.0.0.1", port))?;
        stream.set_read_timeout(Some(Duration::from_secs(30)))?;
        let (socket, _) = tungstenite::client(format!("ws://127.0.0.1:{port}{path}"), stream)
            .map_err(|e| format!("偵錯連線失敗：{e}"))?;
        let mut page = Self { socket, next_id: 0, errors: Vec::new() };
        page.send("Runtime.enable", json!({}))?;
        page.send("Log.enable", json!({}))?;
        Ok(page)
    }

    /// 執行一段 JavaScript（可以用 `await`），回傳它的結果。
    pub fn eval(&mut self, script: &str) -> Result<Value> {
        let params = json!({"expression": script, "awaitPromise": true, "returnByValue": true});
        let mut reply = self.send("Runtime.evaluate", params)?;
        if let Some(thrown) = reply.get("exceptionDetails") {
            return Err(format!("網頁裡的程式出錯：{}", describe(&thrown["exception"])).into());
        }
        Ok(reply["result"]["value"].take())
    }

    /// 等到 `condition`（JavaScript）成立。
    pub fn wait_for(&mut self, condition: &str) -> Result<()> {
        let mut failure = None;
        let ready = wait_until(Duration::from_secs(20), || match self.eval(condition) {
            Ok(value) => value == true,
            Err(e) => {
                failure = Some(e);
                true
            }
        });
        match (failure, ready) {
            (Some(e), _) => Err(e),
            (None, None) => Err(format!("20 秒內沒有等到：{condition}").into()),
            _ => Ok(()),
        }
    }

    fn send(&mut self, method: &str, params: Value) -> Result<Value> {
        self.next_id += 1;
        let request = json!({"id": self.next_id, "method": method, "params": params});
        self.socket.send(Message::text(request.to_string()))?;
        loop {
            let Message::Text(text) = self.socket.read()? else { continue };
            let mut message: Value = serde_json::from_str(&text)?;
            if message["id"] == self.next_id {
                return match message.get("error") {
                    Some(e) => Err(format!("{method}：{e}").into()),
                    None => Ok(message["result"].take()),
                };
            }
            self.note(&message["method"], &message["params"]);
        }
    }

    fn note(&mut self, method: &Value, params: &Value) {
        let error = match method.as_str() {
            Some("Runtime.exceptionThrown") => describe(&params["exceptionDetails"]["exception"]),
            Some("Runtime.consoleAPICalled") if params["type"] == "error" => describe(&params["args"][0]),
            Some("Log.entryAdded") if params["entry"]["level"] == "error" => params["entry"]["text"].to_string(),
            _ => return,
        };
        self.errors.push(error);
    }
}

fn describe(object: &Value) -> String {
    object["description"].as_str().map_or_else(|| object["value"].to_string(), str::to_owned)
}

/// 連接埠與主頁面的 WebSocket 路徑。
fn find_page(port_file: &Path) -> Option<(u16, String)> {
    let port: u16 = std::fs::read_to_string(port_file).ok()?.lines().next()?.parse().ok()?;
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    write!(stream, "GET /json/list HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").ok()?;
    let mut reply = Vec::new();
    // 伺服器不一定會關閉連線，逾時的時候用已經收到的部分。
    let _ = stream.read_to_end(&mut reply);
    let reply = String::from_utf8_lossy(&reply);
    let body = reply.split_once("\r\n\r\n")?.1;
    let pages: Value = serde_json::from_str(body).ok()?;
    let page = pages.as_array()?.iter().find(|p| p["type"] == "page" && p["url"] != "about:blank")?;
    let url = page["webSocketDebuggerUrl"].as_str()?;
    Some((port, url[url.find("/devtools/")?..].to_owned()))
}
