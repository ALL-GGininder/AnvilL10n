//! 在 AnvilKit 裡叫 Claude Code 翻譯：開始前的檢查、背景執行與終端機（P4-U3）。
//!
//! 背景執行和終端機對話用同一個 `ready` 檢查；登入不受限制。

use std::path::PathBuf;

use anvilkit_agent::{Active, Auth, Billing, Opened, Order, Report, Runner, Screen, Terminal, claude, prompts};
use anvilkit_component::{Home, Installed, Kind, LOCK, Task};
use anvilkit_mcp::link::Sessions;
use serde::Serialize;
use serde_json::Map;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};

/// 沒有開始的原因，介面依 `kind` 決定下一步。
#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Refusal {
    /// 還沒看過「文字會送到哪裡」。
    Unread,
    NoClaude,
    LoggedOut,
    /// 會另外收費，要先同意。
    Metered,
    Other { message: String },
}

impl From<String> for Refusal {
    fn from(message: String) -> Self {
        Self::Other { message }
    }
}

/// 啟動之前的全部條件。`stage` 是現在的階段；對話時沒有 `task`，不管階段。
fn allowed(read: bool, auth: Auth, allow_api_key: bool, stage: &str, task: Option<Task>) -> Result<(), Refusal> {
    if !read {
        return Err(Refusal::Unread);
    }
    match auth {
        Auth::LoggedOut => return Err(Refusal::LoggedOut),
        Auth::LoggedIn(Billing::Metered) if !allow_api_key => return Err(Refusal::Metered),
        Auth::LoggedIn(_) => {}
    }
    if task.is_some_and(|task| task.stage() != stage) {
        return Err("現在的階段和按下時不同了。畫面更新後再按一次。".to_owned().into());
    }
    Ok(())
}

/// 檢查條件，回傳 `claude` 的位置與要翻的專案。
async fn ready(
    app: &AppHandle,
    kind: Kind,
    task: Option<Task>,
    model: Option<String>,
    allow_api_key: bool,
) -> Result<(PathBuf, Order), Refusal> {
    let home = app.state::<Home>();
    // 先看不用啟動程式的條件，沒看過說明的人不必等。
    let read = home.settings().agent_read;
    if !read {
        return Err(Refusal::Unread);
    }
    Installed::find(&home, &LOCK).map_err(|e| e.to_string())?;
    let program = claude::find().ok_or(Refusal::NoClaude)?;
    let progress = app.state::<Sessions>().get(kind).call("progress".into(), Map::new()).await.map_err(|e| e.to_string())?;
    let name = progress["workspace"].as_str().ok_or("看不懂目前選的是哪一個。".to_owned())?;
    let at = home.projects(kind).join(name);
    let asked = program.clone();
    let auth = tauri::async_runtime::spawn_blocking(move || claude::auth(&asked)).await;
    let auth = auth.map_err(|e| e.to_string())??;
    allowed(read, auth, allow_api_key, progress["stage"].as_str().unwrap_or_default(), task)?;
    Ok((program, Order { kind, at, task, model }))
}

#[derive(Serialize)]
pub struct Check {
    /// 找得到 `claude`。
    claude: bool,
    install_page: &'static str,
    /// `null` 是沒有登入，或還不知道（看 `problem`）。
    billing: Option<Billing>,
    problem: Option<String>,
    /// 終端機的按鈕要送出的一行。
    prompt: String,
}

/// 能不能在這裡翻譯。只回傳登入與計費方式，不含信箱。
#[tauri::command(async)]
pub fn agent_check(kind: Kind) -> Check {
    let found = claude::find();
    let auth = found.as_deref().map(claude::auth);
    let (billing, problem) = match auth {
        None | Some(Ok(Auth::LoggedOut)) => (None, None),
        Some(Ok(Auth::LoggedIn(billing))) => (Some(billing), None),
        Some(Err(problem)) => (None, Some(problem)),
    };
    let install_page = claude::INSTALL_PAGE;
    Check { claude: found.is_some(), install_page, billing, problem, prompt: prompts::line(kind) }
}

#[tauri::command]
pub async fn agent_start(
    app: AppHandle,
    kind: Kind,
    task: Task,
    model: Option<String>,
    allow_api_key: bool,
) -> Result<(), Refusal> {
    let (program, order) = ready(&app, kind, Some(task), model, allow_api_key).await?;
    Ok(app.state::<Runner>().start(program, order)?)
}

#[derive(Serialize)]
pub struct AgentState {
    active: Option<Active>,
    last: Option<Report>,
    terminal: Option<Opened>,
}

#[tauri::command(async)]
pub fn agent_state(runner: State<'_, Runner>, terminal: State<'_, Terminal>) -> AgentState {
    let (active, last) = runner.state();
    AgentState { active, last, terminal: terminal.state() }
}

