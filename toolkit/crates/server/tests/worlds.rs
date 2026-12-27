//! 多個世界的驗收（更新計畫 v6.1 的 P6-U5）。

mod common;

use std::cell::Cell;
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anvilkit_component::Home;
use anvilkit_server::backup::{book, change, left_behind, save};
use anvilkit_server::console::Core;
use anvilkit_server::fetch::Cancel;
use anvilkit_server::folder::{Config, Folder, Servers};
use anvilkit_server::properties::Properties;
use anvilkit_server::worlds::{self, *};

struct Setup {
    dir: tempfile::TempDir,
    folder: Folder,
    config: Config,
}

const GO: &dyn Fn(Stage) -> io::Result<()> = &|_| Ok(());

impl Setup {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let folder = Servers::new(&Home::at(dir.path().join("home"))).folder("a").unwrap();
        let config = Config::new("甲", "1.21.11");
        folder.save(&config).unwrap();
        let setup = Self { dir, folder, config };
        setup.world("world", 4_671);
        fs::write(setup.files().join("server.jar"), common::jar("1.21.11", "{}")).unwrap();
        fs::write(setup.files().join("server.properties"), "#說明\nlevel-name=world\nmotd=第一個\ngamemode=survival\nserver-port=25565\nmy-key=1\n").unwrap();
        fs::write(setup.files().join("server-icon.png"), "圖一").unwrap();
        setup
    }

    fn files(&self) -> PathBuf {
        self.folder.files(&self.config)
    }

    fn world(&self, name: &str, version: i32) {
        fs::create_dir_all(self.files().join(name).join("region")).unwrap();
        fs::write(self.files().join(name).join("level.dat"), common::level(version)).unwrap();
    }

    fn get(&self, key: &str) -> Option<String> {
        Properties::parse(&fs::read(self.files().join("server.properties")).unwrap()).get(key).map(str::to_owned)
    }

    fn set(&self, key: &str, value: &str) {
        let path = self.files().join("server.properties");
        let mut properties = Properties::parse(&fs::read(&path).unwrap());
        properties.set(key, value);
        fs::write(path, properties.to_bytes()).unwrap();
    }

    fn icon(&self) -> Option<String> {
        fs::read_to_string(self.files().join("server-icon.png")).ok()
    }

    fn switch(&self, to: &str) {
        switch(&self.folder, &self.config, to, GO).unwrap();
    }

    fn names(&self) -> Vec<String> {
        list(&self.folder, &self.config).into_iter().map(|world| world.name).collect()
    }

    fn create(&self, name: &str, settings: &[(&str, &str)]) -> io::Result<()> {
        create(&self.folder, &self.config, name, settings.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect())
    }

    fn import(&self, from: &Path, name: &str) -> io::Result<()> {
        import(&self.folder, &self.config, from, name, &Cancel::default(), &|_, _| {})
    }
}

/// 第 1 條：A → B → A 之後，A 的設定和圖示完全相同；共用的設定不受影響。
#[test]
fn each_world_keeps_its_own_settings() {
    let setup = Setup::new();
    setup.world("第二個", 4_671);
    let before = fs::read(setup.files().join("server.properties")).unwrap();
    setup.switch("第二個");
    assert_eq!((setup.get("level-name"), setup.icon()), (Some("第二個".into()), Some("圖一".into())));
    setup.set("motd", "第二個的");
    setup.set("gamemode", "creative");
    setup.set("server-port", "25570");
    fs::remove_file(setup.files().join("server-icon.png")).unwrap();
    setup.switch("world");
    assert_eq!((setup.get("motd"), setup.get("gamemode"), setup.icon()), (Some("第一個".into()), Some("survival".into()), Some("圖一".into())));
    assert_eq!(setup.get("server-port"), Some("25570".into()), "連接埠是共用的");
    setup.set("server-port", "25565");
    assert_eq!(fs::read(setup.files().join("server.properties")).unwrap(), before);
    setup.switch("第二個");
    assert_eq!((setup.get("motd"), setup.get("gamemode"), setup.icon()), (Some("第二個的".into()), Some("creative".into()), None));
}

