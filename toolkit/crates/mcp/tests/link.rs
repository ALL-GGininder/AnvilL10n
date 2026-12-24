//! 和真正的子程序（假元件）連線：啟動失敗、當掉、協定不合、換工作區資料夾、結束。

use std::time::{Duration, Instant};

use anvilkit_component::{Home, Installer, Kind, Lock, Mode, Source};
use anvilkit_mcp::link::{CallError, Session};
use fake_component::Package;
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

fn start(package: Package) -> (TempDir, Home, Session) {
    let dir = tempfile::Builder::new().prefix("連線 測試").tempdir().unwrap();
    let home = Home::at(dir.path().join("home"));
    let folder = dir.path().join("來源");
    package.write_folder(&folder);
    Installer::new(&home, &lock(), &|_, _| {}).install(Source::Local(&folder)).unwrap();
    let session = Session::new(home.clone(), lock(), Kind::Map, Mode::Ui);
    (dir, home, session)
}

async fn call(session: &Session, tool: &str, arguments: Value) -> Result<Value, CallError> {
    session.call(tool.into(), arguments.as_object().unwrap().clone()).await
}

fn component_error(result: Result<Value, CallError>) -> String {
    match result {
        Err(CallError::Component { message }) => message,
        other => panic!("應該是元件的錯誤：{other:?}"),
    }
}

#[tokio::test]
async fn calls_tools_and_keeps_the_process() {
    let (_dir, _home, session) = start(Package::new("1.0.0", 1));
    let first = call(&session, "component_info", json!({})).await.unwrap();
    assert_eq!((&first["mode"], &first["protocol"]), (&json!("ui"), &json!(1)));
    let again = call(&session, "component_info", json!({})).await.unwrap();
    assert_eq!(first["pid"], again["pid"]);

    let refused = call(&session, "progress", json!({})).await.unwrap_err();
    let message = refused.to_string();
    assert!(message.contains("請先在工具包裡選一張地圖"), "{message}");
    assert_eq!(serde_json::to_value(&refused).unwrap(), json!({"kind": "tool", "message": message}));
    session.close().await;
}

