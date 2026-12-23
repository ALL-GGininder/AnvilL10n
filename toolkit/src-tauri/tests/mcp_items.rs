//! 用真正的子程序測試 `anvilkit.exe mcp items`：直接讀寫 stdio 的位元組，不經過 MCP 用戶端。

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const LIMIT: Duration = Duration::from_secs(20);

struct Server {
    child: Child,
    input: Option<ChildStdin>,
    /// stdout 的每一行，原本的位元組。
    lines: Receiver<Vec<u8>>,
}

impl Server {
    fn start() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_anvilkit"))
            .args(["mcp", "items"])
            // 結果不能跟著這台電腦有沒有裝遊戲而改變。
            .env("ANVILKIT_MINECRAFT", "Z:/沒有這個資料夾")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let (sender, lines) = channel();
        let output = child.stdout.take().unwrap();
        thread::spawn(move || {
            for line in BufReader::new(output).split(b'\n').map_while(Result::ok) {
                let _ = sender.send(line);
            }
        });
        let input = child.stdin.take();
        Self { child, input, lines }
    }

    fn connected() -> Self {
        let mut server = Self::start();
        server.send(json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "測試", "version": "1"},
        }}));
        let hello = server.message();
        assert_eq!(hello["result"]["serverInfo"]["name"], "anvilkit-items");
        assert!(hello["result"]["instructions"].as_str().unwrap().contains("search_items"));
        server.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        server
    }

    fn write(&mut self, bytes: &[u8]) {
        let input = self.input.as_mut().unwrap();
        input.write_all(bytes).unwrap();
        input.flush().unwrap();
    }

    fn send(&mut self, message: Value) {
        self.write(format!("{message}\n").as_bytes());
    }

    fn call(&mut self, id: u32, tool: &str, arguments: Value) {
        let params = json!({"name": tool, "arguments": arguments});
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": params}));
    }

    /// 下一則訊息。stdout 的每一行都必須是 UTF-8 的 JSON-RPC。
    fn message(&self) -> Value {
        parse(&self.lines.recv_timeout(LIMIT).expect("沒有回應"))
    }

    /// 關閉 stdin，回傳剩下的訊息、結束代碼和花的時間。
    fn close(mut self) -> (Vec<Value>, ExitStatus, Duration) {
        let start = Instant::now();
        drop(self.input.take());
        let status = loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                break status;
            }
            assert!(start.elapsed() < LIMIT, "關閉 stdin 後沒有結束");
            thread::sleep(Duration::from_millis(10));
        };
        let took = start.elapsed();
        (self.lines.iter().map(|line| parse(&line)).collect(), status, took)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn parse(line: &[u8]) -> Value {
    let text = std::str::from_utf8(line).expect("不是 UTF-8");
    let message: Value = serde_json::from_str(text).unwrap_or_else(|e| panic!("不是協定訊息（{e}）：{text}"));
    assert_eq!(message["jsonrpc"], "2.0", "{text}");
    message
}

#[test]
fn chinese_and_emoji_survive_in_both_directions() {
    let mut server = Server::connected();
    let name = "王者之劍 😀 \"引號\" \\ 𠮷";
    // 直接寫 UTF-8，再用 \u 跳脫寫一次，兩種都是合法的 JSON。
    let item = json!({"id": "iron_sword", "custom_name": {"text": name}});
    server.call(1, "build_item", json!({"item": item, "version": "26.4.1"}));
    let built = &server.message()["result"];
    assert_eq!(built["isError"], false);
    let command = built["structuredContent"]["command"].as_str().unwrap().to_owned();
    assert!(command.contains("王者之劍 😀") && command.contains('𠮷'), "{command}");

    server.call(2, "parse_item", json!({"command": command, "version": "26.4.1"}));
    assert_eq!(server.message()["result"]["structuredContent"]["item"], item);

    server.write(b"{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{\"name\":\"search_items\",\"arguments\":{\"query\":\"\\u9435\\u528d\",\"version\":\"26.4.1\"}}}\n");
    let reply = &server.message()["result"];
    assert_eq!(reply["isError"], true);
    assert!(reply["content"][0]["text"].as_str().unwrap().contains("請改用英文 ID"), "{reply}");
    let (rest, status, _) = server.close();
    assert!(rest.is_empty() && status.success(), "{rest:?} {status}");
}

#[test]
fn all_tools_are_listed_with_their_fields() {
    let mut server = Server::connected();
    server.send(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}));
    let tools = server.message()["result"]["tools"].clone();
    let names: Vec<_> = tools.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["search_items", "describe_item", "build_item", "parse_item", "build_villager", "build_spawner"]);
    assert_eq!(tools[2]["inputSchema"]["required"], json!(["item", "version"]));
    assert_eq!(tools[4]["inputSchema"]["required"], json!(["villager", "version"]));
}