/// 第 2 條：每一步失敗，或做到一半被強制結束，不是完全切過去，就是維持原狀。
#[test]
fn a_switch_is_all_or_nothing() {
    for killed in [false, true] {
        let mut stops = 0;
        for at in 0.. {
            let setup = Setup::new();
            setup.world("B", 4_671);
            setup.switch("B");
            setup.set("motd", "B 的");
            fs::write(setup.files().join("server-icon.png"), "圖二").unwrap();
            setup.switch("world");
            let count = Cell::new(0);
            let step = |_: Stage| {
                count.set(count.get() + 1);
                if count.get() <= at {
                    return Ok(());
                }
                if killed {
                    // 模擬強制結束：把中途的樣子留下來，等一下照樣放回去。
                    std::panic::panic_any("killed");
                }
                Err(io::Error::other("故意的"))
            };
            let run = std::panic::AssertUnwindSafe(|| switch(&setup.folder, &setup.config, "B", &step));
            let done = match std::panic::catch_unwind(run) {
                Ok(result) => result.is_ok(),
                Err(_) => {
                    recover(&setup.folder, &setup.config).unwrap();
                    false
                }
            };
            let now = (setup.get("level-name").unwrap(), setup.get("motd").unwrap(), setup.icon().unwrap());
            let (a, b) = (("world".into(), "第一個".into(), "圖一".into()), ("B".into(), "B 的".into(), "圖二".into()));
            assert!(now == a || now == b, "第 {at} 步：{now:?}");
            if done {
                assert_eq!(now, b);
                break;
            }
            stops += 1;
            // 之後還是能正常切換。
            setup.switch("world");
            setup.switch("B");
            assert_eq!(setup.icon(), Some("圖二".into()));
        }
        assert_eq!(stops, 4);
    }
}

/// 第 4 條。
#[test]
fn names_must_be_real_folders() {
    let setup = Setup::new();
    for bad in ["CON", "..", ".", "a/b", "a\\b", "a.", "a ", "", "WORLD", "server.properties", "SERVER.JAR", ".hidden", "a\nb"] {
        assert!(setup.create(bad, &[]).is_err(), "{bad:?}");
    }
    assert_eq!(setup.names(), ["world"]);
    setup.create("新世界 😀", &[("level-seed", "-5"), ("gamemode", "creative")]).unwrap();
    assert!(setup.create("新世界 😀", &[]).is_err());
    assert!(setup.create("x", &[("server-port", "1")]).is_err() && setup.create("y", &[("motd", "a\nb")]).is_err());
    let all = list(&setup.folder, &setup.config);
    assert!(all[0].active && !all[0].fresh && all[1].fresh);
    setup.switch("新世界 😀");
    assert_eq!((setup.get("level-seed"), setup.get("gamemode"), setup.get("motd")), (Some("-5".into()), Some("creative".into()), Some("第一個".into())));
}

/// 第 5 條：壞掉的只影響那一列。
#[test]
fn a_broken_world_does_not_hide_the_others() {
    let setup = Setup::new();
    setup.world("好的", 4_671);
    setup.world("壞的", 1);
    let mut seed = 5u32;
    for _ in 0..200 {
        let bytes: Vec<u8> = (0..60)
            .map(|_| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (seed >> 16) as u8
            })
            .collect();
        fs::write(setup.files().join("壞的/level.dat"), [&[10, 0, 0][..], &bytes].concat()).unwrap();
        let all = list(&setup.folder, &setup.config);
        assert_eq!(all.len(), 3);
        assert_eq!(all.iter().find(|world| world.name == "好的").unwrap().level.as_ref().unwrap().data_version, Some(4_671));
    }
    fs::write(setup.files().join("壞的/level.dat"), "x").unwrap();
    assert!(list(&setup.folder, &setup.config).iter().any(|world| world.problem.is_some()));
}

fn snapshot(root: &Path) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
    let (mut all, mut folders) = (BTreeMap::new(), vec![root.to_path_buf()]);
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap().flatten() {
            if entry.path().is_dir() {
                folders.push(entry.path());
            } else {
                all.insert(entry.path(), (fs::read(entry.path()).unwrap(), entry.metadata().unwrap().modified().unwrap()));
            }
        }
    }
    all
}

