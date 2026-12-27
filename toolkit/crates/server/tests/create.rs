//! 建立、匯入伺服器和 EULA 的驗收（更新計畫 v6.1 的 P6-U1）。用假的 Mojang 網站和假伺服器，不連網路。

mod common;
#[path = "common/site.rs"]
mod site;

use std::collections::BTreeMap;
use std::fs;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, SystemTime};

use anvilkit_component::Home;
use anvilkit_server::backup::{self, BACKUPS_ENV};
use anvilkit_server::check::{Problem, check};
use anvilkit_server::console::Core;
use anvilkit_server::create::{CreateError, Step, Wish, accept_eula, adopt, adopt_until, create};
use anvilkit_server::fetch::Cancel;
use anvilkit_server::folder::{BackupPlan, Config, Folder, Place, Servers};
use anvilkit_server::java::{self, JAVA_ENV};
use anvilkit_server::mojang::{MOJANG_ENV, Needs, Versions};
use anvilkit_server::properties::Properties;
use anvilkit_server::upgrade::{go_back, newer, settled, upgrade};
use sha1::{Digest, Sha1};
use site::Site;

const LANG: &str = r#"{"commands.stop.stopping":"要關門了"}"#;

/// 全部的測試共用一個網站：位置寫在環境變數，只能設一次。
static SITE: LazyLock<Site> = LazyLock::new(|| {
    let site = Site::open();
    let good = common::jar("1.21.11", LANG);
    // 官方程式產生設定檔時會失敗的 jar：假伺服器看結尾判斷。
    let mut broken = common::jar("1.21.8", LANG);
    broken.extend(b"broken");
    let next = common::jar("26.1", LANG);
    let versions = [
        ("26.2", "release", good.clone(), sha1(b"other")),
        ("26.1", "release", next.clone(), sha1(&next)),
        ("1.21.11", "release", good.clone(), sha1(&good)),
        ("1.21.10", "release", good.clone(), sha1(b"other")),
        ("1.21.9", "release", b"!cut".to_vec(), sha1(b"other")),
        ("1.21.8", "release", broken.clone(), sha1(&broken)),
        ("26w01a", "snapshot", vec![], String::new()),
        ("1.20.4", "release", vec![], String::new()),
    ];
    let mut list = Vec::new();
    for (version, kind, jar, sum) in versions {
        let url = site.put(&format!("/{version}/server.jar"), &jar);
        let size = if jar == b"!cut" { 100 } else { jar.len() };
        let info = serde_json::json!({
            "downloads": {"server": {"url": url, "sha1": sum, "size": size}},
            "javaVersion": {"component": "java-runtime-delta", "majorVersion": 21},
        })
        .to_string();
        let url = site.put(&format!("/{version}.json"), info.as_bytes());
        list.push(serde_json::json!({"id": version, "type": kind, "url": url, "sha1": sha1(info.as_bytes())}));
    }
    site.put("/version_manifest_v2.json", serde_json::json!({ "versions": list }).to_string().as_bytes());

    let release = b"JAVA_VERSION=\"21.0.7\"\n";
    let exe = site.put("/java/java.exe", b"exe");
    let modules = site.put("/java/modules", b"modules");
    let note = site.put("/java/release", release);
    let raw = |url: &str, bytes: &[u8]| {
        serde_json::json!({"type": "file", "downloads": {"raw": {"url": url, "sha1": sha1(bytes), "size": bytes.len()}}})
    };
    let kinds = [
        ("good", serde_json::json!({"bin": {"type": "directory"}, "bin/java.exe": raw(&exe, b"exe"), "lib/modules": raw(&modules, b"modules"), "release": raw(&note, release)})),
        ("wrong", serde_json::json!({"bin/java.exe": raw(&exe, b"exf"), "release": raw(&note, release)})),
        ("outside", serde_json::json!({"../java.exe": raw(&exe, b"exe")})),
    ];
    let mut all = serde_json::Map::new();
    for (kind, files) in kinds {
        let text = serde_json::json!({ "files": files }).to_string();
        let url = site.put(&format!("/java/{kind}.json"), text.as_bytes());
        let manifest = serde_json::json!({"url": url, "sha1": sha1(text.as_bytes()), "size": text.len()});
        all.insert(kind.into(), serde_json::json!([{ "manifest": manifest }]));
    }
    site.put("/all.json", serde_json::json!({ "windows-x64": all }).to_string().as_bytes());

    // SAFETY: 第一次用到網站時設定，這時測試還沒有讀這些環境變數。
    unsafe {
        std::env::set_var(MOJANG_ENV, &site.url);
        std::env::set_var(JAVA_ENV, env!("CARGO_BIN_EXE_fake-server"));
        std::env::set_var(BACKUPS_ENV, tempfile::tempdir().unwrap().keep());
    }
    site
});

/// 建立時會挑沒有人用的連接埠，同時進行會互相影響。
static TURN: Mutex<()> = Mutex::new(());

fn sha1(bytes: &[u8]) -> String {
    Sha1::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn home() -> (tempfile::TempDir, Home) {
    LazyLock::force(&SITE);
    let dir = tempfile::tempdir().unwrap();
    let home = Home::at(dir.path().join("AnvilKit"));
    (dir, home)
}

fn wish(name: &str, version: &str) -> Wish {
    Wish { core: Core::Vanilla, test_build: false, statistics: false, name: name.into(), version: version.into(), memory_mb: 2_048, files: None, backup: BackupPlan::default() }
}

fn make(home: &Home, wish: &Wish) -> Result<Folder, CreateError> {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    // 編號是秒數，不同測試的會相同，所以備份要各放各的。
    let backup = BackupPlan { folder: Some(home.path().join("備份")), ..wish.backup.clone() };
    create(home, &Wish { backup, ..wish.clone() }, &Cancel::default(), &|_| {})
}

fn files(folder: &Folder) -> PathBuf {
    folder.files(&folder.config().unwrap())
}

/// 資料夾裡的每個檔案和修改時間。
fn snapshot(root: &Path) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
    let mut all = BTreeMap::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else {
                all.insert(path.clone(), (fs::read(&path).unwrap(), entry.metadata().unwrap().modified().unwrap()));
            }
        }
    }
    all
}

#[test]
fn only_supported_releases_are_offered() {
    LazyLock::force(&SITE);
    assert_eq!(Versions::fetch().unwrap().supported(), ["26.2", "26.1", "1.21.11", "1.21.10", "1.21.9", "1.21.8"]);
    assert!(SITE.asked.lock().unwrap().contains(&"/version_manifest_v2.json".into()));
}

