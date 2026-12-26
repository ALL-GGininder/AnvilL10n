//! 〔機〕伺服器管理（更新計畫 v6.1 的 P6）：用 AnvilKit 自己的程式，真的建立、啟動、操作和關閉官方的伺服器。
//!
//! `cargo run -p accept -- server --run <資料夾> [--core fabric|paper] [--only <版本,…>] [--rounds 20] [--servers <資料夾>]`
//!
//! 只有使用者自己在 `--run` 的資料夾放了寫著 `eula=true` 的 `eula.txt` 才會啟動。這支程式不建立也不修改那個檔案。
//! 伺服器只接受本機連線，一次開一個。每個版本都啟動和關閉；代表版本另外做完整的操作。

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf, absolute};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use anvilkit_component::{HOME_ENV, Home};
use anvilkit_server::console::Core;
use anvilkit_server::fetch::{Cancel, fetch};
use anvilkit_server::folder::{Config, Folder, SERVER_JAR, Servers, read_json};
use anvilkit_server::journal;
use anvilkit_server::keeper::{Happened, Running, What};
use anvilkit_server::link::{Link, Presence, presence, start};
use anvilkit_server::message::{Ask, State, Status, Tell};
use anvilkit_server::mojang::Versions;
use anvilkit_server::players::{self, Act};
use anvilkit_server::properties::Properties;
use anvilkit_server::upgrade::{go_back, switch_core};
use anvilkit_server::process::Identity;
use anvilkit_server::{backup, cores, create, jar, java, keeper, packs, paper, settings, usage, worlds};

use crate::data::{Fallible, KEEP};
use crate::t1::require_eula;
use crate::{Report, ensure, proc};

/// 完整操作的版本。Paper 的 26.4.1 只有測試版，改用 26.3。
const FULL: [&str; 3] = ["1.20.6", "1.21.11", "26.4.1"];
const FULL_PAPER: [&str; 3] = ["1.20.6", "1.21.11", "26.3"];
/// 用過這個資料夾的記號：有它才會清掉裡面的東西。
const MARK: &str = "accept-server.txt";
/// 第一次用之前就有的東西放在這裡，永遠不清。
const BEFORE: &str = "before-accept";
const START: Duration = Duration::from_secs(400);
const REPLY: Duration = Duration::from_secs(40);
/// 三個維度各放一塊，名稱是指令裡用的。
const DIMENSIONS: [&str; 3] = ["overworld", "the_nether", "the_end"];

/// 保管程序也由這支程式扮演，和 `anvilkit.exe server run <編號>` 是同一份程式。
pub fn keep(id: &str) -> Result<(), String> {
    keeper::run(&Home::locate(), id, false)
}