/// 關閉 stdin 就結束；已經送出的要求仍然要回覆完。
#[test]
fn closing_stdin_ends_the_process_after_the_pending_replies() {
    let mut server = Server::connected();
    for id in 1..=50 {
        server.call(id, "describe_item", json!({"id": "enchanted_book", "version": "26.4.1"}));
    }
    let (replies, status, took) = server.close();
    let mut ids: Vec<_> = replies.iter().map(|reply| reply["id"].as_u64().unwrap()).collect();
    ids.sort();
    assert_eq!(ids, (1..=50).collect::<Vec<_>>());
    assert!(replies.iter().all(|reply| reply["result"]["isError"] == false));
    assert!(status.success(), "{status}");
    println!("50 個回覆，{took:?} 內結束");
}

#[test]
fn closing_stdin_before_connecting_also_ends() {
    let (rest, _, took) = Server::start().close();
    assert!(rest.is_empty() && took < Duration::from_secs(10), "{rest:?} {took:?}");
}

/// 任何輸入都不能讓 stdout 出現協定以外的內容，也不能讓連線中斷。
#[test]
fn damaged_input_keeps_the_connection_and_stdout_clean() {
    let mut server = Server::connected();
    for garbage in [&b"not json\n"[..], b"\xff\xfe\x80\n", b"\n", b"{\"jsonrpc\":\"2.0\"}\n", b"[1,2]\n"] {
        server.write(garbage);
    }
    server.call(7, "nope", json!({}));
    server.call(8, "build_item", json!({"item": {"id": "stone", "count": "多"}, "version": "26.4.1"}));
    server.call(9, "parse_item", json!({"command": "[".repeat(200_000), "version": "26.4.1"}));
    server.call(10, "build_item", json!({"item": {"id": "stone"}, "version": "26.4.1"}));
    // `message()` 會檢查每一行都是協定訊息。
    let mut replies = std::collections::BTreeMap::new();
    while replies.len() < 4 {
        let message = server.message();
        if let Some(id) = message["id"].as_u64() {
            replies.insert(id, message);
        }
    }
    assert!(replies[&7]["error"]["message"].as_str().unwrap().contains("沒有「nope」"));
    assert_eq!(replies[&8]["result"]["structuredContent"]["errors"][0]["field"], "count");
    assert!(replies[&9]["result"]["content"][0]["text"].as_str().unwrap().contains("太長"));
    assert_eq!(replies[&10]["result"]["structuredContent"]["command"], "/give @p stone");
    let (_, status, _) = server.close();
    assert!(status.success(), "{status}");
}

/// 讀不懂的請求也要有回覆，而且對得上 id，用戶端才不會一直等。
#[test]
fn unreadable_requests_get_an_error_reply() {
    let mut server = Server::connected();
    let name = |id: u32, text: &str| {
        let item = format!(r#"{{"id":"stone","custom_name":{{"text":{text}}}}}"#);
        let arguments = format!(r#"{{"item":{item},"version":"26.4.1"}}"#);
        let params = format!(r#"{{"name":"build_item","arguments":{arguments}}}"#);
        format!("{{\"method\":\"tools/call\",\"params\":{params},\"jsonrpc\":\"2.0\",\"id\":{id}}}\n").into_bytes()
    };
    // 表情符號被切成一半時，Node 會送出這種內容。
    server.write(&name(1, r#""x\ud83d""#));
    let reply = server.message();
    assert_eq!((&reply["id"], &reply["error"]["code"]), (&json!(1), &json!(-32700)), "{reply}");
    assert!(reply["error"]["message"].as_str().unwrap().contains("表情符號被切成一半"), "{reply}");
    let mut invalid = name(3, "\"?\"");
    let at = invalid.iter().position(|b| *b == b'?').unwrap();
    invalid[at] = 0xff;
    for (id, line) in [(2, name(2, "1e999")), (3, invalid)] {
        server.write(&line);
        let reply = server.message();
        assert_eq!((&reply["id"], &reply["error"]["code"]), (&json!(id), &json!(-32700)), "{reply}");
    }
    server.write(b"not json\n");
    assert_eq!(server.message()["error"]["code"], -32700);
    // 完整的表情符號不受影響；參數的形狀不對也對得上 id。
    server.write(&name(4, r#""x\ud83d\ude00""#));
    let reply = server.message();
    assert_eq!((&reply["id"], &reply["result"]["isError"]), (&json!(4), &json!(false)), "{reply}");
    server.send(json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": 3}}));
    let reply = server.message();
    assert!(reply["id"] == 5 && reply["error"].is_object(), "{reply}");
    // 送出後馬上關閉，也要先回覆再結束。
    server.write(&name(6, r#""\ud83d""#));
    let (rest, status, _) = server.close();
    assert_eq!(rest.iter().map(|reply| &reply["id"]).collect::<Vec<_>>(), [6]);
    assert!(status.success(), "{status}");
}

#[test]
fn wrong_arguments_print_the_usage_to_stderr_only() {
    let output = Command::new(env!("CARGO_BIN_EXE_anvilkit")).args(["mcp", "item"]).output().unwrap();
    assert_eq!((output.status.code(), output.stdout.len()), (Some(2), 0));
    let mut text = String::new();
    output.stderr.as_slice().read_to_string(&mut text).unwrap();
    assert!(text.contains("mcp items"), "{text}");
}