/// 第 2 條：按下按鈕之前是 `false`；同意 A 之後 B 仍然要問；其他內容不變。
#[test]
fn each_server_asks_for_the_eula() {
    let (_dir, home) = home();
    let steps = Mutex::new(vec![]);
    let first = {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        create(&home, &wish(" 週末生存 ", "1.21.11"), &Cancel::default(), &|step| steps.lock().unwrap().push(step)).unwrap()
    };
    let steps = steps.into_inner().unwrap();
    assert!(matches!(steps[..], [Step::List, Step::Jar { .. }, .., Step::Settings]), "{steps:?}");
    let second = make(&home, &wish("第二個", "1.21.11")).unwrap();
    assert_ne!(first.id, second.id);
    assert_eq!(Servers::new(&home).list().len(), 2);
    assert_eq!(first.config().unwrap().name, "週末生存");

    let eula = |folder: &Folder| fs::read_to_string(files(folder).join("eula.txt")).unwrap();
    for folder in [&first, &second] {
        assert_eq!(eula(folder), "#自編的說明\neula=false\n");
        assert!(!files(folder).join("ran.txt").exists(), "只能執行 --initSettings");
        assert!(check(&home, folder, &folder.config().unwrap()).contains(&Problem::Eula));
    }
    accept_eula(&first).unwrap();
    assert_eq!(eula(&first), "#自編的說明\neula=true\n");
    assert_eq!(eula(&second), "#自編的說明\neula=false\n");
    assert!(!check(&home, &first, &first.config().unwrap()).contains(&Problem::Eula));

    // 兩個伺服器的連接埠不同，名稱寫進 MOTD。
    let read = |folder: &Folder| Properties::parse(&fs::read(files(folder).join("server.properties")).unwrap());
    assert_eq!(read(&first).get("motd"), Some("週末生存"));
    assert_ne!(read(&first).get("server-port"), read(&second).get("server-port"));

    // 沒有 `eula.txt` 時不自己做一個，使用者按了才做。
    fs::remove_file(files(&second).join("eula.txt")).unwrap();
    assert!(check(&home, &second, &second.config().unwrap()).contains(&Problem::Eula));
    assert!(!files(&second).join("eula.txt").exists());
    accept_eula(&second).unwrap();
    assert_eq!(eula(&second), "eula=true\n");
}

/// 遊戲讀不讀得懂要和檢查說的一樣；還沒有同意的，按了同意之後遊戲也要讀得懂。
/// 最後一欄是真的遊戲（Java 的 `Properties` 加上 `Boolean.parseBoolean`）讀起來的結果。
#[test]
fn every_way_to_write_the_eula() {
    let (dir, home) = home();
    let place = dir.path().join("還沒啟動過的");
    fs::create_dir_all(&place).unwrap();
    fs::write(place.join("server.jar"), common::jar("1.21.11", LANG)).unwrap();
    let folder = adopt(&home, "甲", &place).unwrap();
    let needs = || check(&home, &folder, &folder.config().unwrap()).contains(&Problem::Eula);
    assert!(needs() && !place.join("eula.txt").exists(), "匯入和檢查都不能自己做一個");
    let utf16: Vec<u8> = "\u{feff}eula=true\r\n".encode_utf16().flat_map(u16::to_le_bytes).collect();
    for (what, text, game) in [
        ("平常的", &b"#x\neula=true\n"[..], true),
        ("大寫、用冒號", b"eula: TRUE\n", true),
        ("後面的算數", b"eula=true\neula=false\n", false),
        ("在 cmd 執行 echo eula=true > eula.txt，後面多一個空白", b"eula=true \r\n", false),
        ("在 PowerShell 執行同一句，存成 UTF-16", &utf16, false),
        ("記事本存成有 BOM 的", b"\xef\xbb\xbfeula=true\r\n", false),
        ("空的", b"", false),
        ("只有註解，最後沒有換行", b"#eula=true", false),
        ("註解不是 UTF-8", b"#\xbb\xa1\xa9\xfa\neula=false\nx=1\n", false),
    ] {
        fs::write(place.join("eula.txt"), text).unwrap();
        assert_eq!(!needs(), game, "{what}");
        accept_eula(&folder).unwrap_or_else(|e| panic!("{what}：{e}"));
        assert!(!needs(), "{what}：按了同意還是不行");
        // 其他內容一個位元組都不改。
        let now = fs::read(place.join("eula.txt")).unwrap();
        let rest = |text: &[u8]| text.split(|byte| *byte == b'\n').filter(|line| !line.starts_with(b"eula")).collect::<Vec<_>>().concat();
        assert!(rest(&now).starts_with(&rest(text)), "{what}：{now:?}");
    }
    // 資料夾不在時不另外建立一個。
    fs::rename(&place, dir.path().join("拔掉了")).unwrap();
    assert!(accept_eula(&folder).is_err() && !place.exists());
}

/// 第 3 條：說明原因，不留下半個伺服器，而且可以再做一次。
#[test]
fn failures_leave_nothing_behind() {
    let (dir, home) = home();
    let servers = Servers::new(&home);
    let nothing = |wish: &Wish| {
        assert!(servers.list().is_empty());
        assert_eq!(fs::read_dir(servers.path()).map_or(0, Iterator::count), 0, "{}", wish.version);
        assert!(wish.files.as_ref().is_none_or(|files| !files.exists()));
    };
    for (version, expected) in [
        ("1.21.10", "和官方的不同"),
        ("1.21.9", "沒有下載到 server.jar"),
        ("1.21.8", "沒有產生設定檔"),
        ("1.21.7", "官方清單上沒有這個版本"),
    ] {
        for custom in [None, Some(dir.path().join("自己選的 位置"))] {
            let wish = Wish { files: custom, ..wish("a", version) };
            let error = make(&home, &wish).unwrap_err().to_string();
            assert!(error.contains(expected), "{version}：{error}");
            nothing(&wish);
        }
    }
    // 在每一步取消。
    for at in 0..3 {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let (cancel, wish) = (Cancel::default(), wish("a", "1.21.11"));
        let stop = |step| {
            if at == match step { Step::List => 0, Step::Jar { .. } | Step::Java { .. } | Step::Core => 1, Step::Settings => 2 } {
                cancel.now();
            }
        };
        assert!(matches!(create(&home, &wish, &cancel, &stop), Err(CreateError::Cancelled)), "{at}");
        nothing(&wish);
    }
    for name in ["", "  ", "a\nb", &"字".repeat(61)] {
        assert!(matches!(make(&home, &wish(name, "1.21.11")), Err(CreateError::Name(_))));
    }
    // 已經有東西的資料夾不能用，也不會動到裡面的檔案。
    let used = dir.path().join("used");
    fs::create_dir_all(&used).unwrap();
    fs::write(used.join("重要.txt"), "x").unwrap();
    let wish = Wish { files: Some(used.clone()), ..wish("a", "1.21.11") };
    assert!(matches!(make(&home, &wish), Err(CreateError::Name(reason)) if reason.contains("重要.txt")));
    assert_eq!(fs::read_to_string(used.join("重要.txt")).unwrap(), "x");
    // 再做一次就成功。
    let wish = Wish { files: Some(dir.path().join("自己選的 位置")), ..wish };
    let folder = make(&home, &wish).unwrap();
    assert_eq!(files(&folder), wish.files.unwrap());
}

