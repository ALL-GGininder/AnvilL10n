//! 保管程序的驗收（更新計畫 v6.1 的 P6-T1）。用假伺服器，不需要 Java 和網路。

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use anvilkit_component::{HOME_ENV, Home};
use anvilkit_server::backup::{self, BACKUPS_ENV};
use anvilkit_server::console::Core;
use anvilkit_server::folder::Awake;
use anvilkit_server::folder::{Config, Folder, Servers, read_json};
use anvilkit_server::journal;
use anvilkit_server::java::JAVA_ENV;
use anvilkit_server::keeper::{self, Happened, OFTEN_ENV, PATIENCE_ENV, RESTART_ENV, Running, Took, What};
use anvilkit_server::link::{Link, Presence, end_lost, presence};
use anvilkit_server::message::{Ask, State, Status, Tell, encode};
use anvilkit_server::pipe::{self, Stream};
use anvilkit_server::players::{self, Act, Done, Kind};
use anvilkit_server::power::POWER_ENV;
use anvilkit_server::process::Identity;
use anvilkit_server::settings;
use anvilkit_server::tray;
use anvilkit_server::trouble::Trouble;

/// 只有失敗時才會等這麼久。同時跑很多測試時，壓縮一份就可能要十幾秒。
const SOON: Duration = Duration::from_secs(30);
/// 自編的句子：和官方的不同，程式只能靠鍵認出來。
const LANG: &str = r#"{"commands.stop.stopping":"要關門了","multiplayer.player.joined":"歡迎 %s 光臨",
    "multiplayer.player.joined.renamed":"歡迎 %s（以前叫 %s）光臨","multiplayer.player.left":"%s 回家了",
    "commands.save.disabled":"先不要存","commands.save.enabled":"可以存了","commands.save.success":"存好了",
    "commands.save.failed":"存不了","commands.save.alreadyOn":"本來就可以存","commands.save.alreadyOff":"本來就不存",
    "commands.save.saving":"存一下，請等等",
    "commands.whitelist.add.success":"讓 %s 進來","commands.whitelist.add.failed":"早就可以進來",
    "commands.whitelist.remove.success":"不讓 %s 進來","commands.whitelist.remove.failed":"本來就進不來",
    "commands.whitelist.enabled":"開始檢查","commands.whitelist.disabled":"不檢查了",
    "commands.whitelist.alreadyOn":"本來就在檢查","commands.whitelist.alreadyOff":"本來就不檢查",
    "commands.setidletimeout.success":"%s 分鐘沒動就請出去","commands.op.success":"%s 當管理員","commands.op.failed":"早就是管理員",
    "commands.deop.success":"%s 不當管理員","commands.deop.failed":"本來就不是","commands.ban.success":"趕走 %s",
    "commands.ban.failed":"早就趕走了","commands.pardon.success":"原諒 %s","commands.pardon.failed":"沒有趕走過",
    "commands.banip.success":"擋下 %s","commands.pardonip.success":"放行 %s","argument.player.unknown":"沒這個人",
    "commands.list.players":"有 %s 人，最多 %s 人：%s",
    "commands.data.entity.query":"%s 的資料：%s","commands.data.get.unknown":"沒有 %s",
    "argument.entity.notfound.entity":"找不到","death.attack.fall":"%1$s 摔扁了",
    "death.attack.mob":"%1$s 被 %2$s 打倒","death.attack.mob.item":"%1$s 被 %2$s 打倒，用的是 %3$s",
    "commands.datapack.list.enabled.success":"用了 %s 個：%s","commands.datapack.modify.enable":"開 %s",
    "commands.datapack.modify.disable":"關 %s","commands.datapack.enable.failed":"%s 早就開了",
    "commands.datapack.disable.failed":"%s 沒有開","commands.datapack.unknown":"不認得 %s",
    "commands.give.success.single":"給 %s 個 %s 給 %s","commands.summon.success":"叫來 %s",
    "commands.setblock.success":"放在 %s %s %s","command.context.here":"<--[這裡]",
    "commands.difficulty.success":"難度換成 %s","commands.difficulty.failure":"本來就是 %s",
    "chat.type.admin":"[%s: %s]"}"#;

/// 主控台的格式和種類有關的，用原版和 Paper 各跑一次（P6-U12 第 3 條）。
macro_rules! both_consoles {
    ($($name:ident)*) => {
        mod vanilla { $(#[test] fn $name() { super::$name("") })* }
        mod paper { $(#[test] fn $name() { super::$name("paper ") })* }
    };
}

both_consoles! {
    players_are_managed_while_running
    waiting_changes_are_sent_after_the_start
    a_crash_does_not_lose_waiting_changes
    timed_bans_end_by_themselves
    a_stop_without_the_sentence_is_still_a_stop
    the_player_list_is_checked_after_the_start
    players_are_noticed_when_the_sentences_are_changed
    deaths_are_recorded_with_their_places
}

struct Server {
    folder: Folder,
    keeper: Option<Child>,
    dir: tempfile::TempDir,
}

impl Server {
    fn new(mode: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        // 測試同時執行，管道的名稱不能相同。
        let unique = dir.path().file_name().unwrap().to_string_lossy().to_lowercase().replace('.', "");
        let folder = Servers::new(&Home::at(dir.path())).folder(&format!("t{unique}")).unwrap();
        let mut config = Config::new("測試", "1.21.11");
        if mode.split(' ').any(|word| word == "paper") {
            config.core = Core::Paper;
        }
        folder.save(&config).unwrap();
        let files = folder.files(&config);
        fs::create_dir_all(&files).unwrap();
        fs::write(files.join("eula.txt"), "#自編的測試檔\neula=true\n").unwrap();
        fs::write(files.join("fake.txt"), mode).unwrap();
        fs::write(folder.lang_file(), LANG).unwrap();
        fs::write(files.join("server.jar"), common::jar("1.21.11", LANG)).unwrap();
        // Paper 的 jar 裡沒有版本和語言檔，要從另外放的原版讀。
        fs::create_dir_all(files.join("cache")).unwrap();
        fs::write(files.join("cache/mojang_1.21.11.jar"), common::jar("1.21.11", LANG)).unwrap();
        if config.core == Core::Paper {
            fs::write(files.join("server.jar"), common::zip(&[("a", b"")])).unwrap();
        }
        Self { folder, keeper: None, dir }
    }

    fn files(&self) -> PathBuf {
        self.folder.path().join("files")
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_test-keeper"));
        command
            .arg(&self.folder.id)
            .env(HOME_ENV, self.dir.path())
            .env(JAVA_ENV, env!("CARGO_BIN_EXE_fake-server"))
            .env(PATIENCE_ENV, "500")
            // 重開各等 0.2、0.4、0.6 秒；穩定 3 秒後重新計算。
            .env(RESTART_ENV, "200,400,600,3000")
            .env(OFTEN_ENV, "300")
            .env(POWER_ENV, self.dir.path().join("power.txt"))
            .env(BACKUPS_ENV, self.dir.path().join("備份"))
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        command
    }

    fn start(&mut self) {
        self.keeper = Some(self.command().spawn().unwrap());
    }

    fn open(&self) -> Window {
        self.open_after(0, 0)
    }

    fn open_after(&self, run: u64, after: u64) -> Window {
        let (link, told) = Link::open(&self.folder, run, after, SOON).unwrap();
        Window { link, told, run: 0, lines: vec![], status: vec![], asked: 0 }
    }

    fn java(&self) -> Identity {
        read_json::<Running>(&self.folder.run_file()).unwrap().unwrap().java
    }

    fn events(&self) -> Vec<What> {
        journal::read::<Happened>(&self.folder.events()).into_iter().map(|event| event.what).collect()
    }

    /// 等保管程序自己結束，傳回花了多久。
    fn wait(&mut self) -> Duration {
        let begin = Instant::now();
        let keeper = self.keeper.as_mut().unwrap();
        while keeper.try_wait().unwrap().is_none() {
            assert!(begin.elapsed() < SOON, "保管程序沒有結束");
            std::thread::sleep(Duration::from_millis(10));
        }
        begin.elapsed()
    }
}

impl Drop for Server {
    /// 只結束這個測試開的程序。
    fn drop(&mut self) {
        // 剛啟動時 `run.json` 可能還沒寫好，所以等到真的停下來為止。
        for _ in 0..50 {
            if let Ok(Some(running)) = read_json::<Running>(&self.folder.run_file()) {
                let _ = running.java.end();
            }
            if presence(&self.folder).is_ok_and(|now| now == Presence::Stopped) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if let Some(keeper) = &mut self.keeper {
            let _ = keeper.kill();
            let _ = keeper.wait();
        }
    }
}

struct Window {
    link: Link,
    told: Receiver<Tell>,
    run: u64,
    lines: Vec<(u64, String)>,
    status: Vec<Status>,
    asked: u64,
}

impl Window {
    /// 收到符合的為止。
    fn until(&mut self, mut done: impl FnMut(&Self, &Tell) -> bool) -> Tell {
        let deadline = Instant::now() + SOON;
        loop {
            let message = self.told.recv_timeout(deadline.saturating_duration_since(Instant::now())).unwrap_or_else(|e| {
                panic!("{e}；最後的狀態 {:?}，最後一行 {:?}", self.status.last(), self.lines.last())
            });
            match &message {
                Tell::Hello { run, .. } => self.run = *run,
                Tell::State(status) => self.status.push(status.clone()),
                Tell::Lines { lines } => self.lines.extend(lines.iter().map(|line| (line.number, line.text.clone()))),
                Tell::Answer { .. } | Tell::Packs { .. } => {}
            }
            if done(self, &message) {
                return message;
            }
        }
    }

    fn state(&mut self, state: State) {
        if self.status.last().is_none_or(|status| status.state != state) {
            self.until(|_, message| matches!(message, Tell::State(status) if status.state == state));
        }
    }

    fn players(&mut self, players: &[&str]) {
        if self.status.last().is_none_or(|status| status.players != players) {
            self.until(|_, message| matches!(message, Tell::State(status) if status.players == players));
        }
    }

    /// 等目前的備份結束。除錯版壓縮很慢，見 [`Server::event`]。
    fn idle(&mut self) {
        if self.status.last().is_none_or(|status| status.saving.is_some()) {
            self.wait_for(300, |window, _| window.status.last().is_some_and(|status| status.saving.is_none()));
        }
    }

    /// 保管程序結束之後，把已經送來的收完。
    fn drain(&mut self) {
        while let Ok(message) = self.told.recv_timeout(Duration::from_millis(300)) {
            if let Tell::Lines { lines } = message {
                self.lines.extend(lines.into_iter().map(|line| (line.number, line.text)));
            }
        }
    }

    fn line(&mut self, text: &str) {
        // 看過的不再看，否則行數很多時，慢的是測試自己。
        let mut seen = 0;
        let mut found = |window: &Self| {
            let new = std::mem::replace(&mut seen, window.lines.len());
            window.lines[new..].iter().any(|(_, line)| line.contains(text))
        };
        if !found(self) {
            self.until(|window, _| found(window));
        }
    }

    fn ask(&mut self, make: impl FnOnce(u64) -> Ask) -> Result<(), String> {
        self.asked += 1;
        let asked = self.asked;
        self.link.send(&make(asked)).unwrap();
        match self.until(|_, message| matches!(message, Tell::Answer { id, .. } if *id == asked)) {
            Tell::Answer { error: Some(reason), .. } => Err(reason),
            _ => Ok(()),
        }
    }

    fn command(&mut self, text: &str) -> Result<(), String> {
        self.ask(|id| Ask::Command { id, text: text.into() })
    }
}

/// 假的啟動器附的 Java，傳回 `.minecraft` 所在的資料夾和 Java 的資料夾。
fn launcher(server: &Server) -> (PathBuf, PathBuf) {
    let launcher = server.dir.path().join("啟動器");
    let runtime = launcher.join(".minecraft/runtime/java-runtime-delta/windows-x64");
    let java = runtime.join("java-runtime-delta");
    fs::create_dir_all(java.join("bin")).unwrap();
    fs::copy(env!("CARGO_BIN_EXE_fake-server"), java.join("bin/java.exe")).unwrap();
    fs::write(java.join("release"), "JAVA_VERSION=\"21.0.7\"\r\n").unwrap();
    fs::write(runtime.join("java-runtime-delta.sha1"), "bin/java.exe /#//  1\nrelease /#//  1\n").unwrap();
    (launcher, runtime)
}

/// 準備 Java 可能很久（磁碟很慢、別的視窗正在準備）。這段時間不能算在「背景程序沒有回應」裡，
/// 否則視窗說啟動失敗，伺服器卻自己開起來了。
#[test]
fn preparing_java_does_not_count_as_no_answer() {
    let server = Server::new("");
    let (launcher, _) = launcher(&server);
    let java = server.dir.path().join("java");
    fs::create_dir_all(&java).unwrap();
    let busy = anvilkit_server::folder::hold(&java.join("java-runtime-delta.lock")).unwrap().unwrap();
    let waiting = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(4));
        drop(busy);
    });
    let mut command = server.command();
    command.env_remove(JAVA_ENV).env("APPDATA", &launcher).env("LOCALAPPDATA", server.dir.path().join("沒有"));
    command.env("ANVILKIT_TEST_START_MS", "2000");
    assert_eq!(server.press(command), "");
    waiting.join().unwrap();
    server.open().state(State::Running);
}

/// 啟動器要更新 Java 時會先刪掉舊的；伺服器占用它的檔案，遊戲就開不起來。
#[test]
fn a_running_server_does_not_hold_the_launchers_java() {
    let mut server = Server::new("");
    let (launcher, runtime) = launcher(&server);
    // 第二次啟動時，啟動器的已經不見了。
    for again in [false, true] {
        let mut command = server.command();
        command.env_remove(JAVA_ENV).env("APPDATA", &launcher).env("LOCALAPPDATA", server.dir.path().join("沒有"));
        server.keeper = Some(command.spawn().unwrap());
        let mut window = server.open();
        window.state(State::Running);
        if !again {
            fs::remove_dir_all(&runtime).expect("啟動器刪不掉自己的 Java");
        }
        window.ask(|id| Ask::Stop { id }).unwrap();
        server.wait();
    }
}

fn ran(files: &Path) -> bool {
    files.join("ran.txt").exists()
}

/// 第 1 條。
#[test]
fn starts_runs_and_stops_in_order() {
    let mut server = Server::new("slow");
    assert_eq!(presence(&server.folder).unwrap(), Presence::Stopped);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    assert_eq!(presence(&server.folder).unwrap(), Presence::Kept);
    window.command("hello 中文 😀").unwrap();
    window.line("收到：hello 中文 😀");
    window.ask(|id| Ask::Stop { id }).unwrap();
    let mut states: Vec<State> = window.status.iter().map(|status| status.state).collect();
    states.dedup();
    assert_eq!(states, [State::Starting, State::Running, State::Stopping]);
    assert!(server.wait() < Duration::from_secs(5));
    assert_eq!(presence(&server.folder).unwrap(), Presence::Stopped);
    assert_eq!(server.events(), [What::Started, What::Ready, What::Stopped]);
    assert!(!server.folder.run_file().exists());
}

/// 第 2 條：視窗不見之後伺服器還在，重新連上時主控台沒有少行，也沒有重複。
#[test]
fn a_new_window_continues_where_the_last_one_stopped() {
    let mut server = Server::new("");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    let run = window.run;
    let mut all = std::mem::take(&mut window.lines);
    for round in 0..50 {
        let text = format!("round {round}");
        window.link.send(&Ask::Command { id: 900, text: text.clone() }).unwrap();
        if round % 2 == 0 {
            window.line(&format!("收到：{text}"));
            all.append(&mut window.lines);
        }
        // 單數的那幾次不等輸出就離開，由下一個視窗接著收。
        window.link.close();
        window = server.open_after(run, all.last().unwrap().0);
        if round % 2 == 1 {
            window.line(&format!("收到：{text}"));
            all.append(&mut window.lines);
        }
    }
    assert!(all.windows(2).all(|pair| pair[1].0 == pair[0].0 + 1), "{all:?}");
    for round in 0..50 {
        let text = format!("收到：round {round}");
        assert_eq!(all.iter().filter(|(_, line)| line.ends_with(&text)).count(), 1, "{text}");
    }
    assert!(server.java().alive());
    // 編號屬於別次執行時，從頭開始送。第 7.3 節：接回來不到 1 秒。
    let begin = Instant::now();
    let mut window = server.open_after(run + 1, 1_000);
    window.line("Starting");
    assert!(begin.elapsed() < Duration::from_secs(1), "{:?}", begin.elapsed());
    assert_eq!(window.lines[0].0, 1);
}

/// 第 3 條。完整的 100 次用環境變數開。
#[test]
fn starting_twice_gives_one_server() {
    let rounds = std::env::var("ANVILKIT_ROUNDS").ok().and_then(|text| text.parse().ok()).unwrap_or(5);
    for _ in 0..rounds {
        let mut server = Server::new("");
        let both = [server.command().spawn().unwrap(), server.command().spawn().unwrap()];
        let mut window = server.open();
        window.state(State::Running);
        let deadline = Instant::now() + SOON;
        let [mut first, mut second] = both;
        let loser = loop {
            match (first.try_wait().unwrap(), second.try_wait().unwrap()) {
                (Some(_), Some(_)) => panic!("兩個都結束了"),
                (Some(status), None) => break (status, first, second),
                (None, Some(status)) => break (status, second, first),
                _ => assert!(Instant::now() < deadline, "兩個都在執行"),
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let (status, loser, winner) = loser;
        server.keeper = Some(winner);
        assert!(!status.success());
        let reason = String::from_utf8(loser.wait_with_output().unwrap().stderr).unwrap();
        assert!(reason.contains("已經在執行"), "{reason}");
        assert_eq!(server.events().iter().filter(|what| **what == What::Started).count(), 1);
        window.ask(|id| Ask::Stop { id }).unwrap();
        server.wait();
    }
}

/// 第 4 條。
#[test]
fn two_windows_see_the_same_server() {
    let mut server = Server::new("");
    server.start();
    let (mut one, mut two) = (server.open(), server.open());
    one.state(State::Running);
    two.state(State::Running);
    let send = |link: &Link, who: &str| {
        for number in 0..200 {
            link.send(&Ask::Command { id: number, text: format!("{who} {number} 完") }).unwrap();
        }
    };
    std::thread::scope(|scope| {
        scope.spawn(|| send(&one.link, "甲"));
        scope.spawn(|| send(&two.link, "乙"));
    });
    for window in [&mut one, &mut two] {
        window.line("收到：甲 199 完");
        window.line("收到：乙 199 完");
    }
    let texts = |window: &Window| window.lines.iter().map(|(_, line)| line.clone()).collect::<Vec<_>>();
    let (left, right) = (texts(&one), texts(&two));
    let shorter = left.len().min(right.len());
    assert_eq!(left[..shorter], right[..shorter]);
    for who in ["甲", "乙"] {
        let mine: Vec<&String> = left.iter().filter(|line| line.contains(&format!("收到：{who}"))).collect();
        assert_eq!(mine.len(), 200);
        for (number, line) in mine.iter().enumerate() {
            assert!(line.ends_with(&format!("收到：{who} {number} 完")), "{line}");
        }
    }
    one.ask(|id| Ask::Stop { id }).unwrap();
    two.state(State::Stopping);
    server.wait();
}

/// 第 5 條：保管程序不見了，Java 還在。
#[test]
fn a_lost_server_is_recognised() {
    let mut server = Server::new("");
    server.start();
    server.open().state(State::Running);
    let java = server.java();
    let keeper = server.keeper.as_mut().unwrap();
    keeper.kill().unwrap();
    keeper.wait().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert!(java.alive(), "Java 不會跟著結束");
    assert_eq!(presence(&server.folder).unwrap(), Presence::Lost(java));

    // 編號換成別的程式時，不能當成是它，也不能結束它。
    let other = Identity { started: java.started + 1, ..java };
    anvilkit_server::folder::write_json(&server.folder.run_file(), &Running { java: other, lost: false }).unwrap();
    assert_eq!(presence(&server.folder).unwrap(), Presence::Stopped);
    assert!(java.alive());
    assert!(java.end().unwrap());
    // 保管程序和 Java 都不見了，例如停電：要說沒有正常停止，而且只說一次。
    assert_eq!(presence(&server.folder).unwrap(), Presence::Stopped);
    assert_eq!(server.events(), [What::Started, What::Ready, What::CutShort]);
    // 讀不懂時也不能亂結束。
    fs::write(server.folder.run_file(), "壞掉").unwrap();
    assert_eq!(presence(&server.folder).unwrap(), Presence::Stopped);
    assert_eq!(server.events().len(), 3);
}

impl Server {
    /// 保管程序不見了，Java 還在。
    fn lose(&mut self) -> Identity {
        self.start();
        self.open().state(State::Running);
        let java = self.java();
        let keeper = self.keeper.as_mut().unwrap();
        keeper.kill().unwrap();
        keeper.wait().unwrap();
        java
    }

    fn wait_end(&self, java: Identity) {
        let deadline = Instant::now() + SOON;
        while java.alive() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn last(&self) -> Happened {
        journal::read::<Happened>(&self.folder.events()).pop().unwrap()
    }
}

/// 失去控制時又直接啟動：不能再開一個 Java、弄丟原本那個的紀錄，也不能備份正在寫的世界。
#[test]
fn a_lost_server_is_not_started_twice() {
    let mut server = Server::new("");
    server.world(1);
    let java = server.lose();
    server.overdue();
    let reason = server.press_start();
    assert!(reason.contains("還在執行"), "{reason}");
    assert_eq!(presence(&server.folder).unwrap(), Presence::Lost(java));
    assert_eq!((server.count(What::Started), server.zips().len()), (1, 0));
    assert!(backup::book(&server.folder).dirty);
}

/// 正在關閉時從另一個視窗按「啟動」：不能說啟動了，它幾秒後就會停下來。
#[test]
fn starting_while_stopping_does_not_claim_success() {
    let mut server = Server::new("stopms:8000");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.ask(|id| Ask::Stop { id }).unwrap();
    let reason = server.press_start();
    assert!(reason.contains("正在關閉"), "{reason:?}");
    server.wait();
    assert_eq!(server.count(What::Started), 1);
}

/// 清理上次的半成品時，備份的磁碟很久沒有回應：背景程序還在，不能說啟動失敗，之後卻自己開起來。
#[test]
fn a_slow_backup_drive_is_not_a_failed_start() {
    let server = Server::new("");
    let place = server.dir.path().join("備份").join(&server.folder.id);
    fs::create_dir_all(&place).unwrap();
    let half = place.join("world-20261227-0400.zip.part");
    fs::write(&half, "一半").unwrap();
    let stuck = Stuck::on(&half);
    let mut command = server.command();
    command.env("ANVILKIT_TEST_START_MS", "1500");
    assert_eq!(server.press(command), "");
    drop(stuck);
    server.event(What::Ready);
}

/// 失去控制之後怎麼結束的要說對：照說明在遊戲裡停止、由使用者強制結束，或真的突然不見。
#[test]
fn the_end_of_a_lost_server_is_told_right() {
    let mut server = Server::new("log");
    let java = server.lose();
    assert_eq!(presence(&server.folder).unwrap(), Presence::Lost(java));
    fs::write(server.files().join("exit.txt"), "").unwrap();
    server.wait_end(java);
    assert_eq!(presence(&server.folder).unwrap(), Presence::Stopped);
    assert_eq!(server.last().what, What::Stopped, "{:?}", server.last());

    let mut server = Server::new("log");
    let java = server.lose();
    end_lost(&server.folder).unwrap();
    assert!(!java.alive() && end_lost(&server.folder).is_err());
    assert_eq!(presence(&server.folder).unwrap(), Presence::Stopped);
    assert_eq!((server.last().what, server.count(What::CutShort)), (What::Killed, 0));

    let mut server = Server::new("log");
    let java = server.lose();
    assert_eq!(presence(&server.folder).unwrap(), Presence::Lost(java));
    // 玩家打的字不算。
    let mut log = fs::File::options().append(true).open(server.files().join("logs/latest.log")).unwrap();
    std::io::Write::write_all(&mut log, b"[12:00:00] [Server thread/INFO]: <Alex> x]: Stopping server\n").unwrap();
    java.end().unwrap();
    server.wait_end(java);
    assert_eq!(presence(&server.folder).unwrap(), Presence::Stopped);
    assert_eq!(server.last().what, What::LostEnded);
}

/// 防毒或備份軟體剛好開著 `run.json`：正常停止的不能又說沒有正常停止，還在執行的不能忘掉。
#[test]
fn a_busy_run_file_is_not_a_power_cut() {
    use std::os::windows::fs::OpenOptionsExt;
    let open = |server: &Server, share| fs::File::options().read(true).share_mode(share).open(server.folder.run_file()).unwrap();
    let mut server = Server::new("");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    let busy = open(&server, 1);
    window.ask(|id| Ask::Stop { id }).unwrap();
    server.wait();
    drop(busy);
    assert_eq!(presence(&server.folder).unwrap(), Presence::Stopped);
    assert_eq!(server.events(), [What::Started, What::Ready, What::Stopped]);

    let java = server.lose();
    let busy = open(&server, 0);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(200));
            drop(busy);
        });
        assert_eq!(presence(&server.folder).unwrap(), Presence::Lost(java));
    });
    let _busy = open(&server, 0);
    assert!(presence(&server.folder).is_err(), "讀不到時不能說停止了");
    assert!(server.folder.run_file().exists());
}