/// 第 6 條：加入之後，原來的完全不變。比伺服器新的不收，也不留下東西。
#[test]
fn importing_copies() {
    let setup = Setup::new();
    let from = setup.dir.path().join("下載 的地圖");
    fs::create_dir_all(from.join("地圖/data/空的")).unwrap();
    fs::write(from.join("地圖/level.dat"), common::level(100)).unwrap();
    fs::write(from.join("地圖/data/中文.dat"), "x").unwrap();
    let before = snapshot(&from);
    // 選外面那一層也找得到。
    setup.import(&from, "冒險").unwrap();
    setup.import(&from.join("地圖"), "冒險 2").unwrap();
    assert_eq!(snapshot(&from), before);
    assert!(setup.files().join("冒險/data/空的").is_dir());
    assert!(setup.import(&from, "冒險").is_err(), "同名");

    let zip = setup.dir.path().join("a.zip");
    let level = common::level(100);
    for name in ["level.dat", "地圖/level.dat", "外面/裡面/level.dat"] {
        fs::write(&zip, common::zip(&[(name, &level), ("說明.txt", b"x")])).unwrap();
        assert_eq!(peek(&zip).unwrap().level.data_version, Some(100));
        let world = format!("從 {}", name.len());
        setup.import(&zip, &world).unwrap();
        assert!(setup.files().join(world).join("level.dat").is_file());
    }
    assert!(!peek(&from).unwrap().resources);
    fs::write(&zip, common::zip(&[("a/level.dat", &level), ("a/resources.zip", b"")])).unwrap();
    assert!(peek(&zip).unwrap().resources);
    let count = setup.names().len();
    let new = common::level(9_999);
    for files in [vec![("level.dat", &new[..])], vec![("a/level.dat", &level[..]), ("b/level.dat", &level[..])], vec![("a", b"x" as &[u8])], vec![("../level.dat", &level[..])]] {
        fs::write(&zip, common::zip(&files)).unwrap();
        assert!(setup.import(&zip, "不收").is_err());
        assert_eq!(peek(&zip).is_ok(), files.len() == 1 && files[0].0 == "level.dat", "{:?}", files[0].0);
    }
    assert_eq!(setup.names().len(), count);
    assert!(fs::read_dir(setup.files()).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().starts_with('.')), "沒有留下半成品");
}

/// 第 7 條：正在使用的不能刪；回收失敗時檔案還在。舊版 Paper 的三個資料夾一起。
#[test]
fn deleting_goes_through_the_bin() {
    let mut setup = Setup::new();
    setup.config.core = Core::Paper;
    for name in ["B", "B_nether", "B_the_end"] {
        setup.world(name, 4_671);
    }
    assert_eq!(setup.names(), ["world", "B"], "三個資料夾是同一個世界");
    let failing = |_: &Path| Err(io::Error::other("放不進資源回收筒"));
    let delete = |name: &str, bin: &dyn Fn(&Path) -> io::Result<()>| worlds::delete(&setup.folder, &setup.config, name, bin);
    assert!(delete("world", &|_| Ok(())).is_err());
    assert!(delete("沒有", &|_| Ok(())).is_err());
    assert!(delete("B", &failing).is_err());
    let all = |there: bool| ["B", "B_nether", "B_the_end"].iter().all(|name| setup.files().join(name).join("level.dat").is_file() == there);
    assert!(all(true), "回收失敗時三個都還在");
    // 其中一個正被使用，搬不動：三個都維持原狀。
    let busy = fs::File::open(setup.files().join("B_the_end/level.dat")).unwrap();
    assert!(delete("B", &|_| Ok(())).is_err() && all(true));
    drop(busy);
    let count = Cell::new(0);
    delete("B", &|path| {
        count.set(count.get() + 1);
        fs::remove_dir_all(path)
    })
    .unwrap();
    assert_eq!((count.get(), setup.names(), all(false)), (1, vec!["world".to_owned()], true));
}

/// P6-U12 第 4 條：加入 Paper 的世界時三個資料夾一起；其他種類讀不到，說明後拒絕。
#[test]
fn a_paper_world_is_three_folders() {
    let mut setup = Setup::new();
    let from = setup.dir.path().join("別的伺服器");
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    for name in ["家", "家_nether", "家_the_end"] {
        fs::create_dir_all(from.join(name)).unwrap();
        fs::write(from.join(name).join("level.dat"), common::level(100)).unwrap();
        fs::write(from.join(name).join("id"), name).unwrap();
        parts.extend([(format!("外/{name}/level.dat"), common::level(100)), (format!("外/{name}/id"), name.into())]);
    }
    let zip = setup.dir.path().join("a.zip");
    let parts: Vec<(&str, &[u8])> = parts.iter().map(|(name, bytes)| (name.as_str(), &bytes[..])).collect();
    fs::write(&zip, common::zip(&parts)).unwrap();
    for source in [&from, &from.join("家"), &zip] {
        let error = setup.import(source, "新家").unwrap_err().to_string();
        assert!(error.contains("Paper"), "{error}");
    }
    setup.config.core = Core::Paper;
    // Paper 的版本從另外放的原版檔案讀。
    let game = setup.folder.game_jar(&setup.config);
    fs::create_dir_all(game.parent().unwrap()).unwrap();
    fs::write(game, common::jar("1.21.11", "{}")).unwrap();
    for (at, source) in [&from, &from.join("家"), &zip].into_iter().enumerate() {
        let name = format!("新家{at}");
        setup.import(source, &name).unwrap();
        for end in ["", "_nether", "_the_end"] {
            assert_eq!(fs::read_to_string(setup.files().join(format!("{name}{end}/id"))).unwrap(), format!("家{end}"));
        }
    }
    assert_eq!(peek(&zip).unwrap().level.data_version, Some(100));
    assert_eq!(setup.names(), ["world", "新家0", "新家1", "新家2"]);
    // 取消或失敗時不留下任何一個。
    let cancel = Cancel::default();
    cancel.now();
    assert!(import(&setup.folder, &setup.config, &from, "不要", &cancel, &|_, _| {}).is_err());
    assert!(fs::read_dir(setup.files()).unwrap().flatten().all(|entry| !entry.file_name().to_string_lossy().contains("不要")));
}