/// 第 4 條：匯入時原來的檔案完全不變；不是官方原版時拒絕。
#[test]
fn importing_changes_nothing() {
    let (dir, home) = home();
    let old = dir.path().join("舊的 伺服器");
    fs::create_dir_all(old.join("world")).unwrap();
    let jar = common::jar("1.21.11", LANG);
    fs::write(old.join("minecraft_server.jar"), &jar).unwrap();
    fs::write(old.join("不是伺服器.jar"), "x").unwrap();
    fs::write(old.join("eula.txt"), "eula=true\n").unwrap();
    fs::write(old.join("server.properties"), "motd=舊的\n").unwrap();
    fs::write(old.join("world/level.dat"), "x").unwrap();
    let before = snapshot(&old);
    let folder = adopt(&home, "舊的", &old).unwrap();
    assert_eq!(snapshot(&old), before);
    let config = folder.config().unwrap();
    assert_eq!((config.jar.as_deref(), config.folder.as_deref()), (Some("minecraft_server.jar"), Some(&*old)));
    assert_eq!(folder.jar(&config), old.join("minecraft_server.jar"));
    assert!(matches!(adopt(&home, "再一次", &old), Err(CreateError::Name(_))));

    let changed = dir.path().join("changed");
    fs::create_dir_all(&changed).unwrap();
    for (name, bytes) in [
        ("paper.jar", [jar.clone(), b"changed".to_vec()].concat()),
        ("old.jar", common::jar("1.20.4", LANG)),
        ("mod.jar", common::zip(&[("a", b"b")])),
    ] {
        fs::write(changed.join(name), bytes).unwrap();
        let before = snapshot(&changed);
        assert!(matches!(adopt(&home, "a", &changed), Err(CreateError::Failed(_))), "{name}");
        assert_eq!(snapshot(&changed), before);
        fs::remove_file(changed.join(name)).unwrap();
    }
    assert!(adopt(&home, "a", &dir.path().join("none")).is_err());
    assert_eq!(Servers::new(&home).list().len(), 1);
}

/// 核對途中取消：不會加進清單，也不留下做到一半的資料夾。
#[test]
fn importing_can_be_cancelled() {
    let (dir, home) = home();
    let old = dir.path().join("舊的");
    fs::create_dir_all(&old).unwrap();
    fs::write(old.join("server.jar"), common::jar("1.21.11", LANG)).unwrap();
    let cancel = Cancel::default();
    cancel.now();
    assert!(matches!(adopt_until(&home, "甲", &old, &cancel), Err(CreateError::Cancelled)));
    assert!(Servers::new(&home).list().is_empty());
    assert!(adopt_until(&home, "甲", &old, &Cancel::default()).is_ok());
}

/// 第 12 條的自動部分：每個檔案都核對；沒做完的 Java 不會被當成裝好了。
#[test]
fn java_is_downloaded_and_checked() {
    let (_dir, home) = home();
    let needs = |component: &str| Needs { component: component.into(), major_version: 21 };
    for bad in ["wrong", "outside", "none"] {
        assert!(java::install(&home, &needs(bad), &Cancel::default(), &|_, _| {}).is_err(), "{bad}");
        assert!(!home.path().join("java").join(bad).exists());
    }
    let last = Mutex::new((0, 0));
    let good = java::install(&home, &needs("good"), &Cancel::default(), &|done, total| {
        let mut last = last.lock().unwrap();
        *last = (*last).max((done, total));
    })
    .unwrap();
    assert_eq!((fs::read(&good).unwrap(), java::major(&good)), (b"exe".to_vec(), Some(21)));
    let (done, total) = last.into_inner().unwrap();
    assert!(done == total && total > 0);
    assert!(!home.path().join("java/good.part").exists());
    // 之後被刪掉一個檔案：再準備一次就好。以前沒下載完、現在已經沒有的檔案不能混進來。
    let root = home.path().join("java/good");
    fs::remove_file(root.join("lib/modules")).unwrap();
    fs::create_dir_all(home.path().join("java/good.part/bin")).unwrap();
    fs::write(home.path().join("java/good.part/bin/old.dll"), "舊版的").unwrap();
    java::install(&home, &needs("good"), &Cancel::default(), &|_, _| {}).unwrap();
    assert_eq!(fs::read(root.join("lib/modules")).unwrap(), b"modules");
    assert!(!root.join("bin/old.dll").exists());
}

