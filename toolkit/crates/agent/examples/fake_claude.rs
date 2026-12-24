//! 假的 Claude Code：接受同樣的參數、輸出同樣的事件，也真的讀 `mcp.json` 並呼叫工具。自動測試一律用它。
//!
//! 行為由執行檔旁邊的 `fake-claude.json` 決定：`{"auth": "subscription", "mode": "work"}`。
//!
//! | `auth` | `claude auth status` 的回答 |
//! |---|---|
//! | `subscription`（預設）、`metered`、`none` | 訂閱、API key、沒有登入；`auth login` 之後變成訂閱 |
//!
//! | `mode` | 效果 |
//! |---|---|
//! | `work`（預設） | 取批、交回，直到階段改變 |
//! | `turns` | 每一段交回一筆就用完回合 |
//! | `pause` | 交回一筆就正常結束，像在問要不要繼續 |
//! | `take` | 只取批，不交回，直到用完回合 |
//! | `wrong` | 每一筆都不合格 |
//! | `nothing` | 什麼都不做就結束 |
//! | `stuck` | 交回一筆之後不再有任何動靜 |
//! | `crash` | 當掉 |
//! | `expired`、`limit`、`model` | 登入過期、額度用完、模型不能用 |
//! | `option` | 不認得參數 |
//! | `offline` | 連不上翻譯工具 |
//! | `retry` | 先等重試，再照 `work` |
//!
//! 每次啟動都在 `fake-claude.log` 記一行參數，也記下看到的文字，測試用來確認沒有拿到不該拿的。

use std::fs::OpenOptions;
use std::io::{BufRead, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use rmcp::ServiceExt;
use rmcp::model::CallToolRequestParams;
use serde_json::{Value, json};
use tokio::process::Command;

fn beside(name: &str) -> PathBuf {
    std::env::current_exe().unwrap().with_file_name(name)
}

fn log(line: &str) {
    let file = OpenOptions::new().create(true).append(true).open(beside("fake-claude.log"));
    writeln!(file.unwrap(), "{line}").unwrap();
}

fn settings() -> Value {
    std::fs::read(beside("fake-claude.json")).ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default()
}

fn say(event: Value) {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{event}").and_then(|()| out.flush()).unwrap();
}

fn failed(said: &str, status: Value) -> ExitCode {
    say(json!({"type": "result", "subtype": "success", "is_error": true, "num_turns": 1, "result": said, "api_error_status": status}));
    ExitCode::FAILURE
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    log(&format!("啟動 {}", args.join(" ")));
    log(&format!("程序 {}", std::process::id()));
    log(&format!("不讀 CLAUDE.md {}", std::env::var("CLAUDE_CODE_DISABLE_CLAUDE_MDS").unwrap_or_default()));
    let mut now = settings();
    let mode = now["mode"].as_str().unwrap_or("work").to_owned();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["auth", "status", "--json"] => {
            let auth = now["auth"].as_str().unwrap_or("subscription");
            let method = match auth { "none" => "none", "metered" => "api_key", _ => "claude.ai" };
            println!("{}", json!({"loggedIn": auth != "none", "authMethod": method, "apiProvider": "firstParty", "email": "someone@example.com"}));
            return if auth == "none" { ExitCode::FAILURE } else { ExitCode::SUCCESS };
        }
        ["auth", "login"] => {
            println!("請在瀏覽器登入：https://claude.example/login?code=測試");
            println!("按 Enter 完成");
            std::io::stdin().lock().read_line(&mut String::new()).unwrap();
            now["auth"] = "subscription".into();
            std::fs::write(beside("fake-claude.json"), now.to_string()).unwrap();
            println!("登入完成");
            return ExitCode::SUCCESS;
        }
        _ => {}
    }
    if !args.contains(&"-p".into()) {
        return talk();
    }
    let mut prompt = String::new();
    std::io::stdin().read_to_string(&mut prompt).unwrap();
    log(&format!("提示 {}", prompt.lines().next().unwrap_or_default()));
    match mode.as_str() {
        "option" => {
            eprintln!("error: unknown option '--setting-sources'");
            return ExitCode::FAILURE;
        }
        "crash" => {
            eprintln!("前面的訊息\npanic: 測試用的當機");
            return ExitCode::from(3);
        }
        _ => {}
    }
    let status = if mode == "offline" { "failed" } else { "connected" };
    let (server, _) = connection(&args);
    say(json!({"type": "system", "subtype": "init", "mcp_servers": [{"name": server, "status": status}], "tools": []}));
    match mode.as_str() {
        "expired" => return failed("Failed to authenticate: OAuth session expired and could not be refreshed", Value::Null),
        "limit" => return failed("You've hit your session limit · resets 3:45pm", Value::Null),
        "model" => return failed("There's an issue with the selected model (x). It may not exist or you may not have access to it.", json!(404)),
        "retry" => {
            say(json!({"type": "system", "subtype": "api_retry", "attempt": 1, "error": "rate_limit"}));
            std::thread::sleep(Duration::from_millis(700));
        }
        _ => {}
    }
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let turns = runtime.block_on(work(&args, &mode));
    if turns {
        say(json!({"type": "result", "subtype": "error_max_turns", "is_error": true, "errors": ["Reached maximum number of turns (60)"]}));
        return ExitCode::FAILURE;
    }
    say(json!({"type": "result", "subtype": "success", "is_error": false, "result": "要繼續嗎？"}));
    ExitCode::SUCCESS
}