/// 加入 Paper 的世界時被結束，只放好地獄和終界：不能變成兩個假的世界，也要能再用同一個名稱加入。
#[test]
fn a_paper_import_that_was_cut_short_is_cleaned_up() {
    let mut setup = Setup::new();
    setup.config.core = Core::Paper;
    let marked = setup.folder.path().join("placing.json");
    for end in ["_nether", "_the_end"] {
        setup.world(&format!("新{end}"), 100);
    }
    setup.world("別的_nether", 100);
    fs::write(&marked, r#"{"name":"新"}"#).unwrap();
    tidy(&setup.folder, &setup.config).unwrap();
    assert_eq!(setup.names(), ["world", "別的_nether"], "別的世界不能動");
    assert!(!marked.exists());
    // 三個都放好了才被結束的，是完整的。
    for end in ["", "_nether", "_the_end"] {
        setup.world(&format!("新{end}"), 100);
    }
    fs::write(&marked, r#"{"name":"新"}"#).unwrap();
    tidy(&setup.folder, &setup.config).unwrap();
    assert!(!marked.exists() && setup.files().join("新_nether/level.dat").is_file());
    // 內容奇怪的不能刪到別的地方。
    for name in ["../a", "", "world/region"] {
        fs::write(&marked, serde_json::json!({ "name": name }).to_string()).unwrap();
        tidy(&setup.folder, &setup.config).unwrap();
    }
    assert_eq!(setup.names(), ["world", "別的_nether", "新"]);
}

/// 刪除 Paper 的世界到一半被結束，或回收失敗時防毒軟體正在看裡面的檔案：世界要回到原位，不能從清單消失。
#[test]
fn a_paper_world_is_put_back_when_deleting_fails() {
    let mut setup = Setup::new();
    setup.config.core = Core::Paper;
    for name in ["乙", "乙_nether", "乙_the_end"] {
        setup.world(name, 100);
    }
    let files = setup.files();
    let whole = || ["乙", "乙_nether", "乙_the_end"].iter().all(|name| files.join(name).join("level.dat").is_file());
    let looking = Cell::new(None);
    let bin = |bundle: &Path| {
        let file = fs::File::options().read(true).share_mode(3).open(bundle.join("乙/level.dat")).unwrap();
        looking.set(Some(std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(500));
            drop(file);
        })));
        Err(io::Error::other("回收失敗"))
    };
    assert!(delete(&setup.folder, &setup.config, "乙", &bin).is_err());
    looking.take().unwrap().join().unwrap();
    assert!(whole());
    // 一直放不回去的，說出在哪裡，下次再試。
    let stuck = Cell::new(None);
    let bin = |bundle: &Path| {
        stuck.set(Some(fs::File::options().read(true).share_mode(3).open(bundle.join("乙_nether/level.dat")).unwrap()));
        Err(io::Error::other("回收失敗"))
    };
    let error = delete(&setup.folder, &setup.config, "乙", &bin).unwrap_err().to_string();
    assert!(error.contains("乙-刪除-") && !whole(), "{error}");
    drop(stuck.take());
    tidy(&setup.folder, &setup.config).unwrap();
    assert!(whole());
    // 名稱只是有點像的，和原位已經有別的，都不動。
    for name in ["地圖-刪除-備註/地圖", "乙-刪除-123/乙"] {
        fs::create_dir_all(files.join(name)).unwrap();
    }
    tidy(&setup.folder, &setup.config).unwrap();
    assert!(files.join("地圖-刪除-備註/地圖").is_dir() && files.join("乙-刪除-123/乙").is_dir() && whole());
}

#[test]
fn sizes_can_be_cancelled() {
    let setup = Setup::new();
    fs::write(setup.files().join("world/region/a"), vec![0; 5_000]).unwrap();
    let cancel = Cancel::default();
    let level = common::level(4_671).len() as u64;
    assert_eq!(size(&setup.folder, &setup.config, "world", &cancel).unwrap(), 5_000 + level);
    cancel.now();
    assert!(size(&setup.folder, &setup.config, "world", &cancel).is_err());
}

