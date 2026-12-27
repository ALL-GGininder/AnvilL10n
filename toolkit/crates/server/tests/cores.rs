//! Fabric 和 Paper 的驗收（更新計畫 v6.1 的 P6-U11、P6-U12）。用假的官方網站、假伺服器和自編的模組。

mod common;
#[path = "common/site.rs"]
mod site;

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use anvilkit_component::Home;
use anvilkit_server::addons::{self, Addon};
use anvilkit_server::backup::{self, BACKUPS_ENV};
use anvilkit_server::check::{Problem, check};
use anvilkit_server::console::Core;
use anvilkit_server::cores::{self, FABRIC_ENV};
use anvilkit_server::create::{CreateError, Wish, accept_eula, adopt, create};
use anvilkit_server::fetch::Cancel;
use anvilkit_server::folder::{BackupPlan, Config, Folder, Servers};
use anvilkit_server::java::JAVA_ENV;
use anvilkit_server::mojang::MOJANG_ENV;
use anvilkit_server::paper::{self, AGENT, PAPER_ENV};
use anvilkit_server::upgrade::{go_back, repair, settled, switch_core, update_paper, upgrade};
use sha1::{Digest, Sha1};
use site::Site;

const LANG: &str = r#"{"commands.stop.stopping":"要關門了"}"#;
const LOADER: &str = "/maven/net/fabricmc/fabric-loader/0.20.1/fabric-loader-0.20.1.jar";

