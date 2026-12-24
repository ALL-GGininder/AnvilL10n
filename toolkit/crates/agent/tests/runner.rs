//! 用假的 Claude Code 和假元件，走完「啟動 → 工具 → 階段改變」的每一種情形。真的程序，不連外。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::channel;
use std::sync::{Mutex, MutexGuard, Once, PoisonError};
use std::time::{Duration, Instant};

use anvilkit_agent::events::Reason;
use anvilkit_agent::{Auth, BUSY, Billing, Opened, Order, Outcome, Report, Runner, Screen, Terminal, claude};
use anvilkit_component::{Home, Installer, Kind, LOCK_ENV, Lock, Source, Task};
use fake_component::Package;
use serde_json::{Value, json};
use tempfile::TempDir;

/// 同時跑好幾個真的程序，時間會抓不準。
fn alone() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `target/debug/examples/<名稱>.exe`，和測試一起建置。
fn example(name: &str) -> PathBuf {
    let test = std::env::current_exe().unwrap();
    let profile = test.ancestors().find(|p| p.ends_with("debug") || p.ends_with("release")).unwrap();
    static BUILT: Once = Once::new();
    BUILT.call_once(|| {
        let mut cargo = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
        cargo.args(["build", "--quiet", "-p", "anvilkit-agent", "--examples", "--target-dir"]).arg(profile.parent().unwrap());
        if profile.ends_with("release") {
            cargo.arg("--release");
        }
        assert!(cargo.current_dir(env!("CARGO_MANIFEST_DIR")).status().unwrap().success(), "建置失敗");
    });
    profile.join("examples").join(format!("{name}.exe"))
}

struct World {
    _alone: MutexGuard<'static, ()>,
    dir: TempDir,
    home: Home,
    claude: PathBuf,
}

/// 裝好假元件，有 `first`、`second` 兩張地圖；假的 `claude` 放在有中文和空白的資料夾。
fn start(settings: Value, package: Package) -> World {
    let alone = alone();
    let dir = tempfile::Builder::new().prefix("翻譯 測試").tempdir().unwrap();
    let home = Home::at(dir.path().join("家 home"));
    let lock = json!({"name": "anvill10n", "version": "1.0.0", "protocol": 1, "url": "", "sha256": "", "size": 0});
    let lock_file = dir.path().join("lock.json");
    std::fs::write(&lock_file, lock.to_string()).unwrap();
    // SAFETY: 每個測試輪流跑，這時沒有別的執行緒在讀環境變數。
    unsafe { std::env::set_var(LOCK_ENV, &lock_file) };
    let folder = dir.path().join("來源");
    package.write_folder(&folder);
    let lock: Lock = serde_json::from_value(lock).unwrap();
    Installer::new(&home, &lock, &|_, _| {}).install(Source::Local(&folder)).unwrap();
    let claude = dir.path().join("我的 程式/claude.exe");
    std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
    std::fs::copy(example("fake_claude"), &claude).unwrap();
    std::fs::write(claude.with_file_name("fake-claude.json"), settings.to_string()).unwrap();
    let world = World { _alone: alone, dir, home, claude };
    for name in ["first", "second"] {
        world.ui(&[("import_map", json!({"path": world.map(name)}))]);
    }
    world.ui(&[("select_workspace", json!({"name": "first"}))]);
    world
}

impl World {
    fn map(&self, name: &str) -> PathBuf {
        let map = self.dir.path().join(name);
        std::fs::create_dir_all(&map).unwrap();
        map
    }