/// 第 7.3 節：讀 30 個世界的清單（不含大小）不到 2 秒。
#[test]
fn thirty_worlds_are_listed_quickly() {
    let setup = Setup::new();
    for at in 0..30 {
        setup.world(&format!("世界 {at}"), 4_671);
        for file in 0..50 {
            fs::write(setup.files().join(format!("世界 {at}/region/r.{file}.0.mca")), [0; 4096]).unwrap();
        }
    }
    let begin = std::time::Instant::now();
    assert_eq!(setup.names().len(), 31);
    assert!(begin.elapsed().as_secs_f32() < 2.0, "{:?}", begin.elapsed());
}

/// `server.properties` 正被別的程式占著：不能猜使用中的是 `world`，否則正在用的世界會被刪掉，備份和換版本也會做錯。
#[test]
fn unreadable_settings_stop_everything() {
    use anvilkit_server::upgrade::switch_core;
    use std::os::windows::fs::OpenOptionsExt;
    let setup = Setup::new();
    setup.world("生存二", 4_671);
    setup.world("第三個", 4_671);
    setup.switch("生存二");
    let bin = |path: &Path| fs::remove_dir_all(path);
    let file = setup.files().join("server.properties");
    let held = fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap();
    let home = Home::at(setup.dir.path().join("home"));
    for error in [
        delete(&setup.folder, &setup.config, "生存二", &bin).unwrap_err().to_string(),
        delete(&setup.folder, &setup.config, "第三個", &bin).unwrap_err().to_string(),
        switch(&setup.folder, &setup.config, "第三個", GO).unwrap_err().to_string(),
        switch_core(&home, &setup.folder, Core::Fabric, None, &Cancel::default(), &|_| {}).unwrap_err().to_string(),
    ] {
        assert!(error.contains("server.properties"), "{error}");
    }
    drop(held);
    assert_eq!(setup.names(), ["生存二", "world", "第三個"]);
    delete(&setup.folder, &setup.config, "第三個", &bin).unwrap();
    // 還沒有設定檔時，遊戲用的是 `world`。
    fs::remove_file(file).unwrap();
    assert_eq!(in_use(&setup.folder, &setup.config).unwrap(), "world");
}

/// 正在使用的世界換了一個名稱出現時也不能刪：Paper 的「B_nether」算在「B」裡；用連結切換世界的人，
/// `level-name` 是連結的名稱。
#[test]
fn the_world_in_use_is_kept_under_any_name() {
    let mut setup = Setup::new();
    let bin = |path: &Path| if path.is_symlink() { fs::remove_dir(path) } else { fs::remove_dir_all(path) };
    for name in ["B", "B_nether"] {
        setup.world(name, 4_671);
    }
    // 只有 Paper 把它們當成同一個世界，別的種類要分開列，才切換得過去。
    assert_eq!(setup.names(), ["world", "B", "B_nether"]);
    setup.set("level-name", "B_nether");
    setup.config.core = Core::Paper;
    let error = delete(&setup.folder, &setup.config, "B", &bin).unwrap_err().to_string();
    assert!(error.contains("「B_nether」"), "{error}");
    assert!(setup.files().join("B_nether/level.dat").is_file() && setup.files().join("B/level.dat").is_file());

    let plain = |name: &str| setup.files().join(name).to_string_lossy().replace('/', "\\");
    let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J", &plain("current"), &plain("world")]).output().unwrap();
    assert!(made.status.success(), "{made:?}");
    setup.set("level-name", "current");
    assert!(delete(&setup.folder, &setup.config, "world", &bin).is_err());
    assert!(setup.files().join("current/level.dat").is_file());
    // 換走之後就可以刪。
    setup.set("level-name", "world");
    delete(&setup.folder, &setup.config, "B", &bin).unwrap();
    assert!(!setup.files().join("B_nether").exists());
}

/// 只差大小寫的是同一個世界：只列一次，使用中的不能刪除，也不必切換。
#[test]
fn the_world_in_use_is_found_in_any_case() {
    let setup = Setup::new();
    setup.world("B", 4_671);
    setup.set("level-name", "World");
    let gone = Cell::new(false);
    let result = delete(&setup.folder, &setup.config, "world", &|_| {
        gone.set(true);
        Ok(())
    });
    assert!(result.is_err() && !gone.get());
    let all = list(&setup.folder, &setup.config);
    assert_eq!((setup.names(), all[0].active, all[0].fresh), (vec!["world".to_owned(), "B".into()], true, false));
    setup.switch("world");
    assert_eq!(setup.get("level-name"), Some("World".into()));
    // 切換時改用磁碟上的寫法。
    setup.switch("b");
    assert_eq!(setup.get("level-name"), Some("B".into()));
    setup.switch("WORLD");
    assert_eq!((setup.get("level-name"), setup.names().len()), (Some("world".into()), 2));
}