/// 指定的 `java.exe` 只是轉接時，強制結束也要結束真的那一個，否則它還占著世界。
#[test]
fn ending_reaches_the_real_java_behind_a_launcher() {
    let mut server = Server::new("stub deaf");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    let inner: Identity = read_json(&server.files().join("inner.json")).unwrap().unwrap();
    assert!(inner.alive() && inner != server.java());
    window.ask(|id| Ask::Stop { id }).unwrap();
    window.until(|_, message| matches!(message, Tell::State(status) if status.stuck));
    window.ask(|id| Ask::Kill { id, sure: true }).unwrap();
    server.wait();
    let left = inner.alive();
    let _ = inner.end();
    assert!(!left, "真的 Java 還在執行");
}

/// 保管程序不見之後，照畫面說的請玩家輸入 `/stop`：不能說成沒有正常停止。
#[test]
fn a_lost_server_that_stops_by_itself_is_not_cut_short() {
    let (mut server, java) = lost();
    assert_eq!(presence(&server.folder).unwrap(), Presence::Lost(java));
    fs::write(server.files().join("quit.txt"), "").unwrap();
    let begin = Instant::now();
    while java.alive() {
        assert!(begin.elapsed() < SOON);
        std::thread::sleep(Duration::from_millis(20));
    }
    for _ in 0..2 {
        assert_eq!(presence(&server.folder).unwrap(), Presence::Stopped);
        assert_eq!(server.events(), [What::Started, What::Ready, What::LostEnded]);
    }
    // 下一次照常。
    fs::remove_file(server.files().join("quit.txt")).unwrap();
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    assert!(end_lost(&server.folder).is_err(), "有保管程序的不能這樣結束");
    window.command("stop").unwrap();
    server.wait();
    assert_eq!(server.events().last(), Some(&What::Stopped));
    assert!(end_lost(&server.folder).is_err());
}

/// 使用者自己強制結束的，不能說成關機或停電。
#[test]
fn ending_a_lost_server_is_recorded_as_killed() {
    let (server, java) = lost();
    end_lost(&server.folder).unwrap();
    let begin = Instant::now();
    while java.alive() {
        assert!(begin.elapsed() < SOON);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(presence(&server.folder).unwrap(), Presence::Stopped);
    assert_eq!(server.events(), [What::Started, What::Ready, What::Killed]);
}

/// 已經記下怎麼結束的，`run.json` 剛好沒有刪掉時不能再多記一筆，蓋掉真正的原因。
#[test]
fn a_recorded_end_is_not_told_twice() {
    let mut server = Server::new("fail:它壞掉了");
    server.start();
    server.wait();
    let gone = Identity { id: 0, started: 1 };
    anvilkit_server::folder::write_json(&server.folder.run_file(), &Running { java: gone, lost: false }).unwrap();
    assert_eq!(presence(&server.folder).unwrap(), Presence::Stopped);
    assert!(!server.folder.run_file().exists());
    assert_eq!(server.events(), [What::Started, What::Failed]);
}

/// 第 6 條。測試時把 60 秒縮短成 0.5 秒。
#[test]
fn a_stuck_server_is_ended_only_after_confirmation() {
    let mut server = Server::new("deaf");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    assert!(window.ask(|id| Ask::Kill { id, sure: true }).is_err(), "還沒有要求停止");
    window.ask(|id| Ask::Stop { id }).unwrap();
    assert!(window.ask(|id| Ask::Kill { id, sure: true }).is_err(), "還沒有等夠久");
    window.until(|_, message| matches!(message, Tell::State(status) if status.stuck));
    assert!(window.ask(|id| Ask::Kill { id, sure: false }).is_err(), "沒有確認");
    assert!(server.java().alive());
    window.ask(|id| Ask::Kill { id, sure: true }).unwrap();
    server.wait();
    assert_eq!(server.events().last(), Some(&What::Killed));
}

/// 外掛關掉了 Java 的輸入，`stop` 送不進去：一樣算關閉中，等太久時能強制結束。
#[test]
fn a_server_that_closed_its_input_can_still_be_ended() {
    let mut server = Server::new("closein");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    let deadline = Instant::now() + SOON;
    while !server.files().join("closed.txt").exists() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    }
    // 第一個送失敗之後，保管程序就知道送不進去了。
    std::thread::sleep(Duration::from_millis(200));
    let _ = window.command("hello");
    std::thread::sleep(Duration::from_millis(500));
    window.ask(|id| Ask::Stop { id }).unwrap();
    window.state(State::Stopping);
    window.ask(|id| Ask::Stop { id }).unwrap();
    window.until(|_, message| matches!(message, Tell::State(status) if status.stuck));
    window.ask(|id| Ask::Kill { id, sure: true }).unwrap();
    server.wait();
    assert_eq!(server.events().last(), Some(&What::Killed));
}

/// 第 7 條。
#[test]
fn another_protocol_can_only_look_and_stop() {
    let mut server = Server::new("");
    server.start();
    server.open().state(State::Running);
    let window = server.open();
    window.link.close();
    let stream = Stream::connect(&pipe::name(&server.folder.id), SOON).unwrap();
    use std::io::Write;
    (&stream).write_all(b"{\"do\":\"hello\",\"protocol\":99,\"app\":\"9.0.0\",\"mood\":\"new\"}\n").unwrap();
    let mut input = std::io::BufReader::new(&stream);
    let mut next = || serde_json::from_str::<Tell>(&pipe::read_line(&mut input).unwrap().unwrap()).unwrap();
    assert!(matches!(next(), Tell::Hello { protocol: 1, .. }));
    assert!(matches!(next(), Tell::State(status) if status.state == State::Running));
    let send = |ask: &Ask| (&stream).write_all(encode(ask).as_bytes()).unwrap();
    send(&Ask::Command { id: 1, text: "hello".into() });
    assert!(matches!(next(), Tell::Answer { id: 1, error: Some(reason) } if reason.contains("另一個版本")));
    send(&Ask::State { id: 2 });
    assert!(matches!(next(), Tell::State(_)));
    assert!(matches!(next(), Tell::Answer { id: 2, error: None }));
    send(&Ask::Stop { id: 3 });
    server.wait();
    assert_eq!(server.events().last(), Some(&What::Stopped));
    window.told.try_iter().for_each(drop);
}

/// 第 8 條的一部分：大量輸出不會卡住伺服器，也不會少掉最後的內容。
#[test]
fn a_flood_does_not_block_the_server() {
    let mut server = Server::new("");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    // 這個視窗從來不收。
    let silent = Stream::connect(&pipe::name(&server.folder.id), SOON).unwrap();
    use std::io::Write;
    (&silent).write_all(b"{\"do\":\"hello\",\"protocol\":1,\"app\":\"\"}\n").unwrap();
    let begin = Instant::now();
    window.link.send(&Ask::Command { id: 900, text: "fake flood 100000".into() }).unwrap();
    window.link.send(&Ask::Command { id: 901, text: "after".into() }).unwrap();
    window.line("收到：after");
    assert!(begin.elapsed() < SOON);
    assert_eq!(window.status.last().unwrap().state, State::Running);
}

/// 第 9 條。
#[test]
fn broken_messages_do_not_hurt_the_keeper() {
    let mut server = Server::new("");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    for bad in ["a\nstop", "a\rstop", "\n", "", "   ", "a\0b", "a\u{1b}[31m", "a\u{85}b"] {
        assert!(window.command(bad).is_err(), "{bad:?}");
    }
    let long = [vec![b'x'; pipe::LONGEST + 10], vec![b'\n']].concat();
    let mut noise = vec![0u8; 5_000];
    let mut seed = 7u32;
    for byte in &mut noise {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        *byte = (seed >> 16) as u8;
    }
    let hello = encode(&Ask::Hello { protocol: 1, app: String::new(), run: 0, after: 0 }).into_bytes();
    let twice = [hello.clone(), hello.clone()].concat();
    for bad in [&b"not json\n"[..], b"{}\n", b"[]\n", b"\n", b"{\"do\":\"stop\",\"id\":1}\n", &twice, &long, &noise] {
        use std::io::Write;
        let stream = Stream::connect(&pipe::name(&server.folder.id), SOON).unwrap();
        // 對方可能已經先關掉了。
        let _ = (&stream).write_all(bad);
        let _ = (&stream).write_all(b"\n");
        let mut input = std::io::BufReader::new(&stream);
        while let Ok(Some(_)) = pipe::read_line(&mut input) {}
    }
    window.command("still here").unwrap();
    window.line("收到：still here");
    assert_eq!(window.status.last().unwrap().state, State::Running, "沒打招呼就說的 stop 不算");
}

/// 第 10 條：玩家說出系統訊息，不會改變狀態或玩家清單。原版和 Paper 各一次。
#[test]
fn chat_cannot_pretend_to_be_the_server() {
    for paper in [false, true] {
        let mut server = Server::new(if paper { "paper" } else { "" });
        server.start();
        let mut window = server.open();
        window.state(State::Running);
        window.command("fake join Alex").unwrap();
        window.players(&["Alex"]);
        let lang: std::collections::HashMap<String, String> = serde_json::from_str(LANG).unwrap();
        let before = window.status.len();
        for sentence in lang.values().map(|text| text.replace("%s", "Alex")).chain(["Done (1s)!".into()]) {
            for said in ["<Alex> ", "[Not Secure] <Alex> ", "[Alex] ", "* Alex ", "[Not Secure] [Server] "] {
                window.command(&format!("fake log {said}{sentence}")).unwrap();
            }
            // 句子後面多了字也不算。
            window.command(&format!("fake log {sentence} 再見")).unwrap();
        }
        // 不合法的名稱。
        window.command("fake join a b").unwrap();
        window.command("fake join <Alex>").unwrap();
        window.command("end of chat").unwrap();
        window.line("收到：end of chat");
        let same = |status: &Status| status.state == State::Running && status.players == ["Alex"];
        assert!(window.status[before..].iter().all(same), "{:?}", window.status);
        window.command("fake leave Alex").unwrap();
        window.players(&[]);
        window.command("stop").unwrap();
        server.wait();
        assert_eq!(server.events().last(), Some(&What::Stopped));
    }
}

/// 讀不到設定檔時不知道是哪一個世界，可能漏掉升級之前的備份，所以不啟動。
#[test]
fn unreadable_settings_are_not_started() {
    use std::os::windows::fs::OpenOptionsExt;
    let server = Server::new("");
    let file = server.files().join("server.properties");
    fs::write(&file, "level-name=world\n").unwrap();
    let held = fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap();
    let reason = server.press_start();
    assert!(reason.contains("server.properties"), "{reason}");
    assert!(!ran(&server.files()));
    drop(held);
    assert_eq!(server.press_start(), "");
}

/// 執行中把 `level-name` 改成下次要用的世界：備份的是正在跑的那一個。
#[test]
fn a_running_server_backs_up_its_own_world() {
    let mut server = Server::new("");
    server.world(1);
    copy_world(&server, "下一個");
    fs::write(server.files().join("world/正在玩"), "x").unwrap();
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    fs::write(server.files().join("server.properties"), "level-name=下一個\n").unwrap();
    window.ask(|id| Ask::Backup { id }).unwrap();
    assert!(server.event(What::BackedUp).starts_with("world-"));
    assert_eq!(backup::book(&server.folder).saved[0].world, "world");
}

fn copy_world(server: &Server, name: &str) {
    let to = server.files().join(name);
    fs::create_dir_all(&to).unwrap();
    fs::copy(server.files().join("world/level.dat"), to.join("level.dat")).unwrap();
}

/// 有檔案被占著，自動備份沒有做成：說出是哪一個，過一下就再試，不用等到下一次排定的時間。
#[test]
fn a_busy_file_is_tried_again_soon() {
    let mut server = Server::new("");
    server.world(1);
    let file = server.files().join("world/region/lod.sqlite");
    fs::write(&file, vec![0; 32 << 10]).unwrap();
    let busy = fs::File::open(&file).unwrap();
    busy.lock().unwrap();
    server.configure(|config| config.backup.every = anvilkit_server::folder::Every::Day);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.command("fake join Alex").unwrap();
    window.players(&["Alex"]);
    // 剛才那次備份是兩天前。
    backup::change(&server.folder, |book| book.last = journal::now() - 2 * 86_400).unwrap();
    let reason = server.event(What::BackupFailed);
    assert!(reason.contains("world/region/lod.sqlite"), "{reason}");
    drop(busy);
    server.event(What::BackedUp);
}

/// P6-U1 第 2 條：沒有同意 EULA 就不會執行 Java。
#[test]
fn java_never_runs_without_the_eula() {
    for text in [None, Some(""), Some("eula=false\n"), Some("#eula=true\n"), Some("eula=truely\n"), Some("eula\n")] {
        let mut server = Server::new("");
        let file = server.files().join("eula.txt");
        match text {
            Some(text) => fs::write(&file, text).unwrap(),
            None => fs::remove_file(&file).unwrap(),
        }
        server.start();
        server.wait();
        assert!(!ran(&server.files()), "{text:?}");
        assert_eq!(server.events(), [What::Refused]);
        assert_eq!(fs::read_to_string(&file).ok().as_deref(), text, "不能代為修改");
    }
}

/// 照網路上的教學設過 `_JAVA_OPTIONS` 的人，在「設定」選的記憶體也要有作用。
#[test]
fn the_chosen_memory_is_used() {
    let mut server = Server::new("");
    server.keeper = Some(server.command().env("_JAVA_OPTIONS", "-Xmx512m").spawn().unwrap());
    let mut window = server.open();
    window.state(State::Running);
    let args = fs::read_to_string(server.files().join("ran.txt")).unwrap();
    assert!(args.contains("-Xmx2048M") && !args.contains("-Xmx512m"), "{args}");
    window.ask(|id| Ask::Stop { id }).unwrap();
    server.wait();
}

/// P6-U1 第 7 條的一部分：自己當掉和啟動失敗分得開，也不會自動重開。
#[test]
fn crashes_are_recorded() {
    let mut server = Server::new("");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.link.send(&Ask::Command { id: 900, text: "fake crash".into() }).unwrap();
    server.wait();
    let last = journal::read::<Happened>(&server.folder.events()).pop().unwrap();
    assert_eq!((last.what, last.detail.as_str()), (What::Crashed, "結束代碼 7"));

}

/// P6-U1 第 6 條：每一種失敗都說得出原因；看不出來時留下最後幾行。
#[test]
fn failures_have_a_reason() {
    for (text, trouble) in [
        ("java.lang.UnsupportedClassVersionError:_x", Trouble::Java),
        ("****_FAILED_TO_BIND_TO_PORT!", Trouble::Port),
        ("****_FAILED_TO_BIND_TO_PORT!|java.net.BindException:_Cannot_assign_requested_address:_bind", Trouble::Address),
        ("Error_occurred;_Could_not_reserve_enough_space_for_object_heap", Trouble::Memory),
        ("java.lang.OutOfMemoryError:_Java_heap_space", Trouble::Heap),
        ("Exception_reading_world/level.dat", Trouble::WorldBroken),
        ("already_locked_(possibly_by_other_Minecraft_instance?)", Trouble::WorldUsed),
        ("Incompatible_mods_found!", Trouble::Mods),
        ("它壞掉了", Trouble::Unknown),
    ] {
        let mut server = Server::new(&format!("fail:{text}"));
        server.start();
        server.wait();
        assert_eq!(server.events(), [What::Started, What::Failed]);
        let last = journal::read::<Happened>(&server.folder.events()).pop().unwrap();
        assert_eq!(last.trouble, Some(trouble), "{text}");
        let last = fs::read_to_string(server.folder.last_lines()).unwrap();
        // 標準輸出的那一行可能夾在中間。
        assert!(text.replace('_', " ").split('|').all(|line| last.contains(line)), "{last}");
    }
}

/// 世界被別的程式占用時，伺服器印的是 Windows 的句子，會跟著語言改變，所以不能靠文字認。
#[test]
fn a_world_in_use_is_told_in_any_language() {
    let mut server = Server::new("fail:java.io.IOException:_隨便哪一種語言");
    let world = server.files().join("world");
    fs::create_dir_all(&world).unwrap();
    let lock = fs::File::create(world.join("session.lock")).unwrap();
    lock.lock().unwrap();
    server.start();
    server.wait();
    let last = journal::read::<Happened>(&server.folder.events()).pop().unwrap();
    assert_eq!((last.what, last.trouble), (What::Failed, Some(Trouble::WorldUsed)));
}

/// 資料包壞掉時說得出是哪一個。它寫在很前面，後面有幾十行別的內容。
#[test]
fn a_broken_pack_is_named() {
    let stack = "|at a.b(SourceFile:1)".repeat(60);
    let mode = format!("fail:Failed to parse x:a from pack file/壞的 包.zip{stack}|Failed to load datapacks, can't proceed with server load.");
    let mut server = Server::new(&mode.replace(' ', "_"));
    server.start();
    server.wait();
    let events: Vec<Happened> = journal::read(&server.folder.events());
    let failed = events.iter().find(|event| event.what == What::Failed).unwrap();
    assert_eq!((failed.trouble, &failed.mods[..]), (Some(Trouble::Pack), &["壞的 包.zip".to_owned()][..]));
}

/// P6-U11 第 5 條：缺少前置、版本不合、兩個衝突，都說得出是哪個模組。句子和 Fabric Loader 0.20.1 相同。
#[test]
fn incompatible_mods_are_named() {
    let lines = [
        "Mod 'A' (a) 1.0 requires any version of fabric-api, which is missing!",
        "Mod 'B' (b) 1.0 requires version 2.0 or later of c, but only the wrong version is present: 1.0!",
        "Mod 'D' (d) 1.0 is incompatible with any version of mod 'E' (e), but a matching version is present: 3.0!",
    ];
    let mode = format!("fail:Incompatible mods found!|  - {}|  at somewhere", lines.join("|  - "));
    let mut server = Server::new(&mode.replace(' ', "_"));
    server.start();
    server.wait();
    let events: Vec<Happened> = journal::read(&server.folder.events());
    let failed = events.iter().find(|event| event.what == What::Failed).unwrap();
    assert_eq!((failed.trouble, &failed.mods[..]), (Some(Trouble::Mods), &lines.map(str::to_owned)[..]));
}

/// 找到保管程序的視窗，送出一個訊息。傳回視窗的回答；沒有及時回答時是 `None`。
fn send(server: &Server, message: u32, choice: usize, limit: Duration) -> Option<usize> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, SMTO_NORMAL, SendMessageTimeoutW};
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (class, title) = (wide(tray::CLASS), wide(&server.folder.id));
    let mut answer = 0;
    // SAFETY: 字串以 0 結尾；`answer` 是這裡的變數。
    unsafe {
        let window = FindWindowW(class.as_ptr(), title.as_ptr());
        assert!(!window.is_null(), "沒有圖示的視窗");
        let done = SendMessageTimeoutW(window, message, choice, 0, SMTO_NORMAL, limit.as_millis() as u32, &mut answer);
        (done != 0).then_some(answer)
    }
}

/// 第 1、12 條的一部分：圖示的選單可以停止伺服器，停止後視窗消失。
#[test]
fn the_icon_can_stop_the_server() {
    let mut server = Server::new("");
    server.keeper = Some(server.command().arg("tray").spawn().unwrap());
    server.open().state(State::Running);
    assert_eq!(send(&server, tray::CHOOSE, tray::OPEN, SOON), Some(0));
    assert_eq!(send(&server, tray::CHOOSE, 99, SOON), Some(0));
    assert!(server.java().alive());
    send(&server, tray::CHOOSE, tray::STOP, SOON);
    assert!(server.wait() < Duration::from_secs(5));
    assert_eq!(server.events().last(), Some(&What::Stopped));
}