/// 第 5 條：好幾種問題同時發生時，一次列完。
#[test]
fn every_problem_is_listed_at_once() {
    let (_dir, home) = home();
    let folder = Servers::new(&home).folder("a").unwrap();
    let mut config = Config::new("a", "1.21.11");
    config.memory_mb = u32::MAX;
    folder.save(&config).unwrap();
    let files = files(&folder);
    fs::create_dir_all(files.join("我的世界")).unwrap();
    let busy = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
    let port = busy.local_addr().unwrap().port();
    fs::write(files.join("server.properties"), format!("server-port={port}\nlevel-name=我的世界\n")).unwrap();
    fs::write(files.join("我的世界/level.dat"), "壞掉").unwrap();
    let lock = fs::File::create(files.join("我的世界/session.lock")).unwrap();
    lock.lock().unwrap();
    fs::write(files.join("ops.json"), "{}").unwrap();
    fs::write(files.join("whitelist.json"), "[]").unwrap();
    fs::write(files.join("banned-ips.json"), "").unwrap();
    let before = snapshot_names(&files);
    let found = check(&home, &folder, &config);
    let has = |test: fn(&Problem) -> bool| found.iter().filter(|problem| test(problem)).count();
    assert_eq!(has(|p| matches!(p, Problem::Eula)), 1);
    assert_eq!(has(|p| matches!(p, Problem::Jar { .. })), 1);
    assert_eq!(has(|p| matches!(p, Problem::Port { .. })), 1);
    assert_eq!(has(|p| matches!(p, Problem::WorldUsed)), 1);
    assert_eq!(has(|p| matches!(p, Problem::WorldBroken { .. })), 1);
    assert_eq!(has(|p| matches!(p, Problem::PlayerFile { .. })), 2);
    assert_eq!(has(|p| matches!(p, Problem::Memory { .. })), 1);
    assert_eq!(snapshot_names(&files), before, "檢查不能修改任何東西");

    // 都修好之後就沒有問題；Java 由假伺服器代替，沒有版本可看。
    drop((busy, lock));
    std::thread::sleep(Duration::from_millis(50));
    fs::write(files.join("server.jar"), common::jar("1.21.11", LANG)).unwrap();
    fs::write(files.join("eula.txt"), "eula=true\n").unwrap();
    fs::remove_dir_all(files.join("我的世界")).unwrap();
    fs::remove_file(files.join("ops.json")).unwrap();
    fs::remove_file(files.join("banned-ips.json")).unwrap();
    config.memory_mb = 512;
    let found = check(&home, &folder, &config);
    assert!(found.iter().all(|problem| matches!(problem, Problem::Memory { .. })), "{found:?}");
}

fn snapshot_names(root: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = fs::read_dir(root).unwrap().flatten().map(|entry| entry.path()).collect();
    all.sort();
    all
}

/// P6-U3 第 10 條：備份沒有成功就不換；不能換成舊的；新版啟動不了時可以用備份回去。
#[test]
fn changing_the_version_can_be_undone() {
    let (_dir, home) = home();
    let folder = make(&home, &wish("甲", "1.21.11")).unwrap();
    let config = || folder.config().unwrap();
    let go = |version: &str| upgrade(&home, &folder, version, None, &Cancel::default(), &|_| {});
    let place = files(&folder);
    let world = place.join("world");
    fs::create_dir_all(&world).unwrap();
    fs::write(world.join("level.dat"), common::level(1)).unwrap();
    fs::write(world.join("內容"), "舊版的世界").unwrap();
    let list = Versions::fetch().unwrap();
    assert_eq!(newer(&list, &config()), ["26.2", "26.1"]);
    // 新版的 AnvilKit 建立的，這一版不認得：不能把舊的當成新的。
    assert!(newer(&list, &Config { version: "99.1".into(), ..config() }).is_empty());
    let java = PathBuf::from("D:/選的/java.exe");
    folder.change(|config| config.java = Some(java.clone())).unwrap();

    let before = snapshot(&place);
    for bad in ["1.21.11", "1.21.10", "26.2", "9.9"] {
        assert!(go(bad).is_err(), "{bad}");
        assert_eq!((snapshot(&place), config().version), (before.clone(), "1.21.11".into()), "{bad}");
    }
    // 備份做不成。
    fs::write(world.join("level.dat"), "壞掉").unwrap();
    assert!(go("26.1").unwrap_err().to_string().contains("備份沒有成功"));
    assert_eq!(config().version, "1.21.11");
    assert!(!place.join("server-26.1.jar").exists());
    fs::write(world.join("level.dat"), common::level(1)).unwrap();

    let old_jar = fs::read(place.join("server.jar")).unwrap();
    go("26.1").unwrap();
    assert_eq!(config().version, "26.1");
    assert_ne!(fs::read(place.join("server.jar")).unwrap(), old_jar);
    let held = backup::book(&folder).saved;
    assert!(held.len() == 1 && held[0].hold && held[0].manual);
    assert!(go("26.2").is_err(), "還沒有成功啟動過，不能再換");
    // 新版把世界改壞了，換回去。
    fs::write(world.join("內容"), "新版改過").unwrap();
    go_back(&folder, &Cancel::default(), &|_, _| {}).unwrap();
    assert_eq!((config().version.as_str(), config().previous, config().java), ("1.21.11", None, Some(java)));
    assert_eq!(fs::read(place.join("server.jar")).unwrap(), old_jar);
    assert_eq!(fs::read_to_string(world.join("內容")).unwrap(), "舊版的世界");
    assert!(go_back(&folder, &Cancel::default(), &|_, _| {}).is_err());

    // 成功啟動之後就不必再留。
    go("26.1").unwrap();
    settled(&folder).unwrap();
    assert!(!place.join("server-1.21.11.jar").exists() && config().previous.is_none());
    assert!(backup::book(&folder).saved.iter().all(|saved| saved.manual), "備份還在，只是不必留在本機");
    assert!(!backup::book(&folder).saved.last().unwrap().hold);
}

fn upgraded(home: &Home) -> (Folder, PathBuf) {
    let folder = make(home, &wish("甲", "1.21.11")).unwrap();
    let place = files(&folder);
    fs::create_dir_all(place.join("world")).unwrap();
    fs::write(place.join("world/level.dat"), common::level(1)).unwrap();
    fs::write(place.join("world/內容"), "甲世界").unwrap();
    (folder, place)
}

#[test]
fn going_back_restores_the_world_that_was_saved() {
    let (_dir, home) = home();
    let (folder, place) = upgraded(&home);
    upgrade(&home, &folder, "26.1", None, &Cancel::default(), &|_| {}).unwrap();
    fs::create_dir_all(place.join("other")).unwrap();
    fs::write(place.join("other/level.dat"), common::level(1)).unwrap();
    fs::write(place.join("other/內容"), "乙世界").unwrap();
    let text = fs::read_to_string(place.join("server.properties")).unwrap().replace("level-name=world", "level-name=other");
    fs::write(place.join("server.properties"), text).unwrap();
    fs::write(place.join("world/內容"), "新版改過").unwrap();
    // 本機的備份不見了，就用同步資料夾裡的。
    let cloud = place.join("cloud.zip");
    backup::change(&folder, |book| {
        let saved = book.saved.last_mut().unwrap();
        fs::rename(saved.local.as_ref().unwrap(), &cloud).unwrap();
        saved.cloud = Some(cloud.clone());
    })
    .unwrap();
    go_back(&folder, &Cancel::default(), &|_, _| {}).unwrap();
    assert_eq!(fs::read_to_string(place.join("other/內容")).unwrap(), "乙世界");
    assert_eq!(fs::read_to_string(place.join("world/內容")).unwrap(), "甲世界");
    let text = fs::read(place.join("server.properties")).unwrap();
    assert_eq!(Properties::parse(&text).get("level-name"), Some("world"), "也換回原來的世界");
}