fn sha1(bytes: &[u8]) -> String {
    Sha1::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256(bytes: &[u8]) -> String {
    <sha2::Sha256 as sha2::Digest>::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// 假的 Paper：和真的一樣，裡面沒有遊戲的語言檔。
fn paper_jar(build: u32) -> Vec<u8> {
    common::zip(&[("version.json", b"{}"), ("build", build.to_string().as_bytes())])
}

/// 全部的測試共用一個網站，同時扮演 Mojang 和 Fabric。
static SITE: LazyLock<Site> = LazyLock::new(|| {
    let site = Site::open();
    let mut list = Vec::new();
    for version in ["26.1", "1.21.11"] {
        let jar = common::jar(version, LANG);
        let url = site.put(&format!("/{version}/server.jar"), &jar);
        let info = serde_json::json!({
            "downloads": {"server": {"url": url, "sha1": sha1(&jar), "size": jar.len()}},
            "javaVersion": {"component": "java-runtime-delta", "majorVersion": 21},
        })
        .to_string();
        let url = site.put(&format!("/{version}.json"), info.as_bytes());
        list.push(serde_json::json!({"id": version, "type": "release", "url": url, "sha1": sha1(info.as_bytes())}));
        let loaders = serde_json::json!([
            {"loader": {"version": "0.99.0-beta", "stable": false}}, {"loader": {"version": "0.20.1", "stable": true}}, {"loader": {"version": "0.19.0", "stable": true}},
        ]);
        site.put(&format!("/meta/{version}"), loaders.to_string().as_bytes());
        let profile = serde_json::json!({
            "mainClass": "net.fabricmc.loader.impl.launch.knot.KnotServer",
            // 看不懂的參數不能照用。
            "arguments": {"game": [], "jvm": ["-XX:+Good", "-Dcom.mojang.eula.agree=true", "--add-opens"]},
            "libraries": [
                {"name": "org.ow2.asm:asm:9.10.1", "url": "https://maven.fabricmc.net/", "sha256": sha256(b"asm")},
                {"name": "net.fabricmc:fabric-loader:0.20.1", "url": "https://maven.fabricmc.net/"},
            ],
        });
        site.put(&format!("/meta/{version}/0.20.1/server/json"), profile.to_string().as_bytes());
    }
    // 1.21.11 有穩定版，也有更新的測試版；26.1 只有測試版；其他的沒有 Paper。
    let build = |id: u32, channel: &str, url: Option<&str>| {
        let bytes = paper_jar(id);
        let url = url.map_or_else(|| site.put(&format!("/paper-{id}.jar"), &bytes), str::to_owned);
        serde_json::json!({"id": id, "channel": channel, "downloads": {"server:default": {"checksums": {"sha256": sha256(&bytes)}, "size": bytes.len(), "url": url}}})
    };
    let builds = serde_json::json!([build(12, "BETA", None), build(11, "STABLE", None), build(13, "STABLE", Some("https://example.com/paper-13.jar")), build(10, "STABLE", None)]);
    site.put("/versions/1.21.11/builds", builds.to_string().as_bytes());
    site.put("/versions/26.1/builds", serde_json::json!([build(5, "ALPHA", None)]).to_string().as_bytes());
    site.put("/versions", br#"{"versions":[{"version":{"id":"26.1"}},{"version":{"id":"26.1-rc1"}},{"version":{"id":"1.21.11"}},{"version":{"id":"1.8.8"}}]}"#);
    site.put("/version_manifest_v2.json", serde_json::json!({ "versions": list }).to_string().as_bytes());
    site.put("/maven/org/ow2/asm/asm/9.10.1/asm-9.10.1.jar", b"asm");
    site.put(LOADER, b"loader");
    site.put(&format!("{LOADER}.sha256"), sha256(b"loader").as_bytes());
    // SAFETY: 第一次用到網站時設定，這時測試還沒有讀這些環境變數。
    unsafe {
        std::env::set_var(MOJANG_ENV, &site.url);
        std::env::set_var(FABRIC_ENV, &site.url);
        std::env::set_var(PAPER_ENV, &site.url);
        std::env::set_var(JAVA_ENV, env!("CARGO_BIN_EXE_fake-server"));
        std::env::set_var(BACKUPS_ENV, tempfile::tempdir().unwrap().keep());
    }
    site
});

/// 會改網站內容的測試和其他的不能同時跑。
static TURN: Mutex<()> = Mutex::new(());

struct Setup {
    dir: tempfile::TempDir,
    home: Home,
}

impl Setup {
    fn new() -> Self {
        LazyLock::force(&SITE);
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("AnvilKit"));
        Self { dir, home }
    }

    fn make(&self, core: Core) -> Result<Folder, CreateError> {
        self.make_as(core, "1.21.11", false, false)
    }

    fn make_as(&self, core: Core, version: &str, test_build: bool, statistics: bool) -> Result<Folder, CreateError> {
        let wish = Wish { core, test_build, statistics, name: "甲".into(), version: version.into(), memory_mb: 2_048, files: None, backup: BackupPlan::default() };
        create(&self.home, &wish, &Cancel::default(), &|_| {})
    }
}

fn arguments(folder: &Folder) -> io::Result<Vec<String>> {
    let all = cores::arguments(folder, &folder.config().unwrap())?;
    Ok(all.into_iter().map(|arg| arg.into_string().unwrap()).collect())
}

fn put_world(folder: &Folder) -> PathBuf {
    let world = folder.files(&folder.config().unwrap()).join("world");
    fs::create_dir_all(&world).unwrap();
    fs::write(world.join("level.dat"), common::level(1)).unwrap();
    world
}

/// 第 1、2 條：任何一個檔案不符、缺少或中斷都不能啟動，再做一次就好；參數裡沒有略過 EULA 的。
#[test]
fn every_file_is_checked() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let setup = Setup::new();
    for (path, bad, good) in [(LOADER, &b"changed"[..], &b"loader"[..]), (LOADER, b"!404", b"loader"), (LOADER, b"!cut", b"loader")] {
        SITE.put(path, bad);
        assert!(matches!(setup.make(Core::Fabric), Err(CreateError::Failed(_))));
        assert!(Servers::new(&setup.home).list().is_empty());
        SITE.put(path, good);
    }
    let folder = setup.make(Core::Fabric).unwrap();
    assert_eq!((folder.config().unwrap().core, cores::installed_loader(&folder).as_deref()), (Core::Fabric, Some("0.20.1")), "用最新的穩定版");
    let all = arguments(&folder).unwrap();
    assert!(all.contains(&"-Djava.awt.headless=true".into()) && all.contains(&"-Dfabric.gameJarPath=server.jar".into()), "{all:?}");
    assert_eq!(all[all.len() - 2..], ["net.fabricmc.loader.impl.launch.knot.KnotServer", "--nogui"]);
    assert!(all.iter().all(|arg| !arg.to_lowercase().contains("eula")) && !all.contains(&"--add-opens".into()));
    let config = |core| Config { core, ..folder.config().unwrap() };
    assert_eq!(cores::arguments(&folder, &config(Core::Vanilla)).unwrap(), ["-jar", "server.jar", "--nogui"]);
    let paper = cores::arguments(&folder, &config(Core::Paper)).unwrap();
    assert!(paper.ends_with(&["-jar".into(), "server.jar".into(), "--nogui".into()]));
    assert!(paper.iter().all(|arg| !arg.to_string_lossy().to_lowercase().contains("eula")));
    // EULA 的規則和原版相同。
    let eula = folder.files(&folder.config().unwrap()).join("eula.txt");
    assert!(fs::read_to_string(&eula).unwrap().contains("eula=false"));
    accept_eula(&folder).unwrap();
    // 裝好之後檔案被改過或不見了，就不啟動。
    let library = folder.path().join("fabric-libraries/org/ow2/asm/asm/9.10.1/asm-9.10.1.jar");
    fs::write(&library, "changed").unwrap();
    assert!(arguments(&folder).unwrap_err().to_string().contains("asm-9.10.1.jar"));
    cores::install_fabric(&folder, "1.21.11", &Cancel::default()).unwrap();
    assert!(arguments(&folder).is_ok());
}

fn fabric_mod(json: &str) -> Vec<u8> {
    common::zip(&[("fabric.mod.json", json.as_bytes())])
}

fn mods(folder: &Folder) -> BTreeMap<String, Addon> {
    addons::list(folder, &folder.config().unwrap()).unwrap().into_iter().map(|addon| (addon.file.clone(), addon)).collect()
}

/// 第 3 條：每一種都有標示，不會當掉。
#[test]
fn every_kind_of_mod_is_described() {
    let setup = Setup::new();
    let folder = Servers::new(&setup.home).folder("a").unwrap();
    let mut config = Config::new("甲", "1.21.11");
    config.core = Core::Fabric;
    folder.save(&config).unwrap();
    let place = folder.files(&config).join("mods");
    fs::create_dir_all(&place).unwrap();
    let api = common::zip(&[("fabric.mod.json", br#"{"id":"fabric-api","jars":[{"file":"META-INF/jars/net.jar"}]}"#), ("META-INF/jars/net.jar", &fabric_mod(r#"{"id":"fabric-networking"}"#))]);
    for (name, bytes) in [
        ("好的.jar", fabric_mod(r#"{"id":"good","name":"好的 模組","version":"1.0","depends":{"minecraft":[">=1.21","1.20"],"java":">=21","fabric":"*","fabric-networking":"*"}}"#)),
        ("api.jar", api),
        ("缺.jar", fabric_mod(r#"{"id":"needy","depends":{"other":"*","fabricloader":"*"}}"#)),
        ("client.jar", fabric_mod(r#"{"id":"c","environment":"client"}"#)),
        ("註解.jar", fabric_mod("\u{feff}{ // 說明\n \"id\": \"note\", /* 多行\n */ \"name\": \"a // b\nc\" }")),
        ("沒有.jar", common::zip(&[("a", b"")])),
        ("forge.jar", common::zip(&[("META-INF/mods.toml", b"")])),
        ("plugin.jar", common::zip(&[("plugin.yml", b"")])),
        ("格式.jar", fabric_mod("{")),
        ("沒有 id.jar", fabric_mod("{}")),
        ("壞的.jar", b"x".to_vec()),
        ("停用.jar.disabled", fabric_mod(r#"{"id":"off","depends":{"nothing":"*"}}"#)),
        ("說明.txt", b"x".to_vec()),
    ] {
        fs::write(place.join(name), bytes).unwrap();
    }
    let all = mods(&folder);
    assert_eq!(all.len(), 12);
    let good = &all["好的.jar"];
    assert_eq!((good.name.as_str(), good.game.as_str(), good.missing.len()), ("好的 模組", ">=1.21 或 1.20", 0), "Fabric API 包著的也算");
    assert_eq!(all["缺.jar"].missing, ["other"]);
    assert!(all["client.jar"].client_only && !all["停用.jar.disabled"].enabled && all["停用.jar.disabled"].missing.is_empty());
    assert_eq!(all["註解.jar"].name, "a // b c");
    for (name, reason) in [("沒有.jar", "不是 Fabric 模組"), ("forge.jar", "Forge"), ("plugin.jar", "Paper 的外掛"), ("格式.jar", "格式壞了"), ("沒有 id.jar", "沒有 id"), ("壞的.jar", "檔案壞了")] {
        assert!(all[name].problem.as_ref().unwrap().contains(reason), "{name}：{:?}", all[name].problem);
    }
}

/// 第 4 條：加入、停用、啟用、移除，原來的檔案不變。
#[test]
fn mods_are_copied_and_renamed() {
    let setup = Setup::new();
    let folder = Servers::new(&setup.home).folder("a").unwrap();
    let mut config = Config::new("甲", "1.21.11");
    config.core = Core::Fabric;
    folder.save(&config).unwrap();
    let from = setup.dir.path().join("我的 模組.jar");
    fs::write(&from, fabric_mod(r#"{"id":"mine"}"#)).unwrap();
    addons::add(&folder, &config, &from).unwrap();
    assert!(from.is_file() && addons::add(&folder, &config, &from).is_err(), "同名");
    addons::toggle(&folder, &config, "我的 模組.jar", false).unwrap();
    assert!(addons::add(&folder, &config, &from).is_err(), "停用的也算同名");
    addons::toggle(&folder, &config, "我的 模組.jar.disabled", true).unwrap();
    assert_eq!(mods(&folder).keys().collect::<Vec<_>>(), ["我的 模組.jar"]);
    let bad = setup.dir.path().join("bad.jar");
    fs::write(&bad, common::zip(&[("a", b"")])).unwrap();
    assert!(addons::add(&folder, &config, &bad).is_err());
    let gone = |file: &str| addons::remove(&folder, &config, file, &|path| fs::remove_file(path));
    for file in ["../server.json", "none.jar", "..", ""] {
        assert!(gone(file).is_err(), "{file}");
    }
    gone("我的 模組.jar").unwrap();
    assert!(mods(&folder).is_empty());
    config.core = Core::Vanilla;
    assert!(addons::list(&folder, &config).is_err());
}

/// 第 6 條：沒有備份成功就不換；每一步失敗都維持原狀；換過去和換回來都可以。
#[test]
fn changing_the_kind_can_be_undone() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let setup = Setup::new();
    let folder = setup.make(Core::Vanilla).unwrap();
    let config = || folder.config().unwrap();
    let world = put_world(&folder);
    let switch = |to| switch_core(&setup.home, &folder, to, None, &Cancel::default(), &|_| {});
    fs::write(world.join("level.dat"), "壞掉").unwrap();
    assert!(switch(Core::Fabric).unwrap_err().to_string().contains("備份沒有成功"));
    fs::write(world.join("level.dat"), common::level(1)).unwrap();
    // 備份之前就下載好了，下一次不會再下載；拿掉才看得出內容不同時不換。
    fs::remove_dir_all(folder.path().join("fabric-libraries")).unwrap();
    SITE.put(LOADER, b"changed");
    assert!(switch(Core::Fabric).is_err());
    assert_eq!((config().core, cores::installed_loader(&folder)), (Core::Vanilla, None));
    SITE.put(LOADER, b"loader");
    switch(Core::Fabric).unwrap();
    assert!(arguments(&folder).is_ok() && config().core == Core::Fabric);
    assert!(switch(Core::Vanilla).is_err(), "還沒有成功啟動過，不能再換");
    // 換回去：世界也回到換之前。
    fs::write(world.join("模組的東西"), "x").unwrap();
    go_back(&folder, &Cancel::default(), &|_, _| {}).unwrap();
    assert_eq!(config().core, Core::Vanilla);
    assert!(!world.join("模組的東西").exists());

    switch(Core::Fabric).unwrap();
    settled(&folder).unwrap();
    assert!(config().previous.is_none() && arguments(&folder).is_ok());
    assert!(backup::book(&folder).saved.iter().any(|saved| saved.manual));
    // Fabric 換遊戲版本時，Loader 的檔案也要一起換。
    SITE.put(LOADER, b"changed");
    let up = || upgrade(&setup.home, &folder, "26.1", None, &Cancel::default(), &|_| {});
    fs::remove_dir_all(folder.path().join("fabric-libraries/net")).unwrap();
    assert!(up().is_err());
    assert_eq!(config().version, "1.21.11");
    SITE.put(LOADER, b"loader");
    cores::install_fabric(&folder, "1.21.11", &Cancel::default()).unwrap();
    up().unwrap();
    assert!(config().version == "26.1" && arguments(&folder).is_ok());
    go_back(&folder, &Cancel::default(), &|_, _| {}).unwrap();
    assert!(config().version == "1.21.11" && arguments(&folder).is_ok());
    // 換回原版之後，Fabric 的檔案拿掉，模組留著。
    let place = folder.files(&config()).join("mods");
    fs::create_dir_all(&place).unwrap();
    fs::write(place.join("a.jar"), "x").unwrap();
    switch(Core::Vanilla).unwrap();
    settled(&folder).unwrap();
    assert!(!folder.path().join("fabric-libraries").exists() && place.join("a.jar").exists());
}

fn files_of(root: &Path) -> Vec<PathBuf> {
    let (mut all, mut folders) = (vec![], vec![root.to_path_buf()]);
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap().flatten() {
            if entry.path().is_dir() { folders.push(entry.path()) } else { all.push(entry.path()) }
        }
    }
    all.sort();
    all
}

/// 匯入現有的 Fabric 伺服器：不搬動也不修改，不會多出檔案。
#[test]
fn a_fabric_server_is_imported_untouched() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let setup = Setup::new();
    for (name, jar) in [("舊的", "server.jar"), ("新的", ".fabric/server/1.21.11-server.jar")] {
        let place = setup.dir.path().join(name);
        fs::create_dir_all(place.join(jar).parent().unwrap()).unwrap();
        fs::write(place.join(jar), common::jar("1.21.11", LANG)).unwrap();
        fs::write(place.join(if name == "舊的" { "fabric-server-launch.jar" } else { "fabric-server-mc.1.21.11-loader.0.16.0-launcher.1.1.0.jar" }), common::zip(&[("a", b"")])).unwrap();
        fs::write(place.join("eula.txt"), "eula=true\n").unwrap();
        let before = files_of(&place);
        let folder = adopt(&setup.home, name, &place).unwrap();
        assert_eq!(files_of(&place), before);
        let config = folder.config().unwrap();
        assert_eq!((config.core, config.jar.as_deref().unwrap_or("server.jar")), (Core::Fabric, jar));
        assert!(arguments(&folder).unwrap().contains(&format!("-Dfabric.gameJarPath={jar}")));
    }
}

/// Fabric 還沒有支援，或它的檔案下載不到：先說才備份，不能每試一次就多一份不會自動刪的備份。
#[test]
fn a_missing_loader_is_noticed_before_the_backup() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let setup = Setup::new();
    let folder = setup.make(Core::Fabric).unwrap();
    let world = put_world(&folder);
    let list = SITE.files.lock().unwrap()["/meta/26.1"].clone();
    let up = || upgrade(&setup.home, &folder, "26.1", None, &Cancel::default(), &|_| {}).map_err(|e| e.to_string());
    let nothing = |what: &str| {
        assert!(backup::book(&folder).saved.is_empty(), "{what}");
        assert_eq!(folder.config().unwrap().version, "1.21.11", "{what}");
        assert!(!folder.path().join("fabric-new.json").exists(), "{what}");
    };
    for answer in [&b"[]"[..], b"!404"] {
        SITE.put("/meta/26.1", answer);
        SITE.asked.lock().unwrap().clear();
        let error = up().unwrap_err();
        assert!(error.contains("還沒有支援 26.1") && !error.contains("確認網路"), "{error}");
        assert!(!SITE.asked.lock().unwrap().contains(&"/26.1/server.jar".into()), "不必先下載伺服器");
        nothing("還沒有支援");
    }
    let error = setup.make_as(Core::Fabric, "26.1", false, false).unwrap_err().to_string();
    assert!(error.contains("還沒有支援 26.1"), "{error}");
    SITE.put("/meta/26.1", &list);
    fs::remove_dir_all(folder.path().join("fabric-libraries")).unwrap();
    SITE.put(LOADER, b"!404");
    let missing = up().unwrap_err();
    SITE.put(LOADER, b"loader");
    assert!(missing.contains("fabric-loader-0.20.1.jar"), "{missing}");
    nothing("下載不到");
    // 準備好了，備份卻沒有成功。
    fs::write(world.join("level.dat"), "壞掉").unwrap();
    assert!(up().unwrap_err().contains("備份沒有成功"));
    nothing("沒有備份");
    fs::write(world.join("level.dat"), common::level(1)).unwrap();
    up().unwrap();
    assert!(arguments(&folder).is_ok() && backup::book(&folder).saved.len() == 1);
}

/// 防毒或清理軟體刪掉伺服器自己的一個檔案：檢查要看得到，重新下載就好；別的檔案都不動。
#[test]
fn lost_server_files_are_downloaded_again() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let setup = Setup::new();
    let gone = |path: PathBuf| if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) }.unwrap();
    type Damage<'a> = &'a dyn Fn(&Path, &Path);
    let asm = "fabric-libraries/org/ow2/asm/asm/9.10.1/asm-9.10.1.jar";
    let ways: [(&str, Core, Damage<'_>); 8] = [
        ("找不到「server.jar」", Core::Vanilla, &|_, files| gone(files.join("server.jar"))),
        ("「server.jar」的內容壞了", Core::Vanilla, &|_, files| fs::write(files.join("server.jar"), "").unwrap()),
        ("找不到「mojang_1.21.11.jar」", Core::Paper, &|_, files| gone(files.join("cache"))),
        ("找不到「server.jar」", Core::Paper, &|_, files| gone(files.join("server.jar"))),
        ("找不到「server.jar」", Core::Fabric, &|_, files| gone(files.join("server.jar"))),
        ("「asm-9.10.1.jar」不見了", Core::Fabric, &|own, _| gone(own.join(asm))),
        ("「asm-9.10.1.jar」不見了或內容不同", Core::Fabric, &|own, _| fs::write(own.join(asm), "").unwrap()),
        ("Fabric 還沒有裝好", Core::Fabric, &|own, _| gone(own.join("fabric.json"))),
    ];
    for (reason, core, damage) in ways {
        let folder = setup.make(core).unwrap();
        let config = folder.config().unwrap();
        let files = folder.files(&config);
        put_world(&folder);
        for (path, text) in [("mods/a.jar", "模組"), ("plugins/a.jar", "外掛"), ("ops.json", "[]")] {
            fs::create_dir_all(files.join(path).parent().unwrap()).unwrap();
            fs::write(files.join(path), text).unwrap();
        }
        let kept = |path: &PathBuf| path.extension().is_none_or(|kind| kind != "lock");
        let all = || files_of(folder.path()).into_iter().filter(kept).map(|path| (fs::read(&path).unwrap(), path)).collect::<Vec<_>>();
        let reasons = || -> Vec<String> {
            let jar = |problem| if let Problem::Jar { reason } = problem { Some(reason) } else { None };
            check(&setup.home, &folder, &config).into_iter().filter_map(jar).collect()
        };
        let before = all();
        assert_eq!(reasons(), Vec::<String>::new());
        damage(folder.path(), &files);
        assert!(reasons().first().is_some_and(|found| found.contains(reason)), "{reason}：{:?}", reasons());
        // 取消時什麼都不留。
        let (damaged, cancel) = (all(), Cancel::default());
        cancel.now();
        assert!(matches!(repair(&folder, &cancel, &|_| {}), Err(CreateError::Cancelled)), "{reason}");
        assert!(all() == damaged, "{reason}");
        repair(&folder, &Cancel::default(), &|_| {}).unwrap_or_else(|e| panic!("{reason}：{e}"));
        assert!(all() == before && reasons().is_empty() && arguments(&folder).is_ok(), "{reason}：{:?}", reasons());
    }
}

/// 重新下載時，Loader 照原來的版本；使用者自己換上的 jar 不能蓋掉。
#[test]
fn downloading_again_changes_nothing_else() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let setup = Setup::new();
    let folder = setup.make(Core::Fabric).unwrap();
    let list = SITE.files.lock().unwrap()["/meta/1.21.11"].clone();
    SITE.put("/meta/1.21.11", br#"[{"loader": {"version": "0.21.0", "stable": true}}]"#);
    fs::remove_dir_all(folder.path().join("fabric-libraries")).unwrap();
    let repaired = repair(&folder, &Cancel::default(), &|_| {}).map_err(|e| e.to_string());
    SITE.put("/meta/1.21.11", &list);
    repaired.unwrap();
    assert_eq!(cores::installed_loader(&folder).as_deref(), Some("0.20.1"));
    assert!(arguments(&folder).is_ok());
    // 照網路上的教學，把別種伺服器的啟動檔改名放進來。
    let own = folder.files(&folder.config().unwrap()).join("server.jar");
    fs::write(&own, common::zip(&[("使用者自己的", b"x")])).unwrap();
    let mine = fs::read(&own).unwrap();
    let error = repair(&folder, &Cancel::default(), &|_| {}).unwrap_err().to_string();
    assert!(error.contains("移到別的地方"), "{error}");
    assert_eq!(fs::read(&own).unwrap(), mine);
    // 執行中不能換檔案。
    let _running = folder.lock().unwrap();
    assert!(repair(&folder, &Cancel::default(), &|_| {}).unwrap_err().to_string().contains("先停止"));
}

/// 換版本之後，留著的舊 jar 被清掉了：要能再下載一次換回去，不能兩邊都開不起來。
#[test]
fn going_back_downloads_a_lost_jar() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    for core in [Core::Vanilla, Core::Fabric, Core::Paper] {
        let setup = Setup::new();
        let folder = setup.make(core).unwrap();
        put_world(&folder);
        let (config, files) = (folder.config().unwrap(), folder.files(&folder.config().unwrap()));
        let jar = fs::read(files.join("server.jar")).unwrap();
        let build = (core == Core::Paper).then(|| paper::builds("26.1").unwrap().test.unwrap());
        upgrade(&setup.home, &folder, "26.1", build, &Cancel::default(), &|_| {}).unwrap();
        fs::remove_file(files.join(folder.config().unwrap().previous.unwrap().jar)).unwrap();
        go_back(&folder, &Cancel::default(), &|_, _| {}).unwrap_or_else(|e| panic!("{core:?}：{e}"));
        assert_eq!((folder.config().unwrap(), fs::read(files.join("server.jar")).unwrap()), (config, jar), "{core:?}");
        assert!(arguments(&folder).is_ok(), "{core:?}");
    }
}

/// 旁邊還留著官方原版 jar 的別種伺服器：不能悄悄當成原版，用原版打開世界，模組加的東西會消失。
#[test]
fn another_kind_is_not_imported_as_vanilla() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let setup = Setup::new();
    let make = |name: &str, extra: &[&str]| {
        let place = setup.dir.path().join(name);
        for path in [&["server.jar", "world/level.dat"], extra].concat() {
            let bytes = if path == "server.jar" { common::jar("1.21.11", LANG) } else { common::level(4671) };
            fs::create_dir_all(place.join(path).parent().unwrap()).unwrap();
            fs::write(place.join(path), bytes).unwrap();
        }
        place
    };
    for (kind, signs) in [
        ("Quilt", &["quilt-server-launch.jar", "libraries/org/quiltmc/quilt-loader/a.jar"][..]),
        ("NeoForge", &["libraries/net/neoforged/neoforge/21.11.1/win_args.txt", "mods/a.jar"]),
        ("Forge", &["libraries/net/minecraftforge/forge/1.21.11-61.0.1/win_args.txt", "mods/a.jar"]),
        ("Purpur", &["purpur.yml", "bukkit.yml", "plugins/a.jar"]),
        ("Spigot", &["bukkit.yml", "spigot.yml"]),
        ("Paper", &["world_nether/level.dat"]),
        ("模組", &["mods/a.jar"]),
    ] {
        let place = make(kind, signs);
        let before = files_of(&place);
        let error = adopt(&setup.home, kind, &place).unwrap_err().to_string();
        assert!(error.contains(kind) && error.contains("移到別的地方"), "{kind}：{error}");
        assert_eq!(files_of(&place), before, "{kind}");
    }
    assert!(Servers::new(&setup.home).list().is_empty());
    // 已經不用的移走之後就可以。
    let place = make("以前用過 Spigot", &["bukkit.yml"]);
    assert!(adopt(&setup.home, "a", &place).is_err());
    fs::rename(place.join("bukkit.yml"), setup.dir.path().join("bukkit.yml")).unwrap();
    assert_eq!(adopt(&setup.home, "a", &place).unwrap().config().unwrap().core, Core::Vanilla);
    // 官方的 Paper 也會下載 NeoForge 的工具，不能認錯。
    let place = make("官方的 Paper", &["bukkit.yml", "plugins/a.jar", "libraries/net/neoforged/AutoRenamingTool/a.jar"]);
    fs::write(place.join("server.jar"), paper_jar(10)).unwrap();
    fs::create_dir_all(place.join("cache")).unwrap();
    fs::write(place.join("cache/mojang_1.21.11.jar"), common::jar("1.21.11", LANG)).unwrap();
    assert_eq!(adopt(&setup.home, "b", &place).unwrap().config().unwrap().core, Core::Paper);
}

/// 資料夾裡有好幾個伺服器：用平常用的那一個，看不出來就不匯入。選到新的，世界一啟動就升級。
#[test]
fn the_server_in_use_is_imported() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let setup = Setup::new();
    let (now, new) = (common::jar("1.21.11", LANG), common::jar("26.1", LANG));
    let other = common::zip(&[("version.json", br#"{"id":"1.21.11","world_version":4671,"java_component":"java-runtime-delta","java_version":21}"#)]);
    let two: &[(&str, &[u8])] = &[("minecraft_server.1.21.11.jar", &now), ("server.jar", &new)];
    let mixed: &[(&str, &[u8])] = &[("server.jar", &now), ("purpur-1.21.11.jar", &other)];
    let (old_paper, new_paper) = (paper_jar(10), paper_jar(11));
    let papers: &[(&str, &[u8])] = &[("old.jar", &old_paper), ("paper.jar", &new_paper), ("server.jar", &now), ("cache/mojang_1.21.11.jar", &now)];
    // 世界的版本（0 是還沒有世界）、啟動檔、要用哪一個；空的是不能猜，說明裡要列出每一個。
    let cases = [
        ("和世界同一版的", two, 4_671, "", "minecraft_server.1.21.11.jar"),
        ("世界已經升級過", two, 4_786, "", "server.jar"),
        ("還沒有世界，用新的", two, 0, "", "server.jar"),
        ("還沒有世界，照啟動檔", two, 0, "java -Xmx4G -jar .\\Minecraft_Server.1.21.11.jar nogui", "minecraft_server.1.21.11.jar"),
        ("世界是別的版本", two, 4_600, "", ""),
        ("註解不算", two, 4_600, "@REM java -jar server.jar\r\nrem minecraft_server.1.21.11.jar", ""),
        ("世界是別的版本，照啟動檔", two, 4_600, "set JAR=server.jar\r\njava -jar %JAR%", "server.jar"),
        ("旁邊有不認得的", mixed, 4_671, "", ""),
        ("旁邊有不認得的，照啟動檔", mixed, 4_671, "java -jar \"server.jar\" nogui", "server.jar"),
        ("Paper 用新的建置", papers, 4_671, "", "paper.jar"),
        ("Paper 照啟動檔", papers, 4_671, "java -jar old.jar", "old.jar"),
    ];
    for (what, jars, world, script, expected) in cases {
        let place = setup.dir.path().join(what);
        fs::create_dir_all(place.join("cache")).unwrap();
        jars.iter().for_each(|(name, bytes)| fs::write(place.join(name), bytes).unwrap());
        fs::write(place.join("run.bat"), script).unwrap();
        if world != 0 {
            fs::create_dir_all(place.join("world")).unwrap();
            fs::write(place.join("world/level.dat"), common::level(world)).unwrap();
        }
        let before = files_of(&place);
        match adopt(&setup.home, what, &place) {
            Ok(folder) => assert_eq!(folder.jar(&folder.config().unwrap()), place.join(expected), "{what}"),
            Err(e) => {
                let text = e.to_string();
                assert!(expected.is_empty() && jars.iter().all(|(name, _)| text.contains(name)) && text.contains("移到別的地方"), "{what}：{text}");
            }
        }
        assert_eq!(files_of(&place), before, "{what}");
    }
    // 啟動檔用的是不認得的那一個。
    let place = setup.dir.path().join("旁邊有不認得的");
    fs::write(place.join("run.bat"), "java -jar purpur-1.21.11.jar").unwrap();
    let error = adopt(&setup.home, "a", &place).unwrap_err().to_string();
    assert!(error.contains("「purpur-1.21.11.jar」不是官方的"), "{error}");
    // 一個遊戲版本只向 PaperMC 要一次清單。
    let place = setup.dir.path().join("很多");
    fs::create_dir_all(place.join("cache")).unwrap();
    (0..20).for_each(|at| fs::write(place.join(format!("tool-{at}.jar")), paper_jar(100 + at)).unwrap());
    fs::write(place.join("cache/mojang_1.21.11.jar"), &now).unwrap();
    SITE.asked.lock().unwrap().clear();
    assert!(adopt(&setup.home, "a", &place).is_err());
    assert_eq!(SITE.asked.lock().unwrap().iter().filter(|path| path.ends_with("/builds")).count(), 1);
}

/// P6-U12 第 1 條：沒有這個版本、只有測試版、有穩定版。沒有勾選就拿不到測試版。
#[test]
fn test_builds_are_only_used_when_asked() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let setup = Setup::new();
    assert_eq!(paper::versions().unwrap(), ["26.1", "1.21.11"], "只列我們支援的正式版");
    let numbers = |game: &str| paper::builds(game).map(|all| (all.stable.map(|build| build.number), all.test.map(|build| build.number)));
    // 13 的網址不是官方的，不能用。
    assert_eq!(numbers("1.21.11").unwrap(), (Some(11), Some(12)));
    assert_eq!(numbers("26.1").unwrap(), (None, Some(5)));
    assert!(numbers("1.21.2").unwrap_err().to_string().contains("沒有 Paper"));
    assert!(numbers("../fabric").is_err());

    let build = |folder: &Folder| folder.config().map(|config| (config.core, config.build, config.test_build)).unwrap();
    assert_eq!(build(&setup.make(Core::Paper).unwrap()), (Core::Paper, Some(11), false));
    assert_eq!(build(&setup.make_as(Core::Paper, "1.21.11", true, false).unwrap()), (Core::Paper, Some(12), true));
    let count = Servers::new(&setup.home).list().len();
    assert!(setup.make_as(Core::Paper, "26.1", false, false).unwrap_err().to_string().contains("還沒有穩定版"));
    assert_eq!(Servers::new(&setup.home).list().len(), count);
    assert_eq!(build(&setup.make_as(Core::Paper, "26.1", true, false).unwrap()), (Core::Paper, Some(5), true));
}

/// 第 1、2、5 條：檔案不對就不能用；統計的選擇在第一次啟動之前就寫好；匯入時不帶進略過 EULA 的參數。
#[test]
fn paper_is_installed_and_imported() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let setup = Setup::new();
    for bad in [&b"changed"[..], b"!404", b"!cut"] {
        SITE.put("/paper-11.jar", bad);
        assert!(setup.make(Core::Paper).is_err());
        assert!(Servers::new(&setup.home).list().is_empty());
    }
    SITE.put("/paper-11.jar", &paper_jar(11));
    let folder = setup.make(Core::Paper).unwrap();
    let files = folder.files(&folder.config().unwrap());
    assert!(!files.join("ran.txt").exists(), "還沒有啟動過");
    let statistics = |files: &Path| fs::read_to_string(files.join("plugins/bStats/config.yml")).ok();
    assert_eq!(statistics(&files).as_deref(), Some("enabled: false\n"));
    let other = setup.make_as(Core::Paper, "1.21.11", false, true).unwrap();
    assert_eq!(statistics(&other.files(&other.config().unwrap())), None, "選開啟時不改");
    // 已經有設定檔時只改那一行。
    fs::write(files.join("plugins/bStats/config.yml"), "# 說明\nenabled: true\nserverUuid: a\n").unwrap();
    paper::stop_statistics(&files).unwrap();
    assert_eq!(statistics(&files).unwrap(), "# 說明\nenabled: false\nserverUuid: a\n");
    // 語言檔是從原版的 jar 讀的。
    assert_eq!(fs::read_to_string(folder.lang_file()).unwrap(), LANG);

    // 匯入：啟動檔裡略過 EULA 的參數不會用到，也不動原來的檔案。
    let place = setup.dir.path().join("現有的");
    fs::create_dir_all(place.join("cache")).unwrap();
    fs::write(place.join("paper-1.21.11-10.jar"), paper_jar(10)).unwrap();
    fs::write(place.join("start.bat"), "java -Dcom.mojang.eula.agree=true -jar paper-1.21.11-10.jar").unwrap();
    assert!(adopt(&setup.home, "乙", &place).is_err(), "沒有啟動過的認不出來");
    fs::write(place.join("cache/mojang_1.21.11.jar"), common::jar("1.21.11", LANG)).unwrap();
    let before = files_of(&place);
    let adopted = adopt(&setup.home, "乙", &place).unwrap();
    assert_eq!(files_of(&place), before);
    let config = adopted.config().unwrap();
    assert_eq!((config.core, config.build, config.jar.as_deref(), config.version.as_str()), (Core::Paper, Some(10), Some("paper-1.21.11-10.jar"), "1.21.11"));
    assert!(arguments(&adopted).unwrap().iter().all(|arg| !arg.to_lowercase().contains("eula")));
    // 改過的 Paper 不收。
    let place = setup.dir.path().join("改過的");
    fs::create_dir_all(place.join("cache")).unwrap();
    fs::write(place.join("server.jar"), paper_jar(99)).unwrap();
    fs::write(place.join("cache/mojang_1.21.11.jar"), common::jar("1.21.11", LANG)).unwrap();
    assert!(adopt(&setup.home, "丙", &place).is_err());
}

/// 第 6 條：向 PaperMC 表明的身分只有程式名稱、版本和公開網址；其他標頭也沒有使用者的資料。
#[test]
fn paper_only_learns_which_program_asks() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let setup = Setup::new();
    SITE.headers.lock().unwrap().clear();
    setup.make(Core::Paper).unwrap();
    let all = SITE.headers.lock().unwrap().clone();
    let user = std::env::var("USERNAME").unwrap_or_default().to_lowercase();
    let mut paper = 0;
    for (path, headers) in &all {
        let agent = headers.iter().find_map(|line| line.strip_prefix("User-Agent: ")).unwrap();
        let from_paper = path.starts_with("/versions/") || path.starts_with("/paper-");
        paper += usize::from(from_paper);
        assert_eq!(agent, if from_paper { AGENT } else { "AnvilKit" }, "{path}");
        for line in headers {
            let name = line.split(':').next().unwrap();
            assert!(["User-Agent", "Host", "Connection", "Accept-Encoding", "Cache-Control", "Pragma"].contains(&name), "{line}");
            assert!(user.is_empty() || !line.to_lowercase().contains(&user), "{line}");
        }
    }
    assert_eq!(paper, 2, "清單和檔案各一次：{all:?}");
    assert_eq!(AGENT, format!("AnvilKit/{} (https://github.com/ALL-GGininder/AnvilL10n)", env!("CARGO_PKG_VERSION")));
}

/// 第 4、7 條：換成 Paper 和更新 Paper，沒有備份就不換；啟動不了可以換回舊的；不能從 Paper 換成別的。
#[test]
fn paper_replaces_only_after_a_backup() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let setup = Setup::new();
    let folder = setup.make(Core::Vanilla).unwrap();
    let config = || folder.config().unwrap();
    let files = folder.files(&config());
    let world = put_world(&folder);
    let jar = || fs::read(files.join("server.jar")).unwrap();
    let official = jar();
    let stable = || paper::builds("1.21.11").unwrap().stable;
    let switch = |to, build| switch_core(&setup.home, &folder, to, build, &Cancel::default(), &|_| {});
    assert!(switch(Core::Paper, None).is_err(), "沒有選版本");
    fs::write(world.join("level.dat"), "壞掉").unwrap();
    assert!(switch(Core::Paper, stable()).unwrap_err().to_string().contains("備份沒有成功"));
    fs::write(world.join("level.dat"), common::level(1)).unwrap();
    SITE.put("/paper-11.jar", b"changed");
    assert!(switch(Core::Paper, stable()).is_err());
    SITE.put("/paper-11.jar", &paper_jar(11));
    assert_eq!((config().core, jar() == official), (Core::Vanilla, true));
    assert!(!files.join("anvilkit-new.jar").exists());

    switch(Core::Paper, stable()).unwrap();
    assert_eq!((config().core, config().build, jar() == paper_jar(11)), (Core::Paper, Some(11), true));
    // Paper 把地獄和終界搬出去了，然後啟動失敗：回到原版，世界和換之前相同。
    for end in ["_nether", "_the_end"] {
        fs::create_dir_all(files.join(format!("world{end}"))).unwrap();
        fs::write(files.join(format!("world{end}/level.dat")), common::level(1)).unwrap();
    }
    fs::write(world.join("paper-world.yml"), "x").unwrap();
    go_back(&folder, &Cancel::default(), &|_, _| {}).unwrap();
    assert_eq!((config().core, config().build, jar() == official), (Core::Vanilla, None, true));
    assert!(!world.join("paper-world.yml").exists() && !files.join("world_nether").exists() && !files.join("world_the_end").exists());

    switch(Core::Paper, stable()).unwrap();
    settled(&folder).unwrap();
    assert!(switch(Core::Vanilla, None).unwrap_err().to_string().contains("備份"));
    // 更新：只能往新的；備份含三個資料夾。
    let builds = paper::builds("1.21.11").unwrap();
    assert!(paper::newer(&config(), &builds).is_none(), "測試版不主動提");
    let update = |build| update_paper(&setup.home, &folder, build, &Cancel::default(), &|_| {});
    assert!(update(builds.stable.unwrap()).is_err(), "同一版");
    fs::create_dir_all(files.join("world_nether")).unwrap();
    fs::write(files.join("world_nether/level.dat"), common::level(1)).unwrap();
    fs::write(files.join("world_nether/門"), "舊的").unwrap();
    let test = builds.test.unwrap();
    fs::write(world.join("level.dat"), "壞掉").unwrap();
    assert!(update(test.clone()).is_err());
    assert_eq!((config().build, jar() == paper_jar(11)), (Some(11), true));
    fs::write(world.join("level.dat"), common::level(1)).unwrap();
    update(test).unwrap();
    assert_eq!((config().build, config().test_build, jar() == paper_jar(12)), (Some(12), true, true));
    fs::write(files.join("world_nether/門"), "新的").unwrap();
    go_back(&folder, &Cancel::default(), &|_, _| {}).unwrap();
    assert_eq!((config().build, config().test_build, jar() == paper_jar(11)), (Some(11), false, true));
    assert_eq!(fs::read_to_string(files.join("world_nether/門")).unwrap(), "舊的");
}

/// 換成 Paper 時還沒有世界：之後產生的三個資料夾，原版讀不到，換回去時一起收起來。
#[test]
fn going_back_from_paper_puts_its_world_away() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let setup = Setup::new();
    let folder = setup.make(Core::Vanilla).unwrap();
    let stable = paper::builds("1.21.11").unwrap().stable;
    switch_core(&setup.home, &folder, Core::Paper, stable, &Cancel::default(), &|_| {}).unwrap();
    let world = put_world(&folder);
    let files = folder.files(&folder.config().unwrap());
    fs::create_dir_all(files.join("world_nether")).unwrap();
    go_back(&folder, &Cancel::default(), &|_, _| {}).unwrap();
    assert_eq!(folder.config().unwrap().core, Core::Vanilla);
    assert!(!world.exists() && !files.join("world_nether").exists());
    let kept = files_of(&files)
        .iter()
        .filter(|path| path.ends_with("level.dat") && path.to_string_lossy().contains("world-還原前-"))
        .count();
    assert_eq!(kept, 1);
}

/// 第 8 條。
#[test]
fn every_kind_of_plugin_is_described() {
    let setup = Setup::new();
    let folder = Servers::new(&setup.home).folder("a").unwrap();
    let mut config = Config::new("甲", "1.21.11");
    config.core = Core::Paper;
    folder.save(&config).unwrap();
    let place = folder.files(&config).join("plugins");
    // Paper 自己放的資料夾不算外掛。
    fs::create_dir_all(place.join("bStats")).unwrap();
    let plugin = |yml: &str| common::zip(&[("plugin.yml", yml.as_bytes())]);
    for (name, bytes) in [
        ("好的.jar", plugin("name: 好的\nversion: '1.0' # 說明\napi-version: \"1.21\"\ndepend: [前置, \"缺的\"]\ncommands:\n  name: x\n")),
        ("前置.jar", plugin("version: 2\nname: 前置\ndepend:\n  - 好的\n  - 別的\nmain: a\n")),
        ("新的.jar", common::zip(&[("paper-plugin.yml", b"name: New\n"), ("plugin.yml", b"name: Old\n")])),
        ("模組.jar", fabric_mod("{}")),
        ("代理.jar", common::zip(&[("bungee.yml", b"")])),
        ("沒有.jar", common::zip(&[("a", b"")])),
        ("沒有名稱.jar", plugin("version: 1\n")),
        ("壞的.jar", b"x".to_vec()),
    ] {
        fs::write(place.join(name), bytes).unwrap();
    }
    let all = mods(&folder);
    assert_eq!(all.len(), 8);
    let good = &all["好的.jar"];
    assert_eq!((good.name.as_str(), good.version.as_str(), good.game.as_str(), &good.missing[..]), ("好的", "1.0", "1.21 以上", &["缺的".to_owned()][..]));
    assert_eq!((all["前置.jar"].name.as_str(), &all["前置.jar"].missing[..]), ("前置", &["別的".to_owned()][..]));
    assert_eq!(all["新的.jar"].name, "New");
    for (name, reason) in [("模組.jar", "Fabric 的模組"), ("代理.jar", "代理伺服器"), ("沒有.jar", "不是 Paper 外掛"), ("沒有名稱.jar", "沒有 name"), ("壞的.jar", "檔案壞了")] {
        assert!(all[name].problem.as_ref().unwrap().contains(reason), "{name}：{:?}", all[name].problem);
    }
}

fn fabric_server(setup: &Setup, core: Core, name: &str, bytes: Vec<u8>) -> Folder {
    let folder = Servers::new(&setup.home).folder("a").unwrap();
    let mut config = Config::new("甲", "1.21.11");
    config.core = core;
    folder.save(&config).unwrap();
    let place = folder.files(&config).join(if core == Core::Paper { "plugins" } else { "mods" });
    fs::create_dir_all(&place).unwrap();
    fs::write(place.join(name), bytes).unwrap();
    folder
}

/// 讀清單要在時限內做完。
fn listed_in_time(folder: &Folder) -> bool {
    let (send, done) = std::sync::mpsc::channel();
    let folder = folder.clone();
    std::thread::spawn(move || send.send(mods(&folder).len()));
    done.recv_timeout(std::time::Duration::from_secs(15)).is_ok()
}

/// 備份做好之後到換完之前，別的視窗不能啟動伺服器。
#[test]
fn nobody_can_start_while_the_files_are_changed() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let setup = Setup::new();
    let folder = setup.make(Core::Vanilla).unwrap();
    put_world(&folder);
    let free = std::sync::atomic::AtomicBool::new(false);
    let watch = |_| {
        if folder.lock().unwrap().is_some() {
            free.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    };
    switch_core(&setup.home, &folder, Core::Fabric, None, &Cancel::default(), &watch).unwrap();
    assert!(!free.into_inner(), "有一步沒有鎖住，伺服器可以啟動");
    assert!(folder.lock().unwrap().is_some(), "做完要放開");
}

/// 別的視窗正在換版本，或伺服器正在執行時，不能改模組。
#[test]
fn mods_wait_until_the_folder_is_free() {
    let setup = Setup::new();
    let folder = fabric_server(&setup, Core::Fabric, "a.jar", fabric_mod(r#"{"id":"a"}"#));
    let config = folder.config().unwrap();
    let new = setup.dir.path().join("b.jar");
    fs::write(&new, fabric_mod(r#"{"id":"b"}"#)).unwrap();
    let lock = folder.lock().unwrap().unwrap();
    assert!(addons::add(&folder, &config, &new).is_err());
    assert!(addons::toggle(&folder, &config, "a.jar", false).is_err());
    assert!(addons::remove(&folder, &config, "a.jar", &|path| fs::remove_file(path)).is_err());
    assert_eq!(mods(&folder).into_keys().collect::<Vec<_>>(), ["a.jar"]);
    drop(lock);
    addons::add(&folder, &config, &new).unwrap();
    addons::toggle(&folder, &config, "a.jar", false).unwrap();
    assert_eq!(mods(&folder).into_keys().collect::<Vec<_>>(), ["a.jar.disabled", "b.jar"]);
}

/// 新的 `fabric.json` 已經寫好、設定還是舊的，也沒有紀錄。
fn half_changed(setup: &Setup) -> Folder {
    let folder = setup.make(Core::Fabric).unwrap();
    fs::copy(folder.path().join("fabric.json"), folder.path().join("fabric-old.json")).unwrap();
    cores::install_fabric(&folder, "26.1", &Cancel::default()).unwrap();
    folder
}

/// Fabric 換版本做到一半就斷電：舊的版本要還能啟動。
#[test]
fn fabric_starts_after_an_interrupted_upgrade() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let setup = Setup::new();
    let folder = half_changed(&setup);
    // 下次啟動時的整理。
    anvilkit_server::worlds::sweep(&folder, &folder.config().unwrap()).unwrap();
    let all = arguments(&folder);
    assert!(all.is_ok(), "{all:?}");
}

/// 同上，再換一次版本之後換回去，也要能啟動。
#[test]
fn fabric_goes_back_after_an_interrupted_upgrade() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let setup = Setup::new();
    let folder = half_changed(&setup);
    upgrade(&setup.home, &folder, "26.1", None, &Cancel::default(), &|_| {}).unwrap();
    assert!(arguments(&folder).is_ok());
    go_back(&folder, &Cancel::default(), &|_, _| {}).unwrap();
    assert_eq!(folder.config().unwrap().version, "1.21.11");
    let all = arguments(&folder);
    assert!(all.is_ok(), "{all:?}");
}

/// 停電時可能只剩 `level.dat_old`。遊戲照樣會打開並升級它，所以換版本之前一樣要先備份。
#[test]
fn a_world_with_only_the_older_level_file_is_backed_up_first() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let setup = Setup::new();
    let folder = setup.make(Core::Vanilla).unwrap();
    let world = put_world(&folder);
    fs::rename(world.join("level.dat"), world.join("level.dat_old")).unwrap();
    upgrade(&setup.home, &folder, "26.1", None, &Cancel::default(), &|_| {}).unwrap();
    assert_eq!(anvilkit_server::backup::book(&folder).saved.len(), 1);
}

/// 清單裡的 JVM 參數不能讓 Java 執行別的程式。
#[test]
fn the_list_cannot_run_commands() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let setup = Setup::new();
    let path = "/meta/1.21.11/0.20.1/server/json";
    let before = SITE.files.lock().unwrap()[path].clone();
    let text = String::from_utf8(before.clone()).unwrap().replace("-XX:+Good", "-XX:OnOutOfMemoryError=cmd /c echo x");
    SITE.put(path, text.as_bytes());
    let made = setup.make(Core::Fabric);
    SITE.put(path, &before);
    let all = made.ok().map(|folder| arguments(&folder).unwrap()).unwrap_or_default();
    assert!(all.iter().all(|arg| !arg.contains("OnOutOfMemoryError")), "{all:?}");
}

/// 很小的 jar 說自己包著同一個大檔案幾千次：清單不能卡住。
#[test]
fn repeated_inner_jars_do_not_hang() {
    let setup = Setup::new();
    let jars = vec![serde_json::json!({"file": "a.jar"}); 3_000];
    let about = serde_json::json!({"id": "a", "jars": jars}).to_string();
    let bytes = common::zip(&[("fabric.mod.json", about.as_bytes()), ("a.jar", &vec![0; 60 << 20])]);
    let folder = fabric_server(&setup, Core::Fabric, "a.jar", bytes);
    assert!(listed_in_time(&folder), "15 秒還沒有讀完");
}

/// 一個模組寫了幾萬個別名和前置：清單不能卡住。
#[test]
fn many_names_do_not_hang() {
    let setup = Setup::new();
    let names = |kind: &str| (0..80_000).map(|at| format!("{kind}{at:08}")).collect::<Vec<_>>();
    let depends: serde_json::Map<String, serde_json::Value> = names("a").into_iter().map(|name| (name, "*".into())).collect();
    let about = serde_json::json!({"id": "a", "provides": names("b"), "depends": depends}).to_string();
    let folder = fabric_server(&setup, Core::Fabric, "a.jar", fabric_mod(&about));
    assert!(listed_in_time(&folder), "15 秒還沒有讀完");
}

/// 包在裡面的模組自己又包著的、和它的別名，Fabric 都會載入，不能說缺少。
#[test]
fn deeper_inner_mods_count() {
    let setup = Setup::new();
    let net = fabric_mod(r#"{"id":"net"}"#);
    let api = common::zip(&[("fabric.mod.json", br#"{"id":"api","provides":["old-api"],"jars":[{"file":"net.jar"}]}"#), ("net.jar", &net)]);
    let outer = common::zip(&[("fabric.mod.json", br#"{"id":"outer","jars":[{"file":"api.jar"}],"depends":{"api":"*","old-api":"*","net":"*"}}"#), ("api.jar", &api)]);
    let folder = fabric_server(&setup, Core::Fabric, "a.jar", outer);
    assert_eq!(mods(&folder)["a.jar"].missing, Vec::<String>::new());
}

/// 開頭有 BOM 的 `plugin.yml`，Paper 讀得到。
#[test]
fn a_plugin_with_a_bom_is_read() {
    let setup = Setup::new();
    let folder = fabric_server(&setup, Core::Paper, "a.jar", common::zip(&[("plugin.yml", "\u{feff}name: A\nversion: 1\n".as_bytes())]));
    let addon = &mods(&folder)["a.jar"];
    assert_eq!((addon.name.as_str(), &addon.problem), ("A", &None));
}

/// 前置寫成好幾行、或後面有註解時，也要說缺少。
#[test]
fn every_way_to_write_depend() {
    let setup = Setup::new();
    let mut wrong = vec![];
    for text in ["depend: [B] # 說明", "depend: [\n  B\n]", "depend:\n  # 說明\n  - B", "depend:\n  - B # 說明"] {
        let yml = format!("name: A\nversion: 1\n{text}\n");
        let folder = fabric_server(&setup, Core::Paper, "a.jar", common::zip(&[("plugin.yml", yml.as_bytes())]));
        let missing = mods(&folder)["a.jar"].missing.clone();
        if missing != ["B"] {
            wrong.push((text, missing));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// 外掛統計的設定檔不是 UTF-8 時，其他的內容也要留著。
#[test]
fn statistics_keep_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plugins/bStats/config.yml");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, b"# \xa4\xa4\xa4\xe5\nenabled: true\nserverUuid: abc\n").unwrap();
    paper::stop_statistics(dir.path()).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"# \xa4\xa4\xa4\xe5\nenabled: false\nserverUuid: abc\n");
    // 讀不到時不能當成空的。
    let other = tempfile::tempdir().unwrap();
    fs::create_dir_all(other.path().join("plugins/bStats/config.yml")).unwrap();
    assert!(paper::stop_statistics(other.path()).is_err());
}

/// 新的 `paper-plugin.yml` 另外寫前置；`required: false` 的不是一定要。
#[test]
fn paper_plugins_name_what_they_need() {
    let dir = tempfile::tempdir().unwrap();
    let folder = Servers::new(&Home::at(dir.path())).folder("a").unwrap();
    let config = Config { core: Core::Paper, ..Config::new("甲", "1.21.11") };
    folder.save(&config).unwrap();
    let about = "name: Shop\nversion: '1'\nmain: a.B\n# dependencies:\ndependencies:\n  bootstrap:\n    Early:\n      load: BEFORE\n  server:\n    'Vault':\n      load: BEFORE\n      required: true\n    LuckPerms:\n      required: false\n    Maps: { load: AFTER, required: false }\n    Core: {}\npermissions:\n  server:\n    x: 1\n";
    let from = dir.path().join("Shop.JAR");
    fs::write(&from, common::zip(&[("paper-plugin.yml", about.as_bytes())])).unwrap();
    addons::add(&folder, &config, &from).unwrap();
    let all = addons::list(&folder, &config).unwrap();
    // 只有小寫的 `.jar` 會載入。
    assert_eq!((all[0].file.as_str(), &all[0].missing[..]), ("Shop.jar", &["Early", "Vault", "Core"].map(String::from)[..]));
}

/// 外掛自己的「Exception reading」不是世界壞了。
#[test]
fn a_plugin_warning_is_not_a_broken_world() {
    use anvilkit_server::trouble::{Trouble, find};
    let lines = ["[12:00:00 WARN]: [Some] Exception reading plugins/Some/config.yml", "[12:00:01 ERROR]: **** FAILED TO BIND TO PORT!"];
    assert_eq!(find(lines), Trouble::Port);
    assert_eq!(find(["[12:00:00 ERROR]: Exception reading .\\world\\level.dat"]), Trouble::WorldBroken);
}

/// 換種類要好幾分鐘，這段時間選好的 Java 要留著。
#[test]
fn a_java_chosen_during_the_change_is_kept() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let setup = Setup::new();
    let folder = setup.make(Core::Vanilla).unwrap();
    let java = PathBuf::from("C:/選好的/java.exe");
    let edit = |_| folder.change(|config| config.java = Some(java.clone())).unwrap();
    SITE.put(LOADER, b"loader");
    switch_core(&setup.home, &folder, Core::Fabric, None, &Cancel::default(), &edit).unwrap();
    assert_eq!(folder.config().unwrap().java, Some(java));
}
