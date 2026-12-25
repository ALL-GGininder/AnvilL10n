//! Fabric 的驗收（更新計畫 v6.1 的 P6-U11）。用假的官方網站、假伺服器和自編的模組。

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
use anvilkit_server::console::Core;
use anvilkit_server::cores::{self, FABRIC_ENV};
use anvilkit_server::create::{CreateError, Wish, accept_eula, adopt, create};
use anvilkit_server::fetch::Cancel;
use anvilkit_server::folder::{BackupPlan, Config, Folder, Servers};
use anvilkit_server::java::JAVA_ENV;
use anvilkit_server::mojang::MOJANG_ENV;
use anvilkit_server::upgrade::{go_back, settled, switch_core, upgrade};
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
    site.put("/version_manifest_v2.json", serde_json::json!({ "versions": list }).to_string().as_bytes());
    site.put("/maven/org/ow2/asm/asm/9.10.1/asm-9.10.1.jar", b"asm");
    site.put(LOADER, b"loader");
    site.put(&format!("{LOADER}.sha256"), sha256(b"loader").as_bytes());
    // SAFETY: 第一次用到網站時設定，這時測試還沒有讀這些環境變數。
    unsafe {
        std::env::set_var(MOJANG_ENV, &site.url);
        std::env::set_var(FABRIC_ENV, &site.url);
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
        let wish = Wish { core, test_build: false, statistics: false, name: "甲".into(), version: "1.21.11".into(), memory_mb: 2_048, files: None, backup: BackupPlan::default() };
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