/// 有程式請這個背景程序關閉（`taskkill` 不加 `/F`、更新或清理軟體）：停好伺服器再結束。
/// 不能只有圖示和關機時的存檔不見，伺服器卻還在執行。
#[test]
fn a_close_request_stops_the_server() {
    use windows_sys::Win32::UI::WindowsAndMessaging::WM_CLOSE;
    let mut server = Server::new("");
    server.keeper = Some(server.command().arg("tray").spawn().unwrap());
    server.open().state(State::Running);
    send(&server, WM_CLOSE, 0, SOON);
    server.wait();
    assert_eq!(server.events(), [What::Started, What::Ready, What::Stopped]);
}

/// 登出或關機的通知：先停止伺服器，關好了才說可以。真的登出和關機要由人試。
#[test]
fn leaving_windows_stops_the_server_first() {
    use windows_sys::Win32::UI::WindowsAndMessaging::WM_QUERYENDSESSION;
    let mut server = Server::new("");
    server.keeper = Some(server.command().arg("tray").spawn().unwrap());
    server.open().state(State::Running);
    assert_eq!(send(&server, WM_QUERYENDSESSION, 0, SOON), Some(1));
    server.wait();
    let last = journal::read::<Happened>(&server.folder.events()).pop().unwrap();
    assert_eq!((last.what, last.detail.as_str()), (What::Stopped, "Windows 要登出或關機"));

    // 來不及關好：請 Windows 等待，不強制結束。
    let mut server = Server::new("deaf");
    server.keeper = Some(server.command().arg("tray").spawn().unwrap());
    let mut window = server.open();
    window.state(State::Running);
    assert_eq!(send(&server, WM_QUERYENDSESSION, 0, SOON), Some(0));
    window.state(State::Stopping);
    assert!(server.java().alive());
}

/// 還在啟動時就按停止：等它啟動完的時間不算關閉的時間，否則下次會一直多存檔，也會太早給「強制結束」。
/// 一直啟動不完的，還是要能結束。
#[test]
fn stopping_while_starting_is_not_a_slow_stop() {
    // 比關閉的時限（0.5 秒）長，比啟動時的（五倍）短很多：電腦忙的時候，開程式也要時間。
    let mut server = Server::new("start:1200 stopms:100");
    server.start();
    let mut window = server.open();
    window.state(State::Starting);
    window.ask(|id| Ask::Stop { id }).unwrap();
    assert!(window.status.last().unwrap().starting);
    window.line("要關門了");
    assert!(window.status.iter().all(|status| !status.stuck), "還在啟動就說關閉太久了");
    server.wait();
    assert_eq!(server.events(), [What::Started, What::Stopped]);
    assert!(took(&server).unwrap() < 1_500, "{:?}", took(&server));

    let mut server = Server::new("never deaf");
    server.start();
    let mut window = server.open();
    window.state(State::Starting);
    window.ask(|id| Ask::Stop { id }).unwrap();
    window.until(|_, message| matches!(message, Tell::State(status) if status.stuck));
    window.ask(|id| Ask::Kill { id, sure: true }).unwrap();
    server.wait();
    assert_eq!((server.events().last(), took(&server)), (Some(&What::Killed), None));
}

/// 關機時 Windows 要最先通知保管程序，否則 Java 不到 1 秒就被結束（實際關機的結果在 P6-J1）。
#[test]
fn windows_tells_the_keeper_first() {
    use windows_sys::Win32::System::Threading::GetProcessShutdownParameters;
    let dir = tempfile::tempdir().unwrap();
    // 沒有這個伺服器，所以馬上就回來；順序是一開始就改的。
    assert!(keeper::run(&Home::at(dir.path()), "none", false).is_err());
    let (mut level, mut flags) = (0, 0);
    // SAFETY: 只寫入區域變數。
    assert_ne!(unsafe { GetProcessShutdownParameters(&mut level, &mut flags) }, 0);
    assert_eq!((level, flags), (0x3FF, 0));
}

fn took(server: &Server) -> Option<u64> {
    read_json::<Took>(&server.folder.stop_file()).unwrap().map(|took| took.ms)
}

/// 啟動途中就要它停止：等它啟動完的時間不是在存檔，不能當成關閉很慢。
#[test]
fn stopping_while_starting_does_not_look_slow() {
    let mut server = Server::new("loading");
    server.start();
    let mut window = server.open();
    window.state(State::Starting);
    window.ask(|id| Ask::Stop { id }).unwrap();
    server.wait();
    assert_eq!(server.events(), [What::Started, What::Stopped]);
    assert!(took(&server).unwrap() < 3_000, "{:?}", took(&server));
}

/// 啟動完之後才開始存檔，這時關機要說正在存檔，否則使用者以為可以強制關機。
#[test]
fn windows_is_told_about_saving_after_a_late_start() {
    use windows_sys::Win32::UI::WindowsAndMessaging::WM_QUERYENDSESSION;
    let mut server = Server::new("loading deaf");
    // 測試同時執行，名稱不能相同。
    let mut config = server.folder.config().unwrap();
    config.name = format!("很慢的伺服器 {}", server.folder.id);
    server.folder.save(&config).unwrap();
    server.keeper = Some(server.command().arg("tray").spawn().unwrap());
    let mut window = server.open();
    window.state(State::Starting);
    window.ask(|id| Ask::Stop { id }).unwrap();
    window.line("Done (");
    assert_eq!(send(&server, WM_QUERYENDSESSION, 0, SOON), Some(0));
    assert_eq!(block_reason(&config.name), "Minecraft 伺服器正在存檔");
}