    /// 介面模式的元件；一次啟動，依序呼叫。匯入時等它做完。
    fn ui(&self, calls: &[(&str, Value)]) -> Vec<Value> {
        let entry = self.home.path().join("components/anvill10n/1.0.0").join(fake_component::ENTRY);
        let mut child = Command::new(entry)
            .args(["serve", "--mode", "ui", "--workspaces"])
            .arg(self.home.workspaces())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let mut lines = std::io::BufRead::lines(std::io::BufReader::new(child.stdout.take().unwrap()));
        let mut call = |tool: &str, arguments: &Value| -> Value {
            writeln!(stdin, "{}", json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": arguments}})).unwrap();
            let answer: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
            assert_eq!(answer["result"]["isError"], false, "{tool}：{answer}");
            answer["result"]["structuredContent"].clone()
        };
        let mut answers = Vec::new();
        for (tool, arguments) in calls {
            let answer = call(tool, arguments);
            while answer["job"].is_string() && call("job_status", &json!({"job": answer["job"]}))["state"] == "running" {
                std::thread::sleep(Duration::from_millis(50));
            }
            answers.push(answer);
        }
        drop(stdin);
        // 有的測試用的是不肯自己結束的元件。
        child.kill().unwrap();
        child.wait().unwrap();
        answers
    }

    fn stage(&self, name: &str) -> String {
        let answers = self.ui(&[("list_workspaces", json!({}))]);
        let found = answers[0]["workspaces"].as_array().unwrap().iter().find(|w| w["name"] == name).unwrap().clone();
        found["stage"].as_str().unwrap().into()
    }

    /// 使用者自己把名稱都確認好。
    fn confirm(&self) {
        self.ui(&[("confirm_names", json!({"all": true}))]);
    }

    fn mode(&self, mode: &str) {
        std::fs::write(self.claude.with_file_name("fake-claude.json"), json!({"mode": mode}).to_string()).unwrap();
        let _ = std::fs::remove_file(self.claude.with_file_name("fake-claude.log"));
    }

    fn order(&self, task: Task) -> Order {
        Order { kind: Kind::Map, at: self.home.workspaces().join("first"), task: Some(task), model: None }
    }

    fn runner(&self) -> Runner {
        Runner::new(self.home.clone(), example("mcp_server"))
    }

    fn run(&self, runner: &Runner, task: Task) -> Report {
        runner.start(self.claude.clone(), self.order(task)).unwrap();
        finish(runner)
    }

    /// 假的 `claude` 記下的內容。
    fn log(&self) -> String {
        std::fs::read_to_string(self.claude.with_file_name("fake-claude.log")).unwrap_or_default()
    }

    fn started(&self) -> usize {
        self.log().matches("啟動 ").count()
    }

    /// 元件發出過幾批。
    fn issued(&self, name: &str) -> Vec<String> {
        let log = self.home.workspaces().join(name).join("batches.log");
        std::fs::read_to_string(log).unwrap_or_default().lines().map(|line| line.trim_matches('"').into()).collect()
    }

    /// 執行檔都沒有被鎖住，代表 `claude`、`mcp map` 和元件都真的結束了。
    fn all_gone(&self) {
        let begin = Instant::now();
        for path in [self.claude.clone(), self.home.path().join("components/anvill10n")] {
            let moved = path.with_extension("moved");
            while std::fs::rename(&path, &moved).is_err() {
                assert!(begin.elapsed() < Duration::from_secs(5), "{} 還在執行", path.display());
                std::thread::sleep(Duration::from_millis(50));
            }
            std::fs::rename(&moved, &path).unwrap();
        }
    }
}

fn finish(runner: &Runner) -> Report {
    let begin = Instant::now();
    loop {
        if let (None, Some(report)) = runner.state() {
            return report;
        }
        assert!(begin.elapsed() < Duration::from_secs(60), "沒有結束：{:?}", runner.state());
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// 畫面上的終端機（xterm.js）會自動回答游標在哪裡；沒有回答時，Windows 會一直等。
const WHERE: &str = "\u{1b}[6n";
const HERE: &str = "\u{1b}[1;1R";

fn until(what: &str, mut ready: impl FnMut() -> bool) {
    let begin = Instant::now();
    while !ready() {
        assert!(begin.elapsed() < Duration::from_secs(20), "等不到：{what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

#[test]
fn translates_the_names_then_the_rest() {
    let world = start(json!({}), Package::new("1.0.0", 1));
    let runner = world.runner();
    let names = world.run(&runner, Task::Names);
    assert_eq!((&names.outcome, names.workspace.as_str(), world.stage("first").as_str()), (&Outcome::Done, "first", "waiting_for_person"));
    assert!(names.accepted > 0);
    world.confirm();
    let text = world.run(&runner, Task::Text);
    assert_eq!((&text.outcome, world.stage("first").as_str()), (&Outcome::Done, "done"));
    assert!(text.serial > names.serial);
    world.all_gone();

    let log = world.log();
    assert_eq!(world.started(), 2, "{log}");
    for line in log.lines().filter(|line| line.starts_with("啟動 ")) {
        for needed in ["-p", "--output-format stream-json", "--strict-mcp-config", "--tools=", "--allowedTools mcp__anvilkit-map", "--setting-sources project", "--no-session-persistence"] {
            assert!(line.contains(needed), "{needed}：{line}");
        }
        assert!(!line.contains("dangerously") && !line.contains("bypass") && !line.contains("--model"), "{line}");
    }
    assert_eq!(log.matches("不讀 CLAUDE.md 1").count(), 2, "{log}");
    // 記錄檔只有事件，沒有地圖的文字、譯文和 Claude 說的話。
    let log = std::fs::read_to_string(world.home.logs().join("agent.log")).unwrap();
    assert!(log.contains("submit_translations：收下") && log.contains("結束："), "{log}");
    for never in ["Welcome", "譯文", "要繼續嗎", "someone@example.com"] {
        assert!(!log.contains(never), "{never}：{log}");
    }
}

/// 用完回合、翻一批就停下來問，都接下一段；換成全新的對話。
#[test]
fn goes_on_until_the_stage_is_finished() {
    for mode in ["turns", "pause"] {
        let world = start(json!({"mode": mode}), Package::new("1.0.0", 1));
        let runner = world.runner();
        assert_eq!(world.run(&runner, Task::Names).outcome, Outcome::Done, "{mode}");
        assert!(world.started() > 1, "{mode}：{}", world.log());
    }
}

/// 沒有任何合格的譯文時，再試也只是多用額度。
#[test]
fn stops_when_nothing_comes_back() {
    let world = start(json!({}), Package::new("1.0.0", 1));
    let runner = world.runner();
    for mode in ["take", "nothing"] {
        world.mode(mode);
        assert_eq!(world.run(&runner, Task::Names).outcome, Outcome::NoProgress, "{mode}");
        assert_eq!(world.started(), 1, "{mode}：{}", world.log());
    }
}

#[test]
fn every_failure_has_its_own_explanation_and_is_not_repeated() {
    let world = start(json!({}), Package::new("1.0.0", 1));
    let runner = world.runner().with_silence(Duration::from_secs(3));
    for (mode, reason, said) in [
        ("expired", Reason::Login, "登入 Claude"),
        ("limit", Reason::Limit, "resets 3:45pm"),
        ("model", Reason::Model, "換一個模型"),
        ("option", Reason::Unsupported, "更新 Claude Code"),
        ("offline", Reason::Offline, "連不上"),
        ("crash", Reason::Crashed, "panic: 測試用的當機"),
        ("stuck", Reason::Silent, "沒有任何回應"),
    ] {
        world.mode(mode);
        let report = world.run(&runner, Task::Names);
        let Outcome::Failed { reason: found, message } = &report.outcome else { panic!("{mode}：{report:?}") };
        assert_eq!(*found, reason, "{mode}");
        assert!(message.contains(said), "{mode}：{message}");
        assert_eq!(world.started(), 1, "{mode}");
        world.all_gone();
    }
    // 找不到程式時也要說明。
    runner.start(world.dir.path().join("沒有.exe"), world.order(Task::Names)).unwrap();
    assert!(matches!(finish(&runner).outcome, Outcome::Failed { reason: Reason::Crashed, .. }));
}

#[test]
fn shows_that_the_service_is_busy() {
    let world = start(json!({"mode": "retry"}), Package::new("1.0.0", 1));
    let runner = world.runner();
    runner.start(world.claude.clone(), world.order(Task::Names)).unwrap();
    until("等待重試", || runner.state().0.is_some_and(|now| now.retrying));
    assert_eq!(finish(&runner).outcome, Outcome::Done);
}

/// 使用者換了地圖，不會翻到另一張，也不會照另一張的進度判斷。
#[test]
fn another_chosen_map_is_never_touched() {
    let world = start(json!({"mode": "turns"}), Package::new("1.0.0", 1));
    let runner = world.runner();
    runner.start(world.claude.clone(), world.order(Task::Names)).unwrap();
    world.ui(&[("select_workspace", json!({"name": "second"}))]);
    let report = finish(&runner);
    assert_eq!((&report.outcome, report.workspace.as_str()), (&Outcome::Done, "first"));
    assert_eq!((world.stage("first").as_str(), world.stage("second").as_str()), ("waiting_for_person", "names"));
    assert_eq!(world.issued("second").len(), 0);
}

/// 翻名稱時，使用者剛好在取批之前全部確認：直接是「完成」，Claude 看不到一般文字。
#[test]
fn names_finished_by_the_user_end_the_run() {
    let world = start(json!({}), Package::new("1.0.0", 1).option("confirm_before_batch", json!(true)));
    let runner = world.runner();
    assert_eq!(world.run(&runner, Task::Names).outcome, Outcome::Done);
    assert_eq!(world.started(), 1);
    assert!(!world.log().contains("看到"), "{}", world.log());
    assert_eq!(world.issued("first"), ["text"], "要真的遇到兩次呼叫之間的改變");
}

/// 翻其他文字時，又有名稱要先處理。
#[test]
fn stops_when_the_names_need_attention_again() {
    let world = start(json!({"mode": "turns"}), Package::new("1.0.0", 1));
    let runner = world.runner();
    world.run(&runner, Task::Names);
    world.confirm();
    runner.start(world.claude.clone(), world.order(Task::Text)).unwrap();
    let answers = world.ui(&[("list_names", json!({}))]);
    world.ui(&[("set_status", json!({"ids": [answers[0]["items"][0]["id"]], "action": "release"}))]);
    assert_eq!(finish(&runner).outcome, Outcome::Back);
}

#[test]
fn stopping_ends_everything_and_keeps_what_was_done() {
    let world = start(json!({"mode": "stuck"}), Package::new("1.0.0", 1).option("ignore_close", json!(true)));
    let runner = world.runner();
    runner.stop().unwrap();
    runner.start(world.claude.clone(), world.order(Task::Names)).unwrap();
    until("交回一筆", || runner.state().0.is_some_and(|now| now.accepted > 0));
    // 一次只有一個：同一個視窗、另一個視窗、終端機對話都不行；登入可以。
    assert_eq!(runner.start(world.claude.clone(), world.order(Task::Names)).unwrap_err(), BUSY);
    assert_eq!(world.runner().start(world.claude.clone(), world.order(Task::Names)).unwrap_err(), BUSY);
    let terminal = Terminal::new(world.home.clone(), example("mcp_server"));
    let talk = Order { task: None, ..world.order(Task::Names) };
    assert_eq!(terminal.open(&world.claude, Some(talk), 80, 24, |_| {}).unwrap_err(), BUSY);
    terminal.open(&world.claude, None, 80, 24, |_| {}).unwrap();
    terminal.close().unwrap();

    let begin = Instant::now();
    runner.stop().unwrap();
    assert!(begin.elapsed() < Duration::from_secs(5), "花了 {:?}", begin.elapsed());
    let (now, last) = runner.state();
    assert_eq!((now, last.map(|last| (last.outcome, last.accepted))), (None, Some((Outcome::Stopped, 1))));
    world.all_gone();
    assert_eq!(world.log().matches("啟動 -p").count(), 1, "停止後不能又開一段：{}", world.log());
    assert_eq!(world.stage("first"), "names");
    // 停止之後馬上可以再開始。
    world.mode("work");
    assert_eq!(world.run(&runner, Task::Names).outcome, Outcome::Done);
}

#[test]
fn reads_the_login_without_the_email() {
    let world = start(json!({"auth": "metered"}), Package::new("1.0.0", 1));
    let set = |auth: &str| std::fs::write(world.claude.with_file_name("fake-claude.json"), json!({"auth": auth}).to_string()).unwrap();
    assert_eq!(claude::auth(&world.claude), Ok(Auth::LoggedIn(Billing::Metered)));
    set("subscription");
    assert_eq!(claude::auth(&world.claude), Ok(Auth::LoggedIn(Billing::Subscription)));
    set("none");
    assert_eq!(claude::auth(&world.claude), Ok(Auth::LoggedOut));
    assert!(claude::auth(Path::new("W:/沒有/claude.exe")).unwrap_err().contains("不能執行"));
}

#[test]
fn the_terminal_talks_both_ways() {
    let world = start(json!({}), Package::new("1.0.0", 1));
    let terminal = Terminal::new(world.home.clone(), example("mcp_server"));
    let (send, screen) = channel();
    let talk = Order { task: None, model: Some("haiku".into()), ..world.order(Task::Names) };
    terminal.open(&world.claude, Some(talk), 100, 30, move |part| send.send(part).unwrap()).unwrap();
    assert_eq!(terminal.state(), Some(Opened { login: false, kind: Some(Kind::Map) }));
    let mut seen = String::new();
    let mut wait = |wanted: &str| {
        let begin = Instant::now();
        while !seen.contains(wanted) {
            assert!(begin.elapsed() < Duration::from_secs(10), "等不到「{wanted}」：{seen}");
            match screen.recv_timeout(Duration::from_secs(10)) {
                Ok(Screen::Text { text }) => {
                    if text.contains(WHERE) {
                        terminal.write(HERE).unwrap();
                    }
                    seen += &text;
                }
                other => panic!("等不到「{wanted}」：{other:?} {seen}"),
            }
        }
    };
    wait("海風小鎮");
    // 太小的視窗改成最小的大小，不會失敗。
    terminal.resize(1, 1).unwrap();
    terminal.resize(120, 40).unwrap();
    terminal.write("中文往返 🗺\r").unwrap();
    wait("收到：中文往返");
    terminal.write("exit\r").unwrap();
    wait("再見");
    loop {
        match screen.recv_timeout(Duration::from_secs(10)).unwrap() {
            Screen::Ended => break,
            Screen::Text { .. } => {}
        }
    }
    assert_eq!(terminal.state(), None);
    assert!(terminal.write("還在嗎").is_err());
    let log = world.log();
    assert!(log.contains("輸入 中文往返 🗺") && log.contains("不讀 CLAUDE.md 1"), "{log}");
    let started = log.lines().find(|line| line.starts_with("啟動 ")).unwrap();
    assert!(started.contains("--tools=") && started.contains("--strict-mcp-config") && started.contains("--model haiku"), "{started}");
    assert!(!started.split(' ').any(|word| word == "-p"), "{started}");
    // 對話不限制在一個階段，但一樣固定在這張地圖。
    let config = std::fs::read_to_string(world.home.path().join("agent/mcp.json")).unwrap();
    assert!(config.contains("--at") && !config.contains("--task"), "{config}");
    world.all_gone();
}

#[test]
fn logging_in_happens_in_the_terminal() {
    let world = start(json!({"auth": "none"}), Package::new("1.0.0", 1));
    let terminal = Terminal::new(world.home.clone(), example("mcp_server"));
    let (send, screen) = channel();
    terminal.open(&world.claude, None, 80, 24, move |part| drop(send.send(part))).unwrap();
    assert_eq!(terminal.state(), Some(Opened { login: true, kind: None }));
    let mut seen = String::new();
    while !seen.contains("按 Enter") {
        let Screen::Text { text } = screen.recv_timeout(Duration::from_secs(10)).unwrap() else { panic!("{seen}") };
        if text.contains(WHERE) {
            terminal.write(HERE).unwrap();
        }
        seen += &text;
    }
    terminal.write("\r").unwrap();
    while screen.recv_timeout(Duration::from_secs(10)).unwrap() != Screen::Ended {}
    assert_eq!(claude::auth(&world.claude), Ok(Auth::LoggedIn(Billing::Subscription)));
    // 中途關閉也會結束程序。
    let (send, screen) = channel();
    terminal.open(&world.claude, None, 80, 24, move |part| drop(send.send(part))).unwrap();
    terminal.close().unwrap();
    until("已結束", || screen.try_iter().any(|part| part == Screen::Ended));
    world.all_gone();
}
