//! 會用 MCP 工具的 Agent：真正的 `claude`，或照腳本呼叫工具的假 Agent。
//!
//! 假 Agent 就是這個執行檔自己，接受和 `claude` 相同的參數、輸出相同的 JSON，
//! 所以兩者走的是同一條路：設定檔 → `anvilkit.exe mcp items` → 工具 → 回覆。

use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};
use std::time::Duration;

use rmcp::ServiceExt;
use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::{RoleClient, RunningService};
use serde_json::{Value, json};
use tokio::process::Command;

use super::Task;
use crate::data::Fallible;
use crate::ensure;

const SERVER: &str = "anvilkit-items";
const SCRIPT: &str = include_str!("script.json");
/// 假 Agent 的行為：`expired` 是登入過期，`slip` 是第一次答錯；沒有設定時照腳本做。
const MODE_ENV: &str = "ANVILKIT_FAKE_AGENT";
/// 第幾次試同一題，讓假 Agent 知道要不要答錯。
const ATTEMPT_ENV: &str = "ANVILKIT_ATTEMPT";
/// 一題的時間上限。
const LIMIT: Duration = Duration::from_secs(300);
/// 真正的 `claude` 在登入過期時的回覆（2026-12-23，2.1.332），去掉和判斷無關的欄位。
const EXPIRED: &str = r#"{"is_error":true,"num_turns":1,"subtype":"success","api_error_status":null,"result":"Failed to authenticate: this login reached its time limit and cannot be renewed. Run `claude auth login` to sign in again, or use `claude setup-token` and set CLAUDE_CODE_OAUTH_TOKEN for unattended jobs","type":"result"}"#;

/// 沒有得到答案的原因。
#[derive(Debug, PartialEq)]
pub enum Trouble {
    /// 再試也不會好，例如登入過期。整個停下來，不再呼叫。
    Stop(String),
    /// 這一次沒做完，可以再試。
    Again(String),
}

pub struct Reply {
    pub text: String,
    pub turns: u64,
}

pub struct Agent {
    pub name: String,
    program: PathBuf,
    model: String,
    mode: &'static str,
    /// 空的工作資料夾，裡面只有 MCP 設定檔。
    folder: tempfile::TempDir,
    /// 啟動過幾次。
    pub asked: u32,
}

impl Agent {
    pub fn claude(exe: &Path, model: &str) -> Fallible<Self> {
        Self::new(exe, "claude".into(), format!("Claude Code（{model}）"), model, "")
    }

    pub fn fake(exe: &Path, mode: &'static str) -> Fallible<Self> {
        Self::new(exe, std::env::current_exe()?, "假的 Agent".into(), "none", mode)
    }

    fn new(exe: &Path, program: PathBuf, name: String, model: &str, mode: &'static str) -> Fallible<Self> {
        let folder = tempfile::Builder::new().prefix("anvilkit 驗收 ").tempdir()?;
        let exe = std::path::absolute(exe)?;
        let config = json!({"mcpServers": {SERVER: {"type": "stdio", "command": exe, "args": ["mcp", "items"]}}});
        std::fs::write(folder.path().join("mcp.json"), config.to_string())?;
        Ok(Self { name, program, model: model.into(), mode, folder, asked: 0 })
    }

    /// 問一次。每次都是全新的對話。
    pub fn ask(&mut self, prompt: &str, attempt: u32) -> Result<Reply, Trouble> {
        self.asked += 1;
        let stop = |e: std::io::Error| Trouble::Stop(format!("無法執行 {}：{e}。", self.program.display()));
        let mut command = Command::new(&self.program);
        command
            .args(["-p", prompt, "--model", &self.model, "--max-turns", "15", "--output-format", "json"])
            // 只給這個 MCP 的工具，不載入使用者自己的設定，也不留下對話紀錄。
            .args(["--strict-mcp-config", "--tools", "", "--allowedTools", &format!("mcp__{SERVER}")])
            .args(["--setting-sources", "project", "--no-session-persistence", "--mcp-config"])
            .arg(self.folder.path().join("mcp.json"))
            .env(MODE_ENV, self.mode)
            .env(ATTEMPT_ENV, attempt.to_string())
            .current_dir(self.folder.path())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(stop)?;
        let output = runtime.block_on(async { tokio::time::timeout(LIMIT, command.output()).await });
        match output {
            Ok(output) => {
                let output = output.map_err(stop)?;
                read(&output.stdout, &output.stderr)
            }
            Err(_) => Err(Trouble::Again(format!("超過 {} 秒沒有做完", LIMIT.as_secs()))),
        }
    }
}