/// 關閉很久、最後被強制結束的，也要記得它很慢。
#[test]
fn a_slow_server_that_was_ended_is_remembered() {
    let mut server = Server::new("deaf");
    fs::write(server.folder.stop_file(), r#"{"ms":100}"#).unwrap();
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.ask(|id| Ask::Stop { id }).unwrap();
    std::thread::sleep(Duration::from_millis(3_100));
    window.ask(|id| Ask::Kill { id, sure: true }).unwrap();
    server.wait();
    assert_eq!(server.events().last(), Some(&What::Killed));
    assert!(took(&server).unwrap() >= 3_000);
}

/// Windows 不等存完就結束了 Java：不能寫成一般的「停止了」。
#[test]
fn a_server_cut_short_by_windows_is_told() {
    use windows_sys::Win32::UI::WindowsAndMessaging::WM_QUERYENDSESSION;
    let mut server = Server::new("deaf");
    server.keeper = Some(server.command().arg("tray").spawn().unwrap());
    server.open().state(State::Running);
    assert_eq!(send(&server, WM_QUERYENDSESSION, 0, SOON), Some(0));
    // 保管程序也可能跟著被結束，所以這時就要先當成很慢。
    assert_eq!(took(&server), Some(3_000));
    assert!(server.java().end().unwrap());
    server.wait();
    let last = journal::read::<Happened>(&server.folder.events()).pop().unwrap();
    assert_eq!((last.what, last.detail.as_str()), (What::CutShort, "Windows 要登出或關機"));
    assert_eq!(took(&server), Some(3_000));
}

/// 按了停止，但是存檔途中當掉：不能寫成一般的「停止了」。
#[test]
fn a_server_that_dies_while_saving_is_told() {
    let mut server = Server::new("stopcode:5");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.ask(|id| Ask::Stop { id }).unwrap();
    server.wait();
    let last = journal::read::<Happened>(&server.folder.events()).pop().unwrap();
    assert_eq!((last.what, last.detail.as_str()), (What::CutShort, "結束代碼 5"));
}

/// 關機時 Windows 列出來的名稱和說明：要看得出是哪一個伺服器、在等什麼。
#[test]
fn windows_shows_the_name_and_the_reason() {
    use windows_sys::Win32::UI::WindowsAndMessaging::WM_QUERYENDSESSION;
    for (mode, state, reason) in [
        ("deaf", State::Running, "Minecraft 伺服器正在存檔"),
        ("never deaf", State::Starting, "Minecraft 伺服器還在啟動，啟動完才能關閉"),
    ] {
        let mut server = Server::new(mode);
        let mut config = server.folder.config().unwrap();
        // 測試同時執行，名稱不能相同。
        config.name = format!("朋友的伺服器 {}", server.folder.id);
        server.folder.save(&config).unwrap();
        server.keeper = Some(server.command().arg("tray").spawn().unwrap());
        server.open().state(state);
        assert_eq!(send(&server, WM_QUERYENDSESSION, 0, SOON), Some(0));
        assert_eq!(block_reason(&config.name), reason);
    }
}

/// Windows 關機的畫面會列出的說明。這時視窗的標題是伺服器的名稱。
fn block_reason(name: &str) -> String {
    use windows_sys::Win32::System::Shutdown::ShutdownBlockReasonQuery;
    use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (class, title, mut text, mut size) = (wide(tray::CLASS), wide(name), [0u16; 256], 256);
    // SAFETY: 字串以 0 結尾；最多寫入 `size` 個字。
    let found = unsafe {
        let window = FindWindowW(class.as_ptr(), title.as_ptr());
        assert!(!window.is_null(), "標題不是伺服器的名稱");
        ShutdownBlockReasonQuery(window, text.as_mut_ptr(), &mut size)
    };
    assert_ne!(found, 0);
    let end = text.iter().position(|c| *c == 0).unwrap();
    String::from_utf16_lossy(&text[..end])
}

/// 保管程序當掉、Java 還在的伺服器。
fn lost() -> (Server, Identity) {
    let mut server = Server::new("");
    server.start();
    server.open().state(State::Running);
    let java = server.java();
    let keeper = server.keeper.as_mut().unwrap();
    keeper.kill().unwrap();
    keeper.wait().unwrap();
    (server, java)
}

/// 兩個都被 Windows 結束，之後沒有先打開視窗就直接啟動：也要記下來。
#[test]
fn a_server_cut_short_is_told_when_started_directly() {
    let mut server = Server::new("");
    server.start();
    server.open().state(State::Running);
    let java = server.java();
    let keeper = server.keeper.as_mut().unwrap();
    keeper.kill().unwrap();
    keeper.wait().unwrap();
    assert!(java.end().unwrap());
    server.start();
    server.open().state(State::Running);
    assert_eq!(server.events(), [What::Started, What::Ready, What::CutShort, What::Started, What::Ready]);
}

/// 上次關閉很慢的，有人在玩時更常存檔；使用者停下自動存檔時不存，沒有人玩也不存。
#[test]
fn a_slow_server_is_saved_often() {
    let saves = |server: &Server| -> u32 {
        fs::read_to_string(server.files().join("saves.txt")).ok().and_then(|text| text.parse().ok()).unwrap_or(0)
    };
    let more = |server: &Server, than: u32| {
        let begin = Instant::now();
        while saves(server) <= than {
            assert!(begin.elapsed() < SOON, "沒有存檔");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let pause = || std::thread::sleep(Duration::from_millis(2_500));

    // 平常的伺服器不多存。
    let mut server = Server::new("");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.command("fake join Alex").unwrap();
    window.players(&["Alex"]);
    pause();
    assert_eq!(saves(&server), 0);
    window.command("stop").unwrap();
    server.wait();
    assert!(took(&server).unwrap() < 3_000);

    fs::write(server.folder.stop_file(), r#"{"ms":5000}"#).unwrap();
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    pause();
    assert_eq!(saves(&server), 0, "還沒有人玩過");
    window.command("fake join Alex").unwrap();
    more(&server, 1);

    // 備份工具正在複製世界。
    window.command("save-off").unwrap();
    window.line("先不要存");
    pause();
    let held = saves(&server);
    pause();
    assert_eq!(saves(&server), held);
    window.command("save-on").unwrap();
    more(&server, held);

    // 停下之後 AnvilKit 自己備份過：是使用者停下的，所以備份完照樣停著，打開之後才繼續多存。
    server.world(1);
    window.command("save-off").unwrap();
    window.line("先不要存");
    window.ask(|id| Ask::Backup { id }).unwrap();
    window.idle();
    assert_eq!(server.events().last(), Some(&What::BackedUp));
    let backed = saves(&server);
    pause();
    assert_eq!(saves(&server), backed);
    window.command("save-on").unwrap();
    more(&server, backed);

    // 最後一個人離開之後再存一次就停。
    window.command("fake leave Alex").unwrap();
    window.players(&[]);
    pause();
    let left = saves(&server);
    pause();
    assert_eq!(saves(&server), left);
    window.command("stop").unwrap();
    server.wait();
    assert_eq!(server.events().last(), Some(&What::Stopped));
    assert!(took(&server).unwrap() < 3_000, "這次很快，下次就不必多存");
}

/// 試驗 P6-T0 第 1 項：視窗的程序被結束，連它所在的 Job 一起，伺服器還是要在。
#[test]
fn the_server_outlives_the_window() {
    use std::io::{BufRead, BufReader, Write};
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::JobObjects::*;

    let server = Server::new("");
    let mut window = Command::new(env!("CARGO_BIN_EXE_test-keeper"))
        .args(["window", &server.folder.id])
        .env(HOME_ENV, server.dir.path())
        .env(JAVA_ENV, env!("CARGO_BIN_EXE_fake-server"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    // SAFETY: 指標與大小都來自同一個區域變數；handle 都還開著，只關一次。
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK;
        let size = size_of_val(&limits) as u32;
        assert_ne!(
            SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size),
            0
        );
        assert_ne!(AssignProcessToJobObject(job, window.as_raw_handle()), 0);
        window.stdin.take().unwrap().write_all(b"go\n").unwrap();
        let mut said = String::new();
        BufReader::new(window.stdout.take().unwrap()).read_line(&mut said).unwrap();
        assert_eq!(said.trim(), "ok");
        CloseHandle(job);
    }
    // 它自己要等 60 秒才會結束。
    let begin = Instant::now();
    window.wait().unwrap();
    assert!(begin.elapsed() < SOON, "Job 關掉時，視窗要跟著結束");
    std::thread::sleep(Duration::from_millis(500));
    let mut window = server.open();
    window.state(State::Running);
    window.command("still here").unwrap();
    window.line("收到：still here");
    assert!(server.java().alive());
    window.ask(|id| Ask::Stop { id }).unwrap();
    let deadline = Instant::now() + SOON;
    while presence(&server.folder).unwrap() != Presence::Stopped {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    }
}

impl Server {
    /// 放一個世界；`blobs` 是幾個 1 MB 的檔案，讓備份花一點時間。
    fn world(&self, blobs: usize) {
        let world = self.files().join("world");
        fs::create_dir_all(world.join("region")).unwrap();
        fs::write(world.join("level.dat"), common::level(4_671)).unwrap();
        let mut seed = 1u64;
        for at in 0..blobs {
            let bytes: Vec<u8> = (0..1 << 17).flat_map(|_| {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                seed.to_le_bytes()
            }).collect();
            fs::write(world.join(format!("region/{at}.bin")), bytes).unwrap();
        }
    }

    /// 等到開始壓縮。不看百分比：狀態一秒才送一次，電腦很快時看不到中間的數字。
    fn packing(&self) {
        let begin = Instant::now();
        let started = || {
            let all = fs::read_dir(self.dir.path().join("備份").join(&self.folder.id));
            all.into_iter().flatten().flatten().any(|entry| entry.path().extension().is_some_and(|kind| kind == "part"))
        };
        while !started() {
            assert!(begin.elapsed() < SOON, "沒有開始備份");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn zips(&self) -> Vec<String> {
        let place = self.dir.path().join("備份").join(&self.folder.id);
        let mut all: Vec<String> = fs::read_dir(place).into_iter().flatten().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
        all.sort();
        all
    }

    fn autosave(&self) -> String {
        fs::read_to_string(self.files().join("autosave.txt")).unwrap_or_default()
    }

    /// 等到這種事件出現，傳回說明。除錯版壓縮 150 MB 就要半分鐘，同時跑很多測試時會久好幾倍。
    fn event(&self, what: What) -> String {
        let deadline = Instant::now() + Duration::from_secs(300);
        loop {
            if let Some(event) = journal::read::<Happened>(&self.folder.events()).into_iter().rfind(|event| event.what == what) {
                return event.detail;
            }
            assert!(Instant::now() < deadline, "等不到 {what:?}：{:?}", self.events());
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// P6-U3 第 1 條：成功、失敗、取消、目的地不能用，最後都有恢復自動存檔。
#[test]
fn autosave_always_comes_back() {
    let mut server = Server::new("");
    server.world(2);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.ask(|id| Ask::Backup { id }).unwrap();
    assert!(window.ask(|id| Ask::Backup { id }).is_err(), "一次只做一份");
    let file = server.event(What::BackedUp);
    assert_eq!((server.zips(), server.autosave()), (vec![file], "on".into()));
    window.idle();

    // 世界不見了：沒有做成，也恢復了。
    fs::rename(server.files().join("world/level.dat"), server.files().join("world/x")).unwrap();
    window.ask(|id| Ask::Backup { id }).unwrap();
    assert!(server.event(What::BackupFailed).contains("level.dat"));
    assert_eq!((server.zips().len(), server.autosave()), (1, "on".into()));
    fs::rename(server.files().join("world/x"), server.files().join("world/level.dat")).unwrap();
    // 伺服器說存不了。
    window.command("fake broken").unwrap();
    window.idle();
    window.ask(|id| Ask::Backup { id }).unwrap();
    window.line("存不了");
    window.idle();
    assert!(server.event(What::BackupFailed).contains("沒有存檔成功"));
    assert_eq!((server.zips().len(), server.autosave()), (1, "on".into()));
}

/// 第 2 條：備份途中停止，先取消、恢復自動存檔，再關閉。取消也一樣。
#[test]
fn stopping_during_a_backup_is_orderly() {
    let mut server = Server::new("");
    server.world(150);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.ask(|id| Ask::Backup { id }).unwrap();
    server.packing();
    window.ask(|id| Ask::CancelBackup { id }).unwrap();
    window.idle();
    assert_eq!((server.event(What::BackupFailed), server.autosave(), server.zips().len()), ("取消了".into(), "on".into(), 0));

    window.ask(|id| Ask::Backup { id }).unwrap();
    server.packing();
    window.ask(|id| Ask::Stop { id }).unwrap();
    server.wait();
    assert_eq!(server.events().last(), Some(&What::Stopped));
    assert_eq!((server.autosave(), server.zips().len()), ("on".into(), 0), "沒有留下 .part");
    window.drain();
    let lines: Vec<&str> = window.lines.iter().map(|(_, line)| line.as_str()).collect();
    let at = |text: &str| lines.iter().rposition(|line| line.contains(text));
    assert!(at("可以存了") < at("要關門了"), "{lines:?}");
}

/// 第 3 條的一部分：備份途中伺服器當掉，不留下半成品。
#[test]
fn a_crash_during_a_backup_leaves_nothing() {
    let mut server = Server::new("");
    server.world(150);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.ask(|id| Ask::Backup { id }).unwrap();
    server.packing();
    server.java().end().unwrap();
    server.wait();
    assert!(server.zips().is_empty());
    assert!(server.events().contains(&What::BackupFailed) && server.events().contains(&What::Crashed));
}

/// 別人（外掛）要求的存檔先說「存好了」：不是這裡那一次，世界還沒有寫完，不能開始壓縮。
#[test]
fn the_copy_waits_until_the_world_is_written() {
    let mut server = Server::new("flush:1500");
    server.world(1);
    fs::write(server.files().join("world/region/r.0.0.mca"), "old").unwrap();
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    std::thread::sleep(Duration::from_millis(500));
    // 伺服器正忙，所以指令排在一起：停下自動存檔 → 別人的「存好了」→ 這裡要求的存檔。
    window.command("fake pause 500").unwrap();
    window.ask(|id| Ask::Backup { id }).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    window.command("fake pause 1000").unwrap();
    std::thread::sleep(Duration::from_millis(700));
    window.command("fake pause 300").unwrap();
    window.command("fake log 存好了").unwrap();
    server.event(What::BackedUp);
    let file = &backup::book(&server.folder).saved[0];
    let mut zip = zip::ZipArchive::new(fs::File::open(file.local.as_ref().unwrap()).unwrap()).unwrap();
    let text = std::io::read_to_string(zip.by_name("world/region/r.0.0.mca").unwrap()).unwrap();
    assert_eq!(text, "new");
}

/// 主控台的 `save-on`、`save-all` 會讓正在做的備份不完整，先不送。做完了就可以。
#[test]
fn saving_by_hand_waits_for_the_backup() {
    let mut server = Server::new("");
    server.world(60);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.ask(|id| Ask::Backup { id }).unwrap();
    for text in ["save-on", "/save-all", "save-all flush", "minecraft:save-off"] {
        assert!(window.command(text).unwrap_err().contains("正在備份"), "{text}");
    }
    window.command("say save-on").unwrap();
    server.event(What::BackedUp);
    window.idle();
    window.command("save-all").unwrap();
    window.line("存好了");
}

/// 外掛或 OP 在遊戲裡打開了自動存檔：壓縮到一半的可能前後不一致，要重新來過；一直這樣就說清楚，不留下那一份。
#[test]
fn a_copy_disturbed_by_others_is_made_again() {
    let mut server = Server::new("");
    server.world(60);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    let half = |window: &Window| window.status.last().is_some_and(|status| status.saving.is_some_and(|percent| (10..90).contains(&percent)));
    let flushed = |window: &Window| window.lines.iter().filter(|(_, line)| line.ends_with("存好了")).count();
    window.ask(|id| Ask::Backup { id }).unwrap();
    window.until(|window, _| half(window));
    window.command("fake log [Alex: 可以存了]").unwrap();
    server.event(What::BackedUp);
    window.idle();
    assert_eq!((flushed(&window), server.count(What::BackupFailed), server.zips().len(), server.autosave()), (2, 0, 1, "on".into()));

    window.ask(|id| Ask::Backup { id }).unwrap();
    for round in 3..=5 {
        window.until(|window, _| flushed(window) == round && half(window));
        window.command("fake log 可以存了").unwrap();
    }
    window.idle();
    assert!(server.event(What::BackupFailed).contains("save-on"));
    assert_eq!((server.zips().len(), server.autosave()), (1, "on".into()));
}

/// 使用者或別的備份工具自己停下了自動存檔：備份做完不能打開它，但是要一直提醒。
#[test]
fn a_backup_keeps_the_users_save_off() {
    let mut server = Server::new("");
    server.world(1);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.command("save-off").unwrap();
    window.until(|window, _| window.status.last().is_some_and(|status| status.held));
    window.ask(|id| Ask::Backup { id }).unwrap();
    server.event(What::BackedUp);
    window.idle();
    assert_eq!(server.autosave(), "off");
    assert!(window.status.last().unwrap().held && !window.status.last().unwrap().autosave_off);
    assert!(window.lines.iter().all(|(_, line)| !line.contains("可以存了")), "{:?}", window.lines);
    window.command("save-on").unwrap();
    window.until(|window, _| window.status.last().is_some_and(|status| !status.held));
    window.ask(|id| Ask::Backup { id }).unwrap();
    window.until(|window, _| window.status.last().is_some_and(|status| status.saving.is_some()));
    window.idle();
    assert_eq!((server.count(What::BackedUp), server.autosave()), (2, "on".into()));
}

/// 備份的指令還沒有回覆時，主控台出現「沒有這位玩家」：和備份無關，不能當成存檔失敗。
#[test]
fn a_mistyped_name_does_not_cancel_the_backup() {
    let mut server = Server::new("");
    server.world(1);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    std::thread::sleep(Duration::from_millis(500));
    window.command("fake mute").unwrap();
    window.ask(|id| Ask::Backup { id }).unwrap();
    std::thread::sleep(Duration::from_millis(700));
    window.command("fake speak").unwrap();
    window.command("op Nobody").unwrap();
    window.line("沒這個人");
    window.command("fake log 先不要存").unwrap();
    window.idle();
    assert_eq!((server.count(What::BackedUp), server.count(What::BackupFailed)), (1, 0), "{:?}", server.events());
}

/// 讓別的程式打開這個檔案時卡住，直到放掉為止：代替沒有回應的磁碟（外接硬碟剛醒來、網路磁碟斷線）。
/// 用 Windows 的 oplock，只影響自己的測試檔。
struct Stuck {
    _file: fs::File,
    _over: Box<[u64; 4]>,
}

impl Stuck {
    fn on(path: &Path) -> Self {
        use std::os::windows::fs::OpenOptionsExt;
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::ERROR_IO_PENDING;
        use windows_sys::Win32::System::IO::DeviceIoControl;
        const OVERLAPPED: u32 = 0x4000_0000;
        const REQUEST_BATCH_OPLOCK: u32 = 0x0009_0008;
        let file = fs::File::options().read(true).share_mode(7).custom_flags(OVERLAPPED).open(path).unwrap();
        let mut over = Box::new([0u64; 4]);
        let none = std::ptr::null_mut();
        // SAFETY: `over` 是 0 的 `OVERLAPPED`，放在 Box 裡，活到檔案關掉之後。
        let done = unsafe { DeviceIoControl(file.as_raw_handle(), REQUEST_BATCH_OPLOCK, none, 0, none, 0, none.cast(), over.as_mut_ptr().cast()) };
        let error = std::io::Error::last_os_error();
        assert!(done == 0 && error.raw_os_error() == Some(ERROR_IO_PENDING as i32), "{error}");
        Self { _file: file, _over: over }
    }
}

impl Server {
    /// 備份到一半時磁碟就沒有回應了。
    fn stuck_backup(&mut self) -> (Window, Stuck) {
        self.world(6);
        let stuck = Stuck::on(&self.files().join("world/region/3.bin"));
        self.keeper = Some(self.command().arg("tray").spawn().unwrap());
        let mut window = self.open();
        window.state(State::Running);
        window.ask(|id| Ask::Backup { id }).unwrap();
        // 要等到真的卡在那個檔案。百分比會停在那裡，所以一定看得到。
        window.until(|window, _| window.status.last().is_some_and(|status| status.saving.is_some_and(|percent| percent > 0)));
        (window, stuck)
    }
}

/// 備份的磁碟沒有回應時停止或關機：備份反正不要了，伺服器要馬上存檔，不能等磁碟恢復。
#[test]
fn a_stuck_disk_does_not_hold_back_the_stop() {
    use windows_sys::Win32::UI::WindowsAndMessaging::WM_QUERYENDSESSION;
    for leaving in [false, true] {
        let mut server = Server::new("");
        let (mut window, stuck) = server.stuck_backup();
        let begin = Instant::now();
        if leaving {
            assert_eq!(send(&server, WM_QUERYENDSESSION, 0, SOON), Some(1));
        } else {
            window.ask(|id| Ask::Stop { id }).unwrap();
            window.line("要關門了");
        }
        assert!(begin.elapsed() < Duration::from_secs(3), "{:?}", begin.elapsed());
        assert!(server.wait() < Duration::from_secs(4));
        assert_eq!(server.events(), [What::Started, What::Ready, What::BackupFailed, What::Stopped]);
        assert_eq!(server.autosave(), "on");
        drop(stuck);
    }
}

/// 同樣的情況下取消或當掉：自動存檔要恢復，當掉要看得到、也要重開；晚到的結果不能算到下一份備份。
#[test]
fn a_stuck_disk_does_not_hide_a_crash() {
    let mut server = Server::new("");
    server.configure(|config| config.restart = true);
    let (mut window, stuck) = server.stuck_backup();
    window.ask(|id| Ask::CancelBackup { id }).unwrap();
    window.idle();
    assert_eq!((server.event(What::BackupFailed), server.autosave()), ("取消了".into(), "on".into()));
    window.ask(|id| Ask::Backup { id }).unwrap();
    window.until(|window, _| window.status.last().is_some_and(|status| status.saving.is_some_and(|percent| percent > 0)));
    crash(&window);
    window.state(State::Waiting);
    window.state(State::Running);
    drop(stuck);
    std::thread::sleep(Duration::from_millis(500));
    window.ask(|id| Ask::Backup { id }).unwrap();
    let file = server.event(What::BackedUp);
    window.idle();
    assert_eq!((server.count(What::BackupFailed), server.count(What::BackedUp), server.zips()), (2, 1, vec![file]));
}

/// 沒有收到確認時持續警告，並一直重送，直到伺服器說恢復了。
#[test]
fn an_unconfirmed_save_on_is_repeated() {
    let mut server = Server::new("");
    server.world(1);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.command("fake mute").unwrap();
    window.ask(|id| Ask::Backup { id }).unwrap();
    let deadline = Instant::now() + Duration::from_secs(40);
    while !window.status.last().unwrap().autosave_off {
        assert!(Instant::now() < deadline);
        if let Ok(Tell::State(status)) = window.told.recv_timeout(Duration::from_millis(100)) {
            window.status.push(status);
        }
    }
    window.command("fake speak").unwrap();
    window.until(|window, _| window.status.last().is_some_and(|status| !status.autosave_off));
}

/// 第 7 條的一部分：有人進來過、時間也到了才備份；錯過的在下次啟動之前補做。
#[test]
fn automatic_backups_follow_the_plan() {
    let mut server = Server::new("");
    server.world(1);
    let mut config = server.folder.config().unwrap();
    config.backup.every = anvilkit_server::folder::Every::Hours;
    server.folder.save(&config).unwrap();
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    std::thread::sleep(Duration::from_millis(1_500));
    assert!(server.zips().is_empty(), "沒有人進來過就不必備份");
    window.command("fake join Alex").unwrap();
    server.event(What::BackedUp);
    assert_eq!(server.zips().len(), 1);
    window.command("fake leave Alex").unwrap();
    window.command("fake join Steve").unwrap();
    window.players(&["Steve"]);
    window.ask(|id| Ask::Stop { id }).unwrap();
    server.wait();
    // 很久以後才再啟動：先補做。
    assert!(backup::book(&server.folder).dirty);
    backup::change(&server.folder, |book| book.last -= 7_200).unwrap();
    server.start();
    server.open().state(State::Running);
    assert_eq!(server.zips().len(), 2);
    assert!(!backup::book(&server.folder).dirty);
    let events = server.events();
    assert_eq!(events[events.len() - 3..], [What::BackedUp, What::Started, What::Ready]);
}

/// 壓縮到一半才進來的人也要算：記號不能被做完的備份蓋掉，否則到重開之前都不會再自動備份。
#[test]
fn joining_during_a_backup_counts_for_the_next_one() {
    let mut server = Server::new("");
    server.world(20);
    server.configure(|config| config.backup.every = anvilkit_server::folder::Every::Hours);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    // 開始壓縮時沒有人在線上。
    window.command("fake join Alex").unwrap();
    window.command("fake leave Alex").unwrap();
    for (stays, expected) in [(false, 1), (true, 2), (true, 3)] {
        server.packing();
        window.command("fake join Steve").unwrap();
        window.players(&["Steve"]);
        assert!(window.status.last().unwrap().saving.is_some(), "要在壓縮途中進來");
        if !stays {
            window.command("fake leave Steve").unwrap();
        }
        window.idle();
        assert_eq!(server.count(What::BackedUp), expected);
        assert!(backup::book(&server.folder).dirty, "第 {expected} 份");
        // 過了一小時以上，要再做一份。
        backup::change(&server.folder, |book| book.last -= 7_200).unwrap();
    }
    window.until(|window, _| window.status.last().is_some_and(|status| status.saving.is_some()));
    window.ask(|id| Ask::Stop { id }).unwrap();
    server.wait();
    assert!(backup::book(&server.folder).dirty, "沒有做完的，下次啟動之前要補做");
}

/// 玩過之後、還沒備份就切換走的世界，也在啟動之前補做，不必等到排定的時間。
#[test]
fn a_world_left_behind_is_backed_up_before_the_start() {
    let mut server = Server::new("");
    server.world(1);
    let config = server.folder.config().unwrap();
    fs::write(server.files().join("server.properties"), "level-name=other\n").unwrap();
    backup::change(&server.folder, |book| (book.waiting, book.last) = (vec!["world".into()], journal::now())).unwrap();
    server.start();
    server.open().state(State::Running);
    let book = backup::book(&server.folder);
    assert_eq!(book.saved.iter().map(|saved| saved.world.as_str()).collect::<Vec<_>>(), ["world"]);
    assert!(backup::left_behind(&server.folder, &config).is_empty() && book.waiting.is_empty());
}

/// 換版本時只備份了使用中的世界。之後切換到別的世界，一啟動就會升級、回不去，所以啟動之前也要有備份，
/// 不管自動備份開了沒有。已經有一份、之後沒有改變的不重複做。
#[test]
fn another_world_is_backed_up_before_it_is_upgraded() {
    let mut server = Server::new("");
    server.world(1);
    let level = server.files().join("world/level.dat");
    fs::write(&level, common::level(4_000)).unwrap();
    server.folder.change(|config| config.backup.every = anvilkit_server::folder::Every::Off).unwrap();
    for _ in 0..2 {
        server.start();
        let mut window = server.open();
        window.state(State::Running);
        window.command("stop").unwrap();
        server.wait();
        let saved = backup::book(&server.folder).saved;
        assert_eq!(saved.iter().map(|saved| saved.world.as_str()).collect::<Vec<_>>(), ["world"]);
        assert!(saved[0].local.as_ref().unwrap().is_file());
    }
}

/// 上次還原到一半：放得回去就照常啟動；放不回去就不啟動並說明，不能讓遊戲產生全新的世界。
#[test]
fn a_restore_that_was_cut_off_is_settled_before_the_start() {
    let mut server = Server::new("");
    server.world(1);
    let files = server.files();
    fs::rename(files.join("world"), files.join("world-還原前-1")).unwrap();
    fs::create_dir_all(files.join(".anvilkit-restore-1/world")).unwrap();
    let mark = r#"{"half":".anvilkit-restore-1","moves":[{"new":"world","to":"world","old":"world-還原前-1"}]}"#;
    fs::write(files.join(".anvilkit-restoring.json"), mark).unwrap();
    // 同名的位置被占著，放不回去。
    fs::create_dir(files.join("world")).unwrap();
    server.start();
    server.wait();
    assert_eq!(server.events(), [What::Refused]);
    assert!(files.join("world-還原前-1/level.dat").is_file());
    fs::remove_dir(files.join("world")).unwrap();
    server.start();
    server.open().state(State::Running);
    assert!(files.join("world/level.dat").is_file() && !files.join(".anvilkit-restore-1").exists());
}

fn act(window: &mut Window, act: Act) -> Result<(), String> {
    window.ask(|id| Ask::Player { id, act })
}

fn name(name: &str) -> String {
    name.into()
}

impl Server {
    fn lists(&self) -> players::Lists {
        players::read(&self.folder, &self.folder.config().unwrap())
    }

    fn history(&self) -> Vec<Done> {
        journal::read(&players::history(&self.folder))
    }

    /// 等到紀錄裡有符合的一筆。
    fn recorded(&self, wanted: impl Fn(&Done) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !self.history().iter().any(&wanted) {
            assert!(Instant::now() < deadline, "{:?}", self.history());
            std::thread::sleep(Duration::from_millis(30));
        }
    }
}

fn names(entries: &[players::Entry]) -> Vec<String> {
    entries.iter().map(|entry| entry.name.clone()).collect()
}

/// P6-U4 第 1、4 條：執行中的每一種操作，都等伺服器回覆；在遊戲裡改的 3 秒內看得到，來源不同。
fn players_are_managed_while_running(core: &str) {
    let mut server = Server::new(core);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    act(&mut window, Act::Allow { name: name("Alex") }).unwrap();
    act(&mut window, Act::Op { name: name("Alex") }).unwrap();
    act(&mut window, Act::Ban { name: name("Rude"), reason: name("太吵 了"), until: None }).unwrap();
    act(&mut window, Act::BanIp { target: name("10.1.2.3"), reason: String::new() }).unwrap();
    let lists = server.lists();
    assert_eq!((names(&lists.allowed), names(&lists.ops), names(&lists.banned), names(&lists.banned_ips)), (vec![name("Alex")], vec![name("Alex")], vec![name("Rude")], vec![name("10.1.2.3")]));
    // 沒有做到時說得出原因。
    assert!(act(&mut window, Act::Allow { name: name("Alex") }).unwrap_err().contains("已經在白名單"));
    assert!(act(&mut window, Act::Op { name: name("Nobody") }).unwrap_err().contains("沒有這位玩家"));
    assert!(act(&mut window, Act::Op { name: name("a b") }).unwrap_err().contains("玩家名稱是"));
    assert!(act(&mut window, Act::Level { name: name("Alex"), level: 2, bypass: false }).unwrap_err().contains("停止時"));
    act(&mut window, Act::Disallow { name: name("Alex") }).unwrap();
    act(&mut window, Act::Deop { name: name("Alex") }).unwrap();
    act(&mut window, Act::Pardon { name: name("Rude") }).unwrap();
    act(&mut window, Act::PardonIp { ip: name("10.1.2.3") }).unwrap();
    act(&mut window, Act::Gate { on: true }).unwrap();
    assert!(server.lists().ops.is_empty() && server.lists().banned_ips.is_empty());

    // 在主控台（或遊戲裡）做的。
    let before = window.status.last().map_or(0, |status| status.lists);
    let begin = Instant::now();
    window.command("op Steve").unwrap();
    window.until(|window, _| window.status.last().is_some_and(|status| status.lists > before));
    assert!(begin.elapsed() < Duration::from_secs(3));
    server.recorded(|done| done.act == Kind::Op && done.who == "Steve" && !done.here);
    assert!(server.history().iter().filter(|done| done.who == "Alex").all(|done| done.here), "{:?}", server.history());
    // 第 9 條：自己的檔案裡找不到 IP。
    window.command("fake log Alex[/10.9.8.7:5000] logged in").unwrap();
    window.link.send(&Ask::Command { id: 900, text: "fake crash".into() }).unwrap();
    server.wait();
    for file in ["history.jsonl", "events.jsonl", "last.txt"] {
        let text = fs::read_to_string(server.folder.path().join(file)).unwrap();
        assert!(!text.contains("10.1.2.3") && !text.contains("10.9.8.7"), "{file}：{text}");
    }
}

/// 第 2 條：停止時記下來的，啟動後依序送出；沒有這位玩家時說明，其他的不受影響。
fn waiting_changes_are_sent_after_the_start(core: &str) {
    let mut server = Server::new(core);
    let config = server.folder.config().unwrap();
    for act in [
        Act::Allow { name: name("Alex") },
        Act::Allow { name: name("Nobody") },
        Act::Op { name: name("Steve") },
        Act::Ban { name: name("Rude"), reason: String::new(), until: None },
    ] {
        assert!(!players::offline(&server.folder, &config, &act).unwrap());
    }
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    assert!(server.event(What::ActFailed).contains("沒有這位玩家"));
    server.recorded(|done| done.who == "Steve");
    let lists = server.lists();
    assert_eq!((names(&lists.allowed), names(&lists.ops), names(&lists.banned)), (vec![name("Alex")], vec![name("Steve")], vec![name("Rude")]));
    assert_eq!(server.history()[0].who, "Rude", "封鎖排在最前面");
    // 紀錄先寫，待辦後改。
    let deadline = Instant::now() + SOON;
    while !players::pending(&server.folder).is_empty() {
        assert!(Instant::now() < deadline, "待辦沒有清掉");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// 第 2 條的後半：還沒有結果就當掉，下次啟動不會少做。
fn a_crash_does_not_lose_waiting_changes(core: &str) {
    let mut server = Server::new(core);
    let config = server.folder.config().unwrap();
    players::offline(&server.folder, &config, &Act::Op { name: name("Alex") }).unwrap();
    fs::write(server.files().join("fake.txt"), format!("{core}fail:x")).unwrap();
    server.start();
    server.wait();
    assert_eq!(players::pending(&server.folder).len(), 1);
    fs::write(server.files().join("fake.txt"), core).unwrap();
    server.start();
    server.open().state(State::Running);
    server.recorded(|done| done.who == "Alex" && done.problem.is_empty());
    assert_eq!(names(&server.lists().ops), ["Alex"]);
}

/// 第 5 條：到期自動解除，視窗關著也一樣；停止後期限寫進遊戲的檔案，再啟動接得上。
fn timed_bans_end_by_themselves(core: &str) {
    let mut server = Server::new(core);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    let until = journal::now() + 2;
    act(&mut window, Act::Ban { name: name("Soon"), reason: String::new(), until: Some(until) }).unwrap();
    act(&mut window, Act::Ban { name: name("Later"), reason: String::new(), until: Some(until + 3_600) }).unwrap();
    assert_eq!(server.lists().banned.iter().map(|entry| entry.until).collect::<Vec<_>>(), [Some(until), Some(until + 3_600)]);
    window.link.close();
    server.recorded(|done| done.act == Kind::Pardon && done.who.eq_ignore_ascii_case("soon"));
    assert_eq!(names(&server.lists().banned), ["Later"]);

    let mut window = server.open();
    window.ask(|id| Ask::Stop { id }).unwrap();
    server.wait();
    let text = fs::read_to_string(server.files().join("banned-players.json")).unwrap();
    assert!(!text.contains("forever"), "{text}");
    players::set_timers(&server.folder, &[("later".to_owned(), journal::now() - 1)].into()).unwrap();
    server.start();
    server.open().state(State::Running);
    server.recorded(|done| done.act == Kind::Pardon && done.who.eq_ignore_ascii_case("later"));
    assert!(server.lists().banned.is_empty());
}

/// 啟動後用 `list` 核對誰在線上。
fn the_player_list_is_checked_after_the_start(core: &str) {
    let mut server = Server::new(&format!("{core}online:Alex,Steve"));
    server.start();
    let mut window = server.open();
    window.players(&["Alex", "Steve"]);
    window.command("fake leave Alex").unwrap();
    window.players(&["Steve"]);
}

/// P6-U6 第 2、3 條：座標不會配錯；查不到就留空；聊天假裝的不算。
fn deaths_are_recorded_with_their_places(core: &str) {
    use anvilkit_server::deaths::{self, Death};
    let mut server = Server::new(&format!("{core}online:Alex,Steve,Gone"));
    server.start();
    let mut window = server.open();
    window.players(&["Alex", "Steve", "Gone"]);
    let send = |text: &str| window.link.send(&Ask::Command { id: 900, text: text.into() }).unwrap();
    send("fake place Alex {pos: [I; 1, 64, -3], dimension: \"minecraft:overworld\"}");
    send("fake place Steve {pos: [I; 9, 9, 9], dimension: \"minecraft:the_end\"}");
    send("fake place Gone gone");
    for fake in ["<Alex> Alex 摔扁了", "[Not Secure] <Steve> Alex 被 Steve 打倒", "Zombie 被 Alex 打倒", "Named entity 'Alex' died: Alex 摔扁了"] {
        send(&format!("fake log {fake}"));
    }
    // 兩位同時、同一位連續、死亡後離線。
    send("fake log Alex 被 Steve 打倒，用的是 [神 劍]");
    send("fake log Steve 摔扁了");
    send("fake log Gone 摔扁了");
    let file = deaths::file(&server.folder);
    let read = || journal::read::<Death>(&file);
    let deadline = Instant::now() + SOON;
    while read().len() < 3 {
        assert!(Instant::now() < deadline, "{:?}", read());
        std::thread::sleep(Duration::from_millis(30));
    }
    let all = read();
    let find = |name: &str| all.iter().find(|death| death.player == name).unwrap();
    assert_eq!((find("Alex").key.as_str(), find("Alex").args.clone()), ("death.attack.mob.item", vec![name("Alex"), name("Steve"), name("[神 劍]")]));
    let place = |name: &str| find(name).place.as_ref().map(|place| (place.dimension.clone(), place.x, place.y, place.z));
    assert_eq!(place("Alex"), Some(("minecraft:overworld".into(), 1, 64, -3)));
    assert_eq!(place("Steve"), Some(("minecraft:the_end".into(), 9, 9, 9)));
    assert_eq!(place("Gone"), None);
    // 一直查不到的，最多三次就留空；停止時還在等的也會記下來。
    window.link.send(&Ask::Command { id: 900, text: "fake join Nowhere".into() }).unwrap();
    window.link.send(&Ask::Command { id: 900, text: "fake log Nowhere 摔扁了".into() }).unwrap();
    window.line("Nowhere 摔扁了");
    window.ask(|id| Ask::Stop { id }).unwrap();
    server.wait();
    let last = read().pop().unwrap();
    assert_eq!((last.player.as_str(), last.place), ("Nowhere", None));
}

impl Server {
    fn configure(&self, change: impl FnOnce(&mut Config)) {
        let mut config = self.folder.config().unwrap();
        change(&mut config);
        self.folder.save(&config).unwrap();
    }

    fn count(&self, what: What) -> usize {
        self.events().iter().filter(|other| **other == what).count()
    }

    fn power(&self) -> Vec<String> {
        fs::read_to_string(self.dir.path().join("power.txt")).unwrap_or_default().lines().map(str::to_owned).collect()
    }
}

fn crash(window: &Window) {
    window.link.send(&Ask::Command { id: 900, text: "fake crash".into() }).unwrap();
}

/// P6-U10 第 3、7 條：依序重開，第 4 次不再試；主控台接著編號，待辦和期限都接得上。
#[test]
fn a_crash_restarts_up_to_three_times() {
    let mut server = Server::new("");
    server.configure(|config| config.restart = true);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    let first = server.java();
    let run = window.run;
    act(&mut window, Act::Ban { name: name("Soon"), reason: String::new(), until: Some(journal::now() + 2) }).unwrap();
    for round in 1..=3 {
        crash(&window);
        window.state(State::Waiting);
        assert!(!server.folder.run_file().exists());
        window.state(State::Running);
        assert_eq!(server.count(What::Started), round + 1);
        assert_ne!(server.java(), first);
    }
    server.recorded(|done| done.act == Kind::Pardon);
    // 同一條連線一直都在，編號沒有重新開始。
    assert_eq!(window.run, run);
    assert!(window.lines.windows(2).all(|pair| pair[1].0 == pair[0].0 + 1));
    crash(&window);
    server.wait();
    assert_eq!((server.count(What::Started), server.count(What::Crashed), server.events().last()), (4, 4, Some(&What::GaveUp)));
}

/// 第 3 條的後半：穩定一陣子之後重新計算。
#[test]
fn a_stable_server_starts_counting_again() {
    let mut server = Server::new("");
    server.configure(|config| config.restart = true);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    for _ in 0..2 {
        crash(&window);
        window.state(State::Waiting);
        window.state(State::Running);
    }
    std::thread::sleep(Duration::from_millis(3_200));
    for _ in 0..3 {
        crash(&window);
        window.state(State::Waiting);
        window.state(State::Running);
    }
    assert_eq!(server.count(What::GaveUp), 0);
}

/// 等著重開的時候世界不見了：沒有人在看，不能讓遊戲產生全新的世界。自己按「啟動」的照樣可以。
#[test]
fn a_restart_does_not_replace_a_missing_world() {
    let mut server = Server::new("");
    server.world(1);
    server.configure(|config| config.restart = true);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.ask(|id| Ask::Backup { id }).unwrap();
    server.event(What::BackedUp);
    window.idle();
    fs::rename(server.files().join("world"), server.files().join("搬走了")).unwrap();
    crash(&window);
    server.wait();
    assert_eq!(server.count(What::Started), 1);
    assert!(server.event(What::GaveUp).contains("「world」"));
    server.start();
    server.open().state(State::Running);
}

/// 第 4、8 條：自己停止的不重開；等待時可以不要重開，或現在就重開。預設不重開。
#[test]
fn only_real_crashes_restart() {
    for how in ["stop", "ask", "icon"] {
        let mut server = Server::new("");
        server.configure(|config| config.restart = true);
        server.keeper = Some(server.command().arg("tray").spawn().unwrap());
        let mut window = server.open();
        window.state(State::Running);
        match how {
            "stop" => window.command("stop").unwrap(),
            "ask" => window.ask(|id| Ask::Stop { id }).unwrap(),
            _ => _ = send(&server, tray::CHOOSE, tray::STOP, SOON),
        }
        server.wait();
        assert_eq!((server.count(What::Started), server.events().last()), (1, Some(&What::Stopped)), "{how}");
    }

    let mut server = Server::new("");
    server.configure(|config| config.restart = true);
    let mut command = server.command();
    server.keeper = Some(command.env(RESTART_ENV, "60000,60000,60000,60000").spawn().unwrap());
    let mut window = server.open();
    window.state(State::Running);
    assert!(window.ask(|id| Ask::Restart { id }).is_err());
    crash(&window);
    window.state(State::Waiting);
    assert!(window.status.last().unwrap().again > journal::now() + 30);
    assert!(window.command("say hi").is_err());
    window.ask(|id| Ask::Restart { id }).unwrap();
    window.state(State::Running);
    crash(&window);
    window.state(State::Waiting);
    window.ask(|id| Ask::Stop { id }).unwrap();
    assert!(server.wait() < Duration::from_secs(3));
    assert_eq!(server.count(What::Started), 2);
}

/// 記憶體爆掉。`told` 是有沒有說存檔失敗（1.20.6 沒有說）。
fn die(window: &Window, told: bool) {
    let text = if told { "fake die told" } else { "fake die quiet" };
    window.link.send(&Ask::Command { id: 900, text: text.into() }).unwrap();
}

impl Server {
    fn crashed(&self) -> Happened {
        journal::read::<Happened>(&self.folder.events()).into_iter().rfind(|event| event.what == What::Crashed).unwrap()
    }
}

/// 真的 1.20.6 和 26.4.1 記憶體爆掉之後都不會自己結束：要幫它結束，再照設定重開。
#[test]
fn a_dead_server_is_ended_and_restarted() {
    for told in [true, false] {
        let mut server = Server::new("");
        server.configure(|config| config.restart = true);
        server.start();
        let mut window = server.open();
        window.state(State::Running);
        let first = server.java();
        die(&window, told);
        window.state(State::Stopping);
        window.state(State::Waiting);
        assert!(!first.alive());
        window.state(State::Running);
        let crashed = server.crashed();
        assert_eq!(crashed.trouble, Some(Trouble::Heap));
        assert!(crashed.detail.contains("幫它結束"), "{}", crashed.detail);
        assert_eq!(crashed.detail.contains("存檔時發生錯誤"), told);
        assert!(fs::read_to_string(server.folder.last_lines()).unwrap().contains("OutOfMemoryError"));
    }
}

/// 卡住太久，遊戲自己結束。原版直接結束；Paper 照平常的方式關閉，看起來像有人停止它。
/// 句子和順序是用真的 26.4.1 卡住時看到的，後面跟著幾百行堆疊。
#[test]
fn a_hung_server_says_so_and_restarts() {
    const VANILLA: &str = "Considering it to be crashed, server will forcibly shutdown.";
    const PAPER: &str = "The server has stopped responding! This is (probably) not a Paper bug.";
    for (mode, said, closes, code) in [("", VANILLA, false, 1), ("paper", PAPER, true, 0), ("paper", PAPER, true, 1)] {
        let mut server = Server::new(mode);
        server.configure(|config| config.restart = true);
        server.start();
        let mut window = server.open();
        window.state(State::Running);
        let say = |text: &str| window.link.send(&Ask::Command { id: 900, text: format!("fake {text}") }).unwrap();
        say(&format!("error {said}"));
        (0..120).for_each(|line| say(&format!("raw \tat a.b(SourceFile:{line})")));
        if closes {
            say("log Stopping server");
        }
        say(&format!("exit {code}"));
        window.state(State::Waiting);
        window.state(State::Running);
        let crashed = server.crashed();
        assert_eq!((crashed.trouble, crashed.detail), (Some(Trouble::Hung), format!("結束代碼 {code}")), "{mode}");
        assert!(fs::read_to_string(server.folder.last_lines()).unwrap().contains(said), "畫面附的那幾行要看得到原因");
    }
}

/// 玩家用物品名稱的換行做得出假的一行。之後有人用 `/stop` 停止時，照樣是正常停止，不能重開。
#[test]
fn a_forged_hang_does_not_turn_a_stop_into_a_crash() {
    let mut server = Server::new("");
    server.configure(|config| config.restart = true);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.command("fake error Considering it to be crashed, server will forcibly shutdown.").unwrap();
    window.command("stop").unwrap();
    server.wait();
    assert_eq!((server.count(What::Started), server.events().last()), (1, Some(&What::Stopped)), "{:?}", server.events());
}

/// 不再回答，也沒有輸出，但是還在寫磁碟：可能是很大的世界還在存。寫完才能結束它。
#[test]
fn a_dead_server_that_is_still_writing_is_not_ended() {
    for told in [true, false] {
        let mut server = Server::new("");
        server.configure(|config| config.restart = true);
        // 電腦很忙時，寫檔的執行緒可能一兩秒分不到時間，所以耐心要比較久。
        server.keeper = Some(server.command().env(PATIENCE_ENV, "3000").spawn().unwrap());
        let mut window = server.open();
        window.state(State::Running);
        let java = server.java();
        window.command("fake write 6000").unwrap();
        let begin = Instant::now();
        die(&window, told);
        window.state(State::Waiting);
        assert!(begin.elapsed() >= Duration::from_secs(6), "{told} {:?}", begin.elapsed());
        assert!(!java.alive());
        window.state(State::Running);
    }
}

/// 沒有說存檔失敗，也沒有開自動重開：可能還在存檔，由使用者決定。使用者按過停止的，不再重開。
#[test]
fn a_dead_server_is_left_to_the_user() {
    let mut server = Server::new("");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    die(&window, false);
    window.until(|_, message| matches!(message, Tell::State(status) if status.stuck));
    std::thread::sleep(Duration::from_secs(4));
    assert!(server.java().alive());
    window.ask(|id| Ask::Kill { id, sure: true }).unwrap();
    server.wait();
    assert_eq!(server.events().last(), Some(&What::Crashed));
    assert!(server.crashed().detail.contains("由你強制結束"));

    let mut server = Server::new("");
    server.configure(|config| config.restart = true);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    die(&window, true);
    window.state(State::Stopping);
    window.ask(|id| Ask::Stop { id }).unwrap();
    server.wait();
    assert_eq!((server.events().last(), server.count(What::Started)), (Some(&What::Crashed), 1), "{:?}", server.events());
}

/// 玩家的話不算；模組說了一樣的錯誤、伺服器照樣在執行的，問一次就知道，不能把它結束。
#[test]
fn a_server_that_still_answers_is_not_dead() {
    let mut server = Server::new("");
    server.configure(|config| config.restart = true);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    let java = server.java();
    for text in ["<Alex> Encountered an unexpected exception", "Encountered an unexpected exception", "Exception stopping the server"] {
        window.command(&format!("fake log {text}")).unwrap();
    }
    window.command("fake error 別的錯誤").unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert!(window.status.iter().all(|status| status.state != State::Stopping));
    // 不等回覆：很快就會回到執行中，等的時候會把「關閉中」一起讀掉。
    for (id, text) in [(900, "Encountered an unexpected exception"), (901, "Exception stopping the server")] {
        window.link.send(&Ask::Command { id, text: format!("fake error {text}") }).unwrap();
    }
    window.state(State::Stopping);
    window.state(State::Running);
    std::thread::sleep(Duration::from_secs(5));
    assert!(java.alive());
    // 之後正常停止，不能還說是當掉。
    window.ask(|id| Ask::Stop { id }).unwrap();
    server.wait();
    assert_eq!(server.events(), [What::Started, What::Ready, What::Stopped]);
}

/// 啟動失敗時也有同一句，大多會自己結束。沒有結束的一樣幫它結束，原因照樣說得出來。
#[test]
fn a_failed_start_with_the_same_words_is_still_a_failed_start() {
    let line = |text: &str| format!("[12:00:00] [Server thread/ERROR]: {text}");
    let died = format!("{}|java.net.UnknownHostException: x|{}", line("Encountered an unexpected exception"), line("Exception stopping the server"));
    for stay in ["", " stay"] {
        let mut server = Server::new(&format!("fail:{}{stay}", died.replace(' ', "_")));
        server.start();
        server.wait();
        let last = journal::read::<Happened>(&server.folder.events()).pop().unwrap();
        assert_eq!((server.events(), last.trouble), (vec![What::Started, What::Failed], Some(Trouble::Address)));
    }
    // 模組說了一樣的錯誤，但是照樣啟動好了。
    let mut server = Server::new(&format!("start:500 say:{}", died.replace(' ', "_")));
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    std::thread::sleep(Duration::from_secs(4));
    assert_eq!(server.events(), [What::Started, What::Ready]);
    assert_eq!(window.status.last().unwrap().state, State::Running);
}

/// 伺服器當掉之後，它開的程式還占著輸出，等著重開時才說話：不能當成正在關閉，否則永遠不會重開，也停不掉。
#[test]
fn words_after_the_end_do_not_stop_the_restart() {
    let mut server = Server::new("");
    server.configure(|config| config.restart = true);
    let mut command = server.command();
    server.keeper = Some(command.env(RESTART_ENV, "2500,2500,2500,60000").spawn().unwrap());
    let mut window = server.open();
    window.state(State::Running);
    // 輸出沒有關掉時，保管程序等 2 秒就不等了。
    window.command("fake later 3000 要關門了").unwrap();
    crash(&window);
    window.state(State::Waiting);
    window.line("要關門了");
    assert_eq!(window.status.last().unwrap().state, State::Waiting);
    window.state(State::Running);
    assert_eq!(server.count(What::Started), 2);
}

/// 第 5 條：再試也不會好的，只啟動一次就停下；其他的照樣再試。
#[test]
fn hopeless_failures_are_not_repeated() {
    for (text, again) in [
        ("java.lang.UnsupportedClassVersionError", false), ("FAILED_TO_BIND_TO_PORT", false), ("Exception_reading_level.dat", false),
        ("You_need_to_agree_to_the_EULA", false), ("Incompatible_mods_found!", false), ("java.lang.OutOfMemoryError", true), ("不知道", true),
    ] {
        let mut server = Server::new("");
        server.configure(|config| config.restart = true);
        server.start();
        let mut window = server.open();
        window.state(State::Running);
        fs::write(server.files().join("fake.txt"), format!("fail:{text}")).unwrap();
        crash(&window);
        server.wait();
        assert_eq!((server.count(What::Failed), server.count(What::GaveUp)), (if again { 3 } else { 1 }, 1), "{text}");
    }
    // 一開始就啟動失敗：不是當掉，不重開。
    let mut server = Server::new("fail:x");
    server.configure(|config| config.restart = true);
    server.start();
    server.wait();
    assert_eq!(server.events(), [What::Started, What::Failed]);
}

/// 第 6 條：備份途中當掉，重開之後自動存檔是開著的，那次備份標示失敗。
#[test]
fn a_backup_interrupted_by_a_crash_is_marked() {
    let mut server = Server::new("");
    server.world(150);
    server.configure(|config| config.restart = true);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.ask(|id| Ask::Backup { id }).unwrap();
    server.packing();
    server.java().end().unwrap();
    window.state(State::Waiting);
    window.state(State::Running);
    let last = window.status.last().unwrap().clone();
    assert!(last.saving.is_none() && !last.autosave_off);
    assert_eq!((server.count(What::BackupFailed), server.zips().len()), (1, 0));
    // 大檔案只是為了讓第一次來不及做完。
    fs::remove_dir_all(server.files().join("world/region")).unwrap();
    window.ask(|id| Ask::Backup { id }).unwrap();
    server.event(What::BackedUp);
}

/// 第 1 條：三種設定在啟動、玩家進出、停止和當掉時，要求和取消的時機都正確。
#[test]
fn the_computer_stays_awake_only_when_asked() {
    for (awake, expected) in [
        (Awake::Off, &[][..]),
        (Awake::Players, &["on", "off", "on", "off"][..]),
        (Awake::Running, &["on", "off", "on", "off"][..]),
    ] {
        let mut server = Server::new("");
        server.configure(|config| (config.awake, config.restart) = (awake, true));
        server.start();
        let mut window = server.open();
        window.state(State::Running);
        window.command("fake join Alex").unwrap();
        window.players(&["Alex"]);
        window.command("fake leave Alex").unwrap();
        window.players(&[]);
        window.command("fake join Alex").unwrap();
        window.players(&["Alex"]);
        crash(&window);
        window.state(State::Waiting);
        window.state(State::Running);
        window.ask(|id| Ask::Stop { id }).unwrap();
        server.wait();
        let power = server.power();
        if awake == Awake::Running {
            // 最後一次由程序結束取消，不會寫進檔案。
            assert_eq!(power, ["on", "off", "on"]);
        } else {
            assert_eq!(power, expected, "{awake:?}");
        }
    }
}

/// P6-U9 第 3、5 條：執行中啟用、停用、調整順序；失敗時回到伺服器真正的狀態。
#[test]
fn data_packs_are_changed_while_running() {
    use anvilkit_server::packs::Act as Pack;
    let mut server = Server::new("");
    // `a.zip` 啟動時就已經啟用：等著要做的已經達成，不算失敗。
    let waiting = vec![Pack::Enable { name: name("a.zip") }, Pack::Enable { name: name("等著 的.zip") }, Pack::Enable { name: name("沒有這個.zip") }];
    players::set_pending_packs(&server.folder, waiting).unwrap();
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    assert!(server.event(What::ActFailed).contains("沒有這個.zip"));
    assert_eq!(server.count(What::ActFailed), 1);
    // 送出一個動作，傳回結果和伺服器真正啟用的清單。
    fn change(window: &mut Window, act: Pack) -> (Result<(), String>, Vec<String>) {
        let result = window.ask(|id| Ask::Pack { id, act });
        window.link.send(&Ask::Packs { id: 5_000 }).unwrap();
        let mut last = vec![];
        window.until(|_, message| {
            if let Tell::Packs { enabled } = message {
                last.clone_from(enabled);
            }
            matches!(message, Tell::Answer { id: 5_000, .. })
        });
        (result, last)
    }
    let mut check = |act: Pack, problem: Option<&str>, expected: &[&str]| {
        let (result, enabled) = change(&mut window, act.clone());
        assert_eq!(enabled, expected, "{act:?}");
        match problem {
            None => result.unwrap(),
            Some(problem) => assert!(result.unwrap_err().contains(problem), "{act:?}"),
        }
    };
    let (a, b) = ("file/a.zip", "file/等著 的.zip");
    check(Pack::Enable { name: name("c (1).zip") }, None, &["vanilla", a, b, "file/c (1).zip"]);
    check(Pack::Enable { name: name("a.zip") }, Some("已經啟用"), &["vanilla", a, b, "file/c (1).zip"]);
    check(Pack::Disable { name: name("c (1).zip") }, None, &["vanilla", a, b]);
    check(Pack::Disable { name: name("c (1).zip") }, Some("本來就沒有"), &["vanilla", a, b]);
    check(Pack::Move { name: name("等著 的.zip"), after: Some(name("vanilla")) }, None, &["vanilla", b, a]);
    check(Pack::Move { name: name("a.zip"), after: None }, None, &[a, "vanilla", b]);
    // 停用之後排不進去：照原來的方式再啟用，不會就這樣不見。
    check(Pack::Enable { name: name("不行.zip") }, None, &[a, "vanilla", b, "file/不行.zip"]);
    check(Pack::Move { name: name("不行.zip"), after: Some(name("vanilla")) }, Some("找不到這個資料包"), &[a, "vanilla", b, "file/不行.zip"]);
    // 說了「啟用」之後重新載入失敗：清單沒有變，不能說做好了。
    check(Pack::Enable { name: name("壞掉.zip") }, Some("重新載入失敗"), &[a, "vanilla", b, "file/不行.zip"]);
    let bad = window.ask(|id| Ask::Pack { id, act: Pack::Enable { name: name("b\" stop") } });
    assert!(bad.unwrap_err().contains("名稱"));
    assert!(players::pending_packs(&server.folder).is_empty());
}

/// Paper 把難度記在世界裡：在設定改了之後，下次啟動時送給三個維度，只送一次；別的世界不受影響。
#[test]
fn paper_gets_the_difficulty_by_command() {
    let save = |server: &Server| {
        let config = server.folder.config().unwrap();
        fs::write(server.files().join("server.properties"), "difficulty=easy\nlevel-name=world\n").unwrap();
        let changes = [("difficulty".to_owned(), "hard".to_owned())].into();
        anvilkit_server::settings::save(&Servers::new(&Home::at(server.dir.path())), &server.folder, &config, &changes, None).unwrap();
    };
    let run = |server: &mut Server| {
        server.start();
        let mut window = server.open();
        window.state(State::Running);
        window.command("end").unwrap();
        window.line("收到：end");
        std::thread::sleep(Duration::from_millis(300));
        window.ask(|id| Ask::Stop { id }).unwrap();
        server.wait();
        fs::read_to_string(server.files().join("difficulty.txt")).unwrap_or_default()
    };
    let mut server = Server::new("paper");
    save(&server);
    // 切換到別的世界時不送。
    fs::write(server.files().join("server.properties"), "difficulty=hard\nlevel-name=other\n").unwrap();
    assert_eq!(run(&mut server), "");
    fs::write(server.files().join("server.properties"), "difficulty=hard\nlevel-name=world\n").unwrap();
    let sent = ["overworld", "the_nether", "the_end"].map(|name| format!("minecraft:{name} run difficulty hard\n")).concat();
    assert_eq!(run(&mut server), sent);
    assert!(players::pending_difficulty(&server.folder).is_none());
    assert_eq!(run(&mut server), sent, "只送一次");
    // 原版每次啟動都照設定檔，不必送。
    let mut server = Server::new("");
    save(&server);
    assert_eq!(run(&mut server), "");
}

/// P6-U8 第 4、5 條：送到的內容正確；不能送的都不送，並說明原因。
#[test]
fn made_commands_reach_the_player() {
    let mut server = Server::new("online:Alex");
    server.start();
    let mut window = server.open();
    window.players(&["Alex"]);
    let file = server.files().join("delivered.txt");
    let mut send = |command: &str, version: &str, to: Option<&str>| {
        let _ = fs::remove_file(&file);
        let result = window.ask(|id| Ask::Deliver { id, command: command.into(), version: version.into(), to: to.map(str::to_owned) });
        (result, fs::read_to_string(&file).unwrap_or_default())
    };
    let ok = "1.21.11";
    let item = "/give @p minecraft:stone[custom_name='神 \"劍\" 😀'] 2";
    assert_eq!(send(item, ok, Some("Alex")), (Ok(()), "give Alex minecraft:stone[custom_name='神 \"劍\" 😀'] 2".into()));
    assert_eq!(send(item, ok, None).1, "give @a minecraft:stone[custom_name='神 \"劍\" 😀'] 2");
    assert_eq!(send("/summon minecraft:villager ~ ~ ~ {}", ok, Some("Alex")).1, "execute at Alex run summon minecraft:villager ~ ~ ~ {}");
    assert_eq!(send("/setblock ~ ~ ~2 minecraft:spawner", ok, Some("Alex")).1, "execute at Alex run setblock ~ ~ ~2 minecraft:spawner");
    for (command, version, to, reason) in [
        (item, "1.21.1", Some("Alex"), "同一個版本"),
        (item, ok, Some("Steve"), "不在線上"),
        ("/op Alex", ok, Some("Alex"), "只能送出"),
        ("/summon a", ok, None, "請選一位玩家"),
    ] {
        let (result, sent) = send(command, version, to);
        assert!(result.unwrap_err().contains(reason) && sent.is_empty(), "{command}");
    }
    // 送出去了，但是伺服器看不懂：從「指出錯在哪裡」的那一行看出來，不必等到逾時。
    let begin = Instant::now();
    assert!(send("/give @p 寫錯", ok, Some("Alex")).0.unwrap_err().contains("看不懂"));
    assert!(begin.elapsed() < Duration::from_secs(5));
    window.command("fake leave Alex").unwrap();
    window.players(&[]);
    let nobody = window.ask(|id| Ask::Deliver { id, command: item.into(), version: ok.into(), to: None });
    assert!(nobody.unwrap_err().contains("沒有人在線上"));
    assert!(server.history().iter().any(|done| done.act == Kind::Deliver && done.who == "Alex"));
}

/// P6-J1 第 1 條：連續執行 8 小時，保管程序的記憶體增加不到 5 MB，主控台與排程正常。平常不跑：
/// `ANVILKIT_SOAK_HOURS=8 cargo test -p anvilkit-server --test keeper hours -- --ignored --nocapture`。
#[test]
#[ignore = "要很久"]
fn hours_of_output_do_not_add_up() {
    let hours: f64 = std::env::var("ANVILKIT_SOAK_HOURS").ok().and_then(|hours| hours.parse().ok()).unwrap_or(8.0);
    let mut server = Server::new("");
    server.world(8);
    server.configure(|config| {
        config.backup.every = anvilkit_server::folder::Every::Hours;
        config.backup.keep = 3;
    });
    server.start();
    let keeper = Identity::of(server.keeper.as_ref().unwrap()).unwrap();
    let mut window = server.open();
    window.state(State::Running);
    let memory = || anvilkit_server::usage::read(keeper).unwrap().memory;
    let begin = Instant::now();
    let (mut first, mut most, mut round, mut reported) = (0, 0, 0u64, 0);
    while begin.elapsed().as_secs_f64() < hours * 3_600.0 {
        round += 1;
        // 每 5 秒 200 行，也有人進出。視窗每一分鐘關掉重開一次。
        window.command("fake flood 200").unwrap();
        window.command("fake join Alex").unwrap();
        window.command("fake leave Alex").unwrap();
        let mark = format!("end of {round}");
        window.command(&mark).unwrap();
        window.line(&format!("收到：{mark}"));
        let numbers: Vec<u64> = window.lines.iter().map(|(number, _)| *number).collect();
        assert!(numbers.windows(2).all(|pair| pair[1] == pair[0] + 1), "主控台少了行");
        let (run, last) = (window.run, *numbers.last().unwrap());
        window.lines.drain(..window.lines.len() - 1);
        window.status.drain(..window.status.len() - 1);
        if round.is_multiple_of(12) {
            window.link.close();
            window = server.open_after(run, last);
            window.state(State::Running);
        }
        std::thread::sleep(Duration::from_secs(5));
        // 暖機 10 分鐘之後的當作起點；時間很短時用十分之一。
        let warm = (hours * 360.0).min(600.0);
        if begin.elapsed().as_secs_f64() > warm {
            if first == 0 {
                first = memory();
            }
            most = most.max(memory());
        }
        let minutes = begin.elapsed().as_secs() / 60;
        if minutes >= reported + 15 {
            reported = minutes;
            println!("{minutes} 分鐘：{last} 行，{:.2} MB，{} 份備份", memory() as f64 / 1e6, server.count(What::BackedUp));
            assert!(server.count(What::BackedUp) as u64 >= minutes / 60, "排定的備份停了");
        }
    }
    let grown = most.saturating_sub(first);
    println!("{hours} 小時：起點 {:.2} MB，最多 {:.2} MB，{} 次排定的備份", first as f64 / 1e6, most as f64 / 1e6, server.count(What::BackedUp));
    assert!(grown < 5_000_000, "增加了 {grown} 位元組");
    // 第一次有人進來時一次，之後每小時一次。
    assert!(server.count(What::BackedUp) as f64 >= hours.floor(), "排定的備份少了");
    assert_eq!(server.count(What::BackupFailed), 0);
    window.ask(|id| Ask::Stop { id }).unwrap();
    server.wait();
}

impl Window {
    /// 和 `until` 相同，但是等久一點。
    fn wait_for(&mut self, seconds: u64, mut done: impl FnMut(&Self, &Tell) -> bool) -> Tell {
        let deadline = Instant::now() + Duration::from_secs(seconds);
        loop {
            let message = self.told.recv_timeout(deadline.saturating_duration_since(Instant::now())).expect("等不到");
            match &message {
                Tell::State(status) => self.status.push(status.clone()),
                Tell::Lines { lines } => self.lines.extend(lines.iter().map(|line| (line.number, line.text.clone()))),
                _ => {}
            }
            if done(self, &message) { return message; }
        }
    }

    fn slow_act(&mut self, act: Act) -> Option<String> {
        self.asked += 1;
        let asked = self.asked;
        self.link.send(&Ask::Player { id: asked, act }).unwrap();
        match self.wait_for(30, |_, message| matches!(message, Tell::Answer { id, .. } if *id == asked)) {
            Tell::Answer { error, .. } => error,
            _ => None,
        }
    }
}

#[test]
fn joining_during_a_backup_counts() {
    let mut server = Server::new("");
    server.world(150);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.ask(|id| Ask::Backup { id }).unwrap();
    server.packing();
    window.command("fake join Alex").unwrap();
    window.players(&["Alex"]);
    assert!(window.status.last().unwrap().saving.is_some(), "太快了，沒有測到");
    server.event(What::BackedUp);
    window.idle();
    assert!(backup::book(&server.folder).dirty, "之後不會再自動備份");
}

#[test]
fn stopping_from_the_game_is_not_a_crash() {
    let mut server = Server::new("");
    server.configure(|config| config.restart = true);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.command("fake log [Alex: 要關門了]").unwrap();
    crash(&window);
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!((server.count(What::Started), server.count(What::Crashed)), (1, 0), "{:?}", server.events());
}

/// 地圖關掉 `logAdminCommands`，或外掛自己關閉伺服器時，主控台只有固定的「Stopping server」。
/// 一樣是正常停止，不能當成當掉又自己開起來；這一句是假的時候也看得出來。
fn a_stop_without_the_sentence_is_still_a_stop(core: &str) {
    let mut server = Server::new(core);
    server.configure(|config| config.restart = true);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.command("fake log <Alex> Stopping server").unwrap();
    window.command("fake log Stopping server").unwrap();
    window.state(State::Stopping);
    window.state(State::Running);
    window.command("fake log Stopping server").unwrap();
    window.command("fake log Saving players").unwrap();
    window.link.send(&Ask::Command { id: 900, text: "fake exit 0".into() }).unwrap();
    server.wait();
    let last = journal::read::<Happened>(&server.folder.events()).pop().unwrap();
    assert_eq!((last.what, server.count(What::Started)), (What::Stopped, 1), "{:?}", server.events());
    assert!(last.detail.contains("外掛"), "{}", last.detail);
}

/// 同步資料夾裡已經有同名的檔案，要先讀它，所以會一直卡在那裡：要等它的話，永遠不會發現當掉。
/// 不限制幾秒內：事件和主控台最後幾行要先寫進磁碟，電腦很忙時量到的是磁碟快慢。
#[test]
fn a_crash_while_copying_to_the_cloud_restarts_at_once() {
    let mut server = Server::new("");
    server.world(1);
    let cloud = server.dir.path().join("雲端");
    let into = cloud.join(&server.folder.id);
    fs::create_dir_all(&into).unwrap();
    let config = server.folder.config().unwrap();
    let place = server.dir.path().join("備份");
    let saved =
        backup::save(&server.folder, &config, "world", true, false, &place, &Default::default(), &|_, _| {}).unwrap();
    fs::write(into.join(&saved.file), "另一台電腦的").unwrap();
    let _stuck = Stuck::on(&into.join(&saved.file));
    server.configure(|config| {
        config.restart = true;
        config.backup.to = anvilkit_server::folder::Place::CloudFolder;
        config.backup.cloud_folder = Some(cloud.clone());
    });
    server.start();
    let mut window = server.open();
    window
        .until(|window, _| window.status.last().is_some_and(|status| status.state == State::Running && status.sending));
    crash(&window);
    window.until(|_, message| matches!(message, Tell::State(status) if status.state == State::Waiting));
    assert!(window.status.last().unwrap().sending, "已經不在放了，沒有測到");
}

#[test]
fn a_late_reply_is_not_for_the_next_order() {
    let mut server = Server::new("");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    std::thread::sleep(Duration::from_millis(500));
    window.command("fake pause 11000").unwrap();
    assert!(window.slow_act(Act::Allow { name: name("Alex") }).is_some());
    let second = window.slow_act(Act::Allow { name: name("Nobody") });
    assert!(second.is_some(), "沒有這個人，卻回報成功");
}

#[test]
fn save_on_is_not_piled_up() {
    let mut server = Server::new("");
    server.world(1);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.command("fake mute").unwrap();
    window.ask(|id| Ask::Backup { id }).unwrap();
    window.wait_for(40, |window, _| window.status.last().is_some_and(|status| status.autosave_off));
    std::thread::sleep(Duration::from_secs(15));
    window.command("fake speak").unwrap();
    window.wait_for(20, |window, _| window.status.last().is_some_and(|status| !status.autosave_off));
    std::thread::sleep(Duration::from_secs(8));
    window.drain();
    let count = window.lines.iter().filter(|(_, line)| line.contains("可以存了")).count();
    assert!(count <= 2, "送了 {count} 次");
}

/// 備份的指令還沒有回覆時停止：`stop` 馬上就送出去，從這時開始計時。
#[test]
fn killing_is_not_offered_right_after_stop() {
    let mut server = Server::new("deaf");
    server.world(1);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.command("fake mute").unwrap();
    window.ask(|id| Ask::Backup { id }).unwrap();
    std::thread::sleep(Duration::from_millis(700));
    window.ask(|id| Ask::Stop { id }).unwrap();
    window.idle();
    assert_eq!(window.status.last().unwrap().state, State::Stopping);
    assert!(!window.status.last().unwrap().stuck, "剛送出 stop 就能強制結束");
    window.until(|_, message| matches!(message, Tell::State(status) if status.stuck));
}

#[test]
fn players_in_a_team_are_seen() {
    let mut server = Server::new("");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.command("fake online Alex").unwrap();
    window.command("fake log 歡迎 [紅] Alex 光臨").unwrap();
    window.players(&["Alex"]);
    assert!(backup::book(&server.folder).dirty, "不會自動備份");
    window.command("fake log [紅] Alex 摔扁了").unwrap();
    window.command("fake online Steve").unwrap();
    window.command("fake log [紅] Alex 回家了").unwrap();
    window.players(&["Steve"]);
}

#[test]
fn a_later_ban_is_not_lifted() {
    let mut server = Server::new("");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    act(&mut window, Act::Ban { name: name("Soon"), reason: String::new(), until: Some(journal::now() + 5) }).unwrap();
    window.command("pardon Soon").unwrap();
    std::thread::sleep(Duration::from_millis(1_500));
    window.command("ban Soon").unwrap();
    std::thread::sleep(Duration::from_secs(7));
    assert_eq!(names(&server.lists().banned), ["Soon"], "永久封鎖被解除了");
}

#[test]
fn an_ended_ban_is_forgotten() {
    let mut server = Server::new("");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    act(&mut window, Act::Ban { name: name("Soon"), reason: String::new(), until: Some(journal::now() + 3) }).unwrap();
    window.command("pardon Soon").unwrap();
    std::thread::sleep(Duration::from_secs(6));
    let failed = server.history().iter().filter(|done| done.act == Kind::Pardon && !done.problem.is_empty()).count();
    assert_eq!(failed, 0, "記了失敗，而且每 30 秒再記一次");
}

#[test]
fn chat_does_not_answer_for_the_server() {
    let mut server = Server::new("");
    server.world(1);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    std::thread::sleep(Duration::from_millis(500));
    window.command("fake mute").unwrap();
    window.ask(|id| Ask::Backup { id }).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    window.command("fake log <Alex> 哈<--[這裡]").unwrap();
    std::thread::sleep(Duration::from_secs(2));
    window.command("fake log <Alex> 哈<--[這裡]").unwrap();
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(server.count(What::BackupFailed), 0, "{:?}", server.event(What::BackupFailed));
}

/// 雲端資料夾裡已經放好幾份。
fn zips(place: &Path) -> usize {
    let one = |path: PathBuf| if path.is_dir() { zips(&path) } else { usize::from(path.extension().is_some_and(|kind| kind == "zip")) };
    fs::read_dir(place).unwrap().flatten().map(|entry| one(entry.path())).sum()
}

impl Server {
    /// 扮演視窗按「啟動」，傳回它說的原因；空的是說啟動了。
    fn press_start(&self) -> String {
        self.press(self.command())
    }

    /// 和 [`Self::press_start`] 相同，環境變數用 `command` 的。
    fn press(&self, command: Command) -> String {
        use std::io::{BufRead, Read, Write};
        let mut child = Command::new(env!("CARGO_BIN_EXE_test-keeper"))
            .args(["window", &self.folder.id])
            .envs(command.get_envs().filter_map(|(key, value)| Some((key, value?))))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(b"\n").unwrap();
        let mut said = String::new();
        std::io::BufReader::new(child.stdout.take().unwrap()).read_line(&mut said).unwrap();
        if said.is_empty() {
            child.stderr.take().unwrap().read_to_string(&mut said).unwrap();
        } else {
            said.clear();
        }
        let _ = child.kill();
        let _ = child.wait();
        said
    }

    /// 有人玩過，而且早就該自動備份了。
    fn overdue(&self) {
        self.configure(|config| config.backup.every = anvilkit_server::folder::Every::Hours);
        backup::change(&self.folder, |book| (book.dirty, book.last) = (true, journal::now() - 100_000)).unwrap();
    }

    fn history_elsewhere(&self) -> Vec<Done> {
        self.history().into_iter().filter(|done| !done.here).collect()
    }
}

#[test]
fn the_window_connects_during_the_first_backup() {
    let mut server = Server::new("");
    server.world(150);
    server.overdue();
    server.start();
    let mut window = server.open();
    window.wait_for(60, |_, message| matches!(message, Tell::State(_)));
    assert_eq!(server.count(What::BackedUp), 0, "備份做完之前都看不到狀態，也不能停止");
}

/// 補做備份時可以停止：不啟動伺服器，下次再補做。
#[test]
fn the_first_backup_can_be_stopped() {
    let mut server = Server::new("");
    server.world(60);
    server.overdue();
    server.start();
    let mut window = server.open();
    window.until(|window, _| window.status.last().is_some_and(|status| status.saving.is_some()));
    assert!(window.command("say hi").is_err());
    window.ask(|id| Ask::Stop { id }).unwrap();
    assert!(server.wait() < Duration::from_secs(5));
    assert_eq!(server.events(), [What::BackupFailed, What::Stopped]);
    assert!(!ran(&server.files()) && server.zips().is_empty());
    server.start();
    server.event(What::BackedUp);
    server.event(What::Ready);
}

/// 補做備份時不小心改壞了：啟動不了的原因寫進事件，保管程序也會結束。
#[test]
fn a_failure_after_the_first_backup_is_recorded() {
    let mut server = Server::new("");
    server.world(60);
    server.overdue();
    server.start();
    let mut window = server.open();
    window.until(|window, _| window.status.last().is_some_and(|status| status.saving.is_some()));
    fs::write(server.files().join("server.jar"), "壞掉").unwrap();
    assert!(server.event(What::Refused).contains("jar"));
    server.wait();
}

/// 伺服器停止後還在放上雲端：這時要關機就不等了，下次啟動再放。
#[test]
fn leaving_windows_does_not_wait_for_the_cloud() {
    use windows_sys::Win32::UI::WindowsAndMessaging::WM_QUERYENDSESSION;
    let mut server = Server::new("");
    server.world(100);
    let cloud = server.dir.path().join("雲端");
    fs::create_dir_all(&cloud).unwrap();
    server.configure(|config| {
        config.backup.to = anvilkit_server::folder::Place::CloudFolder;
        config.backup.cloud_folder = Some(cloud.clone());
    });
    server.keeper = Some(server.command().arg("tray").spawn().unwrap());
    let mut window = server.open();
    window.state(State::Running);
    window.ask(|id| Ask::Backup { id }).unwrap();
    server.event(What::BackedUp);
    window.ask(|id| Ask::Stop { id }).unwrap();
    server.event(What::Stopped);
    assert_eq!(zips(&cloud), 0, "太快了，沒有測到");
    window.until(|window, _| window.status.last().is_some_and(|status| status.state == State::Stopping && status.sending));
    assert_eq!(send(&server, WM_QUERYENDSESSION, 0, SOON), Some(1));
    assert!(server.wait() < Duration::from_secs(4));
    assert_eq!((zips(&cloud), server.count(What::CloudFailed)), (0, 0));
}

#[test]
fn the_reason_is_right_after_many_events() {
    let server = Server::new("");
    let event = serde_json::to_string(&Happened { time: 1, what: What::Ready, detail: String::new(), trouble: None, mods: vec![] }).unwrap();
    fs::write(server.folder.events(), format!("{event}\n").repeat(1_000)).unwrap();
    fs::write(server.files().join("eula.txt"), "eula=false\n").unwrap();
    let reason = server.press_start();
    assert!(reason.contains("EULA"), "{reason}");
}

#[test]
fn a_finished_backup_is_reported_when_the_server_ends() {
    let mut server = Server::new("");
    server.world(15);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.ask(|id| Ask::Backup { id }).unwrap();
    window.line("存好了");
    window.command("fake mute").unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while backup::book(&server.folder).saved.is_empty() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(500));
    crash(&window);
    server.wait();
    assert_eq!((server.count(What::BackedUp), server.count(What::BackupFailed)), (1, 0), "{:?}", server.events());
}

#[test]
fn waiting_copies_are_sent_after_the_start() {
    let mut server = Server::new("");
    server.world(1);
    let cloud = server.dir.path().join("雲端");
    server.configure(|config| {
        config.backup.to = anvilkit_server::folder::Place::CloudFolder;
        config.backup.cloud_folder = Some(cloud.clone());
    });
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.ask(|id| Ask::Backup { id }).unwrap();
    server.event(What::CloudFailed);
    window.ask(|id| Ask::Stop { id }).unwrap();
    server.wait();
    // 資料夾還是不在：繼續說有一份沒放上去。
    server.start();
    let mut window = server.open();
    window.until(|window, _| window.status.last().is_some_and(|status| status.not_in_cloud == 1));
    window.ask(|id| Ask::Stop { id }).unwrap();
    server.wait();
    fs::create_dir_all(&cloud).unwrap();
    server.start();
    server.open().state(State::Running);
    std::thread::sleep(Duration::from_secs(5));
    assert_eq!(zips(&cloud), 1, "啟動後沒有再試");
}

/// 等到設定檔裡有這幾行。
fn settled(file: &Path, lines: [&str; 2]) {
    let begin = Instant::now();
    loop {
        let text = fs::read_to_string(file).unwrap_or_default();
        if lines.iter().all(|line| text.lines().any(|other| other == *line)) {
            return;
        }
        assert!(begin.elapsed() < Duration::from_secs(10), "{text}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// 遊戲寫檔時先清空、再寫入。每秒一次的檢查剛好讀到空的：不能當成設定都清掉了，之後就放不回去。
#[test]
fn saved_settings_survive_a_half_written_file() {
    let mut server = Server::new("");
    let file = server.files().join("server.properties");
    fs::write(&file, "max-players=20\nwhite-list=false\n").unwrap();
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    server.save_settings(&[("max-players", "50")]);
    std::thread::sleep(Duration::from_millis(1_300));
    fs::write(&file, "").unwrap();
    std::thread::sleep(Duration::from_millis(1_300));
    fs::write(&file, by_game("max-players=20\nwhite-list=true\n")).unwrap();
    window.command("fake log [Alex: 開始檢查]").unwrap();
    settled(&file, ["max-players=50", "white-list=true"]);
}

/// 遊戲寫的設定檔。每次寫檔，開頭都有這兩行，AnvilKit 看時間就知道是遊戲寫的。
fn by_game(text: &str) -> String {
    format!("#Minecraft server properties\n#{:?}\n{text}", std::time::SystemTime::now())
}

#[test]
fn saved_settings_survive_the_whitelist_switch() {
    let mut server = Server::new("");
    let file = server.files().join("server.properties");
    fs::write(&file, "max-players=20\nwhite-list=false\n").unwrap();
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    let changes = [("max-players".to_owned(), "50".to_owned())].into();
    let servers = Servers::new(&Home::at(server.dir.path()));
    anvilkit_server::settings::save(&servers, &server.folder, &server.folder.config().unwrap(), &changes, None).unwrap();
    act(&mut window, Act::Gate { on: true }).unwrap();
    settled(&file, ["max-players=50", "white-list=true"]);
    std::thread::sleep(Duration::from_millis(1_500));
    settled(&file, ["max-players=50", "white-list=true"]);
    // 在主控台打，或玩家在遊戲裡打，也一樣。
    window.command("whitelist off").unwrap();
    settled(&file, ["max-players=50", "white-list=false"]);
    fs::write(&file, by_game("max-players=20\nwhite-list=true\n")).unwrap();
    window.command("fake log [Alex: 開始檢查]").unwrap();
    settled(&file, ["max-players=50", "white-list=true"]);
}

impl Server {
    fn save_settings(&self, changes: &[(&str, &str)]) {
        let servers = Servers::new(&Home::at(self.dir.path()));
        let changes = changes.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())).collect();
        settings::save(&servers, &self.folder, &self.folder.config().unwrap(), &changes, None).unwrap();
    }
}

/// 遊戲裡的 `/setidletimeout` 也會把啟動時的整份設定寫回去；在遊戲裡打、在主控台打都一樣。
#[test]
fn saved_settings_survive_the_idle_timeout_command() {
    let mut server = Server::new("");
    let file = server.files().join("server.properties");
    fs::write(&file, "motd=舊的\nplayer-idle-timeout=0\nwhite-list=false\n").unwrap();
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    server.save_settings(&[("motd", "新的")]);
    window.command("setidletimeout 30").unwrap();
    window.line("30 分鐘沒動就請出去");
    settled(&file, ["motd=新的", "player-idle-timeout=30"]);
    fs::write(&file, by_game("motd=舊的\nplayer-idle-timeout=5\nwhite-list=false\n")).unwrap();
    window.command("fake log [Alex: 5 分鐘沒動就請出去]").unwrap();
    settled(&file, ["motd=新的", "player-idle-timeout=5"]);
    // 設定頁說的「目前用的」要跟著換。
    let begin = Instant::now();
    while settings::running(&server.folder)["player-idle-timeout"] != "5" {
        assert!(begin.elapsed() < SOON, "{:?}", settings::running(&server.folder));
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(settings::running(&server.folder)["motd"], "舊的");
}

/// 存好設定時，同步軟體剛好占著檔案：不能當成沒有設定，之後打開白名單就全部變回舊的。
#[test]
fn saved_settings_survive_a_busy_file() {
    use std::os::windows::fs::OpenOptionsExt;
    let mut server = Server::new("");
    let file = server.files().join("server.properties");
    fs::write(&file, "motd=舊的\nwhite-list=false\n").unwrap();
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    std::thread::sleep(Duration::from_millis(1_200));
    server.save_settings(&[("motd", "新的")]);
    let busy = fs::File::options().read(true).share_mode(0).open(&file).unwrap();
    std::thread::sleep(Duration::from_millis(1_500));
    drop(busy);
    act(&mut window, Act::Gate { on: true }).unwrap();
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("motd=新的") && text.contains("white-list=true"), "{text}");
}

/// 在設定頁關掉白名單，還沒重新啟動就反悔。伺服器說本來就開著，不會寫檔，下次啟動卻要照按的。
#[test]
fn a_whitelist_opened_again_stays_open_after_a_restart() {
    let mut server = Server::new("");
    let file = server.files().join("server.properties");
    fs::write(&file, "motd=a\nwhite-list=true\n").unwrap();
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    server.save_settings(&[("white-list", "false"), ("motd", "b")]);
    act(&mut window, Act::Gate { on: true }).unwrap();
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("white-list=true") && text.contains("motd=b"), "{text}");
    // 玩家可以讓主控台多出一整行假的，不能憑這一句就關掉。
    window.command("fake log 不檢查了").unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!((fs::read_to_string(&file).unwrap(), settings::running(&server.folder)["white-list"].as_str()), (text, "true"));
    // 在遊戲裡關掉的看得到現在的樣子，也找得到是誰做的。
    let before = window.status.last().unwrap().lists;
    window.command("whitelist off").unwrap();
    window.until(|window, _| window.status.last().is_some_and(|status| status.lists > before));
    assert_eq!(settings::running(&server.folder)["white-list"], "false");
    server.recorded(|done| (done.act, done.here) == (Kind::GateOff, false));
    let done: Vec<_> = server.history().into_iter().map(|done| (done.act, done.here)).collect();
    assert_eq!(done, [(Kind::GateOn, true), (Kind::GateOff, false)]);
}

#[test]
fn lists_saved_by_notepad_are_readable() {
    let server = Server::new("");
    let row = r#"[{"uuid":"00000000-0000-0000-0000-000000000001","name":"Alex"}]"#;
    fs::write(server.files().join("banned-players.json"), format!("\u{feff}{row}")).unwrap();
    let lists = server.lists();
    assert!(lists.broken.is_empty(), "{:?}", lists.broken);
    assert_eq!(names(&lists.banned), ["Alex"]);
    assert!(players::offline(&server.folder, &server.folder.config().unwrap(), &Act::Pardon { name: name("Alex") }).unwrap());
    assert!(server.lists().banned.is_empty());
    // 啟動前的檢查也讀得懂。
    fs::write(server.files().join("banned-players.json"), format!("\u{feff}{row}")).unwrap();
    let home = Home::at(server.dir.path());
    let problems = format!("{:?}", anvilkit_server::check::check(&home, &server.folder, &server.folder.config().unwrap()));
    assert!(!problems.contains("banned-players.json"), "{problems}");
}

#[test]
fn reasons_do_not_select_players() {
    let reason = || name("申訴請找 @admin");
    for act in [
        Act::Ban { name: name("Alex"), reason: reason(), until: None },
        Act::BanIp { target: name("1.2.3.4"), reason: reason() },
        Act::Kick { name: name("Alex"), reason: reason() },
    ] {
        assert!(act.check().is_err() || !act.command().unwrap().0.contains("@a"), "{act:?}");
    }
}

#[test]
fn numbers_are_saved_without_spaces() {
    let server = Server::new("");
    let file = server.files().join("server.properties");
    fs::write(&file, "server-port=25565\n").unwrap();
    let changes = [("server-port".to_owned(), " 25570 ".to_owned())].into();
    let servers = Servers::new(&Home::at(server.dir.path()));
    anvilkit_server::settings::save(&servers, &server.folder, &server.folder.config().unwrap(), &changes, None).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "server-port=25570\n");
}

/// 伺服器已經寫進檔案、還沒回答時，剛好輪到每秒一次的檢查：不能當成別人做的，多記一筆。
#[test]
fn our_own_acts_are_recorded_once_even_when_the_answer_is_late() {
    let mut server = Server::new("lag");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    std::thread::sleep(Duration::from_millis(1_200));
    for made in [
        Act::BanIp { target: name("Alex"), reason: String::new() },
        Act::Ban { name: name("Steve"), reason: String::new(), until: None },
        Act::Allow { name: name("Efe") },
    ] {
        act(&mut window, made).unwrap();
    }
    std::thread::sleep(Duration::from_millis(1_500));
    let done: Vec<_> = server.history().iter().map(|done| (done.act, done.here)).collect();
    assert_eq!(done, [(Kind::BanIp, true), (Kind::Ban, true), (Kind::Allow, true)], "{:?}", server.history());
}

#[test]
fn banning_an_address_by_name_is_recorded_once() {
    let mut server = Server::new("");
    fs::write(server.files().join("banned-ips.json"), "[]").unwrap();
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    std::thread::sleep(Duration::from_millis(1_200));
    act(&mut window, Act::BanIp { target: name("Alex"), reason: String::new() }).unwrap();
    std::thread::sleep(Duration::from_millis(2_500));
    let count = server.history().iter().filter(|done| done.act == Kind::BanIp).count();
    assert_eq!(count, 1, "{:?}", server.history());
}

#[test]
fn packs_move_behind_built_in_ones() {
    let act = anvilkit_server::packs::Act::Move { name: name("b.zip"), after: Some(name("minecart_improvements")) };
    assert_eq!(act.commands()[1], "datapack enable \"file/b.zip\" after \"minecart_improvements\"");
}

/// 64 行合成一則訊息；控制字元跳脫之後變成 6 倍，超過管道的上限，視窗會一直斷線。
#[test]
fn wide_lines_do_not_cut_the_window_off() {
    let mut server = Server::new("");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.link.send(&Ask::Command { id: 900, text: "fake wide 300".into() }).unwrap();
    std::thread::sleep(Duration::from_secs(1));
    // 斷線之後重新連上，也要看得到。
    let mut again = server.open();
    again.link.send(&Ask::Command { id: 901, text: "after".into() }).unwrap();
    again.line("收到：after");
    window.line("收到：after");
}

/// 地圖的指令方塊用 `say` 印得出很長、又有很多「: 」和「]」的一行。不能一直比對，否則連停止都沒有反應。
#[test]
fn a_long_announcement_does_not_block_the_keeper() {
    let mut server = Server::new("");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    let line = format!("[Server] {}{}x", "a: ".repeat(2_000), "]".repeat(4_000));
    let lines = vec![line.as_str(); 20].join("|[12:00:00] [Server thread/INFO]: ");
    window.link.send(&Ask::Command { id: 900, text: format!("fake split {lines}") }).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let begin = Instant::now();
    window.ask(|id| Ask::Stop { id }).unwrap();
    assert!(begin.elapsed() < Duration::from_secs(3), "{:?} 之後才有反應", begin.elapsed());
}

/// 物品名稱裡有換行時，玩家可以讓主控台多出一整行假的系統訊息。
#[test]
fn a_forged_stop_does_not_block_the_real_one() {
    let mut server = Server::new("");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.command("fake split Alex 被 Bob 打倒，用的是 [|[12:00:00] [Server thread/INFO]: 要關門了").unwrap();
    std::thread::sleep(Duration::from_millis(500));
    window.ask(|id| Ask::Stop { id }).unwrap();
    server.wait();
}

/// 伺服器還會回答，就知道剛才說要關閉的是假的。
#[test]
fn a_forged_stop_is_noticed() {
    let mut server = Server::new("");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.command("fake log 要關門了").unwrap();
    window.state(State::Stopping);
    window.state(State::Running);
    assert!(!window.status.last().unwrap().stuck);
}

/// Paper 把玩家打的每個指令寫進主控台，開頭不是 `<`、`[` 或 `* `，也不需要權限。
#[test]
fn commands_typed_by_players_do_not_answer() {
    let mut server = Server::new("paper");
    server.world(1);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    std::thread::sleep(Duration::from_millis(500));
    window.command("fake mute").unwrap();
    window.ask(|id| Ask::Backup { id }).unwrap();
    for _ in 0..2 {
        std::thread::sleep(Duration::from_secs(1));
        window.command("fake log Alex issued server command: /save-off<--[這裡]").unwrap();
    }
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(server.count(What::BackupFailed), 0, "{:?}", server.event(What::BackupFailed));
}

#[test]
fn a_slowly_confirmed_ban_still_ends() {
    let mut server = Server::new("");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    std::thread::sleep(Duration::from_millis(500));
    window.command("fake pause 11000").unwrap();
    let until = journal::now() + 3_600;
    let _ = window.slow_act(Act::Ban { name: name("Soon"), reason: String::new(), until: Some(until) });
    std::thread::sleep(Duration::from_secs(3));
    let banned = server.lists().banned;
    assert_eq!(names(&banned), ["Soon"]);
    assert_eq!(banned[0].until, Some(until), "一小時的封鎖變成永久的");
}

/// 外掛和模組常常改掉「誰加入了」「誰離開了」的句子。伺服器自己寫的連線紀錄改不掉，
/// 所以還是看得出有人進來過（才會自動備份）、線上有誰。
fn players_are_noticed_when_the_sentences_are_changed(core: &str) {
    let mut server = Server::new(core);
    server.world(1);
    server.configure(|config| config.backup.every = anvilkit_server::folder::Every::Hours);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.command("fake log <Bob> Alex[/127.0.0.1:50000] logged in with entity id 12 at (0.5, 64.0, 0.5)").unwrap();
    std::thread::sleep(Duration::from_millis(1_500));
    assert!(!backup::book(&server.folder).dirty, "聊天不算");
    window.command("fake online Alex").unwrap();
    window.command("fake log Alex[/127.0.0.1:50000] logged in with entity id 12 at (0.5, 64.0, 0.5)").unwrap();
    window.command("fake log + Alex 進來了，大家歡迎！").unwrap();
    window.players(&["Alex"]);
    server.event(What::BackedUp);
    window.command("fake online").unwrap();
    window.command("fake log Alex lost connection: Disconnected").unwrap();
    window.command("fake log - Alex 走了").unwrap();
    window.players(&[]);
}

/// 隊伍的前綴可以沒有空白。像名稱的也不能直接收下，要用伺服器的名單核對。
#[test]
fn a_prefix_without_a_space_is_not_part_of_the_name() {
    let mut server = Server::new("");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.command("fake online Alex").unwrap();
    window.command("fake log 歡迎 紅隊Alex 光臨").unwrap();
    window.players(&["Alex"]);
    assert!(window.status.iter().all(|status| status.players.iter().all(|name| name == "Alex")));
    // 全是英文字母的，要靠連線紀錄才看得出來。
    window.command("fake online Alex, Bob").unwrap();
    window.command("fake log Bob[/127.0.0.1:50001] logged in with entity id 13 at (0.5, 64.0, 0.5)").unwrap();
    window.command("fake log 歡迎 VIPBob 光臨").unwrap();
    window.players(&["Alex", "Bob"]);
}

/// 手機版玩家（Floodgate）的名稱以 `.` 開頭。
#[test]
fn players_with_a_dot_count() {
    let mut server = Server::new("paper");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.command("fake join .Steve").unwrap();
    window.players(&[".Steve"]);
    assert!(backup::book(&server.folder).dirty, "不會自動備份");
}

/// Paper 的外掛蓋掉 `ban`、`list`、`give` 時，還是要用原版的：限時封鎖不能變成永久的。
#[test]
fn plugins_do_not_answer_for_the_game() {
    let mut server = Server::new("paper plugin online:Alex");
    server.start();
    let mut window = server.open();
    window.players(&["Alex"]);
    act(&mut window, ban("Rude", Some(2))).unwrap();
    window.ask(|id| Ask::Deliver { id, command: "/give @p minecraft:stone".into(), version: "1.21.11".into(), to: Some(name("Alex")) }).unwrap();
    // 錯在開頭幾個字時，遊戲顯示的可能沒有 `minecraft:`。
    let wrong = window.ask(|id| Ask::Deliver { id, command: "/give @p 寫錯".into(), version: "1.21.11".into(), to: Some(name("Alex")) });
    assert!(wrong.unwrap_err().contains("看不懂"));
    server.recorded(|done| done.act == Kind::Pardon && done.problem.is_empty());
    assert!(server.lists().banned.is_empty());
}

/// 手機版的玩家也能封鎖、送東西，死亡時查得到在哪裡；在隊伍裡也不會認成沒有「.」的那一位。
#[test]
fn players_with_a_dot_can_be_managed() {
    use anvilkit_server::deaths::{self, Death};
    let mut server = Server::new("paper online:Steve,.Steve");
    server.start();
    let mut window = server.open();
    window.players(&["Steve", ".Steve"]);
    act(&mut window, Act::Op { name: name(".Steve") }).unwrap();
    act(&mut window, Act::Ban { name: name(".Steve"), reason: String::new(), until: None }).unwrap();
    assert_eq!((names(&server.lists().ops), names(&server.lists().banned)), (vec![name(".Steve")], vec![name(".Steve")]));
    let give = |id| Ask::Deliver { id, command: "/give @p minecraft:stone".into(), version: "1.21.11".into(), to: Some(name(".Steve")) };
    window.ask(give).unwrap();
    assert_eq!(fs::read_to_string(server.files().join("delivered.txt")).unwrap(), "give .Steve minecraft:stone");
    window.command("fake place .Steve {pos: [I; 1, 64, -3], dimension: \"minecraft:overworld\"}").unwrap();
    window.command("fake log .Steve 摔扁了").unwrap();
    window.command("fake log [紅] .Steve 摔扁了").unwrap();
    let deaths = || journal::read::<Death>(&deaths::file(&server.folder));
    let deadline = Instant::now() + SOON;
    while deaths().len() < 2 || deaths().iter().all(|death| death.place.is_none()) {
        assert!(Instant::now() < deadline, "{:?}", deaths());
        std::thread::sleep(Duration::from_millis(30));
    }
    assert_eq!(deaths().iter().map(|death| death.player.clone()).collect::<Vec<_>>(), [".Steve", ".Steve"]);
}

/// Windows 的修改時間大約 16 毫秒才跳一次：剛看過清單、馬上又封鎖一個人時，時間可能完全相同。
#[test]
fn two_bans_at_the_same_time_are_both_listed() {
    let mut server = Server::new("");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    std::thread::sleep(Duration::from_millis(1_200));
    let (file, part) = (server.files().join("banned-players.json"), server.files().join("new.json"));
    let at = std::time::SystemTime::now() + Duration::from_secs(60);
    for names in [&["Alex"][..], &["Alex", "Steve"]] {
        let rows = names.iter().enumerate().map(|(at, name)| {
            serde_json::json!({"uuid": format!("00000000-0000-0000-0000-00000000000{at}"), "name": name, "created": "1", "expires": "forever"})
        });
        fs::write(&part, serde_json::to_vec(&rows.collect::<Vec<_>>()).unwrap()).unwrap();
        fs::File::options().write(true).open(&part).unwrap().set_modified(at).unwrap();
        fs::rename(&part, &file).unwrap();
        let begin = Instant::now();
        while server.history_elsewhere().len() < names.len() {
            assert!(begin.elapsed() < Duration::from_secs(10), "{names:?} {:?}", server.history_elsewhere());
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// 看到寫到一半或壞掉的清單時，不能記成每個人都被解除。
#[test]
fn an_unreadable_list_is_not_a_pardon() {
    let mut server = Server::new("");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    act(&mut window, Act::Ban { name: name("Alex"), reason: String::new(), until: None }).unwrap();
    std::thread::sleep(Duration::from_millis(2_500));
    assert!(server.history_elsewhere().is_empty());
    let file = server.files().join("banned-players.json");
    let text = fs::read(&file).unwrap();
    fs::write(&file, &text[..text.len() / 2]).unwrap();
    std::thread::sleep(Duration::from_millis(2_500));
    fs::write(&file, &text).unwrap();
    std::thread::sleep(Duration::from_millis(2_500));
    assert!(server.history_elsewhere().is_empty(), "{:?}", server.history_elsewhere());
}

/// 清單改了，防毒軟體剛好占著它：放開之後沒有再改，還是要看到改了什麼。
#[test]
fn a_busy_list_is_read_again() {
    use std::os::windows::fs::OpenOptionsExt;
    let mut server = Server::new("");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    std::thread::sleep(Duration::from_millis(1_200));
    let file = server.files().join("ops.json");
    fs::write(&file, r#"[{"uuid":"00000000-0000-0000-0000-000000000001","name":"Steve","level":4}]"#).unwrap();
    let busy = fs::File::options().read(true).share_mode(0).open(&file).unwrap();
    let shown = std::thread::scope(|scope| {
        let shown = scope.spawn(|| players::read_patiently(&server.folder, &server.folder.config().unwrap()));
        std::thread::sleep(Duration::from_millis(1_200));
        drop(busy);
        shown.join().unwrap()
    });
    assert!(shown.broken.is_empty() && names(&shown.ops) == ["Steve"], "畫面說讀不懂：{:?}", shown.broken);
    server.recorded(|done| (done.act, done.who.as_str()) == (Kind::Op, "Steve"));
}

/// 關機或停止打斷的自動備份，下次啟動要補做；當掉打斷的已經會補。
#[test]
fn a_backup_interrupted_by_stop_is_made_up() {
    let mut server = Server::new("");
    server.world(60);
    server.configure(|config| config.backup.every = anvilkit_server::folder::Every::Hours);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.command("fake join Alex").unwrap();
    server.packing();
    window.ask(|id| Ask::Stop { id }).unwrap();
    server.wait();
    assert_eq!((server.count(What::BackedUp), server.count(What::BackupFailed)), (0, 1), "太快了，沒有測到");
    server.start();
    let mut window = server.open();
    window.wait_for(300, |_, message| matches!(message, Tell::State(status) if status.state == State::Running));
    std::thread::sleep(Duration::from_secs(3));
    assert!(server.count(What::BackedUp) == 1 || window.status.last().unwrap().saving.is_some(), "{:?}", server.events());
}

/// 存起來的語言檔壞了，jar 裡還有好的。
#[test]
fn a_damaged_phrase_file_is_read_again() {
    let mut server = Server::new("");
    server.world(1);
    fs::write(server.folder.lang_file(), "{\"commands").unwrap();
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.command("fake join Alex").unwrap();
    window.ask(|id| Ask::Backup { id }).unwrap();
    server.event(What::BackedUp);
}

/// `[時間] [執行緒/等級] (模組) 內容`：後面的 `]: ` 是玩家打的，不是開頭。
#[test]
fn chat_is_not_part_of_the_heading() {
    use anvilkit_server::console::parse;
    let line = "[12:00:00] [Server thread/INFO] (Chat) <Alex> 哈]: 要關門了";
    let read = parse(Core::Fabric, line).map(|line| line.text);
    assert_ne!(read, Some("要關門了"));
}

/// 管道一建立就算啟動成功，之後才發現不能啟動。
#[test]
fn a_late_refusal_is_told() {
    let server = Server::new("");
    server.world(80);
    server.overdue();
    fs::write(server.files().join("server.jar"), "壞掉").unwrap();
    let reason = server.press_start();
    server.event(What::Refused);
    assert!(reason.contains("jar"), "說啟動了：{reason:?}");
}

/// 當掉時還在放上雲端：主執行緒等它，它又在等主執行緒收訊息。
#[test]
fn many_messages_do_not_lock_up_the_end() {
    let mut server = Server::new("");
    server.world(60);
    let cloud = server.dir.path().join("雲端");
    fs::create_dir_all(&cloud).unwrap();
    server.configure(|config| {
        config.backup.to = anvilkit_server::folder::Place::CloudFolder;
        config.backup.cloud_folder = Some(cloud.clone());
    });
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.ask(|id| Ask::Backup { id }).unwrap();
    server.event(What::BackedUp);
    crash(&window);
    let link = window.link.clone();
    std::thread::spawn(move || (0..20_000).all(|id| link.send(&Ask::State { id }).is_ok()));
    let mut copied: Option<Instant> = None;
    let keeper = server.keeper.as_mut().unwrap();
    while keeper.try_wait().unwrap().is_none() {
        if copied.is_none() && zips(&cloud) == 1 {
            copied = Some(Instant::now());
        }
        assert!(copied.is_none_or(|at| at.elapsed() < Duration::from_secs(10)), "都放好了，保管程序卻沒有結束");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// 很快地連上又離開、送壞掉的內容，都不能讓後面的視窗連不上。
#[test]
fn attack_hasty_and_broken_visitors() {
    use std::io::Write;
    let mut server = Server::new("");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    let pipe = pipe::name(&server.folder.id);
    std::thread::scope(|scope| {
        for thread in 0..8 {
            let pipe = &pipe;
            scope.spawn(move || {
                for round in 0..400 {
                    let Ok(stream) = Stream::connect(pipe, SOON) else { panic!("連不上") };
                    let deep = "[".repeat(5_000) + "\n";
                    let long = vec![b'x'; 70_000];
                    let _ = match (thread + round) % 6 {
                        0 => Ok(()),
                        1 => (&stream).write_all(b"\xe4\xb8"),
                        2 => (&stream).write_all(deep.as_bytes()),
                        3 => (&stream).write_all(&long),
                        4 => (&stream).write_all(b"{\"do\":\"stop\",\"id\":1}\n"),
                        _ => (&stream).write_all(b"{\"do\":\"hello\",\"protocol\":1,\"app\":\"\"}\n{\"do\":\"hello\",\"protocol\":1,\"app\":\"\"}\n{\"do\":\"stop\",\"id\":1}\n"),
                    };
                }
            });
        }
    });
    window.command("still here").unwrap();
    window.line("收到：still here");
    let mut other = server.open();
    other.state(State::Running);
    assert_eq!(server.count(What::Stopped), 0);
}

/// 隊伍在名稱前面加了「[紅] 」：回覆的開頭像玩家打的字，座標還是要查得到，也不能占住後面的指令。
#[test]
fn a_death_in_a_team_has_its_place() {
    use anvilkit_server::deaths::{self, Death};
    let mut server = Server::new("online:Alex,Steve");
    server.start();
    let mut window = server.open();
    window.players(&["Alex", "Steve"]);
    window.command("fake place Alex [紅] |{pos: [I; 1, 64, -3], dimension: \"minecraft:overworld\"}").unwrap();
    window.command("fake log [紅] Alex 摔扁了").unwrap();
    // 別人說的不算。
    window.command("fake log [Steve] Alex 的資料：{pos: [I; 9, 9, 9], dimension: \"minecraft:overworld\"}").unwrap();
    window.line("[Steve] Alex 的資料");
    let begin = Instant::now();
    act(&mut window, Act::Allow { name: name("Eve") }).unwrap();
    assert!(begin.elapsed() < Duration::from_secs(5), "{:?}", begin.elapsed());
    let deaths: Vec<Death> = journal::read(&deaths::file(&server.folder));
    assert_eq!(deaths.iter().map(|death| death.place.as_ref().map(|place| place.x)).collect::<Vec<_>>(), [Some(1)]);
}

/// 線上的人很多時，名單的那一行很長，不能只看前面。
#[test]
fn a_long_player_list_is_complete() {
    let mut server = Server::new("");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    let all: Vec<String> = (0..300).map(|number| format!("Player_{number:09}")).collect();
    window.command(&format!("fake online {}", all.join(", "))).unwrap();
    window.command("fake log 歡迎 [紅] Alex 光臨").unwrap();
    window.until(|window, _| window.status.last().is_some_and(|status| status.players.len() > 1));
    assert_eq!(window.status.last().unwrap().players, all);
}

/// 切換走的世界一直備份不了，不能讓使用中的世界也重新等一輪。
#[test]
fn a_world_that_cannot_be_backed_up_does_not_delay_the_others() {
    let mut server = Server::new("");
    server.world(1);
    let other = server.files().join("other");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("level.dat"), "壞掉").unwrap();
    server.configure(|config| {
        config.backup.every = anvilkit_server::folder::Every::Hours;
        config.backup.number = 10;
    });
    let last = journal::now() - 5 * 3_600;
    backup::change(&server.folder, |book| (book.waiting, book.dirty, book.last) = (vec!["other".into()], true, last)).unwrap();
    server.start();
    server.event(What::BackupFailed);
    server.event(What::Ready);
    let book = backup::book(&server.folder);
    assert_eq!((book.last, book.dirty, book.waiting), (last, true, vec!["other".into()]));
}

/// 還在複製到雲端時當掉又重開：清理半成品時，不能把正在核對的那一份刪掉。
#[test]
fn a_restart_does_not_break_the_copy_to_the_cloud() {
    let mut server = Server::new("");
    server.world(100);
    let cloud = server.dir.path().join("雲端");
    fs::create_dir_all(&cloud).unwrap();
    server.configure(|config| {
        config.restart = true;
        config.backup.to = anvilkit_server::folder::Place::CloudFolder;
        config.backup.cloud_folder = Some(cloud.clone());
    });
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.ask(|id| Ask::Backup { id }).unwrap();
    let file = server.event(What::BackedUp);
    // 複製完、正在核對的那一段。
    let part = cloud.join(&server.folder.id).join(format!("{file}.part"));
    let size = backup::book(&server.folder).saved[0].size;
    let deadline = Instant::now() + SOON;
    while fs::metadata(&part).map_or(0, |part| part.len()) < size {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
    crash(&window);
    let deadline = Instant::now() + Duration::from_secs(30);
    while zips(&cloud) == 0 && server.count(What::CloudFailed) == 0 {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!((zips(&cloud), server.count(What::CloudFailed)), (1, 0));
}

/// 白名單一次多了 1,000 人（從別的伺服器複製過來、外掛同步）：不能一筆一筆記很久，這時停止和關機都沒有反應；
/// 也不能把以前的紀錄全部擠掉。
#[test]
fn a_long_whitelist_does_not_block_the_keeper() {
    let mut server = Server::new("");
    let file = server.files().join("whitelist.json");
    fs::write(&file, "[]").unwrap();
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.command("ban Mallory").unwrap();
    server.recorded(|done| done.act == Kind::Ban);
    let rows: Vec<String> = (0..1_000).map(|at| format!(r#"{{"uuid":"00000000-0000-0000-0000-{at:012}","name":"Player{at}"}}"#)).collect();
    fs::write(&file, format!("[{}]", rows.join(","))).unwrap();
    let (begin, mut most) = (Instant::now(), Duration::ZERO);
    while begin.elapsed() < Duration::from_secs(3) {
        let one = Instant::now();
        window.ask(|id| Ask::State { id }).unwrap();
        most = most.max(one.elapsed());
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(most < Duration::from_secs(1), "{most:?} 沒有反應");
    server.recorded(|done| done.act == Kind::Allow && done.who.contains("1000"));
    assert_eq!(server.history().len(), 2);
}

/// 清單檔都還沒有時，第一次在遊戲裡做的也要記下來。
#[test]
fn the_first_ban_in_the_game_is_recorded() {
    let mut server = Server::new("");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    std::thread::sleep(Duration::from_millis(1_500));
    window.command("ban Mallory").unwrap();
    server.recorded(|done| (done.act, done.who.as_str(), done.here) == (Kind::Ban, "Mallory", false));
}

/// 解除之後馬上又封鎖：看檔案時兩次都在清單裡，還是不能照舊的期限解除。
#[test]
fn a_ban_right_after_a_pardon_is_not_lifted() {
    let mut server = Server::new("");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    act(&mut window, Act::Ban { name: name("Soon"), reason: String::new(), until: Some(journal::now() + 5) }).unwrap();
    std::thread::sleep(Duration::from_millis(1_500));
    window.command("pardon Soon").unwrap();
    window.command("ban Soon").unwrap();
    std::thread::sleep(Duration::from_secs(7));
    assert_eq!(names(&server.lists().banned), ["Soon"], "永久封鎖被解除了");
    // 在這裡做的還是照期限。
    act(&mut window, Act::Pardon { name: name("Soon") }).unwrap();
    act(&mut window, Act::Ban { name: name("Soon"), reason: String::new(), until: Some(journal::now() + 2) }).unwrap();
    server.recorded(|done| (done.act, done.here, done.time) == (Kind::Pardon, true, done.time));
    std::thread::sleep(Duration::from_secs(5));
    assert!(server.lists().banned.is_empty());
}

fn ban(name: &str, seconds: Option<u64>) -> Act {
    Act::Ban { name: name.into(), reason: String::new(), until: seconds.map(|seconds| journal::now() + seconds) }
}

/// 離線模式：`Steve` 是永久封鎖，到期時要放的是 `steve`。
#[test]
fn the_right_person_is_released() {
    let mut server = Server::new("offline");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    act(&mut window, ban("Steve", None)).unwrap();
    act(&mut window, ban("steve", Some(2))).unwrap();
    server.recorded(|done| done.act == Kind::Pardon);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(names(&server.lists().banned), ["Steve"]);
}

/// 到期時那個名稱已經是別人的，指令放不了；停止時照 UUID 放出來，不能變成永久封鎖。
#[test]
fn a_renamed_person_is_released_when_the_server_stops() {
    let mut server = Server::new("");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    act(&mut window, ban("Soon", Some(1))).unwrap();
    window.command("fake renamed Soon").unwrap();
    window.line("沒有趕走過");
    std::thread::sleep(Duration::from_millis(1_500));
    assert_eq!(names(&server.lists().banned), ["Soon"]);
    window.ask(|id| Ask::Stop { id }).unwrap();
    server.wait();
    assert!(server.lists().banned.is_empty(), "{:?}", server.lists().banned);
}

/// 用別的方法開過，在那裡解除又改成永久封鎖：以前的期限不能把他放出來。
#[test]
fn a_ban_made_again_elsewhere_is_not_lifted() {
    let mut server = Server::new("");
    let config = server.folder.config().unwrap();
    let made = |day: u8| {
        let row = format!(r#"[{{"uuid":"00000000-0000-0000-0000-000000000001","name":"Rude","created":"2026-12-{day} 09:00:00 +0800","expires":"forever"}}]"#);
        fs::write(server.files().join("banned-players.json"), row).unwrap();
    };
    made(26);
    players::set_timers(&server.folder, &[("rude".to_owned(), journal::now() + 4)].into()).unwrap();
    players::write_expiry(&server.folder, &config).unwrap();
    made(27);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    std::thread::sleep(Duration::from_secs(6));
    assert_eq!(names(&server.lists().banned), ["Rude"], "永久封鎖被解除了");
}

/// 啟動時防毒軟體剛好占著 `bans.json`：以前的期限不能忘掉，新的也要記下來。
#[test]
fn time_limits_survive_a_busy_file() {
    use std::os::windows::fs::OpenOptionsExt;
    let mut server = Server::new("");
    let row = r#"[{"uuid":"00000000-0000-0000-0000-000000000001","name":"Early","created":"1","expires":"forever"}]"#;
    fs::write(server.files().join("banned-players.json"), row).unwrap();
    let until = journal::now() + 3_600;
    players::set_timers(&server.folder, &[("early".to_owned(), until)].into()).unwrap();
    let busy = fs::File::options().read(true).share_mode(0).open(server.folder.path().join("bans.json")).unwrap();
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    act(&mut window, Act::Ban { name: name("Other"), reason: String::new(), until: Some(until) }).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    drop(busy);
    std::thread::sleep(Duration::from_millis(2_500));
    let limits: Vec<_> = server.lists().banned.into_iter().map(|entry| (entry.name, entry.until)).collect();
    assert_eq!(limits, [(name("Early"), Some(until)), (name("Other"), Some(until))]);
}

/// 一直沒有恢復自動存檔時，別的指令不能排在一長串重送的後面。
#[test]
fn repeated_save_on_does_not_hold_up_other_orders() {
    let mut server = Server::new("");
    server.world(1);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.command("fake mute").unwrap();
    window.ask(|id| Ask::Backup { id }).unwrap();
    window.wait_for(40, |window, _| window.status.last().is_some_and(|status| status.autosave_off));
    std::thread::sleep(Duration::from_secs(8));
    let begin = Instant::now();
    assert_eq!(window.slow_act(Act::Allow { name: name("Eve") }), None);
    assert!(begin.elapsed() < Duration::from_secs(12), "{:?}", begin.elapsed());
}

/// 固定的亂數順序：備份、取消、進出、假冒的訊息、當掉和停止混在一起。不管怎麼排，停止就真的停，
/// 自動存檔會恢復，有人進來過就會記得備份，紀錄和檔案一致，也沒有半成品。
#[test]
fn any_order_of_events_ends_well() {
    let one = |seed: u64| {
        let mut server = Server::new("");
        server.world(10);
        let other = server.files().join("other");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("level.dat"), common::level(4_671)).unwrap();
        let cloud = server.dir.path().join("雲端");
        fs::create_dir_all(&cloud).unwrap();
        server.overdue();
        server.configure(|config| {
            config.restart = true;
            config.backup.keep = 100;
            config.backup.to = anvilkit_server::folder::Place::CloudFolder;
            config.backup.cloud_folder = Some(cloud.clone());
        });
        backup::change(&server.folder, |book| book.waiting = vec!["other".into()]).unwrap();
        server.start();
        let mut window = server.open();
        let mut random = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut next = |below: u64| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random % below
        };
        // 剛說過要關閉就結束的，不算當掉，也不會重開，所以兩種分開試。
        let forged = seed % 4 < 2;
        let (mut crashes, mut done) = (0, vec![]);
        for id in 1_000..1_040 {
            let what = next(12);
            done.push(what);
            let say = |text: &str| Ask::Command { id, text: text.into() };
            let ask = match what {
                0..=2 => Ask::Backup { id },
                3 => Ask::CancelBackup { id },
                4 => say("fake join Alex"),
                5 => say("fake leave Alex"),
                6 if forged => say("fake log 要關門了"),
                7 if forged => say("fake log [Alex: 要關門了]"),
                8 => say("fake pause 150"),
                9 if !forged && crashes < 2 => {
                    crashes += 1;
                    say("fake crash")
                }
                10 => Ask::Restart { id },
                _ => say("fake log 可以存了"),
            };
            window.link.send(&ask).unwrap();
            std::thread::sleep(Duration::from_millis(next(120)));
            while let Ok(message) = window.told.try_recv() {
                if let Tell::State(status) = message {
                    window.status.push(status);
                }
            }
        }
        // 前面的可能還排著，電腦慢的時候現在是執行中，等一下才當掉。伺服器照順序做，看到這一句才是都做完了；
        // 送的時候剛好當掉就不會出現，重開之後再送一次。
        let ended = |window: &Window| window.lines.iter().any(|(_, line)| line.ends_with("]: 都做完了"));
        while !ended(&window) {
            // 狀態可能早就好了，不會再送，所以問一次。
            window.link.send(&Ask::State { id: 1_999 }).unwrap();
            window.wait_for(120, |window, _| {
                window.status.last().is_some_and(|status| status.state == State::Running && status.saving.is_none())
            });
            if window.command("fake log 都做完了").is_ok() && !ended(&window) {
                window.wait_for(120, |window, _| {
                    ended(window) || window.status.last().is_some_and(|status| status.state != State::Running)
                });
            }
        }
        window.command("fake join Steve").unwrap();
        window.until(|window, _| window.status.last().is_some_and(|status| status.players.iter().any(|name| name == "Steve")));
        // 有時候正在備份就停止。
        if seed % 2 == 0 {
            window.link.send(&Ask::Backup { id: 2_000 }).unwrap();
            std::thread::sleep(Duration::from_millis(next(200)));
        }
        let _ = window.ask(|id| Ask::Stop { id });
        let _ = window.link.send(&Ask::Stop { id: 2_001 });
        server.wait();
        let events = server.events();
        let context = format!("第 {seed} 組 {done:?}：{events:?}");
        assert_eq!(events.last(), Some(&What::Stopped), "{context}");
        assert_ne!(server.autosave(), "off", "{context}");
        assert!(backup::book(&server.folder).dirty, "{context}");
        let saved = backup::book(&server.folder).saved.len();
        assert_eq!(server.count(What::BackedUp), saved, "{context}");
        let files = server.zips();
        assert!(files.iter().all(|file| file.ends_with(".zip")), "{files:?} {context}");
        assert!(!server.java_left(), "{context}");
    };
    std::thread::scope(|scope| (0..8).for_each(|seed| _ = scope.spawn(move || one(seed))));
}

impl Server {
    fn java_left(&self) -> bool {
        self.folder.run_file().exists() || presence(&self.folder).unwrap() != Presence::Stopped
    }
}

/// 別人可以讀、不能換掉的備份紀錄：和磁碟滿了一樣寫不進去。
fn locked_book(server: &Server) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    let share_read = 1;
    fs::File::options().read(true).share_mode(share_read).open(server.folder.path().join("backups.json")).unwrap()
}

/// 紀錄寫不進去時，不能一直重做備份，也不能留下沒有紀錄、之後不會自動刪除的檔案。
#[test]
fn a_backup_that_cannot_be_recorded_is_not_repeated() {
    let mut server = Server::new("");
    server.world(1);
    server.overdue();
    let locked = locked_book(&server);
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    std::thread::sleep(Duration::from_secs(6));
    assert_eq!((server.count(What::BackupFailed), server.zips().len()), (1, 0), "{:?}", server.events());
    drop(locked);
    assert!(backup::book(&server.folder).dirty, "下次還是要備份");
}

/// 有人進來時剛好寫不進紀錄，寫得進去之後要補記，否則這次執行都不會自動備份。
#[test]
fn a_player_is_remembered_once_the_record_can_be_written() {
    let mut server = Server::new("");
    server.world(1);
    backup::change(&server.folder, |book| book.last = journal::now()).unwrap();
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    let locked = locked_book(&server);
    window.command("fake join Alex").unwrap();
    window.players(&["Alex"]);
    drop(locked);
    let deadline = Instant::now() + SOON;
    while !backup::book(&server.folder).dirty {
        assert!(Instant::now() < deadline, "之後不會自動備份");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// 到期卻解除不了（例如玩家改了名稱）會一直再試，但是只記一次，才不會把別的紀錄擠掉。
#[test]
fn an_ended_ban_that_cannot_be_lifted_is_recorded_once() {
    let mut server = Server::new("");
    let row = r#"[{"uuid":"00000000-0000-0000-0000-000000000001","name":"Nobody","created":"x","expires":"forever"}]"#;
    fs::write(server.files().join("banned-players.json"), row).unwrap();
    players::set_timers(&server.folder, &[("nobody".to_owned(), journal::now() - 1)].into()).unwrap();
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    window.wait_for(60, |window, _| window.lines.iter().filter(|(_, text)| text.ends_with("沒這個人")).count() == 2);
    window.command("still here").unwrap();
    window.line("收到：still here");
    std::thread::sleep(Duration::from_millis(500));
    let failed = server.history().into_iter().filter(|done| done.act == Kind::Pardon).collect::<Vec<_>>();
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert!(!failed[0].problem.is_empty());
}

/// 離線模式的伺服器分大小寫，到期時要用清單裡的寫法解除，否則會變成永久封鎖。
#[test]
fn an_ended_ban_is_lifted_with_the_name_in_the_list() {
    let mut server = Server::new("offline");
    server.start();
    let mut window = server.open();
    window.state(State::Running);
    act(&mut window, Act::Ban { name: name("Soon"), reason: String::new(), until: Some(journal::now() + 2) }).unwrap();
    let deadline = Instant::now() + SOON;
    while !server.lists().banned.is_empty() {
        assert!(Instant::now() < deadline, "變成永久封鎖了：{:?}", server.lists().banned);
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// 固定的亂數順序：備份、玩家指令、大量輸出、當掉、視窗一直斷開再連上。主控台不少行，
/// 說做到的封鎖真的在清單裡，停止就真的停，紀錄和檔案一致，什麼都沒有留下。
/// `ANVILKIT_ROUNDS` 可以多跑幾組。
#[test]
fn busy_windows_and_crashes_leave_nothing_behind() {
    let one = |seed: u64| {
        let mut server = Server::new(if seed % 2 == 0 { "" } else { "paper" });
        server.world(2);
        server.configure(|config| {
            config.restart = true;
            config.backup.keep = 2;
        });
        server.start();
        let mut window = server.open();
        window.state(State::Running);
        let mut random = seed.wrapping_add(77).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut next = |below: u64| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random % below
        };
        let (mut crashes, mut joined, mut done, mut banned) = (0, false, vec![], std::collections::BTreeMap::new());
        let mut last = 0;
        for id in 5_000..5_040 {
            let what = next(14);
            done.push(what);
            let say = |text: String| Ask::Command { id, text };
            let ask = match what {
                0..=2 => Some(Ask::Backup { id }),
                3 => Some(Ask::CancelBackup { id }),
                4 | 5 => Some(say(format!("fake flood {}", next(3_000)))),
                6 => Some(say(format!("fake join P{id}"))),
                7 => Some(say(format!("fake leave P{}", id - 1))),
                8 if crashes < 2 => {
                    crashes += 1;
                    Some(say("fake crash".into()))
                }
                9 => Some(Ask::Restart { id }),
                10 | 11 => {
                    let who = format!("Bad{}", next(3));
                    let ban = next(3) > 0;
                    let act = if ban { Act::Ban { name: who.clone(), reason: String::new(), until: None } } else { Act::Pardon { name: who.clone() } };
                    match window.slow_act(act) {
                        None => _ = banned.insert(who, ban),
                        // 當掉了，或本來就是這樣：不知道結果。
                        Some(_) => _ = banned.remove(&who),
                    }
                    None
                }
                _ => {
                    // 換一個視窗，從看過的地方接著看。
                    let (run, seen) = (window.run, window.lines.last().map_or(last, |(number, _)| *number));
                    let lines = std::mem::take(&mut window.lines);
                    assert!(lines.windows(2).all(|pair| pair[1].0 == pair[0].0 + 1), "第 {seed} 組 {done:?}：少了行");
                    joined |= lines.iter().any(|(_, line)| line.contains("歡迎"));
                    window.link.close();
                    window = server.open_after(run, seen);
                    window.until(|_, message| matches!(message, Tell::Hello { .. }));
                    assert_eq!(window.run, run, "第 {seed} 組：保管程序換了一個");
                    last = seen;
                    None
                }
            };
            if let Some(ask) = ask {
                window.link.send(&ask).unwrap();
            }
            std::thread::sleep(Duration::from_millis(next(40)));
        }
        // 最後可能剛好當掉，等它重開。指令送到了、來不及回答就當掉的，也要再送一次。
        let deadline = Instant::now() + 2 * SOON;
        loop {
            assert!(Instant::now() < deadline, "第 {seed} 組 {done:?}：沒有重開");
            let mark = "end of the day";
            if window.command(mark).is_ok() {
                std::thread::sleep(Duration::from_millis(300));
                window.link.send(&Ask::State { id: 5_999 }).unwrap();
                window.until(|_, message| matches!(message, Tell::State(_)));
                if window.lines.iter().any(|(_, line)| line.ends_with(mark)) {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(window.lines.windows(2).all(|pair| pair[1].0 == pair[0].0 + 1), "第 {seed} 組 {done:?}：少了行");
        // 正在等重開時送的不會真的進來，所以看主控台。
        joined |= window.lines.iter().any(|(_, line)| line.contains("歡迎"));
        let context = format!("第 {seed} 組 {done:?}：{:?}", server.events());
        let listed = names(&server.lists().banned);
        for (who, is) in &banned {
            assert_eq!(listed.contains(who), *is, "{who} {listed:?} {context}");
        }
        window.link.send(&Ask::Stop { id: 6_000 }).unwrap();
        server.wait();
        let context = format!("第 {seed} 組 {done:?}：{:?}", server.events());
        assert_eq!(server.events().last(), Some(&What::Stopped), "{context}");
        assert_ne!(server.autosave(), "off", "{context}");
        assert!(!server.java_left(), "{context}");
        let book = backup::book(&server.folder);
        assert!(!joined || book.dirty || !book.saved.is_empty(), "有人進來過卻沒有記得：{context}");
        let mut recorded: Vec<String> = book.saved.iter().map(|saved| saved.file.clone()).collect();
        recorded.sort();
        assert_eq!(server.zips(), recorded, "{context}");
        for place in [server.folder.path().to_owned(), server.files()] {
            let left = fs::read_dir(place).unwrap().flatten().find(|entry| entry.file_name().to_string_lossy().ends_with(".part"));
            assert!(left.is_none(), "{left:?} {context}");
        }
    };
    let rounds: u64 = std::env::var("ANVILKIT_ROUNDS").ok().and_then(|text| text.parse().ok()).unwrap_or(1);
    for round in 0..rounds {
        std::thread::scope(|scope| (0..4).for_each(|at| _ = scope.spawn(move || one(round * 4 + at))));
    }
}