pub fn run(args: &[String], report: &mut Report) {
    let option = |name: &str| args.iter().position(|a| a == name).and_then(|at| args.get(at + 1)).map(String::as_str);
    let mut ready = None;
    report.check("Minecraft EULA", || {
        let run = absolute(option("--run").ok_or("需要 --run <資料夾>，裡面要有你自己同意過的 eula.txt。")?)?;
        require_eula(&run)?;
        if !run.join(MARK).is_file() {
            // 第一次用：原有的東西（例如 T1 留下的）收進一個資料夾，不刪。
            let others: Vec<_> = fs::read_dir(&run)?.flatten().filter(|entry| entry.file_name() != "eula.txt").collect();
            fs::create_dir_all(run.join(BEFORE))?;
            for entry in others {
                fs::rename(entry.path(), run.join(BEFORE).join(entry.file_name()))?;
            }
            fs::write(run.join(MARK), "accept -- server 會清掉這個資料夾裡 eula.txt 和 before-accept 以外的東西。\n")?;
        }
        ready = Some(run);
        Ok("使用者已同意".into())
    });
    let Some(run) = ready else { return };
    let core = match option("--core") {
        None | Some("vanilla") => Core::Vanilla,
        Some("fabric") => Core::Fabric,
        Some("paper") => Core::Paper,
        Some(other) => return report.check("參數", || Err(format!("--core 不能是 {other}。").into())),
    };
    let rounds = option("--rounds").and_then(|rounds| rounds.parse().ok()).unwrap_or(3);
    let all: Vec<&str> = anvilkit_core::data::VERSIONS.iter().map(|known| known.version).collect();
    let only: Vec<&str> = option("--only").map_or(all.clone(), |list| list.split(',').collect());
    let full = if core == Core::Paper { FULL_PAPER } else { FULL };
    let papers = if core == Core::Paper { paper::versions().unwrap_or_default() } else { vec![] };
    for version in only {
        if core == Core::Paper && all.contains(&version) && !papers.iter().any(|one| one == version) {
            println!("略過  {version}：沒有 Paper");
            continue;
        }
        if !all.contains(&version) {
            report.check(version, || Err("不支援這個版本。".into()));
            continue;
        }
        let Ok(dir) = tempfile::tempdir() else { return report.check("暫存資料夾", || Err("不能建立。".into())) };
        // SAFETY: 這支程式這時沒有別的執行緒在讀環境變數；保管程序要用同一個資料夾。
        unsafe { std::env::set_var(HOME_ENV, dir.path()) };
        let mut place = None;
        report.check(&format!("{version} 建立"), || {
            let fresh_java = args.iter().any(|arg| arg == "--fresh-java");
            let (made, detail) = Place::make(&run, dir.path(), option("--servers").map(Path::new), core, version, fresh_java)?;
            place = Some(made);
            Ok(detail)
        });
        let Some(place) = place else { continue };
        let mut window = None;
        report.check(&format!("{version} 啟動"), || {
            let begin = Instant::now();
            window = Some(place.start()?);
            Ok(format!("{:.0} 秒", begin.elapsed().as_secs_f32()))
        });
        let Some(mut window) = window else {
            place.end();
            continue;
        };
        report.check(&format!("{version} 中文"), || {
            window.command("say 你好，伺服器「測試」", "你好，伺服器「測試」")?;
            Ok("往返正確".into())
        });
        if KEEP.contains(&version) || full.contains(&version) {
            report.check(&format!("{version} 玩家"), || players_check(&place, &mut window));
        }
        if full.contains(&version) {
            report.check(&format!("{version} 長指令"), || long_command(&mut window));
            report.check(&format!("{version} 資料包"), || pack_check(&place, &mut window));
            report.check(&format!("{version} 線上備份 {rounds} 次"), || backups_check(&place, &mut window, rounds));
            report.check(&format!("{version} 用量"), || usage_check(&place));
        }
        report.check(&format!("{version} 關閉"), || place.stop(&mut window));
        if full.contains(&version) {
            report.check(&format!("{version} 還原 {rounds} 次"), || restore_check(&place, rounds));
            report.check(&format!("{version} 切換世界"), || worlds_check(&place));
            report.check(&format!("{version} 設定生效"), || settings_check(&place));
            report.check(&format!("{version} 停止時加入資料包"), || waiting_pack_check(&place));
            report.check(&format!("{version} 當掉後自動重開"), || crash_check(&place));
            report.check(&format!("{version} 保管程序不見"), || lost_check(&place));
            if args.iter().any(|arg| arg == "--big") {
                report.check(&format!("{version} 2 GB 的世界"), || big_check(&place));
            }
            if core == Core::Vanilla && paper::versions().is_ok_and(|all| all.iter().any(|one| one == version)) {
                report.check(&format!("{version} 換成 Paper 再換回來"), || paper_check(&place));
            }
        }
        place.end();
    }
    report.check("收尾", || {
        tidy(&run)?;
        Ok("產生的都清掉，原有的放回去了".into())
    });
}

/// 資料夾恢復成第一次用之前的樣子。`eula.txt` 不動。
fn tidy(run: &Path) -> Fallible<()> {
    clean(run)?;
    let before = run.join(BEFORE);
    for entry in fs::read_dir(&before)?.flatten() {
        fs::rename(entry.path(), run.join(entry.file_name()))?;
    }
    fs::remove_dir(before)?;
    Ok(fs::remove_file(run.join(MARK))?)
}

struct Place {
    home: Home,
    folder: Folder,
    run: PathBuf,
}

/// 清掉上次留下的，`eula.txt` 和記號不動。
fn clean(run: &Path) -> Fallible<()> {
    ensure!(run.join(MARK).is_file(), "這個資料夾不是給驗收用的。");
    for entry in fs::read_dir(run)?.flatten() {
        if ["eula.txt", MARK, BEFORE].iter().any(|kept| entry.file_name() == *kept) {
            continue;
        }
        if entry.file_type()?.is_dir() { fs::remove_dir_all(entry.path())? } else { fs::remove_file(entry.path())? }
    }
    Ok(())
}