/// 讀懂 `--output-format json` 的結果。
///
/// 只有「有做但沒做完」才值得再試；登入、額度、網路等錯誤再試也是一樣，還可能多用額度。
fn read(stdout: &[u8], stderr: &[u8]) -> Result<Reply, Trouble> {
    let Ok(reply) = serde_json::from_slice::<Value>(stdout) else {
        let said = [stdout, stderr].map(|bytes| String::from_utf8_lossy(bytes).trim().to_owned()).join(" ");
        return Err(Trouble::Stop(format!("回傳的不是 JSON：{}", said.trim())));
    };
    if reply["subtype"] == "error_max_turns" {
        return Err(Trouble::Again("回合數用完了還沒做完".into()));
    }
    let text = reply["result"].as_str().unwrap_or_default();
    if reply["is_error"] == false {
        return Ok(Reply { text: text.into(), turns: reply["num_turns"].as_u64().unwrap_or_default() });
    }
    let lower = text.to_lowercase();
    let login = ["authenticate", "/login", "auth login", "logged in", "oauth", "api key"];
    Err(Trouble::Stop(if login.iter().any(|word| lower.contains(word)) {
        format!("Claude Code 沒有登入，或登入已過期。請自己執行 `claude auth login`，再重跑一次。原始訊息：{text}")
    } else {
        format!("Claude Code 回報錯誤：{}", if text.is_empty() { reply.to_string() } else { text.into() })
    }))
}

pub type Client = RunningService<RoleClient, ()>;

/// 連上 MCP 伺服器，執行 `run`，再關閉。
pub fn with_client<T>(mut command: Command, run: impl AsyncFnOnce(&Client) -> Fallible<T>) -> Fallible<T> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async {
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).kill_on_drop(true).spawn()?;
        let pipes = (child.stdout.take().ok_or("沒有 stdout")?, child.stdin.take().ok_or("沒有 stdin")?);
        let client = tokio::time::timeout(Duration::from_secs(20), ().serve(pipes)).await??;
        let result = run(&client).await?;
        client.cancel().await?;
        let status = tokio::time::timeout(Duration::from_secs(10), child.wait()).await;
        let status = status.map_err(|_| "關閉 stdin 後 10 秒內沒有結束")??;
        ensure!(status.success(), "結束代碼是 {status}");
        Ok(result)
    })
}

/// 呼叫工具，回傳結構化的內容；工具回報錯誤時是 `Err`。
pub async fn call(client: &Client, tool: &str, arguments: Value) -> Fallible<Value> {
    let mut request = CallToolRequestParams::new(tool.to_owned());
    request.arguments = arguments.as_object().cloned();
    let CallToolResult { is_error, structured_content, .. } = client.call_tool(request).await?;
    let content = structured_content.ok_or("沒有結構化的內容")?;
    ensure!(is_error != Some(true), "{tool}：{}", content["message"].as_str().unwrap_or_default());
    Ok(content)
}