/// 加入世界的途中，暫存的資料夾被清掉：不能說成功。zip 和資料夾都一樣。
#[test]
fn files_lost_during_an_import_are_noticed() {
    let mut setup = Setup::new();
    setup.config.backup.folder = Some(setup.dir.path().join("備份"));
    let zip = setup.dir.path().join("a.zip");
    let level = common::level(100);
    fs::write(&zip, common::zip(&[("a/region/r.0.0.mca", b"1"), ("a/region/r.0.1.mca", b"2"), ("a/level.dat", &level)])).unwrap();
    let from = setup.dir.path().join("地圖");
    fs::create_dir_all(from.join("a")).unwrap();
    fs::create_dir_all(from.join("b")).unwrap();
    for (name, bytes) in [("a/1", &b"1"[..]), ("b/2", b"2"), ("level.dat", &level)] {
        fs::write(from.join(name), bytes).unwrap();
    }
    for source in [&zip, &from] {
        let count = Cell::new(0);
        let result = import(&setup.folder, &setup.config, source, "新", &Cancel::default(), &|_, _| {
            count.set(count.get() + 1);
            if count.get() == 1 {
                sweep(&setup.folder, &setup.config).unwrap();
            }
        });
        assert!(result.is_err(), "{source:?}");
        assert_eq!(setup.names(), ["world"]);
    }
}

/// 切換才剛開始就失敗，圖示要是現在的，不是以前記下來的。
#[test]
fn a_failed_switch_keeps_the_current_icon() {
    let setup = Setup::new();
    setup.world("B", 4_671);
    setup.switch("B");
    setup.switch("world");
    fs::write(setup.files().join("server-icon.png"), "圖三").unwrap();
    for failing in [Stage::Saved, Stage::Marked] {
        let stop = |stage| if stage == failing { Err(io::Error::other("中斷")) } else { Ok(()) };
        assert!(switch(&setup.folder, &setup.config, "B", &stop).is_err());
        assert_eq!(setup.icon().as_deref(), Some("圖三"));
    }
}

/// 有改變、還沒備份就切換走：啟動前要補做的是那一個世界。切回來之後照樣記得。
#[test]
fn unsaved_changes_follow_their_world() {
    let setup = Setup::new();
    setup.world("B", 4_671);
    let left = || left_behind(&setup.folder, &setup.config);
    let dirty = || book(&setup.folder).dirty;
    setup.switch("B");
    assert!(left().is_empty() && !dirty());
    setup.switch("world");
    change(&setup.folder, |book| book.dirty = true).unwrap();
    // 沒有切過去，就還是現在這一個的。
    let stop = |stage| if stage == Stage::Icon { Err(io::Error::other("中斷")) } else { Ok(()) };
    assert!(switch(&setup.folder, &setup.config, "B", &stop).is_err());
    assert!(dirty() && left().is_empty());
    setup.switch("B");
    assert!(!dirty());
    assert_eq!(left(), ["world"]);
    setup.switch("world");
    assert!(dirty() && left().is_empty());
    setup.switch("B");
    let place = setup.dir.path().join("備份");
    save(&setup.folder, &setup.config, "world", false, false, &place, &Cancel::default(), &|_, _| {}).unwrap();
    assert!(left().is_empty());
    setup.switch("world");
    assert!(!dirty());
}

/// 使用者自己改 `level-name` 換世界，沒有從世界頁切換：以前那一個玩過的部分還是要補備份。
#[test]
fn a_world_changed_by_hand_is_not_forgotten() {
    let setup = Setup::new();
    setup.world("乙", 4_671);
    let start = || {
        sweep(&setup.folder, &setup.config).unwrap();
        (book(&setup.folder).dirty, left_behind(&setup.folder, &setup.config))
    };
    let back_up = |world: &str| {
        save(&setup.folder, &setup.config, world, false, false, &setup.dir.path().join("備份"), &Cancel::default(), &|_, _| {}).unwrap();
    };
    change(&setup.folder, |book| book.touch("world")).unwrap();
    assert_eq!(start(), (true, vec![]));
    setup.set("level-name", "乙");
    assert_eq!(start(), (false, vec!["world".into()]));
    // 新的這一個也玩過之後，兩個都記得。
    change(&setup.folder, |book| book.touch("乙")).unwrap();
    assert_eq!(start(), (true, vec!["world".into()]));
    setup.set("level-name", "world");
    assert_eq!(start(), (true, vec!["乙".into()]));
    // 執行中才改 `level-name` 時，備份的是正在跑的那一個，不能把別的當成備份過。
    back_up("乙");
    assert_eq!(start(), (true, vec![]));
    setup.set("level-name", "乙");
    back_up("world");
    assert_eq!(start(), (false, vec![]));
    // 以前的紀錄沒有寫是哪一個，當成使用中的。
    change(&setup.folder, |book| (book.dirty, book.changed) = (true, None)).unwrap();
    assert_eq!(start(), (true, vec![]));
    setup.switch("world");
    assert_eq!(start(), (false, vec!["乙".into()]));
}