impl Place {
    fn make(run: &Path, home: &Path, jars: Option<&Path>, core: Core, version: &str, fresh_java: bool) -> Fallible<(Self, String)> {
        clean(run)?;
        let agreed = fs::read(run.join("eula.txt"))?;
        let home = Home::at(home);
        let folder = Servers::new(&home).folder("accept").ok_or("編號不對")?;
        let mut config = Config::new("驗收 用", version);
        config.core = core;
        config.memory_mb = 2_048;
        config.folder = Some(run.into());
        config.backup.folder = Some(home.path().join("備份 資料夾"));
        let kept = jars.map(|jars| jars.join(version).join(SERVER_JAR)).filter(|jar| jar.is_file());
        let cancel = Cancel::default();
        let mut detail = String::from("原版");
        match (core, kept) {
            (Core::Paper, _) => {
                let builds = paper::builds(version)?;
                let build = builds.stable.or(builds.test).ok_or("沒有 Paper")?;
                paper::install(run, version, &build, &run.join(SERVER_JAR), &cancel, &|_, _| {})?;
                (config.build, config.test_build) = (Some(build.number), !build.stable);
                paper::stop_statistics(run)?;
                detail = format!("Paper 第 {} 版{}", build.number, if build.stable { "" } else { "（測試版）" });
            }
            (_, Some(jar)) => _ = fs::copy(jar, run.join(SERVER_JAR))?,
            (_, None) => fetch(&Versions::fetch()?.server(version)?.jar, &run.join(SERVER_JAR), &cancel, &|_| {})?,
        }
        if core == Core::Fabric {
            cores::install_fabric(&folder, version, &cancel)?;
            detail = format!("Fabric Loader {}", cores::installed_loader(&folder).unwrap_or_default());
        }
        let game = folder.game_jar(&config);
        let needs = jar::about(&game)?.java;
        let java = if fresh_java {
            // 當作電腦上沒有 Java：從 Mojang 下載，之後也指定用它。
            let java = java::install(&home, &needs, &cancel, &|_, _| {})?;
            detail += &format!("，下載的 Java {}", java::major(&java).unwrap_or(0));
            config.java = Some(java.clone());
            java
        } else {
            java::ready(&home, &needs, None)?
        };
        let game = game.strip_prefix(run)?.to_string_lossy().into_owned();
        create::settings(&java, run, &game, &cancel).map_err(|e| e.to_string())?;
        ensure!(fs::read(run.join("eula.txt"))? == agreed, "官方程式改了 eula.txt。");
        let port = TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port().to_string();
        let place = Self { home, folder, run: run.into() };
        // 平坦的世界和離線模式：產生得快，也不必連到驗證的伺服器。
        place.set(&[
            ("server-ip", "127.0.0.1"), ("server-port", &port), ("online-mode", "false"), ("white-list", "true"),
            ("level-type", "minecraft:flat"), ("view-distance", "4"), ("spawn-protection", "0"), ("difficulty", "easy"),
        ])?;
        place.folder.save(&config)?;
        Ok((place, detail))
    }

    fn config(&self) -> Fallible<Config> {
        Ok(self.folder.config().map_err(|e| e.to_string())?)
    }

    fn set(&self, changes: &[(&str, &str)]) -> Fallible<()> {
        let path = self.run.join("server.properties");
        let mut properties = Properties::parse(&fs::read(&path)?);
        for (key, value) in changes {
            properties.set(key, value);
        }
        Ok(fs::write(path, properties.to_bytes())?)
    }

    fn start(&self) -> Fallible<Window> {
        start(&Home::locate(), &self.folder, &std::env::current_exe()?, &["keep"], Duration::from_secs(30))?;
        let (link, told) = Link::open(&self.folder, 0, 0, Duration::from_secs(10))?;
        let mut window = Window { link, told, lines: vec![], status: None, packs: vec![], asked: 0 };
        window.until("啟動完成", START, |window| window.status.as_ref().is_some_and(|status| status.state == State::Running))?;
        Ok(window)
    }

    fn stop(&self, window: &mut Window) -> crate::Outcome {
        let begin = Instant::now();
        let _ = fs::remove_file(self.folder.stop_file());
        window.ask(|id| Ask::Stop { id })?;
        while presence(&self.folder)? != Presence::Stopped {
            ensure!(begin.elapsed() < Duration::from_secs(120), "兩分鐘還沒有關閉。");
            std::thread::sleep(Duration::from_millis(100));
        }
        // 結束代碼是 0 才會寫。不是 0 的話，關機時存完了也會被當成沒存完。
        ensure!(self.folder.stop_file().exists(), "正常關閉的結束代碼不是 0。");
        Ok(format!("{:.1} 秒", begin.elapsed().as_secs_f32()))
    }