/// 假 Agent 的進入點。`args` 和 `claude` 的參數相同。
pub fn main(args: &[String]) -> ExitCode {
    let mode = std::env::var(MODE_ENV).unwrap_or_default();
    if mode == "expired" {
        println!("{EXPIRED}");
        return ExitCode::FAILURE;
    }
    let first = std::env::var(ATTEMPT_ENV).is_ok_and(|attempt| attempt == "1");
    let slip = mode == "slip" && first;
    let (result, code) = match script(args, slip) {
        Ok((text, turns)) => (json!({"is_error": false, "num_turns": turns, "result": text}), ExitCode::SUCCESS),
        Err(e) => (json!({"is_error": true, "result": format!("腳本失敗：{e}")}), ExitCode::FAILURE),
    };
    println!("{result}");
    code
}

/// 照腳本呼叫工具。`$found` 換成上一次搜尋的第一個物品。
fn script(args: &[String], slip: bool) -> Fallible<(String, usize)> {
    let option = |name: &str| args.iter().position(|a| a == name).and_then(|at| args.get(at + 1));
    let prompt = option("-p").ok_or("沒有 -p")?;
    let config: Value = serde_json::from_slice(&std::fs::read(option("--mcp-config").ok_or("沒有 --mcp-config")?)?)?;
    let server = &config["mcpServers"][SERVER];
    let mut command = Command::new(server["command"].as_str().ok_or("設定檔沒有 command")?);
    command.args(server["args"].as_array().into_iter().flatten().filter_map(Value::as_str));

    let at = Task::all()?.iter().position(|task| prompt.contains(&task.prompt)).ok_or("腳本裡沒有這一題")?;
    let steps: Vec<Vec<(String, Value)>> = serde_json::from_str(SCRIPT)?;
    let steps = steps.get(at).ok_or("腳本的題數不對")?;
    with_client(command, async |client| {
        let (mut found, mut answer) = (String::new(), String::new());
        for (tool, arguments) in steps {
            let mut arguments: Value = serde_json::from_str(&arguments.to_string().replace("$found", &found))?;
            if slip && tool == "build_item" {
                arguments["item"]["id"] = "stone".into();
            }
            let reply = call(client, tool, arguments).await?;
            match tool.as_str() {
                "search_items" => found = reply["items"][0]["id"].as_str().ok_or("沒有找到物品")?.into(),
                "build_item" => answer = reply["command"].as_str().ok_or("沒有指令")?.into(),
                _ => {}
            }
        }
        Ok((answer, steps.len()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trouble(stdout: &str) -> Trouble {
        read(stdout.as_bytes(), b"").err().unwrap()
    }

    #[test]
    fn an_expired_login_stops_with_the_next_step() {
        for text in [EXPIRED, r#"{"is_error":true,"result":"Not logged in · Please run /login"}"#] {
            let Trouble::Stop(reason) = trouble(text) else { panic!("登入過期不能重試") };
            assert!(reason.contains("claude auth login") && reason.contains("原始訊息"), "{reason}");
        }
    }

    #[test]
    fn only_unfinished_work_is_tried_again() {
        assert!(matches!(trouble(r#"{"subtype":"error_max_turns","is_error":true}"#), Trouble::Again(_)));
        for text in [r#"{"is_error":true,"result":"Usage limit reached"}"#, "不是 JSON", ""] {
            assert!(matches!(trouble(text), Trouble::Stop(_)), "{text}");
        }
        let reply = read(br#"{"is_error":false,"num_turns":4,"result":"/give @p stone"}"#, b"").ok().unwrap();
        assert_eq!((reply.text.as_str(), reply.turns), ("/give @p stone", 4));
    }

    /// 腳本要和題目一一對應，而且每一題最後都產生指令。
    #[test]
    fn the_script_covers_every_task() {
        let steps: Vec<Vec<(String, Value)>> = serde_json::from_str(SCRIPT).unwrap();
        let tasks = Task::all().unwrap();
        assert_eq!(steps.len(), tasks.len());
        for (steps, task) in steps.iter().zip(&tasks) {
            assert_eq!(steps.last().unwrap().0, "build_item");
            assert!(steps.iter().all(|(_, arguments)| arguments["version"] == *task.version), "{}", task.name);
        }
    }
}