/// 加入的世界玩過之後，原來的那一份就不同了：伺服器換了版本再用它，啟動之前要先備份。
#[test]
fn an_added_world_that_was_played_is_backed_up_before_an_upgrade() {
    let setup = Setup::new();
    let from = setup.dir.path().join("家");
    fs::create_dir_all(&from).unwrap();
    fs::write(from.join("level.dat"), common::level(4_671)).unwrap();
    setup.import(&from, "家").unwrap();
    let about = br#"{"id":"26.4.1","world_version":5141,"java_component":"x","java_version":25}"#;
    fs::write(setup.files().join("server.jar"), common::zip(&[("version.json", about)])).unwrap();
    assert!(!will_upgrade(&setup.folder, &setup.config, "家"), "剛加入的，原來的還在");
    std::thread::sleep(std::time::Duration::from_millis(50));
    setup.world("家", 4_671);
    assert!(will_upgrade(&setup.folder, &setup.config, "家"));
}

/// 備份過的世界不見了：啟動前要說，不然遊戲會產生全新的。還沒產生過的新世界不算。
#[test]
fn a_missing_world_is_told_before_the_start() {
    use anvilkit_server::check::{Problem, check};
    let setup = Setup::new();
    let place = setup.dir.path().join("備份");
    let back_up = |world: &str| {
        save(&setup.folder, &setup.config, world, false, false, &place, &Cancel::default(), &|_, _| {}).unwrap();
    };
    let lost = || missing(&setup.folder, &setup.config);
    let world = setup.files().join("world");
    fs::remove_dir_all(&world).unwrap();
    assert_eq!(lost(), None, "從來沒有備份過的，可能本來就還沒產生");
    setup.world("world", 4_671);
    back_up("world");
    assert_eq!(lost(), None);
    fs::rename(world.join("level.dat"), world.join("level.dat_old")).unwrap();
    assert_eq!(lost(), None, "遊戲照樣打得開");
    fs::remove_dir_all(&world).unwrap();
    assert_eq!(lost().as_deref(), Some("world"));
    let home = Home::at(setup.dir.path().join("home"));
    assert!(check(&home, &setup.folder, &setup.config).contains(&Problem::WorldMissing { world: "world".into() }));

    // 刪掉之後另外建立同名的：以前的備份不是它的。
    setup.world("乙", 4_671);
    back_up("乙");
    delete(&setup.folder, &setup.config, "乙", &|path| fs::remove_dir_all(path)).unwrap();
    change(&setup.folder, |book| book.saved.iter_mut().for_each(|saved| saved.time -= 60)).unwrap();
    setup.create("乙", &[]).unwrap();
    setup.set("level-name", "乙");
    assert_eq!(lost(), None, "下次啟動才會產生");
    setup.world("乙", 4_671);
    back_up("乙");
    fs::remove_dir_all(setup.files().join("乙")).unwrap();
    assert_eq!(lost().as_deref(), Some("乙"));
}

/// 「甲_nether」在 Paper 是「甲」的地獄，不能另外當成一個世界。現在是別的種類也一樣：之後可以換成 Paper。
#[test]
fn a_world_cannot_be_named_like_a_side() {
    let setup = Setup::new();
    for name in ["world_nether", "World_the_end", "還沒有_NETHER"] {
        assert!(setup.create(name, &[]).is_err(), "{name}");
    }
    setup.create("nether", &[]).unwrap();
}

/// 同上：刪掉「B」時，不能連使用者另外加入的「B_nether」一起刪，所以一開始就不收。
#[test]
fn deleting_a_world_keeps_the_others() {
    let mut setup = Setup::new();
    setup.world("B", 4_671);
    let from = setup.dir.path().join("另一個");
    fs::create_dir_all(&from).unwrap();
    fs::write(from.join("level.dat"), common::level(100)).unwrap();
    assert!(setup.import(&from, "B_nether").is_err());
    setup.import(&from, "C").unwrap();
    setup.config.core = Core::Paper;
    delete(&setup.folder, &setup.config, "B", &|path| fs::remove_dir_all(path)).unwrap();
    assert_eq!(setup.names(), ["world", "C"]);
}

/// 伺服器自己要用的名稱，現在還沒有那個資料夾或檔案時，也不能當成世界。
#[test]
fn names_the_server_uses_are_refused() {
    let setup = Setup::new();
    let names = ["logs", "Mods", "plugins", "config", "libraries", "versions", "ops.json", "eula.txt"];
    let taken: Vec<&str> = names.into_iter().filter(|name| setup.create(name, &[]).is_ok()).collect();
    assert!(taken.is_empty(), "{taken:?}");
}

