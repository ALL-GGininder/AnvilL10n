//! 啟動一個只接受本機連線的伺服器，從主控台送指令、讀回覆。

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, absolute};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::thread;
use std::time::{Duration, Instant};

use super::Console;
use crate::data::Fallible;
use crate::proc::wait_until;
use crate::{Outcome, ensure};

const START: Duration = Duration::from_secs(300);
const REPLY: Duration = Duration::from_secs(30);
const STOP: Duration = Duration::from_secs(60);
/// 世界放在執行資料夾裡的這個資料夾，每次重新產生。
const WORLDS: &str = "t1";

pub struct Server {
    child: Child,
    lines: Receiver<String>,
    asked: u32,
    pub startup: Duration,
}

impl Server {
    /// 呼叫前要先確認使用者同意 EULA。`packs` 是要開啟的實驗資料包。
    pub fn start(java: &Path, jar: &Path, run: &Path, version: &str, packs: &[&str]) -> Fallible<Self> {
        super::require_eula(run)?;
        ensure!(jar.is_file(), "找不到 {}。請先執行 accept -- data 下載。", jar.display());
        let world = run.join(WORLDS).join(version);
        if world.exists() {
            fs::remove_dir_all(&world)?;
        }
        let port = TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port();
        fs::write(run.join("server.properties"), properties(port, packs))?;

        let mut command = Command::new(java);
        command
            // Windows 預設用系統的編碼輸出，中文會變成亂碼。
            .args(["-Xmx2G", "-Dfile.encoding=UTF-8", "-Dstdout.encoding=UTF-8", "-Dstderr.encoding=UTF-8", "-jar"])
            .arg(absolute(jar)?)
            .args(["--nogui", "--universe", WORLDS, "--world", version])
            .current_dir(run);
        Self::launch(command)
    }

    fn launch(mut command: Command) -> Fallible<Self> {
        let begin = Instant::now();
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("無法執行 {}：{e}", command.get_program().display()))?;
        let output = child.stdout.take().ok_or("讀不到伺服器的輸出")?;
        let (sender, lines) = channel();
        thread::spawn(move || {
            for line in BufReader::new(output).split(b'\n').map_while(Result::ok) {
                if sender.send(String::from_utf8_lossy(&line).trim_end_matches('\r').to_owned()).is_err() {
                    break;
                }
            }
        });
        let mut server = Self { child, lines, asked: 0, startup: Duration::ZERO };
        server.until(START, |message| message.starts_with("Done ("))?;
        server.startup = begin.elapsed();
        Ok(server)
    }

    /// 讀到符合的訊息為止，回傳在它之前的訊息。沒有時間開頭的行接在前一則後面。
    fn until(&mut self, limit: Duration, done: impl Fn(&str) -> bool) -> Fallible<Vec<String>> {
        let deadline = Instant::now() + limit;
        let mut messages: Vec<String> = Vec::new();
        loop {
            let last = messages.last().cloned().unwrap_or_default();
            match self.lines.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(line) => match message(&line) {
                    Some(text) if done(text) => return Ok(messages),
                    Some(text) => messages.push(text.into()),
                    None => match messages.last_mut() {
                        Some(last) => *last = format!("{last}\n{line}"),
                        None => messages.push(line),
                    },
                },
                Err(RecvTimeoutError::Timeout) => {
                    return Err(format!("等了 {limit:?} 沒有回應，最後一行：{last}").into());
                }
                Err(RecvTimeoutError::Disconnected) => return Err(format!("伺服器自己結束了，最後一行：{last}").into()),
            }
        }
    }

    pub fn stop(mut self) -> Outcome {
        self.send("stop")?;
        let took = wait_until(STOP, || !matches!(self.child.try_wait(), Ok(None)));
        Ok(format!("{:.0} 秒", took.ok_or("60 秒內沒有關閉，已強制結束")?.as_secs_f32()))
    }

    fn send(&mut self, line: &str) -> Fallible<()> {
        let input = self.child.stdin.as_mut().ok_or("伺服器的輸入已關閉")?;
        input.write_all(format!("{line}\n").as_bytes())?;
        Ok(input.flush()?)
    }
}