/// 沒有 `-p`：終端機裡的對話。印出大小，照打的字回答，`exit` 結束。
fn talk() -> ExitCode {
    println!("假的 Claude Code：你好，海風小鎮");
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        log(&format!("輸入 {line}"));
        if line.trim() == "exit" {
            println!("再見");
            return ExitCode::SUCCESS;
        }
        println!("收到：{line}");
    }
    ExitCode::SUCCESS
}

/// `mcp.json` 裡唯一的伺服器：名稱與設定。
fn connection(args: &[String]) -> (String, Value) {
    let at = args.iter().position(|arg| arg == "--mcp-config").unwrap();
    let config: Value = serde_json::from_slice(&std::fs::read(&args[at + 1]).unwrap()).unwrap();
    let mut servers = config["mcpServers"].as_object().unwrap().clone().into_iter();
    servers.next().unwrap()
}

/// 回傳是不是用完了回合。
async fn work(args: &[String], mode: &str) -> bool {
    let (name, server) = connection(args);
    let mut command = Command::new(server["command"].as_str().unwrap());
    command.args(server["args"].as_array().unwrap().iter().map(|arg| arg.as_str().unwrap()));
    for (name, value) in server["env"].as_object().unwrap() {
        command.env(name, value.as_str().unwrap());
    }
    command.creation_flags(0x0800_0000).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped());
    let mut child = command.spawn().unwrap();
    log(&format!("工具 {}", child.id().unwrap()));
    let client = ().serve((child.stdout.take().unwrap(), child.stdin.take().unwrap())).await.unwrap();
    let mut turn = 0;
    let mut call = async |tool: &str, arguments: Value| -> Value {
        turn += 1;
        let id = format!("toolu_{turn}");
        say(json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": id, "name": format!("mcp__{name}__{tool}"), "input": arguments}]}}));
        let mut request = CallToolRequestParams::new(tool.to_owned());
        request.arguments = arguments.as_object().cloned();
        let result = client.call_tool(request).await.unwrap();
        let text: String = result.content.iter().filter_map(|part| part.as_text()).map(|text| text.text.as_str()).collect();
        say(json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": id, "content": text}]}}));
        result.structured_content.unwrap_or_default()
    };
    let mut ended = false;
    if mode != "nothing" {
        // 真的 Claude Code 會先看進度；它的 `stage` 不能當成翻完的依據。
        call("progress", json!({})).await;
    }
    for round in 0..60 {
        if mode == "nothing" {
            break;
        }
        let size = if ["turns", "stuck", "pause"].contains(&mode) { 1 } else { 2 };
        let batch = call("next_batch", json!({"max_items": size})).await;
        let items = batch["items"].as_array().cloned().unwrap_or_default();
        for item in &items {
            log(&format!("看到 {} {}", item["kind"].as_str().unwrap_or_default(), item["text"].as_str().unwrap_or_default()));
        }
        if items.is_empty() {
            break;
        }
        if mode == "take" {
            ended = round == 59;
            if round < 5 { continue } else { ended = true; break }
        }
        let translations: Vec<_> = items.iter().map(|item| json!({"id": item["id"], "text": translated(item, mode)})).collect();
        let answer = call("submit_translations", json!({"batch": batch["batch"], "translations": translations})).await;
        match mode {
            "stuck" => std::future::pending::<()>().await,
            "turns" => { ended = true; break }
            "pause" => break,
            "wrong" if round == 1 => break,
            _ if answer["stage"] == "done" => break,
            _ => {}
        }
    }
    client.cancellation_token().cancel();
    let _ = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
    ended
}

/// 假元件只檢查三件事：`%s` 和 `<1>` 要留著、確認過的譯名要照用。
fn translated(item: &Value, mode: &str) -> String {
    let source = item["text"].as_str().unwrap_or_default();
    if mode == "wrong" {
        // 名稱沒有可以檢查的東西，用錯的代號交不出去。
        return if source.contains("%s") { "少了代號".into() } else { String::new() };
    }
    let names: String = item["names"].as_array().into_iter().flatten().filter_map(|name| name["target"].as_str()).collect();
    let code = if source.contains("%s") { "%s" } else { "" };
    if source.contains("<1>") { format!("前<1>中</1>後{names}") } else { format!("譯文{names}{code}") }
}
