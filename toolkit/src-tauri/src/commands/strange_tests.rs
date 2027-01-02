//! 伺服器的 command 收到奇怪的參數時（編號含 `..`、完整路徑、保留名稱、控制字元等），不能碰到這個伺服器以外的檔案，
//! 也不能當掉。

use std::collections::BTreeMap;
use std::fmt::Debug;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use anvilkit_component::Home;
use anvilkit_server::fetch::Cancel;
use anvilkit_server::folder::{BackupPlan, Config, Folder, Servers};
use anvilkit_server::{create, keeper, packs as datapacks, players, properties::Properties, worlds};
use serde::Serialize;
use tauri::Manager;
use tauri::test::{MockRuntime, mock_app};

use super::{cores, hosting, packs, people, realms, server};

/// 每次都相同的亂數（splitmix64）。
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        value ^ (value >> 31)
    }

    fn pick<'a, T: ?Sized>(&mut self, all: &[&'a T]) -> &'a T {
        all[(self.next() % all.len() as u64) as usize]
    }
}

/// 別人的檔案裡都有這幾個字，回答裡不能出現。
const SECRET: &str = "canary-7f3a";

const PARTS: &[&str] = &[
    "..",
    ".",
    "/",
    "\\",
    "a",
    "b",
    "world",
    "files",
    "other",
    "secret.txt",
    "C:",
    ":",
    "::$DATA",
    "*",
    "?",
    "\0",
    "\n",
    "\r",
    "\t",
    "\u{1b}",
    "\u{202e}",
    " ",
    "CON",
    "nul",
    "COM1",
    "aux.zip",
    "a.zip",
    "file/",
    "\"",
    "'",
    "<b>",
    "|",
    "$RECYCLE.BIN",
    "~1",
    "%TEMP%",
    "\\\\?\\",
    "\\\\.\\",
    "é",
    "地圖",
    "😀",
    "\u{0130}",
    "=",
    "#",
    "level-name",
    "server.json",
    "level.dat",
    "ops.json",
    ".disabled",
    "-",
];

fn strange(home: &Path) -> Vec<String> {
    let mut all: Vec<String> = [
        "",
        " ",
        ".",
        "..",
        "../b",
        "..\\b",
        "../b/files/world",
        "..\\..\\b\\files\\world",
        "../../other/world",
        "./world",
        "world/",
        "world\\..\\..\\..\\b",
        "WORLD",
        "A",
        "b/files/../../a",
        "a/",
        "a\\",
        "a.",
        "a ",
        "/a",
        "CON",
        "nul",
        "COM1",
        "nul.zip",
        "world:x",
        "world::$DATA",
        "-a",
        "server.json",
        "../server.json",
        "level.dat",
        "../../secret.txt",
        "a.zip/..",
        "file/../../../server.json",
    ]
    .map(str::to_owned)
    .into();
    // 完整路徑、超長的。
    all.extend(
        [home.join("servers/b"), home.join("other/world"), home.join("secret.txt")]
            .map(|path| path.display().to_string()),
    );
    all.extend(["a".repeat(41), "a".repeat(70_000), "地".repeat(300), "../".repeat(2_000), "\u{202e}".repeat(50)]);
    let mut dice = Dice(6);
    all.extend((0..60).map(|_| (0..=dice.next() % 5).map(|_| dice.pick(PARTS)).collect::<String>()));
    all
}

/// `except` 以外的全部檔案和內容。
fn seen(folder: &Path, except: &Path, all: &mut BTreeMap<PathBuf, Option<Vec<u8>>>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path == except {
            continue;
        }
        if path.is_dir() {
            seen(&path, except, all);
            all.insert(path, None);
        } else {
            let bytes = fs::read(&path).unwrap();
            all.insert(path, Some(bytes));
        }
    }
}

fn level() -> Vec<u8> {
    let name = |text: &str| [&(text.len() as u16).to_be_bytes()[..], text.as_bytes()].concat();
    let version = [&[3][..], &name("DataVersion"), &4_671_i32.to_be_bytes()].concat();
    [&[10, 0, 0, 10][..], &name("Data"), &version, &[0, 0]].concat()
}

