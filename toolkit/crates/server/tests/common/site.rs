//! 只在這台電腦開的假網站，代替 Mojang 等官方網站。

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;

/// 只在這台電腦開的假網站。內容可以寫成 `!404`、`!cut`（送一半就斷線）、`!flaky …`（第一次不回答）。
pub struct Site {
    pub url: String,
    pub files: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    #[allow(dead_code)]
    pub asked: Arc<Mutex<Vec<String>>>,
    /// 每一次連線送來的標頭。
    #[allow(dead_code)]
    pub headers: Arc<Mutex<Vec<(String, Vec<String>)>>>,
}

impl Site {
    pub fn open() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let files: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::default();
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let headers: Arc<Mutex<Vec<(String, Vec<String>)>>> = Arc::default();
        let (mine, heard, sent) = (files.clone(), asked.clone(), headers.clone());
        thread::spawn(move || {
            for stream in listener.incoming().map_while(Result::ok) {
                let (files, asked, headers) = (mine.clone(), heard.clone(), sent.clone());
                thread::spawn(move || {
                    let mut lines = BufReader::new(&stream).lines().map_while(Result::ok);
                    let first = lines.next().unwrap_or_default();
                    let path = first.split(' ').nth(1).unwrap_or_default().to_owned();
                    let sent: Vec<String> = lines.take_while(|line| !line.is_empty()).collect();
                    headers.lock().unwrap().push((path.clone(), sent));
                    let body = files.lock().unwrap().get(&path).cloned();
                    let first = !asked.lock().unwrap().contains(&path);
                    asked.lock().unwrap().push(path);
                    let mut out = &stream;
                    let _ = match body.as_deref() {
                        None | Some(b"!404") => out.write_all(b"HTTP/1.1 404 No\r\nContent-Length: 0\r\n\r\n"),
                        // 第一次不回答就斷線，之後正常。
                        Some(body) if body.starts_with(b"!flaky ") && first => Ok(()),
                        Some(b"!cut") => out.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nhalf"),
                        Some(body) => {
                            let body = body.strip_prefix(b"!flaky ").unwrap_or(body);
                            // 送完就關，要先說，下一個要求才不會用到正在關閉的連線。
                            out.write_all(format!("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n", body.len()).as_bytes())
                                .and_then(|()| out.write_all(body))
                        }
                    };
                });
            }
        });
        Self { url, files, asked, headers }
    }

    pub fn put(&self, path: &str, body: &[u8]) -> String {
        self.files.lock().unwrap().insert(path.into(), body.into());
        format!("{}{path}", self.url)
    }
}