/// 換回去時舊的 jar 正被占用：放回新版的樣子；再按一次就換好，不再還原一次世界。
#[test]
fn going_back_continues_after_a_failure() {
    let (_dir, home) = home();
    let (folder, place) = upgraded(&home);
    upgrade(&home, &folder, "26.1", None, &Cancel::default(), &|_| {}).unwrap();
    let new = fs::read(place.join("server.jar")).unwrap();
    let busy = fs::OpenOptions::new().read(true).share_mode(0).open(place.join("server-1.21.11.jar")).unwrap();
    assert!(go_back(&folder, &Cancel::default(), &|_, _| {}).is_err());
    assert_eq!(
        (folder.config().unwrap().version.as_str(), fs::read(place.join("server.jar")).unwrap() == new),
        ("26.1", true)
    );
    drop(busy);
    go_back(&folder, &Cancel::default(), &|_, _| {}).unwrap();
    assert_eq!(folder.config().unwrap().version, "1.21.11");
    assert_eq!(fs::read_to_string(place.join("world/內容")).unwrap(), "甲世界");
    let away = snapshot_names(&place).iter().filter(|path| path.to_string_lossy().contains("還原前")).count();
    assert_eq!(away, 1);
    assert!(!place.join("server-back.jar").exists() && !folder.path().join("replacing.json").exists());
}

#[test]
fn going_back_works_without_the_new_jar() {
    let (_dir, home) = home();
    let (folder, place) = upgraded(&home);
    upgrade(&home, &folder, "26.1", None, &Cancel::default(), &|_| {}).unwrap();
    fs::remove_file(place.join("server.jar")).unwrap();
    go_back(&folder, &Cancel::default(), &|_, _| {}).map_err(|e| e.to_string()).unwrap();
}

#[test]
fn an_interrupted_upgrade_can_be_done_again() {
    let (_dir, home) = home();
    let (folder, place) = upgraded(&home);
    fs::rename(place.join("server.jar"), place.join("server-1.21.11.jar")).unwrap();
    upgrade(&home, &folder, "26.1", None, &Cancel::default(), &|_| {}).map_err(|e| e.to_string()).unwrap();
}

/// 匯入的資料夾裡已經有別的 `server.jar`，換版本不能蓋掉它。
#[test]
fn upgrading_keeps_other_jars() {
    let (dir, home) = home();
    for (at, theirs) in ["server.jar", "server-1.21.11.jar"].into_iter().enumerate() {
        let old = dir.path().join(format!("匯入 {at}"));
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("minecraft_server.jar"), common::jar("1.21.11", LANG)).unwrap();
        let mine = common::zip(&[("使用者自己的", b"x")]);
        fs::write(old.join(theirs), &mine).unwrap();
        let folder = adopt(&home, "甲", &old).unwrap();
        assert_eq!(folder.config().unwrap().jar.as_deref(), Some("minecraft_server.jar"));
        let before = snapshot(&old);
        upgrade(&home, &folder, "26.1", None, &Cancel::default(), &|_| {}).unwrap();
        assert_eq!(fs::read(old.join(theirs)).unwrap(), mine);
        let config = folder.config().unwrap();
        assert_eq!(fs::read(folder.jar(&config)).unwrap(), common::jar("26.1", LANG), "{:?}", config.jar);
        go_back(&folder, &Cancel::default(), &|_, _| {}).unwrap();
        assert_eq!(snapshot(&old), before);
        upgrade(&home, &folder, "26.1", None, &Cancel::default(), &|_| {}).unwrap();
        settled(&folder).unwrap();
        assert_eq!(fs::read(old.join(theirs)).unwrap(), mine);
    }
}

/// 位置有表情符號或太長時 Java 執行不了：下載之前就說，匯入時也不動。官方程式失敗時要說出原因。
#[test]
fn places_java_cannot_use_are_refused_first() {
    let (dir, home) = home();
    for (place, expected) in [(dir.path().join("🎮 伺服器"), "🎮"), (dir.path().join("長".repeat(150)).join("路".repeat(150)), "太長")] {
        let wish = Wish { files: Some(place.clone()), ..wish("甲", "1.21.11") };
        let error = create(&home, &wish, &Cancel::default(), &|step| panic!("已經開始做了：{step:?}")).unwrap_err().to_string();
        assert!(error.contains(expected) && !place.exists(), "{error}");
        fs::create_dir_all(&place).unwrap();
        fs::write(place.join("server.jar"), common::jar("1.21.11", LANG)).unwrap();
        let error = adopt(&home, "甲", &place).unwrap_err().to_string();
        assert!(error.contains(expected), "{error}");
    }
    assert!(Servers::new(&home).list().is_empty());
}

/// 整個 AnvilKit 資料夾和備份一起搬到別的位置（換電腦、磁碟代號改了）：照樣換得回去，同名的別的檔案不能用。
#[test]
fn going_back_finds_a_backup_that_was_moved() {
    let (dir, _) = home();
    let (old, new) = (dir.path().join("old"), dir.path().join("new"));
    let (folder, _) = upgraded(&Home::at(old.join("AnvilKit")));
    let home = Home::at(old.join("AnvilKit"));
    upgrade(&home, &folder, "26.1", None, &Cancel::default(), &|_| {}).unwrap();
    fs::rename(&old, &new).unwrap();
    let folder = Servers::new(&Home::at(new.join("AnvilKit"))).folder(&folder.id).unwrap();
    let place = new.join("AnvilKit/備份");
    folder.change(|config| config.backup.folder = Some(place.clone())).unwrap();
    let zip = place.join(&folder.id).join(&backup::book(&folder).saved[0].file);
    let good = fs::read(&zip).unwrap();
    fs::write(&zip, "同名的別的檔案").unwrap();
    let error = go_back(&folder, &Cancel::default(), &|_, _| {}).unwrap_err().to_string();
    assert!(error.contains("找不到備份「") && error.contains(&place.display().to_string()), "{error}");
    assert_eq!(folder.config().unwrap().version, "26.1");
    fs::write(&zip, good).unwrap();
    go_back(&folder, &Cancel::default(), &|_, _| {}).map_err(|e| e.to_string()).unwrap();
    assert_eq!(folder.config().unwrap().version, "1.21.11");
    assert_eq!(fs::read_to_string(files(&folder).join("world/內容")).unwrap(), "甲世界");
}