#[tauri::command(async)]
pub fn agent_stop(runner: State<'_, Runner>) -> Result<(), String> {
    runner.stop()
}

/// 開終端機：`login` 是登入，否則是和 Claude 對話。
#[tauri::command]
pub async fn terminal_open(
    app: AppHandle,
    kind: Kind,
    login: bool,
    columns: u16,
    rows: u16,
    model: Option<String>,
    allow_api_key: bool,
    screen: Channel<Screen>,
) -> Result<(), Refusal> {
    let (program, order) = if login {
        (claude::find().ok_or(Refusal::NoClaude)?, None)
    } else {
        let (program, order) = ready(&app, kind, None, model, allow_api_key).await?;
        (program, Some(order))
    };
    // 視窗關了就收不到，不影響程序結束。
    let show = move |part| drop(screen.send(part));
    Ok(app.state::<Terminal>().open(&program, order, columns, rows, show)?)
}

#[tauri::command(async)]
pub fn terminal_write(terminal: State<'_, Terminal>, text: String) -> Result<(), String> {
    terminal.write(&text)
}

#[tauri::command(async)]
pub fn terminal_resize(terminal: State<'_, Terminal>, columns: u16, rows: u16) -> Result<(), String> {
    terminal.resize(columns, rows)
}

#[tauri::command(async)]
pub fn terminal_close(terminal: State<'_, Terminal>) -> Result<(), String> {
    terminal.close()
}

/// 停止全部的 `claude` 並等它們結束。重新安裝元件、換資料夾和關閉程式之前要先做，檔案才放得開。
pub fn end_all(app: &AppHandle) -> Result<(), String> {
    app.state::<Runner>().stop()?;
    app.state::<Terminal>().close()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_starts_without_permission() {
        let subscription = Auth::LoggedIn(Billing::Subscription);
        let metered = Auth::LoggedIn(Billing::Metered);
        let names = Some(Task::Names);
        assert_eq!(allowed(true, subscription, false, "names", names), Ok(()));
        assert_eq!(allowed(true, metered, true, "names", names), Ok(()));
        // 對話不管階段。
        assert_eq!(allowed(true, subscription, false, "done", None), Ok(()));
        for task in [names, None] {
            assert_eq!(allowed(false, subscription, true, "names", task), Err(Refusal::Unread));
            assert_eq!(allowed(true, Auth::LoggedOut, true, "names", task), Err(Refusal::LoggedOut));
            assert_eq!(allowed(true, metered, false, "names", task), Err(Refusal::Metered));
        }
        for (stage, task) in [("waiting_for_person", Task::Names), ("names", Task::Text), ("done", Task::Text), ("", Task::Text)] {
            assert!(matches!(allowed(true, subscription, true, stage, Some(task)), Err(Refusal::Other { .. })), "{stage}");
        }
    }

    /// 欄位要和 `ui/src/api.ts` 相同；`ui/tests/agent.json` 兩邊共用。
    #[test]
    fn replies_match_the_interface() {
        use anvilkit_agent::Outcome;
        use anvilkit_agent::events::Reason;
        use serde_json::{Value, json};

        let shared: Value = serde_json::from_str(include_str!("../../../ui/tests/agent.json")).unwrap();
        let same = |name: &str, ours: Value| assert_eq!(ours, shared[name], "{name}");
        let check = Check {
            claude: true,
            install_page: "https://example.com/",
            billing: Some(Billing::Subscription),
            problem: None,
            prompt: "請翻譯".into(),
        };
        same("check", json!(check));
        let active = Active { kind: Kind::Map, workspace: "first".into(), task: Task::Names, accepted: 3, retrying: false };
        let report = |outcome| Report { serial: 1, kind: Kind::Mods, workspace: "first".into(), task: Task::Text, accepted: 3, outcome };
        same("running", json!(AgentState { active: Some(active), last: None, terminal: None }));
        same("done", json!(AgentState { active: None, last: Some(report(Outcome::Done)), terminal: Some(Opened { login: true, kind: None }) }));
        let failed = Outcome::Failed { reason: Reason::Limit, message: "額度用完了".into() };
        same("failed", json!(AgentState { active: None, last: Some(report(failed)), terminal: None }));
        let kinds = [Outcome::Done, Outcome::Stopped, Outcome::Back, Outcome::NoProgress].map(|o| json!(o)["kind"].clone());
        same("outcomes", json!(kinds));
        let refusals = [
            Refusal::Unread,
            Refusal::NoClaude,
            Refusal::LoggedOut,
            Refusal::Metered,
            Refusal::Other { message: "原因".into() },
        ];
        same("refusals", json!(refusals));
        same("screen", json!([Screen::Text { text: "海風".into() }, Screen::Ended]));
    }
}
