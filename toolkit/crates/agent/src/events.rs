//! 讀懂 `claude -p --output-format stream-json` 的事件，以及失敗的原因。
//!
//! 只依賴少數欄位；不認得的事件略過，認不出的錯誤附上原文。

use std::collections::HashMap;

use serde::Serialize;
use serde_json::Value;

/// 和翻譯有關的事件。
#[derive(Debug, PartialEq)]
pub enum Event {
    /// 工具回答了。`stage` 是當時的階段，`accepted` 是這次收下幾筆。
    Answer { tool: String, stage: Option<String>, accepted: usize },
    /// 服務忙碌，`claude` 自己在等著重試。
    Retrying,
    /// 連不上翻譯工具。
    Offline,
    /// 說完了，或停下來了。
    Ended(Ending),
    Other,
}

/// 一次執行怎麼結束的。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ending {
    /// 回合數用完，還沒做完。
    Turns,
    /// Claude 自己停下來。
    Finished,
    Failed(Trouble),
}

/// 失敗的種類。再試也不會好，所以都不自動重試。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Login,
    Limit,
    Offline,
    Unsupported,
    Model,
    Crashed,
    Silent,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trouble {
    pub reason: Reason,
    /// `claude` 自己說的話，不含地圖的文字。
    pub said: String,
}

impl Trouble {
    pub fn new(reason: Reason, said: impl Into<String>) -> Self {
        Self { reason, said: said.into() }
    }

    /// 給人看的說明和下一步。
    pub fn message(&self) -> String {
        let next = match self.reason {
            Reason::Login => "Claude Code 沒有登入，或登入已經過期。請按「登入 Claude」。",
            Reason::Limit => "Claude 的額度用完了，已經交回的譯文都還在。等額度恢復後再按一次就會接著翻。",
            Reason::Offline => "Claude Code 連不上地圖翻譯的工具。請再試一次；一直失敗時，請重新安裝地圖翻譯。",
            Reason::Unsupported => "這個版本的 Claude Code 不認得需要的參數。請更新 Claude Code 再試。",
            Reason::Model => "這個模型不能用。請換一個模型，或選「帳號預設」。",
            Reason::Crashed => "Claude Code 中途停止了。已經交回的譯文都還在，請再試一次。",
            Reason::Silent => "Claude Code 很久沒有任何回應，已經停止它。已經交回的譯文都還在，請再試一次。",
            Reason::Other => "Claude Code 回報錯誤，已經停止。",
        };
        if self.said.is_empty() { next.into() } else { format!("{next}\n原始訊息：{}", self.said) }
    }
}

/// 一段執行裡的事件。記得每次呼叫的是哪個工具，回答才對得起來。
#[derive(Default)]
pub struct Reader {
    tools: HashMap<String, String>,
}

impl Reader {
    /// 一行一個事件；一個事件裡可能有好幾個工具的回答。
    pub fn read(&mut self, line: &[u8], server: &str) -> Vec<Event> {
        let Ok(event) = serde_json::from_slice::<Value>(line) else { return vec![Event::Other] };
        let blocks = || event["message"]["content"].as_array().into_iter().flatten();
        match (event["type"].as_str().unwrap_or_default(), event["subtype"].as_str().unwrap_or_default()) {
            ("system", "init") => {
                let servers = event["mcp_servers"].as_array().into_iter().flatten();
                let status = servers.filter(|s| s["name"] == server).find_map(|s| s["status"].as_str());
                // 還在連線（pending）時不能當成失敗。
                vec![if matches!(status, None | Some("failed" | "needs-auth" | "disabled")) { Event::Offline } else { Event::Other }]
            }
            ("system", "api_retry") => vec![Event::Retrying],
            ("assistant", _) => {
                for block in blocks().filter(|block| block["type"] == "tool_use") {
                    if let (Some(id), Some(name)) = (block["id"].as_str(), block["name"].as_str()) {
                        let short = name.rsplit("__").next().unwrap_or(name);
                        self.tools.insert(id.into(), short.into());
                    }
                }
                vec![Event::Other]
            }
            ("user", _) => {
                let answers: Vec<_> = blocks()
                    .filter(|block| block["type"] == "tool_result")
                    .filter_map(|block| {
                        let tool = self.tools.remove(block["tool_use_id"].as_str()?)?;
                        let answer = content(&event, block);
                        Some(Event::Answer {
                            stage: answer["stage"].as_str().map(str::to_owned),
                            accepted: answer["accepted"].as_array().map_or(0, Vec::len),
                            tool,
                        })
                    })
                    .collect();
                if answers.is_empty() { vec![Event::Other] } else { answers }
            }
            ("result", _) => vec![Event::Ended(ending(&event))],
            _ => vec![Event::Other],
        }
    }
}

/// 工具回答的 JSON。文字可能是一段，也可能分成好幾塊；太長被換掉時，看另外附的結構化內容。
fn content(event: &Value, block: &Value) -> Value {
    let text = match &block["content"] {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts.iter().filter_map(|part| part["text"].as_str()).collect(),
        _ => String::new(),
    };
    serde_json::from_str(&text).unwrap_or_else(|_| event["tool_use_result"]["structuredContent"].clone())
}