/// 匯入的伺服器在隨身碟上，沒有接上：說找不到哪個資料夾，不是說沒有同意 EULA。
#[test]
fn a_missing_drive_is_explained() {
    let (dir, home) = home();
    let place = dir.path().join("隨身碟");
    fs::create_dir_all(&place).unwrap();
    fs::write(place.join("server.jar"), common::jar("1.21.11", LANG)).unwrap();
    let folder = adopt(&home, "甲", &place).unwrap();
    fs::rename(&place, dir.path().join("拔掉了")).unwrap();
    let found = check(&home, &folder, &folder.config().unwrap());
    assert_eq!(found, [Problem::Folder { path: place.display().to_string() }]);
    assert!(!place.exists(), "檢查不能自己建立一個");
}

/// 還沒有世界時換了版本，新版產生世界之後才失敗：換回去時不能留著舊版打不開的世界。
#[test]
fn going_back_does_not_leave_a_newer_world() {
    let (_dir, home) = home();
    let folder = make(&home, &wish("甲", "1.21.11")).unwrap();
    let world = files(&folder).join("world");
    upgrade(&home, &folder, "26.1", None, &Cancel::default(), &|_| {}).unwrap();
    fs::create_dir_all(&world).unwrap();
    fs::write(world.join("level.dat"), common::level(9_999)).unwrap();
    go_back(&folder, &Cancel::default(), &|_, _| {}).unwrap();
    let found = check(&home, &folder, &folder.config().unwrap());
    assert!(!found.iter().any(|problem| matches!(problem, Problem::WorldNewer { .. })), "{found:?}");
    assert!(!world.join("level.dat").exists(), "1.21.11 打不開這個世界");
    let kept = snapshot(&files(&folder))
        .into_keys()
        .any(|path| path.to_string_lossy().contains("world-還原前-") && path.ends_with("level.dat"));
    assert!(kept, "改名留著，不刪掉");
}

/// 選了自己已經有的空資料夾：取消時不能刪掉它，以及這段時間放進去的東西。
#[test]
fn cancelling_keeps_the_chosen_folder() {
    let (dir, home) = home();
    let place = dir.path().join("使用者的");
    fs::create_dir_all(&place).unwrap();
    let (cancel, wish) = (Cancel::default(), Wish { files: Some(place.clone()), ..wish("甲", "1.21.11") });
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let stop = |step| {
        if step == Step::Settings {
            fs::write(place.join("重要.txt"), "x").unwrap();
            cancel.now();
        }
    };
    assert!(create(&home, &wish, &cancel, &stop).is_err());
    assert_eq!(snapshot_names(&place), [place.join("重要.txt")]);
    // 放進去的東西和伺服器的檔案同名時，不蓋掉，也不留下別的。
    fs::remove_file(place.join("重要.txt")).unwrap();
    let same = |step| {
        if step == Step::Settings {
            fs::write(place.join("server.properties"), "我的").unwrap();
        }
    };
    let error = create(&home, &wish, &Cancel::default(), &same).unwrap_err().to_string();
    assert!(error.contains("server.properties"), "{error}");
    assert_eq!(snapshot_names(&place), [place.join("server.properties")]);
    assert_eq!(fs::read_to_string(place.join("server.properties")).unwrap(), "我的");
    // 使用者自己的空資料夾也不刪。
    fs::remove_file(place.join("server.properties")).unwrap();
    assert!(create(&home, &wish, &cancel, &|_| {}).is_err());
    assert!(place.is_dir() && snapshot_names(&place).is_empty());
}

/// 建立到一半突然中斷，留下的 `new-` 資料夾（可能有幾百 MB）之後要清掉。
#[test]
fn a_half_made_server_is_cleaned_up() {
    let (_dir, home) = home();
    let half = Servers::new(&home).path().join("new-s1/files");
    fs::create_dir_all(&half).unwrap();
    fs::write(half.join("server.jar"), "x").unwrap();
    // 建立時一定先做好這個檔案，中斷時會留下來。
    fs::write(Servers::new(&home).path().join("new-s1.lock"), "").unwrap();
    // 別的視窗正在做的、做好了只差改名的，都不能刪。
    let servers = Servers::new(&home).path().to_path_buf();
    fs::create_dir_all(servers.join("new-s2")).unwrap();
    let busy = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .open(servers.join("new-s2.lock"))
        .unwrap();
    fs::create_dir_all(servers.join("new-s3")).unwrap();
    fs::write(servers.join("new-s3/server.json"), "{}").unwrap();
    make(&home, &wish("甲", "1.21.11")).unwrap();
    assert!(!servers.join("new-s1").exists() && !servers.join("new-s1.lock").exists());
    assert!(servers.join("new-s2").exists() && servers.join("new-s3").exists());
    drop(busy);
    make(&home, &wish("乙", "1.21.11")).unwrap();
    assert!(!servers.join("new-s2").exists() && !servers.join("new-s2.lock").exists());
}

/// 寫好 `server.json`、還沒改名就被結束的已經做好了。編號是秒數，同一秒內（或時鐘往回調）再建立一個，
/// 不能做進同一個資料夾，把前一個蓋掉。
#[test]
fn a_finished_server_is_not_built_over() {
    let (_dir, home) = home();
    let servers = Servers::new(&home);
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs();
    let done: Vec<Folder> = (now..now + 60).map(|number| servers.folder(&format!("new-s{number}")).unwrap()).collect();
    for folder in &done {
        folder.save(&Config::new("之前的", "1.21.11")).unwrap();
        fs::write(folder.path().with_extension("lock"), "").unwrap();
    }
    make(&home, &wish("新的", "1.21.11")).unwrap();
    assert!(done.iter().all(|folder| folder.config().is_ok_and(|config| config.name == "之前的")));
    assert_eq!(servers.list().len(), done.len() + 1);
}

