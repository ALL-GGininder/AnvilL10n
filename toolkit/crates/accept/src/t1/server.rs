//! 啟動一個只接受本機連線的伺服器，從主控台送指令、讀回覆。

use std::ffi::OsString;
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
    ///
    /// 沒有 `jar` 時，改用 `game`（`.minecraft`）裡官方啟動器裝好的同一版：遊戲本體也包含伺服器。
    pub fn start(
        java: &Path, jar: &Path, game: Option<&Path>, run: &Path, version: &str, packs: &[&str],
    ) -> Fallible<Self> {
        super::require_eula(run)?;
        let program: Vec<OsString> = match game {
            _ if jar.is_file() => vec!["-jar".into(), absolute(jar)?.into()],
            Some(game) => vec!["-cp".into(), classpath(game, version)?, "net.minecraft.server.Main".into()],
            None => return Err(format!("找不到 {}。請先執行 accept -- data 下載。", jar.display()).into()),
        };
        let world = run.join(WORLDS).join(version);
        if world.exists() {
            fs::remove_dir_all(&world)?;
        }
        let port = TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port();
        fs::write(run.join("server.properties"), properties(port, packs))?;

        let mut command = Command::new(java);
        command
            // Windows 預設用系統的編碼輸出，中文會變成亂碼。
            .args(["-Xmx2G", "-Dfile.encoding=UTF-8", "-Dstdout.encoding=UTF-8", "-Dstderr.encoding=UTF-8"])
            .args(program)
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

/// 官方啟動器裝好的一個版本：遊戲本體和它需要的函式庫。只讀取。
fn classpath(game: &Path, version: &str) -> Fallible<OsString> {
    let folder = game.join("versions").join(version);
    let missing = |file: &Path| format!("找不到 {}。請用官方啟動器安裝 {version} 並執行一次。", file.display());
    let manifest = folder.join(format!("{version}.json"));
    let text = fs::read_to_string(&manifest).map_err(|_| missing(&manifest))?;
    let manifest: serde_json::Value = serde_json::from_str(&text)?;
    let mut files = Vec::new();
    for library in manifest["libraries"].as_array().ok_or("版本描述檔沒有 libraries")? {
        // 其他作業系統的函式庫不會安裝。
        let rules = library["rules"].as_array().map(Vec::as_slice).unwrap_or_default();
        let applies = |rule: &serde_json::Value| rule["os"]["name"].as_str().is_none_or(|name| name == "windows");
        let allowed = rules.iter().rfind(|rule| applies(rule)).map(|rule| rule["action"] == "allow");
        if !allowed.unwrap_or(rules.is_empty()) {
            continue;
        }
        // LWJGL 只用來畫畫面，伺服器不需要；啟動器也不一定會裝齊。
        let path = library["downloads"]["artifact"]["path"].as_str().filter(|path| !path.starts_with("org/lwjgl/"));
        files.extend(path.map(|path| game.join("libraries").join(path)));
    }
    files.push(folder.join(format!("{version}.jar")));
    if let Some(file) = files.iter().find(|file| !file.is_file()) {
        return Err(missing(file).into());
    }
    Ok(std::env::join_paths(files)?)
}

/// 去掉 `[12:00:00] [Server thread/INFO]: ` 這樣的開頭。
fn message(line: &str) -> Option<&str> {
    let (head, text) = line.split_once("]: ")?;
    let time = head.strip_prefix('[')?.split_once("] [")?.0;
    // 26.4 起，指令的回覆前面多了「System chat: 」。
    let text = text.strip_prefix("System chat: ").unwrap_or(text);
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
        // 1.21.2 起，沒有玩家時會停下來，生物就不會動。
        ("pause-when-empty-seconds", "0"),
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
        assert_eq!(message("[12:34:56] [Server thread/INFO]: System chat: a"), Some("a"));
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
    fn an_installed_game_is_used_without_the_server_jar() {
        let game = tempfile::tempdir().unwrap();
        let folder = game.path().join("versions/1.2");
        fs::create_dir_all(&folder).unwrap();
        fs::create_dir_all(game.path().join("libraries/a")).unwrap();
        assert!(classpath(game.path(), "1.2").unwrap_err().to_string().contains("1.2.json"));
        let manifest = r#"{"libraries":[
            {"downloads":{"artifact":{"path":"a/a.jar"}}},
            {"downloads":{"artifact":{"path":"org/lwjgl/lwjgl.jar"}}},
            {"downloads":{"artifact":{"path":"a/win.jar"}},"rules":[{"action":"allow","os":{"name":"windows"}}]},
            {"downloads":{"artifact":{"path":"a/mac.jar"}},"rules":[{"action":"allow","os":{"name":"osx"}}]}]}"#;
        fs::write(folder.join("1.2.json"), manifest).unwrap();
        fs::write(folder.join("1.2.jar"), "").unwrap();
        fs::write(game.path().join("libraries/a/a.jar"), "").unwrap();
        assert!(classpath(game.path(), "1.2").unwrap_err().to_string().contains("win.jar"));
        fs::write(game.path().join("libraries/a/win.jar"), "").unwrap();
        let path = classpath(game.path(), "1.2").unwrap();
        let names: Vec<_> = std::env::split_paths(&path).map(|p| p.file_name().unwrap().to_owned()).collect();
        assert_eq!(names, ["a.jar", "win.jar", "1.2.jar"]);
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
