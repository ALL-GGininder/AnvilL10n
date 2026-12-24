//! 使用者電腦上的 `claude`：在哪裡、有沒有登入、怎麼啟動。

use std::env;
use std::fs;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anvilkit_component::{CREATE_NO_WINDOW, Home};
use serde::Serialize;
use serde_json::{Value, json};

use crate::job::Job;
use crate::{Order, folder};

/// 測試用：指定要執行的程式。
pub const PROGRAM_ENV: &str = "ANVILKIT_CLAUDE";
/// 官方的安裝說明；程式不代為下載。
pub const INSTALL_PAGE: &str = "https://code.claude.com/docs/zh-TW/setup";
/// 查登入狀態最多等多久。
const AUTH_LIMIT: Duration = Duration::from_secs(20);

/// 依序找 `ANVILKIT_CLAUDE`、`PATH`、官方安裝程式的預設位置。
pub fn find() -> Option<PathBuf> {
    if let Some(chosen) = env::var_os(PROGRAM_ENV) {
        return Some(PathBuf::from(chosen)).filter(|path| path.is_file());
    }
    let path = env::var_os("PATH").unwrap_or_default();
    let on_path = env::split_paths(&path).flat_map(|folder| ["claude.exe", "claude.cmd"].map(|name| folder.join(name)));
    // 剛裝好時，已經開著的程式還看不到新的 PATH。
    let usual = env::var_os("USERPROFILE").map(|home| Path::new(&home).join(".local/bin/claude.exe"));
    on_path.chain(usual).find(|path| path.is_file())
}

/// 用什麼付費。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Billing {
    /// 用 Claude 帳號登入，算在訂閱的額度裡。
    Subscription,
    /// API key 或其他雲端服務，依用量另外收費。
    Metered,
}

/// 登入狀態。只取需要的兩項；`claude` 回答裡的信箱與組織不讀，也不記錄。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Auth {
    LoggedOut,
    LoggedIn(Billing),
}

/// 問 `claude auth status`。錯誤是給人看的原因。
pub fn auth(program: &Path) -> Result<Auth, String> {
    let mut command = command(program);
    command.args(["auth", "status", "--json"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let (mut child, job) = Job::spawn(&mut command).map_err(|e| format!("不能執行 {}（{e}）。", program.display()))?;
    let mut stdout = child.stdout.take().expect("已設定 piped");
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = stdout.read_to_end(&mut text);
        let _ = send.send(text);
    });
    let answer = receive.recv_timeout(AUTH_LIMIT);
    job.end();
    let _ = child.wait();
    let text = answer.map_err(|_| format!("Claude Code 沒有在 {} 秒內回答登入狀態。請再試一次。", AUTH_LIMIT.as_secs()))?;
    read_auth(&text).ok_or_else(|| "看不懂 Claude Code 回答的登入狀態。請更新 Claude Code 再試。".into())
}

fn read_auth(text: &[u8]) -> Option<Auth> {
    let status: Value = serde_json::from_slice(text).ok()?;
    if !status["loggedIn"].as_bool()? {
        return Some(Auth::LoggedOut);
    }
    // 認不得的方式當成另外收費，寧可多問一次。
    let subscription = ["claude.ai", "oauth_token"].contains(&status["authMethod"].as_str().unwrap_or_default())
        && status["apiProvider"].as_str().is_none_or(|provider| provider == "firstParty");
    Some(Auth::LoggedIn(if subscription { Billing::Subscription } else { Billing::Metered }))
}

pub(crate) fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

/// 只給翻譯工具，不載入使用者自己的設定、hook 與其他 MCP。背景執行和終端機都用這一組。
pub(crate) fn limits(order: &Order) -> Vec<String> {
    let mut args = vec![
        "--strict-mcp-config".into(),
        "--mcp-config".into(),
        "mcp.json".into(),
        // 不給任何內建工具。寫成一個參數，後面的才不會被當成工具名稱。
        "--tools=".into(),
        "--allowedTools".into(),
        format!("mcp__anvilkit-{}", order.kind.name()),
        "--setting-sources".into(),
        "project".into(),
    ];
    if let Some(model) = &order.model {
        args.extend(["--model".into(), model.clone()]);
    }
    args
}