/// 使用者自己放進 `servers` 的資料夾，名稱剛好用 `new-` 開頭：不能當成建立到一半的刪掉。
#[test]
fn a_folder_that_only_looks_half_made_is_kept() {
    let (_dir, home) = home();
    let servers = Servers::new(&home).path().to_path_buf();
    let put = |place: &Path| {
        fs::create_dir_all(place.join("world")).unwrap();
        fs::write(place.join("server.jar"), common::jar("1.21.11", LANG)).unwrap();
        fs::write(place.join("world/level.dat"), common::level(1)).unwrap();
    };
    for name in ["new-server", "new-s7", "new-"] {
        put(&servers.join(name));
    }
    adopt(&home, "匯入的", &servers.join("new-server")).unwrap();
    let chosen = Wish { files: Some(servers.join("new-world")), ..wish("選的", "1.21.11") };
    make(&home, &chosen).unwrap();
    let before = snapshot(&servers);
    make(&home, &wish("之後的", "1.21.11")).unwrap();
    let after = snapshot(&servers);
    assert!(before.iter().all(|(path, file)| after.get(path) == Some(file)), "{:?}", after.keys());
}

/// 移除伺服器會帶走它的整個資料夾，所以裡面不能再放別的伺服器。設定讀不懂的那種也一樣。
#[test]
fn a_server_is_never_put_inside_another() {
    let (dir, home) = home();
    let outer = make(&home, &wish("外面的", "1.21.11")).unwrap();
    let place = files(&outer);
    let error = make(&home, &Wish { files: Some(place.join("第二個")), ..wish("乙", "1.21.11") }).unwrap_err();
    assert!(matches!(&error, CreateError::Name(reason) if reason.contains("外面的")), "{error}");
    assert!(!place.join("第二個").exists());
    fs::write(outer.path().join("server.json"), "壞掉").unwrap();
    for path in [place.clone(), place.join("../files"), PathBuf::from(place.to_string_lossy().to_uppercase())] {
        let error = adopt(&home, "救回來的", &path).unwrap_err().to_string();
        assert!(error.contains(&outer.id) && error.contains("移到別的地方"), "{error}");
    }
    // 照說明移到別的地方就可以。
    let moved = dir.path().join("移出來的");
    fs::rename(&place, &moved).unwrap();
    assert_eq!(files(&adopt(&home, "救回來的", &moved).unwrap()), moved);
}

/// 網站連上了卻不送資料時，按「取消」要馬上有反應。
#[test]
fn cancelling_a_stalled_download_is_quick() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/a.jar", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let mut held = vec![];
        for mut stream in listener.incoming().flatten() {
            let _ = stream.read(&mut [0; 1024]);
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nhalf");
            held.push(stream);
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let (cancel, to) = (Cancel::default(), dir.path().join("a.jar"));
    let (send, done) = std::sync::mpsc::channel();
    let (mine, list) = (cancel.clone(), url.clone());
    let (also, other) = (cancel.clone(), send.clone());
    std::thread::spawn(move || {
        let _ = other.send(anvilkit_server::fetch::text(&list, 100, &also).is_err());
    });
    std::thread::spawn(move || {
        let remote = anvilkit_server::fetch::Remote { url, size: 100, sum: anvilkit_server::fetch::Sum::Sha1(sha1(b"x")) };
        let _ = send.send(anvilkit_server::fetch::fetch(&remote, &to, &mine, &|_| {}).is_err());
    });
    std::thread::sleep(Duration::from_millis(500));
    cancel.now();
    for _ in 0..2 {
        assert!(done.recv_timeout(Duration::from_secs(5)).unwrap(), "取消之後 5 秒還沒有停");
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

/// 匯入的伺服器自己的 jar 剛好叫 `server-new.jar`，或旁邊有這個檔案：換版本沒有做成時不能刪掉或蓋掉它。
#[test]
fn a_failed_upgrade_keeps_a_jar_named_like_the_new_one() {
    let (dir, home) = home();
    for (at, own) in ["server-new.jar", "minecraft_server.jar"].into_iter().enumerate() {
        let old = dir.path().join(format!("匯入 {at}"));
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("server-new.jar"), "使用者自己的").unwrap();
        fs::write(old.join(own), common::jar("1.21.11", LANG)).unwrap();
        let folder = adopt(&home, "甲", &old).unwrap();
        let before = snapshot(&old);
        // 26.2 的內容和官方的不同；26.1 下載好之後才取消。
        assert!(upgrade(&home, &folder, "26.2", None, &Cancel::default(), &|_| {}).is_err());
        assert_eq!(snapshot(&old), before, "{own}");
        let cancel = Cancel::default();
        assert!(upgrade(&home, &folder, "26.1", None, &cancel, &|_| cancel.now()).is_err());
        assert_eq!(snapshot(&old), before, "{own}");
        upgrade(&home, &folder, "26.1", None, &Cancel::default(), &|_| {}).unwrap();
        go_back(&folder, &Cancel::default(), &|_, _| {}).unwrap();
        assert_eq!(snapshot(&old), before, "{own}");
    }
}

/// 沒有換成，或換回去之後，那一份備份不必再一直留在本機。
#[test]
fn a_backup_is_not_held_after_the_change_is_over() {
    let (_dir, home) = home();
    let (folder, _) = upgraded(&home);
    let held = || backup::book(&folder).saved.iter().filter(|saved| saved.hold).count();
    let cancel = Cancel::default();
    let stop = |step| {
        if let anvilkit_server::upgrade::Progress::Backup(done, total) = step
            && done == total
        {
            // 最後一次進度之後還要核對，等備份記好了才取消。
            let (cancel, folder) = (cancel.clone(), folder.clone());
            std::thread::spawn(move || {
                while backup::book(&folder).saved.is_empty() {
                    std::thread::yield_now();
                }
                cancel.now();
            });
        }
    };
    let _ = upgrade(&home, &folder, "26.1", None, &cancel, &stop);
    if folder.config().unwrap().previous.is_none() {
        assert_eq!(held(), 0, "取消了");
        upgrade(&home, &folder, "26.1", None, &Cancel::default(), &|_| {}).unwrap();
    }
    assert_eq!(held(), 1, "還可以換回去，要留著");
    go_back(&folder, &Cancel::default(), &|_, _| {}).unwrap();
    assert_eq!(held(), 0, "已經換回去了");
}

/// 上次在選的資料夾裡建立到一半就斷電：再選同一個資料夾要能用，不必自己去刪。
#[test]
fn a_chosen_folder_can_be_used_again_after_a_power_cut() {
    let (dir, home) = home();
    let place = dir.path().join("使用者的");
    let half = place.join("anvilkit-new-s1");
    fs::create_dir_all(half.join("cache")).unwrap();
    fs::write(half.join("server.jar"), "一半").unwrap();
    fs::create_dir_all(Servers::new(&home).path().join("new-s1")).unwrap();
    let wish = Wish { files: Some(place.clone()), ..wish("甲", "1.21.11") };
    // 裡面還有別的東西時照樣不能用，也什麼都不刪。
    fs::write(place.join("重要.txt"), "x").unwrap();
    assert!(matches!(make(&home, &wish), Err(CreateError::Name(_))));
    assert!(half.join("server.jar").exists());
    fs::remove_file(place.join("重要.txt")).unwrap();
    make(&home, &wish).map_err(|e| e.to_string()).unwrap();
    assert!(!half.exists() && place.join("server.jar").is_file());
}

/// 防毒軟體正在看剛寫好的檔案時，資料夾暫時不能改名：等一下就好，不必整個重做。
#[test]
fn a_finished_server_waits_for_a_busy_file() {
    let (_dir, home) = home();
    let servers = Servers::new(&home).path().to_path_buf();
    let (seen, stop) = (servers.clone(), std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)));
    let over = stop.clone();
    let watcher = std::thread::spawn(move || {
        while !over.load(std::sync::atomic::Ordering::Relaxed) {
            let making = fs::read_dir(&seen).into_iter().flatten().flatten().map(|entry| entry.path());
            let Some(done) = making.into_iter().find(|path| path.join("server.json").exists()) else { continue };
            let Ok(held) = fs::File::open(done.join("lang.json")) else { continue };
            std::thread::sleep(Duration::from_millis(250));
            drop(held);
            return true;
        }
        false
    });
    let made = make(&home, &wish("甲", "1.21.11")).map_err(|e| e.to_string());
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    watcher.join().unwrap();
    made.unwrap();
}

