//! 在 AnvilKit 裡叫 Agent 翻譯時：固定在一張地圖（`--at`）、一個階段（`--task`）。

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anvilkit_component::{Home, Installer, Kind, Lock, Mode, Source, Task};
use anvilkit_mcp::link::Session;
use anvilkit_mcp::map::{Map, Options};
use fake_component::Package;
use rmcp::ServiceExt;
use rmcp::model::CallToolRequestParams;
use serde_json::{Value, json};
use tempfile::TempDir;

fn lock() -> Lock {
    Lock {
        name: "anvill10n".into(),
        version: "1.0.0".into(),
        protocol: 1,
        url: String::new(),
        sha256: String::new(),
        size: 0,
    }
}

/// 裝好假元件，並匯入 `first`、`second` 兩張地圖；目前選的是 `first`。
async fn start(package: Package) -> (TempDir, Home, Session) {
    let dir = tempfile::Builder::new().prefix("固定 測試").tempdir().unwrap();
    let home = Home::at(dir.path().join("home"));
    let folder = dir.path().join("來源");
    package.write_folder(&folder);
    Installer::new(&home, &lock(), &|_, _| {}).install(Source::Local(&folder)).unwrap();
    let session = Session::new(home.clone(), lock(), Kind::Map, Mode::Ui);
    for name in ["first", "second"] {
        let map = dir.path().join(name);
        std::fs::create_dir(&map).unwrap();
        ui(&session, "import_map", json!({"path": map})).await;
        let begin = Instant::now();
        while !home.workspaces().join(name).join("state.json").exists() {
            assert!(begin.elapsed() < Duration::from_secs(10));
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    ui(&session, "select_workspace", json!({"name": "first"})).await;
    (dir, home, session)
}

async fn ui(session: &Session, tool: &str, arguments: Value) -> Value {
    session.call(tool.into(), arguments.as_object().unwrap().clone()).await.unwrap()
}

/// 用真的 MCP 連線呼叫 `mcp map` 的工具。
async fn agent(home: &Home, options: Options, run: impl AsyncFnOnce(&dyn Fn(&str, Value) -> Call)) {
    agent_of(Kind::Map, home, options, run).await;
}

async fn agent_of(kind: Kind, home: &Home, options: Options, run: impl AsyncFnOnce(&dyn Fn(&str, Value) -> Call)) {
    let map = Arc::new(Map::new(home.clone(), lock(), kind, options));
    let (server_end, client_end) = tokio::io::duplex(1 << 16);
    let served = map.clone();
    let server = tokio::spawn(async move { served.serve(server_end).await.unwrap().waiting().await });
    let client = Arc::new(().serve(client_end).await.unwrap());
    let call = |tool: &str, arguments: Value| -> Call {
        let mut request = CallToolRequestParams::new(tool.to_owned());
        request.arguments = arguments.as_object().cloned();
        let client = client.clone();
        Box::pin(async move { client.call_tool(request).await.unwrap().structured_content.unwrap() })
    };
    run(&call).await;
    client.cancellation_token().cancel();
    let _ = server.await;
    map.close().await;
}
type Call = std::pin::Pin<Box<dyn Future<Output = Value>>>;

/// 元件發出過幾批，以及各是哪個階段的。
fn issued(home: &Home, name: &str) -> Vec<String> {
    let text = std::fs::read_to_string(home.workspaces().join(name).join("batches.log")).unwrap_or_default();
    text.lines().map(|line| line.trim_matches('"').to_owned()).collect()
}

fn at(home: &Home, name: &str, task: Option<Task>) -> Options {
    Options { at: Some(home.workspaces().join(name)), task }
}

#[tokio::test]
async fn stays_on_its_map_when_another_is_chosen() {
    let (_dir, home, session) = start(Package::new("1.0.0", 1)).await;
    agent(&home, at(&home, "first", None), async |call| {
        let before = call("next_batch", json!({})).await;
        ui(&session, "select_workspace", json!({"name": "second"})).await;
        assert_eq!(call("progress", json!({})).await["workspace"], "first");
        let id = &before["items"][0]["id"];
        let answer =
            call("submit_translations", json!({"batch": before["batch"], "translations": [{"id": id, "text": "甲"}]}));
        assert_eq!(answer.await["accepted"], json!([id]));
        call("next_batch", json!({})).await;
    })
    .await;
    assert_eq!((issued(&home, "first").len(), issued(&home, "second").len()), (2, 0));
    assert_eq!(ui(&session, "progress", json!({})).await["counts"]["translated"], 0, "另一張地圖不能被改到");
    session.close().await;
}

#[tokio::test]
async fn a_finished_stage_gives_no_more_text() {
    let (_dir, home, session) = start(Package::new("1.0.0", 1)).await;
    let stage = async |task, call: &dyn Fn(&str, Value) -> Call| {
        let answer = call("next_batch", json!({})).await;
        assert_eq!((&answer["batch"], &answer["items"]), (&Value::Null, &json!([])), "{task:?} {answer}");
        assert!(answer["message"].as_str().unwrap().contains("請停止"));
        answer["stage"].as_str().unwrap().to_owned()
    };
    // 名稱還沒翻完時，不能先翻其他文字。
    agent(&home, at(&home, "first", Some(Task::Text)), async |call| {
        assert_eq!(stage(Task::Text, call).await, "names");
    })
    .await;
    agent(&home, at(&home, "first", Some(Task::Names)), async |call| {
        assert_eq!(call("next_batch", json!({})).await["stage"], "names");
        // 使用者自己把名稱翻完、全部確認，已經到下一個階段。
        let names = ui(&session, "list_names", json!({})).await;
        for name in names["items"].as_array().unwrap() {
            let edit = json!({"id": name["id"], "translation": "名稱", "base_version": name["version"]});
            ui(&session, "edit_text", edit).await;
        }
        ui(&session, "confirm_names", json!({"all": true})).await;
        assert_eq!(stage(Task::Names, call).await, "text");
    })
    .await;
    assert_eq!(issued(&home, "first"), ["names"], "階段不符時，元件不能記成已發出");
    session.close().await;
}

/// 看過階段之後、取批之前，使用者剛好把名稱全部確認：元件發出的是一般文字，要扣住。
#[tokio::test]
async fn text_taken_just_after_the_stage_changed_is_held_back() {
    let (dir, home, session) =
        start(Package::new("1.0.0", 1).option("confirm_before_batch", json!(true))).await;
    agent(&home, at(&home, "first", Some(Task::Names)), async |call| {
        let answer = call("next_batch", json!({})).await;
        assert_eq!((&answer["stage"], &answer["batch"], &answer["items"]), (&json!("text"), &Value::Null, &json!([])));
        assert!(!answer.to_string().contains("Welcome"), "{answer}");
    })
    .await;
    assert_eq!(issued(&home, "first"), ["text"], "這個測試要真的遇到兩次呼叫之間的改變");
    session.close().await;
    assert!(Path::new(dir.path()).exists());
}

/// 地圖和模組各有自己的專案與元件程序，兩個 Agent 同時連線也不會拿到對方的文字。
#[tokio::test]
async fn maps_and_mods_do_not_see_each_other() {
    let (dir, home, session) = start(Package::new("1.0.0", 1)).await;
    let mods = Session::new(home.clone(), lock(), Kind::Mods, Mode::Ui);
    let folder = dir.path().join("mods");
    std::fs::create_dir(&folder).unwrap();
    ui(&mods, "import_mods", json!({"paths": [folder], "version": "1.21.1"})).await;
    let begin = Instant::now();
    while !home.projects(Kind::Mods).join("mods-1/state.json").exists() {
        assert!(begin.elapsed() < Duration::from_secs(10));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    ui(&mods, "select_workspace", json!({"name": "mods-1"})).await;
    ui(&mods, "choose_mods", json!({"ids": ["moss"]})).await;
    let names = async |session: &Session| {
        let answer = ui(session, "list_workspaces", json!({})).await;
        let mut found: Vec<_> =
            answer["workspaces"].as_array().unwrap().iter().map(|w| w["name"].as_str().unwrap().to_owned()).collect();
        found.sort();
        found
    };
    assert_eq!((names(&session).await, names(&mods).await), (vec!["first".into(), "second".into()], vec!["mods-1".into()]));

    agent(&home, Options::default(), async |map_call| {
        agent_of(Kind::Mods, &home, Options::default(), async |mods_call| {
            let (map, mods) = (map_call("next_batch", json!({})).await, mods_call("next_batch", json!({})).await);
            assert_eq!((&map["stage"], &mods["stage"]), (&json!("names"), &json!("text")));
            assert_eq!(mods["items"].as_array().unwrap().len(), 1);
            assert_eq!(mods["items"][0]["text"], "Mossy Path");
            assert!(!map["items"].to_string().contains("Mossy"));
            let done = json!({"batch": mods["batch"], "translations": [{"id": "moss0", "text": "苔蘚小徑"}]});
            assert_eq!(mods_call("submit_translations", done).await["accepted"], json!(["moss0"]));
        })
        .await;
    })
    .await;
    let translated = async |session: &Session| ui(session, "progress", json!({})).await["counts"]["translated"].clone();
    assert_eq!((translated(&session).await, translated(&mods).await), (json!(0), json!(1)));
    tokio::join!(session.close(), mods.close());
}