    /// 不管做到哪裡，離開之前都關掉。只結束自己啟動的。
    fn end(&self) {
        if let Ok((link, _told)) = Link::open(&self.folder, 0, 0, Duration::from_secs(2)) {
            let _ = link.send(&Ask::Kill { id: 1, sure: true });
        }
        let begin = Instant::now();
        while begin.elapsed() < Duration::from_secs(30) {
            match presence(&self.folder) {
                Ok(Presence::Stopped) => break,
                Ok(Presence::Lost(java)) => _ = java.end(),
                _ => {}
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// 啟動、做一件事、關閉。
    fn session<T>(&self, action: impl FnOnce(&mut Window) -> Fallible<T>) -> Fallible<T> {
        let mut window = self.start()?;
        let result = action(&mut window);
        // 沒做到也要關，才不會影響下一項。
        let stopped = self.stop(&mut window);
        let result = result?;
        stopped?;
        Ok(result)
    }
}

struct Window {
    link: Link,
    told: Receiver<Tell>,
    lines: Vec<String>,
    status: Option<Status>,
    packs: Vec<String>,
    asked: u64,
}

impl Window {
    fn until(&mut self, what: &str, limit: Duration, mut done: impl FnMut(&Self) -> bool) -> Fallible<()> {
        let deadline = Instant::now() + limit;
        while !done(self) {
            let left = deadline.saturating_duration_since(Instant::now());
            self.hear(left).map_err(|_| format!("等不到「{what}」。最後幾行：{:?}", &self.lines[self.lines.len().saturating_sub(5)..]))?;
        }
        Ok(())
    }

    /// 收下一則；是回答時傳回它的編號和原因。
    fn hear(&mut self, limit: Duration) -> Fallible<Option<(u64, Option<String>)>> {
        match self.told.recv_timeout(limit)? {
            Tell::State(status) => self.status = Some(status),
            Tell::Lines { lines } => self.lines.extend(lines.into_iter().map(|line| line.text)),
            Tell::Packs { enabled } => self.packs = enabled,
            Tell::Answer { id, error } => return Ok(Some((id, error))),
            Tell::Hello { .. } => {}
        }
        Ok(None)
    }

    fn ask(&mut self, make: impl FnOnce(u64) -> Ask) -> Fallible<()> {
        self.asked += 1;
        self.link.send(&make(self.asked))?;
        let deadline = Instant::now() + REPLY;
        loop {
            match self.hear(deadline.saturating_duration_since(Instant::now())).map_err(|_| "保管程序沒有回答。")? {
                Some((id, Some(reason))) if id == self.asked => return Err(reason.into()),
                Some((id, None)) if id == self.asked => return Ok(()),
                _ => {}
            }
        }
    }

    /// 送一個指令，等到之後的某一行有 `expect`。
    fn command(&mut self, text: &str, expect: &str) -> Fallible<()> {
        let from = self.lines.len();
        self.ask(|id| Ask::Command { id, text: text.into() })?;
        self.until(expect, REPLY, |window| window.lines[from..].iter().any(|line| line.contains(expect)))
    }
}

fn names(entries: &[players::Entry]) -> Vec<&str> {
    entries.iter().map(|entry| entry.name.as_str()).collect()
}

/// P6-U4 第 10 條。
fn players_check(place: &Place, window: &mut Window) -> crate::Outcome {
    // 離線模式的伺服器會把名稱變成小寫。
    let name = || "accept_one".to_owned();
    let config = place.config()?;
    let read = || players::read(&place.folder, &config);
    let mut act = |act| window.ask(|id| Ask::Player { id, act });
    act(Act::Allow { name: name() })?;
    ensure!(names(&read().allowed) == [name()], "白名單沒有加進去：{:?}", names(&read().allowed));
    act(Act::Op { name: name() })?;
    ensure!(names(&read().ops) == [name()], "OP 沒有加進去");
    act(Act::Deop { name: name() })?;
    act(Act::Ban { name: name(), reason: "測試 原因".into(), until: None })?;
    let banned = read().banned;
    ensure!(names(&banned) == [name()] && banned[0].reason.as_deref() == Some("測試 原因"), "封鎖不對：{banned:?}");
    act(Act::Pardon { name: name() })?;
    act(Act::BanIp { target: "203.0.113.7".into(), reason: String::new() })?;
    ensure!(names(&read().banned_ips) == ["203.0.113.7"], "IP 沒有封鎖");
    act(Act::PardonIp { ip: "203.0.113.7".into() })?;
    act(Act::Disallow { name: name() })?;
    for on in [false, true] {
        act(Act::Gate { on })?;
    }
    let left = read();
    ensure!(left.allowed.is_empty() && left.ops.is_empty() && left.banned.is_empty() && left.banned_ips.is_empty(), "沒有清乾淨");
    Ok("10 種操作，檔案都正確".into())
}

/// P6-T2 第 1 項：主控台收得下多長的指令。
fn long_command(window: &mut Window) -> crate::Outcome {
    let mut passed = vec![];
    for length in [256, 32_500, 100_000] {
        let text: String = "長".repeat(length - 60);
        window.command(&format!("data merge storage accept:a {{t:\"{text}\"}}"), "storage accept:a").map_err(|e| format!("{length} 個字元：{e}"))?;
        window.command("execute store result storage accept:b n int 1 run data get storage accept:a t", "accept:a")?;
        window.command("data get storage accept:b n", &(length - 60).to_string())?;
        passed.push(length.to_string());
    }
    Ok(format!("{} 個字元，內容完整", passed.join("、")))
}

/// 自編的資料包，格式和伺服器相同。
fn own_pack(place: &Place, name: &str) -> Fallible<PathBuf> {
    let format = packs::formats(&place.folder.game_jar(&place.config()?))?.data;
    let source = place.home.path().join(name);
    fs::create_dir_all(source.join("data/accept/function"))?;
    let (major, minor) = (format.0, format.1);
    let range = serde_json::json!({"pack": {"description": "驗收", "pack_format": major, "min_format": [major, minor], "max_format": [major, minor]}});
    fs::write(source.join("pack.mcmeta"), range.to_string())?;
    Ok(source)
}

/// P6-U9 第 9 條。
fn pack_check(place: &Place, window: &mut Window) -> crate::Outcome {
    let config = place.config()?;
    let source = own_pack(place, "自編 資料包")?;
    let added = packs::add(&place.folder, &config, &source, &Cancel::default())?;
    let own = format!("file/{}", added.name);
    let has = |window: &mut Window, on: bool| -> Fallible<()> {
        window.ask(|id| Ask::Packs { id })?;
        window.until("資料包清單", REPLY, |window| !window.packs.is_empty())?;
        ensure!(window.packs.contains(&own) == on, "伺服器說的清單不對：{:?}", window.packs);
        Ok(())
    };
    let name = || added.name.clone();
    window.ask(|id| Ask::Pack { id, act: packs::Act::Enable { name: name() } })?;
    has(window, true)?;
    window.ask(|id| Ask::Pack { id, act: packs::Act::Disable { name: name() } })?;
    has(window, false)?;
    window.ask(|id| Ask::Pack { id, act: packs::Act::Enable { name: name() } })?;
    window.ask(|id| Ask::Pack { id, act: packs::Act::Disable { name: name() } })?;
    packs::remove(&place.folder, &config, &added.name, &|path| fs::remove_dir_all(path))?;
    Ok("加入、啟用、停用、移除都相符".into())
}

/// 不會往下掉的方塊。
fn block(at: u32) -> &'static str {
    ["stone", "dirt", "glass", "bricks", "obsidian"][at as usize % 5]
}

/// P6-T0 第 4 項、P6-U3 第 11 條：一邊改變世界一邊備份，每一份是當時的樣子。
fn backups_check(place: &Place, window: &mut Window, rounds: u32) -> crate::Outcome {
    let mut slowest = Duration::ZERO;
    for dimension in DIMENSIONS {
        window.ask(|id| Ask::Command { id, text: format!("execute in minecraft:{dimension} run forceload add 0 0") })?;
        place_block(window, dimension, "gold_block")?;
    }
    for round in 0..rounds {
        window.command(&format!("setblock 1 100 {round} minecraft:{}", block(round)), "1, 100")?;
        window.command(&format!("scoreboard objectives add r{round} dummy"), &format!("r{round}"))?;
        let begin = Instant::now();
        let before = backup::book(&place.folder).saved.len();
        window.ask(|id| Ask::Backup { id })?;
        // 備份途中繼續改變世界。
        let mut changed = 0;
        while backup::book(&place.folder).saved.len() == before {
            ensure!(begin.elapsed() < START, "備份沒有做完。");
            window.ask(|id| Ask::Command { id, text: format!("fill 2 100 0 12 110 10 minecraft:{}", block(changed)) })?;
            changed += 1;
            std::thread::sleep(Duration::from_millis(50));
        }
        slowest = slowest.max(begin.elapsed());
    }
    let status = window.status.clone().ok_or("沒有狀態")?;
    ensure!(!status.autosave_off, "自動存檔沒有恢復");
    Ok(format!("最慢 {:.1} 秒", slowest.as_secs_f32()))
}

fn place_block(window: &mut Window, dimension: &str, what: &str) -> Fallible<()> {
    // 剛強制載入的區塊要等一下才能放。
    for _ in 0..40 {
        let from = window.lines.len();
        window.ask(|id| Ask::Command { id, text: format!("execute in minecraft:{dimension} run setblock 0 100 0 minecraft:{what}") })?;
        window.until("放方塊的回覆", REPLY, |window| window.lines.len() > from)?;
        if window.lines[from..].iter().any(|line| line.contains("Changed the block")) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Err(format!("{dimension} 放不了方塊。").into())
}

fn has_block(window: &mut Window, dimension: &str, at: &str, what: &str) -> Fallible<()> {
    window.command(&format!("execute in minecraft:{dimension} if block {at} minecraft:{what}"), "Test passed").map_err(|e| format!("{dimension} 的 {at} 不是 {what}：{e}").into())
}

fn restore_check(place: &Place, rounds: u32) -> crate::Outcome {
    let config = place.config()?;
    let mut saved = backup::book(&place.folder).saved;
    saved.sort_by_key(|saved| saved.time);
    ensure!(saved.len() == rounds as usize, "有 {} 份備份，不是 {rounds} 份。", saved.len());
    for (round, saved) in (0..rounds).zip(&saved) {
        let zip = saved.local.as_ref().ok_or("本機沒有這一份")?;
        let world = keeper::world(&place.folder, &config);
        backup::restore(zip, &place.run, &world, config.core, &Cancel::default(), &|_, _| {}, &|_| Ok(()))?;
        place.session(|window| {
            for dimension in DIMENSIONS {
                has_block(window, dimension, "0 100 0", "gold_block")?;
            }
            has_block(window, "overworld", &format!("1 100 {round}"), block(round))?;
            // 下一次的東西還不能出現。
            window.command(&format!("execute if block 1 100 {} minecraft:air", round + 1), "Test passed")?;
            let errors = window.lines.iter().filter(|line| line.contains("Chunk file at") || line.contains("Couldn't load chunk")).count();
            ensure!(errors == 0, "有 {errors} 個區塊錯誤。");
            Ok(())
        })
        .map_err(|e| format!("第 {} 份：{e}", round + 1))?;
    }
    Ok("每一份都能啟動，內容是備份那一刻的".into())
}

/// P6-U5 第 8 條、P6-U2 第 10 條。
fn worlds_check(place: &Place) -> crate::Outcome {
    let config = place.config()?;
    let settings = |seed: &str, difficulty: &str| -> BTreeMap<String, String> { [("level-seed", seed), ("difficulty", difficulty)].map(|(k, v)| (k.to_owned(), v.to_owned())).into() };
    worlds::create(&place.folder, &config, "世界 甲", settings("123456", "hard"))?;
    worlds::create(&place.folder, &config, "世界 乙", settings("-98765", "peaceful"))?;
    for (name, seed, difficulty) in [("世界 甲", "123456", "Hard"), ("世界 乙", "-98765", "Peaceful"), ("世界 甲", "123456", "Hard")] {
        worlds::switch(&place.folder, &config, name, &|_| Ok(()))?;
        place.session(|window| {
            window.command("seed", seed)?;
            window.command("difficulty", difficulty)
        })
        .map_err(|e| format!("{name}：{e}"))?;
    }
    worlds::switch(&place.folder, &config, "world", &|_| Ok(()))?;
    Ok("種子和難度都跟著世界走".into())
}

/// P6-U12 第 10 條：三個維度的方塊都還在；用備份回到原版，和換之前相同。
fn paper_check(place: &Place) -> crate::Outcome {
    let version = place.config()?.version;
    let builds = paper::builds(&version)?;
    let build = builds.stable.or(builds.test).ok_or("沒有 Paper")?;
    let cancel = Cancel::default();
    switch_core(&place.home, &place.folder, Core::Paper, Some(build), &cancel, &|_| {}).map_err(|e| e.to_string())?;
    paper::stop_statistics(&place.run)?;
    let look = |window: &mut Window| DIMENSIONS.iter().try_for_each(|dimension| has_block(window, dimension, "0 100 0", "gold_block"));
    // 啟動成功之前就換回來，才用得到換之前的備份：所以先記住設定，啟動之後再放回去。
    let config = place.config()?;
    place.session(look).map_err(|e| format!("換成 Paper：{e}"))?;
    let before = config.previous.as_ref().and_then(|previous| previous.backup.clone()).ok_or("沒有換之前的備份")?;
    if place.config()?.previous.is_some() {
        go_back(&place.folder, &cancel, &|_, _| {}).map_err(|e| e.to_string())?;
    } else {
        // 已經成功啟動過：照使用者的做法，用那一份備份還原，再放回原版的 jar。
        let book = backup::book(&place.folder);
        let zip = book.saved.iter().find(|saved| saved.file == before).and_then(|saved| saved.local.clone()).ok_or("備份不見了")?;
        backup::restore(&zip, &place.run, &keeper::world(&place.folder, &config), Core::Paper, &cancel, &|_, _| {}, &|_| Ok(()))?;
        fs::copy(place.folder.game_jar(&config), place.run.join(SERVER_JAR))?;
        let mut vanilla = place.config()?;
        (vanilla.core, vanilla.build, vanilla.test_build) = (Core::Vanilla, None, false);
        place.folder.save(&vanilla)?;
        let _ = fs::remove_file(place.folder.lang_file());
    }
    place.session(look).map_err(|e| format!("回到原版：{e}"))?;
    Ok("三個維度的方塊都在，也回得去".into())
}

/// 和遊戲的伺服器清單一樣問一次：公告、人數上限。
fn ping(port: u16) -> Fallible<serde_json::Value> {
    let mut stream = TcpStream::connect(("127.0.0.1", port))?;
    stream.set_read_timeout(Some(REPLY))?;
    let host = b"127.0.0.1";
    let mut hello = vec![0, 0, host.len() as u8];
    hello.extend(host);
    hello.extend(port.to_be_bytes());
    hello.push(1);
    stream.write_all(&[&[hello.len() as u8][..], &hello, &[1, 0]].concat())?;
    let mut number = || -> Fallible<usize> {
        let (mut value, mut byte) = (0, [0]);
        for shift in 0..5 {
            stream.read_exact(&mut byte)?;
            value |= usize::from(byte[0] & 0x7f) << (7 * shift);
            if byte[0] & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err("回答的長度不對".into())
    };
    let (_, _, length) = (number()?, number()?, number()?);
    let mut text = vec![0; length];
    stream.read_exact(&mut text)?;
    Ok(serde_json::from_slice(&text)?)
}

/// P6-U2 第 10 條。
fn settings_check(place: &Place) -> crate::Outcome {
    let config = place.config()?;
    let changes = [("difficulty", "hard"), ("max-players", "7"), ("motd", "改過的 公告"), ("gamemode", "adventure")];
    let changes = changes.map(|(key, value)| (key.to_owned(), value.to_owned())).into();
    settings::save(&Servers::new(&place.home), &place.folder, &config, &changes, None).map_err(|e| format!("{e:?}"))?;
    let port = Properties::parse(&fs::read(place.run.join("server.properties"))?).get("server-port").and_then(|port| port.parse().ok()).ok_or("沒有連接埠")?;
    let shown = place.session(|window| {
        // Paper 的難度是啟動之後才送的，等一下再問。
        let hard = (0..20).any(|_| {
            std::thread::sleep(Duration::from_millis(500));
            window.command("difficulty", "The difficulty is Hard").is_ok()
        });
        ensure!(hard, "難度沒有改變");
        ping(port)
    })?;
    ensure!(shown["players"]["max"] == 7 && shown["description"].to_string().contains("改過的 公告"), "伺服器說的不對：{shown}");
    Ok("難度、人數和公告都生效；模式要玩家進去才看得到".into())
}

/// 停止時加入，而且記下「下次啟動後啟用」：伺服器自己也會啟用新的，不能因此當成失敗。
fn waiting_pack_check(place: &Place) -> crate::Outcome {
    let config = place.config()?;
    let added = packs::add(&place.folder, &config, &own_pack(place, "等著 啟用")?, &Cancel::default())?;
    players::set_pending_packs(&place.folder, vec![packs::Act::Enable { name: added.name.clone() }])?;
    let own = format!("file/{}", added.name);
    let before = failures(place);
    place.session(|window| {
        window.ask(|id| Ask::Packs { id })?;
        window.until("資料包清單", REPLY, |window| window.packs.contains(&own))
    })?;
    ensure!(failures(place) == before && players::pending_packs(&place.folder).is_empty(), "當成失敗了");
    ensure!(packs::enabled(&place.folder, &config).is_some_and(|all| all.contains(&own)), "停止後從 level.dat 看不到：{:?}", packs::enabled(&place.folder, &config));
    Ok("啟動後就啟用；停止時從 level.dat 也看得到".into())
}

fn events(place: &Place) -> Vec<Happened> {
    journal::read(&place.folder.events())
}

fn failures(place: &Place) -> usize {
    events(place).iter().filter(|event| event.what == What::ActFailed).count()
}

fn running(place: &Place) -> Fallible<Identity> {
    Ok(read_json::<Running>(&place.folder.run_file())?.ok_or("沒有執行中的 Java")?.java)
}

/// P6-U10 第 3 條，用真的 Java。
fn crash_check(place: &Place) -> crate::Outcome {
    let mut config = place.config()?;
    config.restart = true;
    place.folder.save(&config)?;
    let mut window = place.start()?;
    let first = running(place)?;
    first.end()?;
    let begin = Instant::now();
    window.until("等待重開", REPLY, |window| window.status.as_ref().is_some_and(|status| status.state == State::Waiting))?;
    window.until("重開完成", START, |window| window.status.as_ref().is_some_and(|status| status.state == State::Running))?;
    let took = begin.elapsed();
    ensure!(running(place)? != first, "還是同一個 Java");
    place.stop(&mut window)?;
    config.restart = false;
    place.folder.save(&config)?;
    Ok(format!("{:.0} 秒後可以再加入", took.as_secs_f32()))
}

/// P6-U6 第 6 條：和 Windows 自己說的（工作管理員用的是同一個來源）相差 10% 以內。
fn usage_check(place: &Place) -> crate::Outcome {
    let java = running(place)?;
    let before = usage::read(java)?;
    let script = format!(
        "$p = Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter 'IDProcess={0}'; $q = Get-Process -Id {0}; \"$($p.WorkingSetPrivate) $([int64]($q.TotalProcessorTime.TotalMilliseconds))\"",
        java.id
    );
    let output = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &script]).output()?;
    let after = usage::read(java)?;
    let text = String::from_utf8_lossy(&output.stdout);
    let numbers: Vec<u64> = text.split_whitespace().filter_map(|word| word.parse().ok()).collect();
    let [memory, cpu] = numbers[..] else { return Err(format!("Windows 沒有回答：{text}").into()) };
    let near = |ours: u64, theirs: u64| ours.abs_diff(theirs) * 10 <= theirs;
    ensure!(near(after.memory, memory), "記憶體 {} 和 {memory}", after.memory);
    ensure!((before.cpu_ms * 9 / 10..=after.cpu_ms * 11 / 10).contains(&cpu), "CPU {}～{} 和 {cpu} 毫秒", before.cpu_ms, after.cpu_ms);
    Ok(format!("記憶體 {} MB 和 {} MB，CPU 時間 {} 和 {cpu} 毫秒", after.memory / 1_000_000, memory / 1_000_000, after.cpu_ms))
}

/// P6-T0 第 2 項：保管程序被結束，Java 還在、不會占滿 CPU，也認得出「失去控制」。
fn lost_check(place: &Place) -> crate::Outcome {
    let window = place.start()?;
    let java = running(place)?;
    let keeper = proc::parent(java.id).ok_or("找不到保管程序")?;
    let stopped = std::process::Command::new("taskkill").args(["/F", "/PID", &keeper.to_string()]).output()?;
    ensure!(stopped.status.success(), "沒有結束保管程序");
    drop(window);
    std::thread::sleep(Duration::from_secs(2));
    ensure!(presence(&place.folder)? == Presence::Lost(java), "沒有認出「失去控制」：{:?}", presence(&place.folder)?);
    let before = usage::read(java)?;
    std::thread::sleep(Duration::from_secs(10));
    let after = usage::read(java)?;
    let percent = (after.cpu_ms - before.cpu_ms) as f64 / 10_000.0 / f64::from(after.cores) * 100.0;
    java.end()?;
    std::thread::sleep(Duration::from_secs(2));
    ensure!(percent < 20.0, "CPU 用了 {percent:.0}%");
    // 結束之後可以再啟動，世界沒有壞。
    place.session(|window| has_block(window, "overworld", "0 100 0", "gold_block"))?;
    Ok(format!("Java 還在，CPU {percent:.1}%；強制結束後可以再啟動"))
}

/// P6-U3 第 12 條：2 GB 的世界要備份多久，伺服器有沒有變慢。
fn big_check(place: &Place) -> crate::Outcome {
    let world = place.run.join(keeper::world(&place.folder, &place.config()?));
    // 不會載入的區域檔，內容和真的一樣壓不小。
    let region = world.join("region");
    fs::create_dir_all(&region)?;
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut block = vec![0u8; 8 << 20];
    for at in 0..256 {
        for word in block.chunks_exact_mut(8) {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            word.copy_from_slice(&seed.to_le_bytes());
        }
        fs::write(region.join(format!("r.{}.5000.mca", 5_000 + at)), &block)?;
    }
    let result = place.session(|window| {
        let tick = |window: &mut Window| -> Fallible<String> {
            let from = window.lines.len();
            window.command("tick query", "Average time per tick")?;
            let line = window.lines[from..].iter().find(|line| line.contains("Average time per tick")).cloned().unwrap_or_default();
            Ok(line.split("tick: ").nth(1).unwrap_or(&line).to_owned())
        };
        let idle = tick(window)?;
        let before = backup::book(&place.folder).saved.len();
        let begin = Instant::now();
        window.ask(|id| Ask::Backup { id })?;
        let mut during = String::new();
        while backup::book(&place.folder).saved.len() == before {
            ensure!(begin.elapsed() < START, "備份沒有做完。");
            std::thread::sleep(Duration::from_secs(1));
            during = tick(window)?;
        }
        Ok(format!("{:.0} 秒；每一刻平時 {idle}，備份時 {during}", begin.elapsed().as_secs_f32()))
    });
    for at in 0..256 {
        let _ = fs::remove_file(region.join(format!("r.{}.5000.mca", 5_000 + at)));
    }
    result
}