/// 兩個視窗同時下載同一種 Java：一個取消，另一個照樣裝好完整的一份。
#[test]
fn two_windows_can_install_the_same_java() {
    let (_dir, home) = home();
    let needs = Needs { component: "good".into(), major_version: 21 };
    for _ in 0..20 {
        let _ = fs::remove_dir_all(home.path().join("java"));
        let install = || java::install(&home, &needs, &Cancel::default(), &|_, _| {}).map_err(|e| e.to_string());
        let (one, two) = std::thread::scope(|scope| {
            let (one, two) = (scope.spawn(install), scope.spawn(install));
            (one.join().unwrap(), two.join().unwrap())
        });
        for java in [one, two] {
            assert_eq!(fs::read(java.unwrap()).unwrap(), b"exe");
        }
    }
}

/// 換版本時在兩次改名之間斷電：檢查不能只說找不到 jar，要先整理，才能啟動。
#[test]
fn the_check_before_a_start_settles_an_interrupted_upgrade() {
    let (_dir, home) = home();
    let (folder, place) = upgraded(&home);
    let jar = fs::read(place.join("server.jar")).unwrap();
    fs::rename(place.join("server.jar"), place.join("server-1.21.11.jar")).unwrap();
    fs::write(place.join("server-new.jar"), common::jar("26.1", LANG)).unwrap();
    let mark = serde_json::json!({
        "from": {"version": "1.21.11", "core": "vanilla", "build": null}, "back": false,
        "swap": {"old": "server.jar", "kept": "server-1.21.11.jar", "new": "server-new.jar", "now": "server.jar"},
    });
    fs::write(folder.path().join("replacing.json"), mark.to_string()).unwrap();
    let missing = || check(&home, &folder, &folder.config().unwrap()).iter().any(|p| matches!(p, Problem::Jar { .. }));
    let lock = folder.lock().unwrap();
    assert!(missing(), "正在執行或換版本時不整理");
    drop(lock);
    assert!(!missing());
    assert_eq!(fs::read(place.join("server.jar")).unwrap(), jar);
    assert!(!place.join("server-new.jar").exists() && !folder.path().join("replacing.json").exists());
}

/// 換版本要好幾分鐘，這段時間改的名稱和備份方式要留著。
#[test]
fn settings_changed_during_an_upgrade_are_kept() {
    let (_dir, home) = home();
    let (folder, _) = upgraded(&home);
    let edit = |_| {
        folder.change(|config| (config.name, config.backup.keep) = ("新名稱".into(), 3)).unwrap();
    };
    upgrade(&home, &folder, "26.1", None, &Cancel::default(), &edit).unwrap();
    let config = folder.config().unwrap();
    assert_eq!((config.version.as_str(), config.name.as_str(), config.backup.keep), ("26.1", "新名稱", 3));
}

/// 世界放在伺服器的資料夾外面時不能還原，換了版本就回不來，所以一開始就不換。
#[test]
fn a_version_that_cannot_be_undone_is_not_changed() {
    let (dir, home) = home();
    let (folder, place) = upgraded(&home);
    let outside = dir.path().join("外面");
    fs::rename(place.join("world"), &outside).unwrap();
    let path = place.join("server.properties");
    let mut properties = Properties::parse(&fs::read(&path).unwrap());
    properties.set("level-name", &outside.to_string_lossy().replace('\\', "/"));
    fs::write(&path, properties.to_bytes()).unwrap();
    let before = (snapshot(&place), snapshot(&outside), folder.config().unwrap());
    let error = upgrade(&home, &folder, "26.1", None, &Cancel::default(), &|_| {}).unwrap_err().to_string();
    assert!(error.contains("外面"), "{error}");
    assert!((snapshot(&place), snapshot(&outside), folder.config().unwrap()) == before);
    assert!(backup::book(&folder).saved.is_empty());
}

/// 本機和同步資料夾是同一個地方時只會有一份，建立時和「備份」頁一樣不能這樣選。
#[test]
fn a_new_server_cannot_keep_both_copies_in_one_place() {
    let (dir, home) = home();
    let one = home.path().join("備份");
    fs::create_dir_all(&one).unwrap();
    let backup = BackupPlan { to: Place::CloudFolder, cloud_folder: Some(one), ..BackupPlan::default() };
    let before = snapshot(dir.path());
    let error = make(&home, &Wish { backup, ..wish("甲", "1.21.11") }).unwrap_err().to_string();
    assert!(error.contains("同一個地方"), "{error}");
    assert_eq!(snapshot(dir.path()), before);
}