/// 讀懂 `result` 事件，或 `--output-format json` 的整份回答。
pub fn ending(result: &Value) -> Ending {
    if result["subtype"] == "error_max_turns" {
        return Ending::Turns;
    }
    if result["is_error"] == false {
        return Ending::Finished;
    }
    let mut said = result["result"].as_str().unwrap_or_default().trim().to_owned();
    if said.is_empty() {
        let errors = result["errors"].as_array().into_iter().flatten().filter_map(Value::as_str);
        said = errors.collect::<Vec<_>>().join(" ");
    }
    let lower = said.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    let status = result["api_error_status"].as_u64();
    let reason = if has(&["authenticate", "/login", "auth login", "logged in", "oauth", "api key"]) || status == Some(401) {
        Reason::Login
    } else if status == Some(429) || has(&["usage limit", "rate limit", "hit your", "limit reached", "limit will reset", "out of extra usage", "credit balance"]) {
        Reason::Limit
    } else if lower.contains("model") && (status == Some(404) || has(&["not exist", "not found", "not have access", "not available", "unrecognized", "invalid model"])) {
        Reason::Model
    } else {
        Reason::Other
    };
    Ending::Failed(Trouble::new(reason, said))
}

/// 沒有 `result` 就結束了。`stderr` 是最後的幾行。
pub fn without_result(stderr: &str) -> Trouble {
    let last = stderr.lines().map(str::trim).rfind(|line| !line.is_empty()).unwrap_or_default();
    let reason = if stderr.to_lowercase().contains("unknown option") { Reason::Unsupported } else { Reason::Crashed };
    Trouble::new(reason, last)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const SERVER: &str = "anvilkit-map";

    /// 2026-12-25 用 Claude Code 2.1.337 錄到的事件，去掉和判斷無關的欄位。
    #[test]
    fn reads_what_claude_really_prints() {
        let mut reader = Reader::default();
        let mut read = |event: Value| reader.read(event.to_string().as_bytes(), SERVER);
        let init = |status: &str| json!({"type": "system", "subtype": "init", "mcp_servers": [{"name": SERVER, "status": status, "source": "dynamic"}]});
        assert_eq!(read(init("connected")), [Event::Other]);
        assert_eq!(read(init("pending")), [Event::Other]);
        assert_eq!(read(init("failed")), [Event::Offline]);
        assert_eq!(read(json!({"type": "system", "subtype": "init", "mcp_servers": []})), [Event::Offline]);
        let call = |id: &str, tool: &str| json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "好"}, {"type": "tool_use", "id": id, "name": format!("mcp__anvilkit-map__{tool}"), "input": {}}]}});
        let reply = |id: &str, content: Value| json!({"type": "user", "message": {"content": [{"tool_use_id": id, "type": "tool_result", "content": content}]}});
        read(call("a", "submit_translations"));
        let answer = json!({"accepted": ["x", "y"], "rejected": [], "remaining": 3, "stage": "text"}).to_string();
        let expected = |tool: &str, accepted| [Event::Answer { tool: tool.into(), stage: Some("text".into()), accepted }];
        assert_eq!(read(reply("a", json!(answer))), expected("submit_translations", 2));
        read(call("b", "submit_translations"));
        assert_eq!(read(reply("b", json!([{"type": "text", "text": answer}]))), expected("submit_translations", 2));
        // 太長時文字被換成說明，結構化的內容還在。
        read(call("c", "next_batch"));
        let mut long = reply("c", json!("Error: result exceeds maximum allowed tokens."));
        long["tool_use_result"] = json!({"structuredContent": {"stage": "text", "items": []}});
        assert_eq!(read(long), expected("next_batch", 0));
        // 沒有呼叫過的、工具回報錯誤的，都不會誤認。
        assert_eq!(read(reply("沒有", json!("{}"))), [Event::Other]);
        read(call("d", "next_batch"));
        assert_eq!(read(reply("d", json!("請先選一張地圖"))), [Event::Answer { tool: "next_batch".into(), stage: None, accepted: 0 }]);
        assert_eq!(read(json!({"type": "system", "subtype": "api_retry", "error": "rate_limit"})), [Event::Retrying]);
        assert_eq!(read(json!({"type": "以後才有的事件"})), [Event::Other]);
        assert_eq!(reader.read(b"not json", SERVER), [Event::Other]);
    }

    #[test]
    fn sorts_the_ways_it_can_end() {
        let reason = |result: Value| match ending(&result) {
            Ending::Failed(trouble) => trouble.reason,
            other => panic!("{result}：{other:?}"),
        };
        assert_eq!(ending(&json!({"subtype": "error_max_turns", "is_error": true, "errors": ["Reached maximum number of turns (1)"]})), Ending::Turns);
        assert_eq!(ending(&json!({"subtype": "success", "is_error": false, "result": "完成。"})), Ending::Finished);
        for (said, status, expected) in [
            ("Failed to authenticate: OAuth session expired and could not be refreshed", Value::Null, Reason::Login),
            ("Not logged in · Please run /login", Value::Null, Reason::Login),
            ("Invalid API key · Fix external API key", json!(401), Reason::Login),
            ("You've hit your session limit · resets 3:45pm", Value::Null, Reason::Limit),
            ("Claude usage limit reached. Your limit will reset at 3pm.", Value::Null, Reason::Limit),
            ("API Error: Request rejected (429)", json!(429), Reason::Limit),
            ("There's an issue with the selected model (x). It may not exist or you may not have access to it.", json!(404), Reason::Model),
            ("API Error: 500 Internal server error", json!(500), Reason::Other),
        ] {
            let result = json!({"subtype": "success", "is_error": true, "result": said, "api_error_status": status});
            assert_eq!(reason(result.clone()), expected, "{said}");
            let Ending::Failed(trouble) = ending(&result) else { unreachable!() };
            assert!(trouble.message().contains(said), "要看得到原始訊息：{said}");
        }
        assert_eq!(without_result("error: unknown option '--no-such-flag'\n").reason, Reason::Unsupported);
        assert_eq!(without_result("一行\npanic: boom\n\n"), Trouble::new(Reason::Crashed, "panic: boom"));
        assert_eq!(without_result("").reason, Reason::Crashed);
    }
}