struct Setup {
    dir: tempfile::TempDir,
    app: tauri::App<MockRuntime>,
    folder: Folder,
    config: Config,
    before: BTreeMap<PathBuf, Option<Vec<u8>>>,
}

impl Setup {
    /// 兩個伺服器 `a`、`b`，以及旁邊不相干的檔案。
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        for id in ["a", "b"] {
            let folder = Servers::new(&home).folder(id).unwrap();
            let mut config = Config::new(if id == "a" { "甲" } else { SECRET }, "1.21.11");
            config.backup.folder = Some(dir.path().join("backups"));
            fs::create_dir_all(folder.path()).unwrap();
            folder.save(&config).unwrap();
            let files = folder.files(&config);
            for world in ["world", "world2"] {
                fs::create_dir_all(files.join(world).join("datapacks")).unwrap();
                fs::write(files.join(world).join("level.dat"), level()).unwrap();
            }
            fs::write(
                files.join("server.properties"),
                format!("level-name=world\nmotd={}\n", if id == "a" { "" } else { SECRET }),
            )
            .unwrap();
            fs::write(files.join("ops.json"), "[]").unwrap();
            let mut jar = zip::ZipWriter::new(File::create(files.join("server.jar")).unwrap());
            jar.start_file("version.json", zip::write::SimpleFileOptions::default()).unwrap();
            jar.write_all(
                br#"{"id":"1.21.11","world_version":4671,"java_component":"java-runtime-delta","java_version":21}"#,
            )
            .unwrap();
            jar.finish().unwrap();
        }
        fs::create_dir_all(dir.path().join("other/world")).unwrap();
        fs::create_dir_all(dir.path().join("backups")).unwrap();
        fs::write(dir.path().join("other/world/level.dat"), level()).unwrap();
        fs::write(dir.path().join("secret.txt"), SECRET).unwrap();
        let folder = Servers::new(&home).folder("a").unwrap();
        let config = folder.config().unwrap();
        let app = mock_app();
        app.manage(home);
        let mut before = BTreeMap::new();
        seen(dir.path(), folder.path(), &mut before);
        Self { dir, app, folder, config, before }
    }

    fn home(&self) -> tauri::State<'_, Home> {
        self.app.state()
    }

    /// 別的地方都沒有變。
    fn same(&self, what: &str) {
        let mut now = BTreeMap::new();
        seen(self.dir.path(), self.folder.path(), &mut now);
        assert!(now == self.before, "{what} 之後，伺服器以外的檔案變了");
    }
}

fn show(id: &str) -> String {
    id.chars().take(60).collect::<String>().escape_debug().to_string()
}

fn refused<T, E: Debug>(what: &str, id: &str, reply: Result<T, E>) {
    assert!(reply.is_err(), "{what} 收下了編號「{}」", show(id));
}

/// 做到了也沒關係，但是不能說出別人的內容。
fn quiet<T: Serialize, E: Serialize>(what: &str, given: &str, reply: Result<T, E>) {
    let text = match &reply {
        Ok(value) => serde_json::to_string(value),
        Err(error) => serde_json::to_string(error),
    };
    assert!(!text.unwrap().contains(SECRET), "{what} 用「{}」讀到別的地方", show(given));
}