impl Drop for Server {
    /// 只結束自己啟動的這一個。
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Console for Server {
    /// 指令沒有固定的結尾訊息，所以接著送一個記號；記號出現時，回覆就齊了。
    fn ask(&mut self, command: &str) -> Fallible<Vec<String>> {
        ensure!(!command.contains(['\n', '\r']), "指令裡有換行");
        self.asked += 1;
        let mark = format!("accept-mark-{}", self.asked);
        self.send(command)?;
        self.send(&format!("say {mark}"))?;
        self.until(REPLY, |message| message.ends_with(&mark))
    }
}

/// 去掉 `[12:00:00] [Server thread/INFO]: ` 這樣的開頭。
fn message(line: &str) -> Option<&str> {
    let (head, text) = line.split_once("]: ")?;
    let time = head.strip_prefix('[')?.split_once("] [")?.0;
    (time.len() == 8 && time.bytes().all(|b| b.is_ascii_digit() || b == b':')).then_some(text)
}

fn properties(port: u16, packs: &[&str]) -> String {
    let packs: Vec<&str> = ["vanilla"].iter().chain(packs).copied().collect();
    [
        ("server-ip", "127.0.0.1"),
        ("server-port", &port.to_string()),
        // 不連線到 Mojang，也沒有人能加入。
        ("online-mode", "false"),
        ("white-list", "true"),
        ("enforce-whitelist", "true"),
        ("level-type", "minecraft\\:flat"),
        ("generate-structures", "false"),
        ("spawn-monsters", "false"),
        ("view-distance", "2"),
        ("simulation-distance", "2"),
        ("max-tick-time", "-1"),
        ("initial-enabled-packs", &packs.join(",")),
    ]
    .map(|(key, value)| format!("{key}={value}\n"))
    .concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_prefix_is_removed() {
        assert_eq!(message("[12:34:56] [Server thread/INFO]: a]: b"), Some("a]: b"));
        assert_eq!(message("\tat java.base/x"), None);
        assert_eq!(message("[I;1]: x"), None);
    }

    /// 假的伺服器：測試程式用環境變數再執行自己，只跑這一個測試。
    #[test]
    fn fake_server() {
        let Ok(mode) = std::env::var("ACCEPT_FAKE_SERVER") else { return };
        let log = |text: &str| println!("[12:00:00] [Server thread/INFO]: {text}");
        if mode == "crash" {
            log("Failed to start");
            return;
        }
        println!("沒有時間開頭的行");
        log("Done (1.234s)! For help, type \"help\"");
        for line in std::io::stdin().lines().map_while(Result::ok) {
            match line.split_once(' ') {
                Some(("say", text)) => log(&format!("[Not Secure] [Server] {text}")),
                Some(("echo", text)) => {
                    log(text);
                    println!("第二行");
                }
                _ if line == "stop" => return,
                _ if line == "exit" => std::process::exit(1),
                _ => {}
            }
        }
    }

    fn fake(mode: &str) -> Fallible<Server> {
        let mut command = Command::new(std::env::current_exe()?);
        command.args(["t1::server::tests::fake_server", "--exact", "--nocapture"]).env("ACCEPT_FAKE_SERVER", mode);
        Server::launch(command)
    }

    #[test]
    fn commands_get_their_own_answers() {
        let mut server = fake("run").unwrap();
        for _ in 0..12 {
            assert_eq!(server.ask("echo 甲 😀 ]: b").unwrap(), ["甲 😀 ]: b\n第二行"]);
            assert_eq!(server.ask("silent").unwrap(), [""; 0]);
        }
        assert!(server.ask("a\nstop").is_err());
        server.stop().unwrap();
    }

    #[test]
    fn a_dead_server_is_reported() {
        let error = fake("crash").err().unwrap().to_string();
        assert!(error.contains("自己結束了"), "{error}");
        assert!(fake("run").unwrap().ask("exit").is_err());
    }

    #[test]
    fn only_local_connections_are_accepted() {
        let text = properties(1234, &["update_1_21"]);
        for line in
            ["server-ip=127.0.0.1", "server-port=1234", "white-list=true", "initial-enabled-packs=vanilla,update_1_21"]
        {
            assert!(text.lines().any(|l| l == line), "{line}");
        }
    }
}