/// 固定的錯誤代碼要交給介面，介面不解讀句子。
#[tokio::test]
async fn passes_on_the_error_code() {
    let (dir, home, session) = start(Package::new("1.0.0", 1));
    let map = dir.path().join("Sea Town");
    std::fs::create_dir(&map).unwrap();
    call(&session, "import_map", json!({"path": map})).await.unwrap();
    let begin = Instant::now();
    while !home.workspaces().join("sea-town/state.json").exists() {
        assert!(begin.elapsed() < Duration::from_secs(10));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    call(&session, "select_workspace", json!({"name": "sea-town"})).await.unwrap();
    let refused = call(&session, "confirm_names", json!({"all": true, "workspace": "other"})).await.unwrap_err();
    let shown = serde_json::to_value(&refused).unwrap();
    assert_eq!((&shown["code"], &shown["workspace"]), (&json!("workspace_changed"), &json!("sea-town")), "{shown}");
    session.close().await;
}

#[tokio::test]
async fn explains_a_component_that_cannot_start() {
    let cases = [
        (Package::new("1.0.0", 1).option("crash_on_start", json!("缺少程式庫 demo.dll")), "缺少程式庫 demo.dll"),
        (Package::new("1.0.0", 1).option("protocol", json!(2)), "需要協定 1，元件用的是 2"),
    ];
    for (package, expected) in cases {
        let (_dir, _home, session) = start(package);
        let message = component_error(call(&session, "progress", json!({})).await);
        assert!(message.contains(expected) && message.contains("重新安裝"), "{message}");
    }
}

#[tokio::test]
async fn starts_again_after_a_crash() {
    let (_dir, home, session) = start(Package::new("1.0.0", 1).option("crash_on_tool", json!("check")));
    let before = call(&session, "component_info", json!({})).await.unwrap();
    let message = component_error(call(&session, "check", json!({})).await);
    assert!(message.contains("中途停止") && message.contains("再試一次"), "{message}");
    let after = call(&session, "component_info", json!({})).await.unwrap();
    assert_ne!(before["pid"], after["pid"]);
    session.close().await;
    // 當掉的原因留在記錄檔裡，兩次啟動各有一行。
    let log = std::fs::read_to_string(home.logs().join("map-ui.log")).unwrap();
    assert!(log.contains("測試用的當機") && log.matches("啟動").count() == 2, "{log}");
}

#[tokio::test]
async fn follows_the_workspace_folder() {
    let (dir, home, session) = start(Package::new("1.0.0", 1));
    let map = dir.path().join("海風小鎮");
    std::fs::create_dir(&map).unwrap();
    let count = async || {
        let answer = call(&session, "list_workspaces", json!({})).await.unwrap();
        answer["workspaces"].as_array().unwrap().len()
    };
    call(&session, "import_map", json!({"path": map})).await.unwrap();
    let start = Instant::now();
    while count().await == 0 {
        assert!(start.elapsed() < Duration::from_secs(10));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    home.change_settings(|s| s.workspaces = Some(dir.path().join("別處"))).unwrap();
    assert_eq!(count().await, 0);
    home.change_settings(|s| s.workspaces = None).unwrap();
    assert_eq!(count().await, 1);
    session.close().await;
}

/// 隨身碟拔掉、資料夾被移走：元件沒有壞，不能叫使用者重新安裝。
#[tokio::test]
async fn a_missing_map_folder_is_not_a_broken_component() {
    let (dir, home, session) = start(Package::new("1.0.0", 1));
    let folder = dir.path().join("隨身碟");
    home.change_settings(|s| s.workspaces = Some(folder.clone())).unwrap();
    call(&session, "component_info", json!({})).await.unwrap();
    let refused = async || match call(&session, "list_workspaces", json!({})).await {
        Err(CallError::Folder { message }) => message,
        other => panic!("應該是資料夾的錯誤：{other:?}"),
    };
    // 用到一半不見了，和一開始就不能用（這裡用同名的檔案擋住）。
    std::fs::remove_dir(&folder).unwrap();
    let gone = refused().await;
    std::fs::write(&folder, b"").unwrap();
    session.close().await;
    for message in [gone, refused().await] {
        assert!(message.contains("隨身碟") && message.contains("「設定」") && !message.contains("重新安裝"), "{message}");
    }
    // 給 Agent 的說明沒有本機的路徑。
    let error = session.link().await.err().unwrap();
    assert!(!error.without_path().contains("隨身碟"), "{}", error.without_path());
    std::fs::remove_file(&folder).unwrap();
    call(&session, "list_workspaces", json!({})).await.unwrap();
    session.close().await;
}

/// 模組專案的資料夾不能換，所以不能叫使用者按「設定」。
#[tokio::test]
async fn a_missing_mods_folder_does_not_point_to_the_settings() {
    let (_dir, home, map) = start(Package::new("1.0.0", 1));
    let session = Session::new(home.clone(), lock(), Kind::Mods, Mode::Ui);
    std::fs::write(home.projects(Kind::Mods), b"").unwrap();
    let Err(CallError::Folder { message }) = call(&session, "list_workspaces", json!({})).await else { panic!() };
    assert!(message.contains("模組") && !message.contains("設定"), "{message}");
    assert!(session.link().await.err().unwrap().without_path().contains("模組翻譯"));
    tokio::join!(session.close(), map.close());
}

/// 官方譯名要從使用者選的遊戲讀；換了資料夾就重新啟動。
#[tokio::test]
async fn passes_on_the_game_folder() {
    let (dir, home, session) = start(Package::new("1.0.0", 1));
    let game = async || call(&session, "component_info", json!({})).await.unwrap()["game"].clone();
    assert_eq!(game().await, Value::Null);
    home.change_settings(|s| s.game_folder = Some(dir.path().join("我的遊戲"))).unwrap();
    assert_eq!(game().await, json!(dir.path().join("我的遊戲")));
    session.close().await;
}

/// 關閉後元件會自己結束；不肯結束的，10 秒後強制停止。
#[tokio::test]
async fn closing_ends_the_process() {
    for (package, limit) in
        [(Package::new("1.0.0", 1), 2), (Package::new("1.0.0", 1).option("ignore_close", json!(true)), 12)]
    {
        let (_dir, home, session) = start(package);
        call(&session, "component_info", json!({})).await.unwrap();
        // 另一個人還拿著連線，也要能結束。
        let held = session.link().await.unwrap();
        let start = Instant::now();
        session.close().await;
        assert!(start.elapsed() < Duration::from_secs(limit), "花了 {:?}", start.elapsed());
        assert!(held.is_closed());
        // 執行檔沒有被鎖住，代表程序真的結束了。
        std::fs::rename(home.component(&lock()), home.path().join("移開")).unwrap();
    }
}

/// 還在等元件回應時關閉，不必等到啟動逾時；之後還能再啟動。
#[tokio::test]
async fn closing_gives_up_on_a_silent_start() {
    let (dir, home, session) = start(Package::new("1.0.0", 1).option("silent", json!(true)));
    let started = async || {
        let log = home.logs().join("map-ui.log");
        let begin = Instant::now();
        while !std::fs::read_to_string(&log).is_ok_and(|text| text.contains("啟動")) {
            assert!(begin.elapsed() < Duration::from_secs(10), "元件沒有啟動");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        let begin = Instant::now();
        session.close().await;
        begin.elapsed()
    };
    // 第二個在排隊，也要一起放棄。
    let ((first, second), took) = tokio::join!(
        async { tokio::join!(call(&session, "progress", json!({})), call(&session, "progress", json!({}))) },
        started()
    );
    assert!(took < Duration::from_secs(2), "花了 {took:?}");
    assert!(component_error(first).contains("啟動時被關閉"));
    assert!(component_error(second).contains("啟動時被關閉"));
    // 執行檔沒有被鎖住，代表子程序真的停了。kill 之後系統要一點時間收尾。
    let (old, begin) = (home.component(&lock()), Instant::now());
    while std::fs::rename(&old, dir.path().join("移開")).is_err() {
        assert!(begin.elapsed() < Duration::from_secs(5), "子程序還在");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let folder = dir.path().join("好的");
    Package::new("1.0.0", 1).write_folder(&folder);
    Installer::new(&home, &lock(), &|_, _| {}).install(Source::Local(&folder)).unwrap();
    call(&session, "component_info", json!({})).await.unwrap();
    session.close().await;
}