#[test]
fn strange_ids_never_reach_a_folder() {
    let setup = Setup::new();
    let home = || setup.home();
    let mine = Servers::new(&home());
    let ids = strange(setup.dir.path());
    // `a`、`b` 本來就是兩個伺服器。
    for id in ids.iter().filter(|id| !matches!(id.as_str(), "a" | "b")) {
        let given = || id.clone();
        if let Some(folder) = mine.folder(id) {
            assert_eq!(folder.path().parent(), Some(mine.path()), "{}", show(id));
        }
        let ban = || players::Act::Ban { name: "Alex".into(), reason: String::new(), until: None };
        let pack = || datapacks::Act::Enable { name: "a.zip".into() };
        refused("server_check", id, server::server_check(given(), home()));
        refused("server_start", id, server::server_start(given(), home()));
        refused("server_end_lost", id, server::server_end_lost(given(), true, home()));
        refused("server_events", id, server::server_events(given(), home()));
        refused("server_place", id, server::server_place(given(), home()));
        refused("server_rename", id, server::server_rename(given(), "新名稱".into(), home()));
        refused("server_remove", id, server::server_remove(given(), home()));
        refused("server_settings", id, hosting::server_settings(given(), home()));
        refused(
            "server_save_settings",
            id,
            hosting::server_save_settings(given(), BTreeMap::from([("motd".into(), "x".into())]), None, home())
                .map_err(|_| ()),
        );
        refused(
            "server_configure",
            id,
            hosting::server_configure(
                given(),
                serde_json::from_str(r#"{"memory_mb":1024,"java":null,"awake":"off","restart":true}"#).unwrap(),
                home(),
            ),
        );
        refused("server_icon", id, hosting::server_icon(given(), home()));
        refused("server_set_icon", id, hosting::server_set_icon(given(), vec![1], home()));
        refused("server_backups", id, hosting::server_backups(given(), home()));
        refused("server_backup_plan", id, hosting::server_backup_plan(given(), BackupPlan::default(), true, home()));
        refused("server_newer", id, hosting::server_newer(given(), home()));
        refused("server_paper_newer", id, cores::server_paper_newer(given(), home()));
        refused("server_addons", id, cores::server_addons(given(), home()));
        refused("server_addon_add", id, cores::server_addon_add(given(), vec!["x.jar".into()], home()));
        refused("server_addon_toggle", id, cores::server_addon_toggle(given(), "x.jar".into(), true, home()));
        refused("server_addon_remove", id, cores::server_addon_remove(given(), "x.jar".into(), home()));
        refused("server_paper_files", id, cores::server_paper_files(given(), home()));
        refused("server_open_paper_file", id, cores::server_open_paper_file(given(), "bukkit.yml".into(), home()));
        refused("server_packs", id, packs::server_packs(given(), home()));
        refused("server_pack_later", id, packs::server_pack_later(given(), pack(), home()));
        refused("server_pack_forget", id, packs::server_pack_forget(given(), pack(), home()));
        refused("server_pack_remove", id, packs::server_pack_remove(given(), "a.zip".into(), home()));
        refused(
            "server_set_resource",
            id,
            packs::server_set_resource(given(), None, None, None, home()).map_err(|_| ()),
        );
        refused("server_players", id, people::server_players(given(), home()));
        refused("server_player_act", id, people::server_player_act(given(), ban(), home()));
        refused("server_player_forget", id, people::server_player_forget(given(), ban(), home()));
        refused("server_history", id, people::server_history(given(), home()));
        refused("server_repair", id, people::server_repair(given(), "ops.json".into(), None, home()));
        refused("server_worlds", id, realms::server_worlds(given(), home()));
        refused("server_world_size", id, realms::server_world_size(given(), "world".into(), home()));
        refused("server_world_switch", id, realms::server_world_switch(given(), "world2".into(), home()));
        refused(
            "server_world_create",
            id,
            realms::server_world_create(given(), "新的".into(), BTreeMap::new(), home()),
        );
        refused("server_world_delete", id, realms::server_world_delete(given(), "world2".into(), home()));
        refused("server_deaths", id, realms::server_deaths(given(), home()));
        refused("server_usage", id, realms::server_usage(given(), home()));
        // 要執行中的程式才能呼叫的（備份、還原、換版本等），都先經過這裡。
        refused("configured", id, server::configured(&home(), id).map(drop));
    }
    setup.same("奇怪的編號");
    assert_eq!(mine.list().len(), 2, "沒有多出或少掉伺服器");
}

#[test]
fn strange_names_stay_inside_the_server() {
    let setup = Setup::new();
    let home = || setup.home();
    let id = || "a".to_owned();
    let files = setup.folder.files(&setup.config);
    let names = strange(setup.dir.path());
    // 會移到資源回收筒的，名稱不能真的存在。
    for name in &names {
        let given = || name.clone();
        let there =
            |folder: &str| anvilkit_server::unpack::plain_name(name) && files.join(folder).join(name.trim()).exists();
        quiet("server_world_size", name, realms::server_world_size(id(), given(), home()));
        if name.to_lowercase() != "world2" {
            quiet("server_world_delete", name, realms::server_world_delete(id(), given(), home()));
        }
        if !there("world/datapacks") {
            quiet("server_pack_remove", name, packs::server_pack_remove(id(), given(), home()));
        }
        for act in [
            datapacks::Act::Enable { name: given() },
            datapacks::Act::Disable { name: given() },
            datapacks::Act::Move { name: "a.zip".into(), after: Some(given()) },
        ] {
            let lines: Vec<String> = act.commands();
            if act.check().is_ok() {
                assert!(lines.iter().all(|line| !line.contains(char::is_control)), "{}", show(name));
            }
            quiet("server_pack_later", name, packs::server_pack_later(id(), act.clone(), home()));
            quiet("server_pack_forget", name, packs::server_pack_forget(id(), act, home()));
        }
        quiet("server_addon_toggle", name, cores::server_addon_toggle(id(), given(), false, home()));
        quiet("server_addon_remove", name, cores::server_addon_remove(id(), given(), home()));
        refused("server_open_paper_file", name, cores::server_open_paper_file(id(), given(), home()));
        for remove in [None, Some(vec![0, usize::MAX])] {
            if name != "ops.json" {
                refused("server_repair", name, people::server_repair(id(), given(), remove, home()));
            }
        }
        for act in [
            players::Act::Op { name: given() },
            players::Act::Ban { name: "Alex".into(), reason: given(), until: Some(u64::MAX) },
            players::Act::BanIp { target: given(), reason: String::new() },
            players::Act::Level { name: given(), level: u8::MAX, bypass: true },
        ] {
            if act.check().is_ok() {
                let line = act.command().map(|(line, ..)| line).unwrap_or_default();
                assert!(!line.contains(char::is_control), "{}", show(name));
            }
            quiet("server_player_act", name, people::server_player_act(id(), act.clone(), home()));
            quiet("server_player_forget", name, people::server_player_forget(id(), act, home()));
        }
        let _ = server::server_rename(id(), given(), home());
        // 沒有現有的伺服器檔案，所以不會連線。
        refused("server_adopt", name, create::adopt(&home(), &given(), &setup.dir.path().join("other")).map(drop));
    }
    setup.same("奇怪的名稱");
    assert!(files.join("world2/level.dat").is_file() && files.join("world/level.dat").is_file());

    let mut made = 0;
    // 建立和加入世界：做得出來的都要在伺服器的資料夾裡，而且看得到。
    for name in names.iter().step_by(3) {
        let odd = realms::server_world_create(
            id(),
            format!("{name}y"),
            BTreeMap::from([(name.clone(), name.clone())]),
            home(),
        );
        quiet("server_world_create", name, odd);
        let created = realms::server_world_create(
            id(),
            name.clone(),
            BTreeMap::from([("level-seed".into(), name.replace(char::is_control, ""))]),
            home(),
        )
        .is_ok();
        let from = setup.dir.path().join("other/world");
        let again = format!("{name}x");
        let added = worlds::import(&setup.folder, &setup.config, &from, &again, &Cancel::default(), &|_, _| {}).is_ok();
        let all = worlds::list(&setup.folder, &setup.config);
        made += usize::from(created) + usize::from(added);
        assert!(!created || all.iter().any(|world| world.name == *name), "建立了「{}」卻看不到", show(name));
        assert!(
            !added || (all.iter().any(|world| world.name == again) && files.join(&again).join("level.dat").is_file()),
            "加入了「{}」卻看不到",
            show(&again)
        );
    }
    setup.same("奇怪的世界名稱");
    assert!(made > 10, "只做出 {made} 個，等於沒有試到");
    for name in names.iter().filter(|name| *name != "world") {
        quiet("server_world_switch", name, realms::server_world_switch(id(), name.clone(), home()));
        let now = keeper::world(&setup.folder, &setup.config);
        assert!(anvilkit_server::unpack::plain_name(&now), "切換到「{}」", show(&now));
    }
    setup.same("切換到奇怪的世界");
}

/// 執行中在設定頁打開白名單，要重新啟動才生效：這之前玩家頁還是要說任何人都進得來。
#[test]
fn the_players_page_shows_the_whitelist_in_use() {
    let setup = Setup::new();
    let shown = || serde_json::to_value(people::server_players("a".into(), setup.home()).unwrap()).unwrap()["whitelist"].clone();
    let save = |value: &str| {
        let changes = BTreeMap::from([("white-list".to_owned(), value.to_owned())]);
        assert!(hosting::server_save_settings("a".into(), changes, None, setup.home()).is_ok());
    };
    anvilkit_server::settings::remember(&setup.folder, &setup.config).unwrap();
    let running = setup.folder.lock().unwrap().unwrap();
    save("true");
    assert_eq!(shown(), false);
    drop(running);
    assert_eq!(shown(), true, "停止時看檔案");
}

/// 執行中換了連接埠，要重新啟動才生效：這之前給朋友的位址、清單上的連接埠，都是正在用的那一個。
#[test]
fn the_address_shows_the_port_in_use() {
    let setup = Setup::new();
    let shown = || {
        let place = serde_json::to_value(server::server_place("a".into(), setup.home()).unwrap()).unwrap();
        let card = serde_json::to_value(&server::server_list(setup.home())[0]).unwrap();
        assert_eq!(place["port"], card["port"]);
        (place["port"].clone(), place["allowed"].clone())
    };
    let save = |port: &str, whitelist: &str| {
        let changes = [("server-port", port), ("white-list", whitelist)].map(|(key, value)| (key.to_owned(), value.to_owned()));
        assert!(hosting::server_save_settings("a".into(), changes.into(), None, setup.home()).is_ok());
    };
    assert_eq!(shown(), (25565.into(), serde_json::Value::Null), "沒有寫是 25565");
    save("25567", "true");
    fs::write(setup.folder.files(&setup.config).join("whitelist.json"), r#"[{"uuid":"00000000-0000-4000-8000-000000000001","name":"Alex"}]"#).unwrap();
    assert_eq!(shown(), (25567.into(), 1.into()));
    anvilkit_server::settings::remember(&setup.folder, &setup.config).unwrap();
    let running = setup.folder.lock().unwrap().unwrap();
    save("25570", "false");
    assert_eq!(shown(), (25567.into(), 1.into()));
    drop(running);
    assert_eq!(shown(), (25570.into(), serde_json::Value::Null), "停止時看檔案");
}

/// 停止時記下的資料包和難度跟著世界走：切換之後不能套用到另一個世界，切換回來還在。
#[test]
fn waiting_changes_stay_with_their_world() {
    let mut setup = Setup::new();
    setup.config.core = anvilkit_server::console::Core::Paper;
    setup.folder.save(&setup.config).unwrap();
    let files = setup.folder.files(&setup.config);
    fs::create_dir_all(files.join("cache")).unwrap();
    let mut jar = zip::ZipWriter::new(File::create(files.join("cache/mojang_1.21.11.jar")).unwrap());
    jar.start_file("version.json", zip::write::SimpleFileOptions::default()).unwrap();
    jar.write_all(br#"{"pack_version":{"data":94,"resource":75}}"#).unwrap();
    jar.finish().unwrap();
    let id = || "a".to_owned();
    let switch = |world: &str| realms::server_world_switch(id(), world.into(), setup.home()).unwrap();
    let hard = |value: &str| {
        let changes = BTreeMap::from([("difficulty".to_owned(), value.to_owned())]);
        assert!(hosting::server_save_settings(id(), changes, None, setup.home()).is_ok());
    };
    let waiting = || {
        let page = serde_json::to_value(packs::server_packs(id(), setup.home()).unwrap()).unwrap();
        (page["pending"].clone(), players::pending_difficulty(&setup.folder).map(|(_, difficulty)| difficulty))
    };
    let disable = |name: &str| datapacks::Act::Disable { name: name.into() };
    let of = |name: &str| serde_json::json!([{ "pack": "disable", "name": name }]);
    // 以前記的沒有寫是哪個世界，當成目前的。
    fs::write(setup.folder.path().join("pending.json"), r#"{"packs":[{"pack":"disable","name":"a.zip"}],"difficulty":["world","easy"]}"#).unwrap();
    assert_eq!(waiting(), (of("a.zip"), Some("easy".into())));
    packs::server_pack_later(id(), disable("a.zip"), setup.home()).unwrap();
    hard("hard");
    switch("world2");
    assert_eq!(waiting(), (serde_json::json!([]), None));
    packs::server_pack_later(id(), disable("b.zip"), setup.home()).unwrap();
    hard("peaceful");
    switch("world");
    assert_eq!(waiting(), (of("a.zip"), Some("hard".into())));
    packs::server_pack_forget(id(), disable("a.zip"), setup.home()).unwrap();
    assert_eq!(waiting().0, serde_json::json!([]));
    // 刪掉之後，同名的新世界不是原來的那一個。
    worlds::delete(&setup.folder, &setup.config, "world2", &|place| fs::remove_dir_all(place)).unwrap();
    worlds::create(&setup.folder, &setup.config, "world2", BTreeMap::new()).unwrap();
    switch("world2");
    assert_eq!(waiting(), (serde_json::json!([]), None));
}

#[test]
fn strange_settings_and_paths_change_only_what_was_asked() {
    let setup = Setup::new();
    let home = || setup.home();
    let id = || "a".to_owned();
    let file = setup.folder.files(&setup.config).join("server.properties");
    let read = || Properties::parse(&fs::read(&file).unwrap());
    let names = strange(setup.dir.path());
    let mut dice = Dice(9);
    let start = fs::read(&file).unwrap();
    for key in &names {
        // 一直加的話檔案會越來越大，測試會很慢。
        fs::write(&file, &start).unwrap();
        let value = &names[(dice.next() % names.len() as u64) as usize];
        for (key, value) in [
            (key, value),
            (&"motd".to_owned(), value),
            (&"server-port".to_owned(), value),
            (&"level-seed".to_owned(), value),
        ] {
            let saved =
                hosting::server_save_settings(id(), BTreeMap::from([(key.clone(), value.clone())]), None, home());
            assert_eq!(read().get("level-name"), Some("world"), "「{}」改掉了目前的世界", show(key));
            if saved.is_ok() {
                assert_eq!(read().get(key).map(str::trim), Some(value.trim()), "「{}」存成別的了", show(key));
            }
        }
        quiet(
            "server_set_resource",
            value,
            packs::server_set_resource(id(), Some(value.clone()), Some(value.clone()), Some(value.clone()), home()),
        );
        // 開頭有兩條斜線的是別的電腦，會去找它。
        if !value.starts_with(['/', '\\']) {
            quiet("server_peek", value, packs::server_peek(PathBuf::from(value)));
            quiet("server_picture", value, hosting::server_picture(PathBuf::from(value)).map(drop));
        }
        let value = value.trim_start_matches(['/', '\\']);
        let java =
            serde_json::json!({ "memory_mb": dice.next() as u32, "java": value, "awake": "off", "restart": false });
        refused(
            "server_configure",
            value,
            hosting::server_configure(id(), serde_json::from_value(java).unwrap(), home()),
        );
        let plan = BackupPlan {
            number: dice.next() as u32 % 2_000,
            at: value.into(),
            keep: dice.next() as u32,
            folder: Some(setup.dir.path().join("backups")),
            ..BackupPlan::default()
        };
        quiet("server_backup_plan", value, hosting::server_backup_plan(id(), plan, true, home()));
        quiet("server_backups", value, hosting::server_backups(id(), home()));
        quiet("server_settings", value, hosting::server_settings(id(), home()));
    }
    setup.same("奇怪的設定");
    assert!(setup.folder.config().is_ok(), "設定檔還讀得懂");
}