/// 從唯讀的檔案（例如光碟）複製的世界，伺服器要寫得進去。
#[test]
fn an_imported_world_is_writable() {
    let setup = Setup::new();
    let from = setup.dir.path().join("唯讀");
    fs::create_dir_all(from.join("region")).unwrap();
    fs::write(from.join("level.dat"), common::level(100)).unwrap();
    let region = from.join("region/r.0.0.mca");
    fs::write(&region, "x").unwrap();
    let mut mode = fs::metadata(&region).unwrap().permissions();
    mode.set_readonly(true);
    fs::set_permissions(&region, mode).unwrap();
    setup.import(&from, "新").unwrap();
    let opened = fs::OpenOptions::new().write(true).open(setup.files().join("新/region/r.0.0.mca"));
    assert!(opened.is_ok(), "{opened:?}");
}

const DEEP: &str = "ANVILKIT_TEST_DEEP";

/// 下一個測試用的另一個程序：卡住時才停得掉。
#[test]
#[ignore = "由 a_very_deep_zip_is_refused 執行"]
fn deep_child() {
    let Some(zip) = std::env::var_os(DEEP) else { return };
    let setup = Setup::new();
    let _ = setup.import(Path::new(&zip), "新");
}

/// 幾千層資料夾的 zip（檔案只有幾 KB）只能是錯誤：不能當掉，也不能卡住。
#[test]
fn a_very_deep_zip_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let zip = dir.path().join("a.zip");
    let level = common::level(100);
    let deep = format!("w/{}x", "a/".repeat(3_000));
    fs::write(&zip, common::zip(&[("w/level.dat", &level), (&deep, b"x")])).unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "deep_child", "--ignored"])
        .env(DEEP, &zip)
        .env("TMP", dir.path())
        .env("TEMP", dir.path())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let begin = std::time::Instant::now();
    let status = loop {
        match child.try_wait().unwrap() {
            Some(status) => break Some(status),
            None if begin.elapsed().as_secs() >= 5 => break None,
            None => std::thread::sleep(std::time::Duration::from_millis(50)),
        }
    };
    if status.is_none() {
        child.kill().unwrap();
        child.wait().unwrap();
    }
    println!("{:?} {status:?}", begin.elapsed());
    assert!(status.is_some_and(|status| status.success()), "5 秒還沒有做完，或整個程式當掉了：{status:?}");
}

/// 匯入的伺服器可以把世界放在下一層。切換走之後要切得回來。
#[test]
fn a_nested_world_can_be_used_again() {
    let setup = Setup::new();
    setup.world("worlds/main", 4_671);
    // 遊戲也接受反斜線。
    for name in ["worlds/main", "worlds\\main"] {
        setup.set("level-name", name);
        assert_eq!(setup.names().len(), 2);
        setup.switch("world");
        assert_eq!(setup.names(), ["world", "worlds/main"]);
        setup.switch("worlds/main");
        assert_eq!(setup.get("level-name"), Some("worlds/main".into()));
        assert!(!list(&setup.folder, &setup.config)[0].fresh);
    }
    setup.switch("world");
    delete(&setup.folder, &setup.config, "worlds/main", &|path| fs::remove_dir_all(path)).unwrap();
    assert_eq!(setup.names(), ["world"]);
}

/// 世界的名稱不能指到伺服器外面。
#[test]
fn size_stays_inside_the_server() {
    let setup = Setup::new();
    let outside = setup.dir.path().join("別的");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("秘密.txt"), "12345").unwrap();
    for name in [outside.to_str().unwrap(), "..\\..", "world\\..\\.."] {
        let found = size(&setup.folder, &setup.config, name, &Cancel::default());
        assert!(found.is_err(), "{name}：{found:?}");
    }
}

/// 匯入的伺服器把世界放在外面：切換時不能把紀錄寫到 `worlds` 外面，尤其不能蓋掉 `server.json`。
#[test]
fn a_world_outside_the_server_is_not_recorded() {
    let setup = Setup::new();
    setup.world("other", 4_671);
    let outside = setup.dir.path().join("外面");
    fs::create_dir_all(&outside).unwrap();
    for name in ["../server".to_owned(), outside.join("world").to_string_lossy().replace('\\', "/")] {
        setup.set("level-name", &name);
        let before = fs::read(setup.folder.path().join("server.json")).unwrap();
        let error = switch(&setup.folder, &setup.config, "other", GO).unwrap_err().to_string();
        assert!(error.contains("外面"), "{error}");
        assert_eq!(fs::read(setup.folder.path().join("server.json")).unwrap(), before);
        assert_eq!(setup.get("level-name"), Some(name));
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    }
}