/// 不讀使用者自己的 `CLAUDE.md`：`--setting-sources` 擋不住它（2026-12-25 用 2.1.337 試過），
/// 裡面的規則（例如「先問過再做」）會讓翻譯停下來，或讓譯文多出不相干的內容。
pub(crate) const NO_MEMORY: (&str, &str) = ("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1");

/// 背景執行另外加上的參數；提示從 stdin 送。
pub(crate) const BACKGROUND: [&str; 7] =
    ["-p", "--output-format", "stream-json", "--verbose", "--max-turns", "60", "--no-session-persistence"];

/// 寫好 `mcp.json`，讓 `claude` 連到固定在這個專案（和階段）的工具。`server` 是主程式的位置。
pub(crate) fn write_config(home: &Home, server: &Path, order: &Order) -> Result<(), String> {
    let kind = order.kind.name();
    let mut args = vec![json!("mcp"), json!(kind), json!("--at"), json!(order.at)];
    if let Some(task) = order.task {
        args.extend([json!("--task"), json!(task.stage())]);
    }
    let config = json!({"mcpServers": {format!("anvilkit-{kind}"): {
        "type": "stdio", "command": server, "args": args,
        // 測試時不能連到使用者平常的資料夾。
        "env": {anvilkit_component::HOME_ENV: home.path()},
    }}});
    let file = folder(home).join("mcp.json");
    fs::write(&file, config.to_string()).map_err(|e| format!("不能寫入 {}（{e}）。", file.display()))
}

#[cfg(test)]
mod tests {
    use anvilkit_component::{Kind, Task};

    use super::*;

    /// 2026-12-25 用 Claude Code 2.1.337 試到的回答，拿掉信箱與組織。
    #[test]
    fn tells_how_the_user_is_logged_in() {
        for (text, expected) in [
            (r#"{"loggedIn": false, "authMethod": "none", "apiProvider": "firstParty"}"#, Some(Auth::LoggedOut)),
            (
                r#"{"loggedIn": true, "authMethod": "claude.ai", "apiProvider": "firstParty", "subscriptionType": "pro"}"#,
                Some(Auth::LoggedIn(Billing::Subscription)),
            ),
            (
                r#"{"loggedIn": true, "authMethod": "api_key", "apiProvider": "firstParty", "apiKeySource": "ANTHROPIC_API_KEY"}"#,
                Some(Auth::LoggedIn(Billing::Metered)),
            ),
            (r#"{"loggedIn": true, "authMethod": "claude.ai", "apiProvider": "bedrock"}"#, Some(Auth::LoggedIn(Billing::Metered))),
            (r#"{"loggedIn": true}"#, Some(Auth::LoggedIn(Billing::Metered))),
            ("Not logged in", None),
            ("{}", None),
        ] {
            assert_eq!(read_auth(text.as_bytes()), expected, "{text}");
        }
    }

    #[test]
    fn only_the_translation_tools_are_allowed() {
        let order = Order { kind: Kind::Map, at: "W:/maps/first".into(), task: Some(Task::Names), model: Some("haiku".into()) };
        let all = [limits(&order), BACKGROUND.map(str::to_owned).to_vec()].concat().join(" ");
        for needed in ["--strict-mcp-config", "--tools= ", "--allowedTools mcp__anvilkit-map ", "--setting-sources project", "--model haiku"] {
            assert!(all.contains(needed), "{needed}：{all}");
        }
        for never in ["dangerously", "bypass", "--permission-mode", "--bare"] {
            assert!(!all.contains(never), "{never}：{all}");
        }
    }
}
