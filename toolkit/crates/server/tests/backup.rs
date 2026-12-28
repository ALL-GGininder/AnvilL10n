//! 備份與還原的驗收（更新計畫 v6.1 的 P6-U3）。執行中的備份在 `keeper.rs`。

mod common;

use std::cell::Cell;
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use anvilkit_component::Home;
use anvilkit_server::backup::*;
use anvilkit_server::console::Core;
use anvilkit_server::fetch::Cancel;
use anvilkit_server::folder::{BackupPlan, Config, Folder, Place, Servers};

struct Setup {
    dir: tempfile::TempDir,
    folder: Folder,
    config: Config,
}

const NOTHING: &dyn Fn(u64, u64) = &|_, _| {};
const GO: &dyn Fn(Stage) -> io::Result<()> = &|_| Ok(());

impl Setup {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let folder = Servers::new(&Home::at(dir.path().join("home"))).folder("a").unwrap();
        let config = Config::new("甲", "1.21.11");
        folder.save(&config).unwrap();
        let setup = Self { dir, folder, config };
        setup.write("world", "第一版");
        setup
    }

    fn files(&self) -> PathBuf {
        self.folder.files(&self.config)
    }

    fn fallback(&self) -> PathBuf {
        self.dir.path().join("備份 資料夾")
    }

    fn write(&self, world: &str, text: &str) {
        let world = self.files().join(world);
        fs::create_dir_all(world.join("region/空的 資料夾")).unwrap();
        fs::write(world.join("level.dat"), common::level(4_671)).unwrap();
        fs::write(world.join("session.lock"), "☃").unwrap();
        fs::write(world.join("region/r.0.0.mca"), text.repeat(1_000)).unwrap();
        fs::write(world.join("中文 😀.json"), text).unwrap();
        fs::write(world.join("沒有內容"), "").unwrap();
    }

    fn save(&self, manual: bool) -> Saved {
        save(&self.folder, &self.config, "world", manual, false, &self.fallback(), &Cancel::default(), NOTHING).unwrap()
    }

    fn restore(&self, zip: &Path, step: &dyn Fn(Stage) -> io::Result<()>) -> io::Result<()> {
        restore(zip, &self.files(), "world", self.config.core, &Cancel::default(), NOTHING, step)
    }

    /// 選雲端硬碟，用同步資料夾。
    fn cloudy(&mut self) -> PathBuf {
        let cloud = self.dir.path().join("雲端");
        fs::create_dir_all(&cloud).unwrap();
        self.config.backup.to = Place::CloudFolder;
        self.config.backup.cloud_folder = Some(cloud.clone());
        cloud
    }

    fn settle(&self) -> (usize, Option<String>) {
        let sent = send(&self.folder, &self.config.backup, &Cancel::default());
        prune(&self.folder, &self.config.backup).unwrap();
        sent
    }

    /// 本機和雲端各有幾份 zip。
    fn count(&self) -> (usize, usize) {
        let zips = |place: PathBuf| {
            fs::read_dir(place).map_or(0, |all| all.flatten().filter(|e| e.path().extension().is_some_and(|kind| kind == "zip")).count())
        };
        let cloud = self.config.backup.cloud_folder.as_ref().map_or(0, |cloud| zips(cloud.join("a")));
        (zips(self.fallback().join("a")), cloud)
    }
}

/// 每個檔案的內容；資料夾是 `None`。
fn snapshot(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let (mut all, mut folders) = (BTreeMap::new(), vec![root.to_path_buf()]);
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            let name = path.strip_prefix(root).unwrap().to_path_buf();
            if path.is_dir() {
                all.insert(name, None);
                folders.push(path);
            } else if !name.ends_with("session.lock") {
                all.insert(name, Some(fs::read(&path).unwrap()));
            }
        }
    }
    all
}

/// 第 4 條：還原之後每個檔案都相同，含中文檔名和空資料夾；現在的世界改名留著。
#[test]
fn everything_comes_back() {
    let setup = Setup::new();
    let before = snapshot(&setup.files().join("world"));
    let saved = setup.save(true);
    assert!(saved.file.starts_with("world-20") && saved.file.ends_with(".zip"));
    setup.write("world", "第二版");
    fs::write(setup.files().join("world/多出來的"), "x").unwrap();
    let after = snapshot(&setup.files().join("world"));
    setup.restore(saved.local.as_ref().unwrap(), GO).unwrap();
    assert_eq!(snapshot(&setup.files().join("world")), before);
    let old: Vec<PathBuf> = fs::read_dir(setup.files()).unwrap().flatten().map(|e| e.path()).filter(|p| p.to_string_lossy().contains("還原前")).collect();
    assert_eq!(old.len(), 1);
    assert_eq!(snapshot(&old[0]), after);
    // 同一分鐘再做一份，不會蓋掉前一份。
    assert_ne!(setup.save(false).file, saved.file);
    assert_eq!(setup.count().0, 2);
}

/// 磁碟上做得出來的檔名都要能備份：`aux` 是資料包常用的函式名稱，很深的資料夾和結尾的點也一樣。
/// 加入這種世界也不能少檔案。
#[test]
fn any_real_file_name_comes_back() {
    use anvilkit_server::{paths::exact, worlds};
    let setup = Setup::new();
    let deep = "很深的/".repeat(70) + "a";
    let names = ["datapacks/工具/data/a/function/aux.mcfunction", "con.nbt", "NUL", "com1", "結尾是點.", "點./空白 /b", &deep];
    let read = |world: &str| -> Vec<Option<String>> {
        let world = exact(&setup.files().join(world));
        names.iter().map(|name| fs::read_to_string(world.join(name.replace('/', "\\"))).ok()).collect()
    };
    let all: Vec<Option<String>> = names.iter().map(|name| Some((*name).to_owned())).collect();
    for name in names {
        let path = exact(&setup.files().join("world")).join(name.replace('/', "\\"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, name).unwrap();
    }
    assert_eq!(read("world"), all);
    let zip = setup.save(true).local.unwrap();
    fs::remove_dir_all(setup.files().join("world")).unwrap();
    setup.restore(&zip, GO).unwrap();
    assert_eq!(read("world"), all);
    fs::write(setup.files().join("server.jar"), common::jar("1.21.11", "{}")).unwrap();
    worlds::import(&setup.folder, &setup.config, &setup.files().join("world"), "加入的", &Cancel::default(), NOTHING).unwrap();
    assert_eq!(read("加入的"), all);
}

/// 停電可能剛好停在遊戲換 `level.dat` 的時候：只剩 `level.dat_old`，或新的只寫了一半。遊戲打得開，所以也要能備份和還原。
#[test]
fn a_world_with_only_the_older_level_file_is_a_world() {
    use anvilkit_server::worlds;
    for broken in [false, true] {
        let setup = Setup::new();
        let world = setup.files().join("world");
        fs::rename(world.join("level.dat"), world.join("level.dat_old")).unwrap();
        if broken {
            fs::write(world.join("level.dat"), [0; 200]).unwrap();
        }
        let before = snapshot(&world);
        let zip = setup.save(true).local.unwrap();
        setup.write("world", "第二版");
        setup.restore(&zip, GO).unwrap();
        assert_eq!(snapshot(&world), before);
        let listed = &worlds::list(&setup.folder, &setup.config)[0];
        assert!(!listed.fresh && listed.level.as_ref().unwrap().data_version == Some(4_671));
        // 兩個都不行才算壞掉，說的是第一個的原因。
        fs::write(world.join("level.dat"), [0; 200]).unwrap();
        fs::write(world.join("level.dat_old"), "").unwrap();
        let error = save(&setup.folder, &setup.config, "world", true, false, &setup.fallback(), &Cancel::default(), NOTHING);
        assert_eq!(error.unwrap_err().to_string(), "開頭不是 NBT");
    }
}

/// 改地形的資料包會把幾萬筆生態域寫進 `level.dat`：正在用的世界不能因為大就不能啟動、不能備份。
#[test]
fn a_very_long_level_file_is_fine() {
    use anvilkit_server::check::{Problem, check};
    let setup = Setup::new();
    let name = |text: &str| [&(text.len() as u16).to_be_bytes()[..], text.as_bytes()].concat();
    let one = [&[8][..], &name("biome"), &name("minecraft:plains"), &[6], &name("offset"), &[0; 8], &[0]].concat();
    let list = [&[9][..], &name("biomes"), &[10], &400_000i32.to_be_bytes(), &one.repeat(400_000)].concat();
    let level = common::level(4_671);
    // 放在世界版本的前面。
    fs::write(setup.files().join("world/level.dat"), [&level[..10], &list, &level[10..]].concat()).unwrap();
    let home = Home::at(setup.dir.path().join("home"));
    assert!(!check(&home, &setup.folder, &setup.config).iter().any(|problem| matches!(problem, Problem::WorldBroken { .. })));
    let zip = setup.save(true).local.unwrap();
    setup.restore(&zip, GO).unwrap();
    assert_eq!(anvilkit_server::level::read(&setup.files().join("world")).unwrap().data_version, Some(4_671));
}

/// 有檔案讀不到：說出是哪一個，不能少了檔案還說備份好了。只是暫時占著的就等一下。
#[test]
fn an_unreadable_file_is_named_and_never_left_out() {
    let setup = Setup::new();
    let world = setup.files().join("world");
    let hold = |name: &str| fs::OpenOptions::new().read(true).share_mode(0).open(world.join(name)).unwrap();
    let try_save = || save(&setup.folder, &setup.config, "world", true, false, &setup.fallback(), &Cancel::default(), NOTHING);
    fs::write(world.join("region/lod.sqlite"), "資料庫").unwrap();
    fs::write(world.join("region/lod.sqlite-shm"), "索引").unwrap();
    fs::write(world.join("region/x-shm"), "旁邊沒有資料庫").unwrap();
    fs::write(world.join("lock"), "").unwrap();
    // 整個檔案被占著，或只鎖住一段。
    let locked = fs::OpenOptions::new().read(true).write(true).open(world.join("region/lod.sqlite")).unwrap();
    for (name, held) in [("region/r.0.0.mca", Some(hold("region/r.0.0.mca"))), ("region/x-shm", Some(hold("region/x-shm"))), ("region/lod.sqlite", None)] {
        if held.is_none() {
            locked.lock().unwrap();
        }
        let error = try_save().unwrap_err();
        assert!(error.to_string().contains(&format!("「world/{name}」")), "{error}");
        assert_eq!(error.kind(), io::ErrorKind::ResourceBusy);
        assert!(book(&setup.folder).saved.is_empty() && setup.count().0 == 0);
    }
    drop(locked);

    let brief = hold("region/r.0.0.mca");
    let saved = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(300));
            drop(brief);
        });
        try_save().unwrap()
    });
    assert_eq!((saved.told(), saved.skipped.len()), (saved.file.clone(), 0));

    // 資料庫的索引會自己重建，可以少；空的檔案讀不讀得到都一樣。
    let held = [hold("region/lod.sqlite-shm"), hold("lock")];
    let saved = try_save().unwrap();
    assert!(saved.told().contains("world/region/lod.sqlite-shm") && saved.skipped.len() == 1, "{}", saved.told());
    drop(held);
    fs::remove_file(world.join("region/lod.sqlite-shm")).unwrap();
    let before = snapshot(&world);
    setup.restore(saved.local.as_ref().unwrap(), GO).unwrap();
    assert_eq!(snapshot(&world), before);
}

/// 備份的途中刪掉的檔案（例如模組的暫存檔）要說出來。一次少很多或整個資料夾不見，是有人在搬動世界，不能算備份好了。
#[test]
fn files_removed_during_a_backup_are_told() {
    for (count, folder) in [(3, false), (30, false), (3, true)] {
        let setup = Setup::new();
        let place = setup.files().join("world/暫存");
        fs::create_dir_all(&place).unwrap();
        for at in 0..count {
            fs::write(place.join(format!("{at}.tmp")), "x").unwrap();
        }
        let removed = Cell::new(false);
        let remove = |_: u64, _: u64| {
            if removed.replace(true) {
                return;
            }
            fs::remove_dir_all(&place).unwrap();
            if !folder {
                fs::create_dir(&place).unwrap();
            }
        };
        let result = save(&setup.folder, &setup.config, "world", true, false, &setup.fallback(), &Cancel::default(), &remove);
        if count == 3 && !folder {
            let saved = result.unwrap();
            assert_eq!(saved.skipped.len(), 3);
            assert!(saved.told().contains("world/暫存/0.tmp"), "{}", saved.told());
        } else {
            assert!(result.unwrap_err().to_string().contains("world/暫存/"), "{count} {folder}");
            assert_eq!(setup.count().0, 0);
        }
    }
}

/// 第 5 條：每一步失敗，原來的世界都在，也沒有留下半成品。原版和三個資料夾的 Paper 各一次。
#[test]
fn a_failed_restore_changes_nothing() {
    for core in [Core::Vanilla, Core::Paper] {
        let mut setup = Setup::new();
        setup.config.core = core;
        if core == Core::Paper {
            setup.write("world_nether", "地獄一");
            setup.write("world_the_end", "終界一");
        }
        let saved = setup.save(true);
        let zip = saved.local.unwrap();
        for world in ["world", "world_nether", "world_the_end"] {
            if setup.files().join(world).exists() {
                setup.write(world, "第二版");
            }
        }
        let before = snapshot(&setup.files());
        let mut failures = 0;
        for at in 0.. {
            let count = Cell::new(0);
            let step = |_: Stage| {
                count.set(count.get() + 1);
                if count.get() == at + 1 { Err(io::Error::other("故意的")) } else { Ok(()) }
            };
            if setup.restore(&zip, &step).is_ok() {
                break;
            }
            failures += 1;
            assert_eq!(snapshot(&setup.files()), before, "{core:?} 第 {at} 步");
        }
        assert_eq!(failures, if core == Core::Paper { 9 } else { 5 });
        let read = |world: &str| fs::read_to_string(setup.files().join(world).join("中文 😀.json")).unwrap();
        assert_eq!(read("world"), "第一版");
        if core == Core::Paper {
            assert_eq!((read("world_nether"), read("world_the_end")), ("地獄一".into(), "終界一".into()));
        }
    }
}

/// 第 6 條。
#[test]
fn strange_zips_are_refused() {
    let setup = Setup::new();
    let zip = setup.dir.path().join("a.zip");
    let level = common::level(1);
    let before = snapshot(setup.dir.path());
    for files in [
        vec![("world/level.dat", &level[..]), ("../外面", b"x")],
        vec![("world/level.dat", &level[..]), ("C:/外面", b"x")],
        vec![("world/a", b"x")],
        vec![("level.dat", &level[..])],
        vec![("甲/level.dat", &level[..]), ("乙/level.dat", &level[..])],
        vec![("world/level.dat", b"broken")],
        vec![],
    ] {
        fs::write(&zip, common::zip(&files)).unwrap();
        assert!(setup.restore(&zip, GO).is_err());
        fs::remove_file(&zip).unwrap();
        assert_eq!(snapshot(setup.dir.path()), before);
    }
    // 內容壞掉的備份：檢查碼不對。
    let saved = setup.save(true);
    let path = saved.local.unwrap();
    let mut bytes = fs::read(&path).unwrap();
    let middle = bytes.len() / 3;
    bytes[middle] ^= 0xff;
    fs::write(&path, bytes).unwrap();
    let before = snapshot(&setup.files());
    assert!(setup.restore(&path, GO).is_err());
    assert_eq!(snapshot(&setup.files()), before);
}

/// 第 3 條：做到一半停下來，看不到壞掉的 zip；下次會清掉 `.part`。
#[test]
fn unfinished_backups_are_never_visible() {
    let setup = Setup::new();
    let cancel = Cancel::default();
    let stop = |_: u64, _: u64| cancel.now();
    let error = save(&setup.folder, &setup.config, "world", false, false, &setup.fallback(), &cancel, &stop).unwrap_err();
    assert!(is_cancelled(&error));
    let place = setup.fallback().join("a");
    assert_eq!(fs::read_dir(&place).unwrap().count(), 0);
    assert!(book(&setup.folder).saved.is_empty());
    // 強制結束時來不及清掉的。
    fs::write(place.join("world-1.zip.part"), "x").unwrap();
    fs::write(place.join("使用者的.part"), "x").unwrap();
    let half = setup.files().join(".anvilkit-restore-5/world");
    fs::create_dir_all(&half).unwrap();
    sweep(&setup.folder, &setup.config, &setup.fallback()).unwrap();
    assert!(!place.join("world-1.zip.part").exists() && !half.exists());
    assert!(place.join("使用者的.part").exists(), "不是我們的不能刪");
    // 沒有世界、沒有 level.dat 時不會產生備份。
    let missing = |world: &str| save(&setup.folder, &setup.config, world, false, false, &setup.fallback(), &Cancel::default(), NOTHING);
    assert!(missing("none").is_err());
    fs::create_dir_all(setup.files().join("empty")).unwrap();
    assert!(missing("empty").is_err());
    assert!(book(&setup.folder).saved.is_empty());
}

/// 第 8 條。
#[test]
fn only_recorded_automatic_backups_are_removed() {
    let mut setup = Setup::new();
    setup.config.backup.keep = 3;
    let manual = setup.save(true);
    let place = setup.fallback().join("a");
    let own = place.join("world-20200101-0000.zip");
    fs::write(&own, "使用者自己放的").unwrap();
    let autos: Vec<Saved> = (0..6).map(|_| setup.save(false)).collect();
    setup.write("other", "別的世界");
    save(&setup.folder, &setup.config, "other", false, false, &setup.fallback(), &Cancel::default(), NOTHING).unwrap();
    prune(&setup.folder, &setup.config.backup).unwrap();
    assert!(own.exists() && manual.local.unwrap().exists());
    let left: Vec<bool> = autos.iter().map(|saved| saved.local.as_ref().unwrap().exists()).collect();
    assert_eq!(left, [false, false, false, true, true, true]);
    assert_eq!(book(&setup.folder).saved.len(), 5, "每個世界分開算");
}

/// 第 15、16 條：確認放上雲端之後，本機才只留最新的一份；有任何問題時一份都不刪。
#[test]
fn local_copies_go_only_after_the_cloud_has_them() {
    let mut setup = Setup::new();
    // 選本機時完全不碰雲端。
    let cloud = setup.cloudy();
    setup.config.backup.to = Place::Local;
    setup.save(false);
    setup.save(true);
    assert_eq!(setup.settle(), (0, None));
    assert_eq!((setup.count(), fs::read_dir(&cloud).unwrap().count()), ((2, 0), 0));

    setup.config.backup.to = Place::CloudFolder;
    // 同步資料夾不見了。
    fs::remove_dir(&cloud).unwrap();
    let (left, reason) = setup.settle();
    assert_eq!((left, setup.count()), (2, (2, 0)));
    assert!(reason.unwrap().contains("找不到同步資料夾") && !cloud.exists());
    fs::create_dir(&cloud).unwrap();
    // 放不進去：同名的位置被一個資料夾占著。
    let first = book(&setup.folder).saved[0].clone();
    fs::create_dir_all(cloud.join("a").join(&first.file).join("x")).unwrap();
    assert_eq!((setup.settle().0, setup.count().0), (1, 2));
    fs::remove_dir_all(cloud.join("a").join(&first.file)).unwrap();
    assert_eq!(setup.settle(), (0, None));
    assert_eq!(setup.count(), (1, 2));
    let book_now = book(&setup.folder);
    assert!(book_now.saved.iter().all(|saved| saved.cloud.is_some()));
    assert_eq!(fs::read_dir(cloud.join("a")).unwrap().count(), 2, "沒有留下 .part");

    // 雲端那一份後來不見了：本機最新的還在，舊的在本機已經沒有，不會再刪別的。
    let latest = setup.save(false);
    setup.settle();
    assert_eq!(setup.count(), (1, 3));
    assert!(latest.local.unwrap().exists());
    // 內容不符時不算放好。
    let next = setup.save(false);
    fs::write(next.local.as_ref().unwrap(), "壞掉").unwrap();
    assert_eq!(setup.settle().0, 1);
    assert_eq!(setup.count(), (2, 3));
}

/// 第 9 條：檔案被占用時再試，已經做好的備份不會不見。
#[test]
fn a_busy_file_is_tried_again() {
    let mut setup = Setup::new();
    let cloud = setup.cloudy();
    setup.config.backup.keep = 1;
    let old = setup.save(false);
    setup.settle();
    let held = fs::OpenOptions::new().read(true).share_mode(1).open(cloud.join("a").join(&old.file)).unwrap();
    let new = setup.save(false);
    setup.settle();
    // 舊的刪不掉就先留著紀錄，新的已經放好。
    let now = book(&setup.folder);
    assert!(now.saved.iter().any(|saved| saved.file == old.file && saved.cloud.is_some()));
    assert!(now.saved.iter().any(|saved| saved.file == new.file && saved.cloud.is_some() && saved.local.is_some()));
    drop(held);
    prune(&setup.folder, &setup.config.backup).unwrap();
    assert_eq!(setup.count(), (1, 1));
}

/// 第 17、18 條：手動的、換版本之前的、選擇不放上去的，任何時候都至少有一份。
#[test]
fn protected_backups_always_exist_somewhere() {
    let mut setup = Setup::new();
    setup.config.backup.keep = 1;
    let old = setup.save(false);
    let hold = save(&setup.folder, &setup.config, "world", true, true, &setup.fallback(), &Cancel::default(), NOTHING).unwrap();
    let manual = setup.save(true);
    // 改成雲端，舊的自動備份選擇不放上去。
    setup.cloudy();
    change(&setup.folder, |book| book.saved.iter_mut().find(|saved| saved.file == old.file).unwrap().stay = true).unwrap();
    for _ in 0..3 {
        setup.save(false);
        setup.settle();
    }
    let find = |file: &str| book(&setup.folder).saved.into_iter().find(|saved| saved.file == file).unwrap();
    assert!(old.local.as_ref().unwrap().exists() && find(&old.file).cloud.is_none());
    assert!(hold.local.as_ref().unwrap().exists() && find(&hold.file).cloud.unwrap().exists());
    assert!(!manual.local.as_ref().unwrap().exists() && find(&manual.file).cloud.unwrap().exists());
    // 改回本機：雲端的還在清單裡，也能還原。
    setup.config.backup.to = Place::Local;
    setup.settle();
    let cloud = find(&manual.file).cloud.unwrap();
    setup.write("world", "改過");
    setup.restore(&cloud, GO).unwrap();
    assert_eq!(fs::read_to_string(setup.files().join("world/中文 😀.json")).unwrap(), "第一版");
}

/// 第 15 條：預設的位置不在同步資料夾裡。
#[test]
fn the_default_place_is_really_local() {
    let profile = Path::new(r"C:\Users\someone");
    let place = |documents: Option<&str>| default_folder(documents.map(PathBuf::from), profile);
    assert_eq!(place(Some(r"C:\Users\someone\Documents")), Path::new(r"C:\Users\someone\Documents\AnvilKit 備份"));
    let base = r"C:\Users\someone";
    for synced in ["OneDrive", "OneDrive - 學校", "Dropbox", "Dropbox (Personal)", "Dropbox (某公司)", "iCloudDrive", "iCloud Drive"].map(|name| format!(r"{base}\{name}\Documents")) {
        let synced = synced.as_str();
        assert!(is_synced(Path::new(synced)), "{synced}");
        assert_eq!(place(Some(synced)), profile.join("AnvilKit 備份"));
    }
    assert_eq!(place(None), profile.join("AnvilKit 備份"));
    assert!(is_synced(Path::new(r"G:\我的雲端硬碟\備份")) && !is_synced(Path::new(r"D:\OneDriveBackup\x")));
}

/// 換了同步資料夾：新的裡面也要有最新的一份，舊的留在原來的地方，都還能還原。
#[test]
fn a_new_cloud_folder_gets_the_newest_copy() {
    let mut setup = Setup::new();
    let old = setup.cloudy();
    let all: Vec<Saved> = (0..3).map(|_| {
        let saved = setup.save(true);
        assert_eq!(setup.settle(), (0, None));
        saved
    }).collect();
    let new = setup.dir.path().join("新的雲端");
    fs::create_dir_all(&new).unwrap();
    let before = setup.config.backup.clone();
    setup.config.backup.cloud_folder = Some(new.clone());
    plan_changed(&setup.folder, &before, &setup.config.backup, true).unwrap();
    assert_eq!(setup.settle(), (0, None));
    let places: Vec<PathBuf> = book(&setup.folder).saved.into_iter().map(|saved| saved.cloud.unwrap()).collect();
    assert_eq!(places, [old.join("a").join(&all[0].file), old.join("a").join(&all[1].file), new.join("a").join(&all[2].file)]);
    assert!(places.iter().all(|path| path.is_file()) && old.join("a").join(&all[2].file).is_file());
    // 不會每次都再放一次。
    let time = |path: &Path| fs::metadata(path).unwrap().modified().unwrap();
    let first = time(&places[2]);
    assert_eq!(setup.settle(), (0, None));
    assert_eq!((time(&places[2]), setup.count()), (first, (1, 1)));
}

/// 用 WSL 等打開過「區分大小寫」的資料夾：兩個檔案還原時會變成同一個，要在備份時就說是哪兩個。
#[test]
fn files_that_differ_only_in_case_are_told() {
    let setup = Setup::new();
    let place = setup.files().join("world/data");
    fs::create_dir_all(&place).unwrap();
    let plain = place.to_string_lossy().replace('/', "\\");
    let done = std::process::Command::new("fsutil").args(["file", "setCaseSensitiveInfo", &plain, "enable"]).output().unwrap();
    if !done.status.success() {
        eprintln!("這台電腦不能打開區分大小寫，沒有測到");
        return;
    }
    fs::write(place.join("Map.dat"), "大").unwrap();
    fs::write(place.join("map.dat"), "小").unwrap();
    let error = save(&setup.folder, &setup.config, "world", true, false, &setup.fallback(), &Cancel::default(), NOTHING).unwrap_err().to_string();
    assert!(error.contains("Map.dat") && error.contains("map.dat"), "{error}");
    assert!(book(&setup.folder).saved.is_empty() && setup.count().0 == 0);
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() { copy_tree(&entry.path(), &target) } else { _ = fs::copy(entry.path(), target).unwrap() }
    }
}

/// 從雲端硬碟改成本機：只算本機的份數，以前放上雲端的不刪。
#[test]
fn cloud_copies_stay_after_going_local() {
    let mut setup = Setup::new();
    setup.cloudy();
    setup.config.backup.keep = 2;
    for _ in 0..2 {
        setup.save(false);
        setup.settle();
    }
    assert_eq!(setup.count().1, 2);
    setup.config.backup.to = Place::Local;
    for _ in 0..3 {
        setup.save(false);
        setup.settle();
    }
    assert_eq!(setup.count(), (2, 2), "雲端的不刪，本機的照份數留");
    assert_eq!(book(&setup.folder).saved.len(), 4, "雲端的還在清單裡");
}

/// 世界不見之後，遊戲產生的新世界也叫 `world`：它的自動備份不能把原來的全部擠掉。
/// 使用者指定了種子時，新的世界種子也相同，要看玩了多久。以前的一樣有上限，每天重置的世界才不會塞滿磁碟。
#[test]
fn a_new_world_keeps_the_last_backup_of_the_old_one() {
    for cloudy in [false, true] {
        let mut setup = Setup::new();
        setup.config.backup.keep = 2;
        if cloudy {
            setup.cloudy();
        }
        let save = |seed, ticks| {
            fs::write(setup.files().join("world/level.dat"), common::played_level(seed, ticks)).unwrap();
            let saved = setup.save(false);
            setup.settle();
            saved.sha256
        };
        let there = |sum: &String| {
            let saved = book(&setup.folder).saved.into_iter().find(|saved| saved.sha256 == *sum);
            saved.is_some_and(|saved| (if cloudy { saved.cloud } else { saved.local }).is_some_and(|path| path.is_file()))
        };
        let worlds: Vec<Vec<String>> =
            [(1, 100), (2, 100), (2, 1)].map(|(seed, ticks)| (1..=3).map(|turn| save(seed, ticks * turn)).collect()).into();
        let left: Vec<Vec<bool>> = worlds.iter().map(|sums| sums.iter().map(there).collect()).collect();
        assert_eq!(left, [[false, false, true], [false, false, true], [false, true, true]], "雲端 {cloudy}");
        save(3, 1);
        assert_eq!([&worlds[0][2], &worlds[1][2], &worlds[2][2]].map(there), [false, true, true], "雲端 {cloudy}");
    }
}

/// 讀不懂的紀錄改名留著，不能被空的蓋掉。暫時讀不到時不改。
#[test]
fn unreadable_records_are_not_replaced() {
    let setup = Setup::new();
    setup.save(true);
    let file = setup.folder.path().join("backups.json");
    let good = fs::read_to_string(&file).unwrap();
    // 別的程式占著：不能當成空的。
    let held = fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap();
    assert!(change(&setup.folder, |book| book.dirty = true).is_err());
    drop(held);
    assert_eq!(fs::read_to_string(&file).unwrap(), good);

    for text in [good.replace("vanilla", "forge"), good[..good.len() / 2].to_owned(), String::new()] {
        fs::write(&file, &text).unwrap();
        change(&setup.folder, |book| book.dirty = true).unwrap();
        assert!(book(&setup.folder).dirty);
        let kept: Vec<PathBuf> = fs::read_dir(setup.folder.path())
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.to_string_lossy().contains("backups.json.broken-"))
            .collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(fs::read_to_string(&kept[0]).unwrap(), text);
        fs::remove_file(&kept[0]).unwrap();
    }
    assert_eq!(fs::read_to_string(setup.folder.events()).unwrap().lines().count(), 3, "每一次都有說明");
}

/// 哪一份比較新看紀錄的先後。電腦的時鐘調過之後，剛做好的不能馬上刪掉。
#[test]
fn the_new_one_survives_a_clock_change() {
    let mut setup = Setup::new();
    setup.config.backup.keep = 2;
    for _ in 0..2 {
        setup.save(false);
    }
    change(&setup.folder, |book| book.saved.iter_mut().for_each(|saved| saved.time += 86_400)).unwrap();
    let new = setup.save(false);
    prune(&setup.folder, &setup.config.backup).unwrap();
    assert!(new.local.unwrap().is_file(), "最新的一份被刪了");
    assert_eq!(setup.count().0, 2);
}

/// 兩個伺服器用同一個自選的資料夾，同一分鐘備份：各自放在自己的資料夾。就算編號也相同
/// （兩台電腦共用一個網路資料夾），也不會寫進同一個檔案。
#[test]
fn two_servers_can_share_a_folder() {
    let (mut one, mut two) = (Setup::new(), Setup::new());
    let place = one.dir.path().join("一起用");
    let other = Servers::new(&Home::at(one.dir.path())).folder("b").unwrap();
    let plan = BackupPlan { folder: Some(place.clone()), ..BackupPlan::default() };
    assert_ne!(local_folder(&one.folder, &plan, &one.fallback()), local_folder(&other, &plan, &one.fallback()));

    for (first, setup) in [(7u64, &mut one), (9, &mut two)] {
        setup.config.backup.folder = Some(place.clone());
        let mut seed = first;
        let mut next = || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            seed.to_le_bytes()
        };
        let bytes: Vec<u8> = (0..4 << 20).flat_map(|_| next()).collect();
        fs::write(setup.files().join("world/region/r.1.0.mca"), bytes).unwrap();
    }
    let (a, b) = std::thread::scope(|scope| {
        let (a, b) = (scope.spawn(|| one.save(false)), scope.spawn(|| two.save(false)));
        (a.join().unwrap(), b.join().unwrap())
    });
    assert_ne!(a.file, b.file);
    for saved in [&a, &b] {
        assert_eq!(sha256(saved.local.as_ref().unwrap(), &Cancel::default()).unwrap(), saved.sha256);
    }
    assert_eq!(fs::read_dir(place.join("a")).unwrap().count(), 2, "沒有留下 .part");
}

/// 使用者複製伺服器的資料夾來試模組，備份的紀錄也跟著複製。複製出來的只能刪自己做的，本機和雲端都一樣。
#[test]
fn a_copied_server_keeps_the_backups_of_the_original() {
    for cloudy in [false, true] {
        let mut setup = Setup::new();
        setup.config.backup.keep = 2;
        if cloudy {
            setup.cloudy();
        }
        for _ in 0..2 {
            setup.save(false);
            setup.settle();
        }
        let originals: Vec<PathBuf> =
            book(&setup.folder).saved.into_iter().flat_map(|saved| [saved.local, saved.cloud]).flatten().collect();
        let copy = Servers::new(&Home::at(setup.dir.path().join("home"))).folder("b").unwrap();
        copy_tree(setup.folder.path(), copy.path());
        for _ in 0..3 {
            save(&copy, &setup.config, "world", false, false, &setup.fallback(), &Cancel::default(), NOTHING).unwrap();
            send(&copy, &setup.config.backup, &Cancel::default());
            prune(&copy, &setup.config.backup).unwrap();
        }
        assert!(originals.iter().all(|path| path.is_file()), "雲端 {cloudy}：原本那個的備份被刪了");
        assert_eq!(book(&copy).saved.len(), 2, "複製出來的照樣算自己的份數");
        assert_eq!(fs::read_dir(setup.fallback().join("b")).unwrap().count(), if cloudy { 1 } else { 2 });
    }
}

/// 還原到一半斷電，或程式被結束：下次啟動前先整理好。不管停在哪一步，都是完整的一邊，不會少了世界。
#[test]
fn a_restore_that_was_cut_off_is_settled_later() {
    // 本來就有世界、還沒有世界，以及 Paper 的三個資料夾（備份裡沒有終界）。
    for (core, exists) in [(Core::Vanilla, true), (Core::Vanilla, false), (Core::Paper, true)] {
        let mut setup = Setup::new();
        setup.config.core = core;
        let zip = setup.dir.path().join("a.zip");
        if core == Core::Paper {
            setup.write("world_nether", "地獄一");
        }
        fs::rename(setup.save(true).local.unwrap(), &zip).unwrap();
        for world in if core == Core::Paper { &["world", "world_nether", "world_the_end"][..] } else { &["world"] } {
            setup.write(world, "第二版");
        }
        if !exists {
            fs::remove_dir_all(setup.files().join("world")).unwrap();
        }
        let before = snapshot(&setup.files());
        // 每一步都留下當時的樣子。
        let images = std::cell::RefCell::new(vec![]);
        let step = |stage: Stage| {
            let image = setup.dir.path().join(format!("斷電 {}", images.borrow().len()));
            copy_tree(&setup.files(), &image);
            images.borrow_mut().push((stage, image));
            Ok(())
        };
        setup.restore(&zip, &step).unwrap();
        let after = snapshot(&setup.files());
        let images = images.into_inner();
        for (stage, image) in images {
            fs::remove_dir_all(setup.files()).unwrap();
            fs::rename(&image, setup.files()).unwrap();
            sweep(&setup.folder, &setup.config, &setup.fallback()).unwrap();
            // 終界只要收起來，所以收好就全部完成了。
            let finished = if core == Core::Paper {
                [Stage::MovedAway(2), Stage::MovedIn(2)].contains(&stage)
            } else {
                stage == Stage::MovedIn(0)
            };
            assert!(snapshot(&setup.files()) == *if finished { &after } else { &before }, "{core:?} {stage:?}");
            // 之後還原照樣能用。
            setup.restore(&zip, GO).unwrap();
            assert_eq!(fs::read_to_string(setup.files().join("world/中文 😀.json")).unwrap(), "第一版");
        }
    }
}

/// 停在還原的一半的樣子，還沒有整理。
fn cut_off(setup: &Setup) {
    cut_off_at(setup, &setup.save(true).local.unwrap(), Stage::MovedAway(0));
}

fn cut_off_at(setup: &Setup, zip: &Path, at: Stage) {
    let image = setup.dir.path().join("斷電");
    let step = |stage| {
        if stage == at {
            copy_tree(&setup.files(), &image);
        }
        Ok(())
    };
    setup.restore(zip, &step).unwrap();
    fs::remove_dir_all(setup.files()).unwrap();
    fs::rename(&image, setup.files()).unwrap();
}

/// Paper 只換好主世界就當掉，之後使用者用自己的 start.bat 玩了一陣子。放回原來的世界時，玩過的那一份
/// 不能跟著解到一半的資料夾刪掉；沒有人玩過的和備份相同，不必留。
#[test]
fn a_world_played_after_a_cut_off_restore_is_kept() {
    for played in [false, true] {
        let mut setup = Setup::new();
        setup.config.core = Core::Paper;
        setup.write("world_nether", "第一版");
        let zip = setup.save(true).local.unwrap();
        setup.write("world", "第二版");
        setup.write("world_nether", "第二版");
        let before = snapshot(&setup.files());
        cut_off_at(&setup, &zip, Stage::MovedIn(0));
        if played {
            fs::write(setup.files().join("world/region/r.0.0.mca"), "玩了一個星期").unwrap();
        }
        sweep(&setup.folder, &setup.config, &setup.fallback()).unwrap();
        let mut after = snapshot(&setup.files());
        let kept = after.keys().find(|name| name.to_string_lossy().starts_with("world-還原到一半-")).cloned();
        assert_eq!(kept.is_some(), played);
        if let Some(kept) = kept {
            assert_eq!(after[&kept.join("region/r.0.0.mca")].as_deref(), Some("玩了一個星期".as_bytes()));
            after.retain(|name, _| !name.starts_with(&kept));
            let told = fs::read_to_string(setup.folder.events()).unwrap();
            assert!(told.contains(kept.to_str().unwrap()), "{told}");
        }
        assert!(after == before, "其他的都放回原來的樣子");
    }
}

/// 放不回去時是錯誤，而且什麼都不刪；原因排除之後就能繼續。
#[test]
fn a_restore_that_cannot_be_settled_stops_everything() {
    let setup = Setup::new();
    let before = snapshot(&setup.files());
    cut_off(&setup);
    // 有人另外放了一個同名的世界。
    setup.write("world", "別人的");
    let stuck = snapshot(&setup.files());
    let clean = || sweep(&setup.folder, &setup.config, &setup.fallback());
    assert!(clean().unwrap_err().to_string().contains("還原前"));
    assert_eq!(snapshot(&setup.files()), stuck);
    let saving =
        save(&setup.folder, &setup.config, "world", true, false, &setup.fallback(), &Cancel::default(), NOTHING);
    assert!(saving.is_err(), "不能把別的世界當成原來的備份");
    fs::remove_dir_all(setup.files().join("world")).unwrap();
    // 原來的世界正被別的程式使用。
    let old = fs::read_dir(setup.files())
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.to_string_lossy().contains("還原前"))
        .unwrap();
    let busy = fs::File::open(old.join("level.dat")).unwrap();
    assert!(clean().is_err());
    drop(busy);
    clean().unwrap();
    assert_eq!(snapshot(&setup.files()), before);
}

/// 記號放在伺服器的檔案旁邊，匯入的伺服器可能帶著別人寫的：不能動到外面。
#[test]
fn a_strange_restore_mark_touches_nothing_outside() {
    let setup = Setup::new();
    let outside = setup.dir.path().join("外面");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("重要"), "x").unwrap();
    let mark = setup.files().join(".anvilkit-restoring.json");
    let text = |half: &str, new: &str, to: &str, old: &str| {
        serde_json::json!({ "half": half, "moves": [{ "new": new, "to": to, "old": old }] }).to_string()
    };
    let half = ".anvilkit-restore-1";
    let up = "../../../../外面";
    for text in [
        text(up, "world", "world", "舊的"),
        text(half, up, "world", "舊的"),
        text(half, "world", up, "world"),
        text(half, "world", "新的", up),
        text("world", "x", "y", "z"),
        "{".into(),
    ] {
        fs::write(&mark, &text).unwrap();
        let before = snapshot(setup.dir.path());
        assert!(sweep(&setup.folder, &setup.config, &setup.fallback()).is_err(), "{text}");
        assert_eq!(snapshot(setup.dir.path()), before);
    }
}

/// 自選的資料夾裡，別人下載到一半的檔案不能刪；正在寫的備份也不能刪。
#[test]
fn other_unfinished_files_are_kept() {
    let mut setup = Setup::new();
    let place = setup.dir.path().join("下載");
    let own = place.join("a");
    fs::create_dir_all(&own).unwrap();
    setup.config.backup.folder = Some(place.clone());
    let others = [place.join("setup.zip.part"), place.join("world-20260101-0400.zip.part"), own.join("setup.zip.part")];
    for other in &others {
        fs::write(other, "下載中").unwrap();
    }
    let left = own.join("world-20260101-0400-2.zip.part");
    fs::write(&left, "上次當掉時留下的").unwrap();
    let clean = |_: u64, _: u64| sweep(&setup.folder, &setup.config, &setup.fallback()).unwrap();
    save(&setup.folder, &setup.config, "world", false, false, &setup.fallback(), &Cancel::default(), &clean).unwrap();
    assert!(!left.exists());
    assert!(others.iter().all(|other| other.is_file()));
}

/// 整個備份資料夾搬到新的硬碟，設定也改過去：以前的備份還在清單裡，能還原，也照樣算份數。
#[test]
fn moved_backups_are_found_again() {
    for cloudy in [false, true] {
        let mut setup = Setup::new();
        setup.config.backup.keep = 2;
        let (old, new) = (setup.dir.path().join("舊硬碟"), setup.dir.path().join("新硬碟"));
        fs::create_dir_all(&old).unwrap();
        let point = |setup: &mut Setup, to: &Path| {
            if cloudy {
                (setup.config.backup.to, setup.config.backup.cloud_folder) = (Place::CloudFolder, Some(to.into()));
            } else {
                setup.config.backup.folder = Some(to.into());
            }
        };
        point(&mut setup, &old);
        for _ in 0..2 {
            setup.save(false);
            setup.settle();
        }
        let other = old.join("a").join("world-20200101-0000.zip");
        fs::write(&other, "別的").unwrap();
        change(&setup.folder, |book| {
            let mut gone = book.saved[0].clone();
            (gone.file, gone.local, gone.cloud) = ("world-20200101-0000.zip".into(), Some(other.clone()), None);
            book.saved.insert(0, gone);
        })
        .unwrap();
        fs::rename(&old, &new).unwrap();
        point(&mut setup, &new);
        let place = |saved: &Saved| if cloudy { saved.cloud.clone() } else { saved.local.clone() };
        find_moved(&setup.folder, &setup.config.backup, &setup.fallback());
        let saved = book(&setup.folder).saved;
        assert!(!saved[0].local.as_ref().unwrap().is_file(), "同名但大小不同的不是它");
        assert!(saved[1..].iter().all(|saved| place(saved).unwrap().is_file()), "雲端 {cloudy}：{saved:#?}");
        setup.write("world", "第二版");
        restore_saved(&setup.folder, &setup.config, &saved[1].file, "world", &Cancel::default(), NOTHING).unwrap();
        assert_eq!(fs::read_to_string(setup.files().join("world/中文 😀.json")).unwrap(), "第一版");
        setup.save(false);
        setup.settle();
        assert_eq!(fs::read_dir(new.join("a")).unwrap().count(), 3, "舊的照樣會刪，別的檔案不動");
    }
}

/// 本機的那一份壞了：用雲端的。都壞了才失敗，說出各是什麼原因，原來的世界不變。
#[test]
fn a_damaged_copy_is_replaced_by_the_other_one() {
    let mut setup = Setup::new();
    setup.cloudy();
    let saved = setup.save(true);
    setup.settle();
    let cloud = book(&setup.folder).saved[0].cloud.clone().unwrap();
    let spoil = |path: &Path| {
        let mut bytes = fs::read(path).unwrap();
        let middle = bytes.len() / 3;
        bytes[middle] ^= 0xff;
        fs::write(path, bytes).unwrap();
    };
    setup.write("world", "第二版");
    let again = |world: &str| restore_saved(&setup.folder, &setup.config, &saved.file, world, &Cancel::default(), NOTHING);
    spoil(saved.local.as_ref().unwrap());
    again("world").unwrap();
    assert_eq!(fs::read_to_string(setup.files().join("world/中文 😀.json")).unwrap(), "第一版");
    spoil(&cloud);
    let before = snapshot(&setup.files());
    let error = again("world").unwrap_err().to_string();
    assert!(error.contains("本機的那一份：檔案壞了") && error.contains("雲端的那一份：檔案壞了"), "{error}");
    fs::remove_file(saved.local.as_ref().unwrap()).unwrap();
    fs::remove_file(&cloud).unwrap();
    assert!(again("world").unwrap_err().to_string().contains("找不到備份「"));
    assert!(again("../外面").is_err());
    assert_eq!(snapshot(&setup.files()), before);
}

/// 選「留在本機」的舊備份：改回本機之後照樣算份數；下次改成雲端選「一起放上去」時就放上去。
#[test]
fn copies_kept_back_can_be_brought_along_later() {
    let mut setup = Setup::new();
    setup.config.backup.keep = 2;
    let local = setup.config.backup.clone();
    for _ in 0..4 {
        setup.save(false);
    }
    setup.cloudy();
    let cloudy = setup.config.backup.clone();
    plan_changed(&setup.folder, &local, &cloudy, false).unwrap();
    assert_eq!(setup.settle(), (0, None));
    assert_eq!(setup.count(), (4, 0));

    setup.config.backup.to = Place::Local;
    plan_changed(&setup.folder, &cloudy, &setup.config.backup, true).unwrap();
    setup.settle();
    assert_eq!(setup.count(), (2, 0));

    plan_changed(&setup.folder, &setup.config.backup, &cloudy, true).unwrap();
    setup.config.backup = cloudy;
    assert_eq!(setup.settle(), (0, None));
    assert_eq!(setup.count(), (1, 2));
}

/// 執行中改成雲端、舊的選「不要，留在本機」：重新啟動之前還照原來的設定做，也不能刪掉說好要留的。
#[test]
fn copies_kept_back_survive_the_old_plan() {
    let mut setup = Setup::new();
    setup.config.backup.keep = 1;
    let old = setup.config.backup.clone();
    let kept: Vec<PathBuf> = (0..2).map(|_| setup.save(false).local.unwrap()).collect();
    setup.cloudy();
    plan_changed(&setup.folder, &old, &setup.config.backup, false).unwrap();
    for _ in 0..2 {
        setup.save(false);
        prune(&setup.folder, &old).unwrap();
    }
    assert!(kept.iter().all(|path| path.is_file()), "說好不會自動刪除的被刪了");
    assert_eq!(setup.count().0, 3, "後來做的照份數留");
}

/// 有改變的世界各記各的：備份了另一個，不能把這一個當成也備份過。
#[test]
fn each_world_remembers_its_changes() {
    let setup = Setup::new();
    setup.write("乙", "乙");
    change(&setup.folder, |book| (book.dirty, book.last) = (true, 5)).unwrap();
    let save = |world: &str| {
        save(&setup.folder, &setup.config, world, false, false, &setup.fallback(), &Cancel::default(), NOTHING).unwrap()
    };
    save("乙");
    let now = book(&setup.folder);
    assert!(now.dirty && now.last == 5, "world 有改變，卻不會再備份");
    save("world");
    let now = book(&setup.folder);
    assert!(!now.dirty && now.last > 5);
}

/// 區塊檔不壓縮，需要的空間是全部的大小。用稀疏檔，而且第一段就取消，不會真的占空間。
#[test]
fn region_files_need_their_full_size() {
    let setup = Setup::new();
    let region = setup.files().join("world/region/r.9.9.mca");
    let file = fs::File::create(&region).unwrap();
    let sparse = std::process::Command::new("fsutil").args(["sparse", "setflag"]).arg(&region).output().unwrap();
    assert!(sparse.status.success(), "不能做稀疏檔");
    let free = anvilkit_server::check::free(setup.dir.path()).unwrap();
    assert!(free > 4 << 30, "磁碟太滿，不能測");
    file.set_len(free + free / 4).unwrap();
    drop(file);
    let cancel = Cancel::default();
    let error = save(&setup.folder, &setup.config, "world", true, false, &setup.fallback(), &cancel, &|_, _| cancel.now()).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::StorageFull, "放不下卻開始寫");
}

/// 同步資料夾放不下時不開始複製，本機的留著。
#[test]
fn the_cloud_folder_needs_room_too() {
    let mut setup = Setup::new();
    let cloud = setup.cloudy();
    setup.save(true);
    let free = anvilkit_server::check::free(&cloud).unwrap();
    change(&setup.folder, |book| book.saved[0].size = free).unwrap();
    assert_eq!(setup.settle().0, 1);
    assert_eq!((setup.count(), fs::read_dir(cloud.join("a")).unwrap().count()), ((1, 0), 0));
}

const CHILD: &str = "ANVILKIT_TEST_CHANGE";

/// 下一個測試用的另一個程序。
#[test]
#[ignore = "由 two_processes_can_change_the_records 執行"]
fn change_child() {
    let Some(root) = std::env::var_os(CHILD) else { return };
    let folder = Servers::new(&Home::at(PathBuf::from(root))).folder("a").unwrap();
    for _ in 0..200 {
        change(&folder, |book| book.last += 1).unwrap();
    }
}

/// 視窗和保管程序同時改紀錄，兩邊的都要留下來。
#[test]
fn two_processes_can_change_the_records() {
    let setup = Setup::new();
    let go = || {
        std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "change_child", "--ignored"])
            .env(CHILD, setup.dir.path().join("home"))
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap()
    };
    let children = [go(), go()];
    for child in children {
        let done = child.wait_with_output().unwrap();
        assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stdout));
    }
    assert_eq!(book(&setup.folder).last, 400);
}

/// 磁碟沒有接上時，不能當成已經刪掉。
#[test]
fn records_stay_while_the_disk_is_away() {
    let mut setup = Setup::new();
    let cloud = setup.cloudy();
    for _ in 0..3 {
        setup.save(false);
        setup.settle();
    }
    let away = setup.dir.path().join("拔掉了");
    fs::rename(&cloud, &away).unwrap();
    setup.config.backup.keep = 1;
    prune(&setup.folder, &setup.config.backup).unwrap();
    fs::rename(&away, &cloud).unwrap();
    assert_eq!((setup.count().1, book(&setup.folder).saved.len()), (3, 3));
    // 接回來之後照樣會清。
    prune(&setup.folder, &setup.config.backup).unwrap();
    assert_eq!((setup.count().1, book(&setup.folder).saved.len()), (1, 1));
}

/// 同步資料夾和本機的備份是同一個地方時，兩邊是同一個檔案，不能當成多出來的刪掉。
#[test]
fn the_same_file_is_not_an_extra_copy() {
    let mut setup = Setup::new();
    fs::create_dir_all(setup.fallback()).unwrap();
    setup.config.backup.to = Place::CloudFolder;
    // 只差大小寫，也是同一個。
    let other = setup.dir.path().join("HOME/../備份 資料夾");
    fs::create_dir_all(setup.dir.path().join("home")).unwrap();
    setup.config.backup.cloud_folder = Some(other);
    for _ in 0..3 {
        setup.save(true);
        setup.settle();
    }
    assert_eq!(setup.count(), (3, 3), "手動備份被刪掉了");
    // 改回本機之後，它也是雲端的那一份。
    setup.config.backup.to = Place::Local;
    setup.config.backup.keep = 1;
    setup.save(false);
    setup.settle();
    setup.save(false);
    setup.settle();
    assert_eq!(setup.count().0, 4);
}

/// 同步資料夾是本機備份的網路路徑：設定時就要看得出來；以前已經這樣設定的，手動備份一份都不能少。
#[test]
fn a_network_path_to_the_local_backups_is_the_same_place() {
    let mut setup = Setup::new();
    let root = setup.dir.path().join("備份資料夾");
    fs::create_dir_all(&root).unwrap();
    let way = PathBuf::from(root.to_string_lossy().replace('/', "\\").replacen("C:", r"\\localhost\C$", 1));
    if !way.is_dir() {
        eprintln!("這台電腦不能用網路路徑連到自己，沒有測到");
        return;
    }
    setup.config.backup.folder = Some(root);
    setup.config.backup.to = Place::CloudFolder;
    setup.config.backup.cloud_folder = Some(way);
    for exists in [false, true] {
        assert!(overlaps(&setup.folder, &setup.config.backup, &setup.fallback()), "資料夾建立了：{exists}");
        let made: Vec<Saved> = (0..3).map(|_| setup.save(true)).inspect(|_| _ = setup.settle()).collect();
        assert!(made.iter().all(|saved| saved.local.as_ref().unwrap().is_file()), "手動備份被刪掉了");
    }
}

/// 備份不能放在世界裡面：每一份都會把以前的再包一次，大小一直加倍；刪掉或移除時也會一起不見。
#[test]
fn backups_cannot_be_kept_inside_a_world() {
    use anvilkit_server::worlds;
    let mut setup = Setup::new();
    setup.write("舊世界", "舊");
    let refused = |setup: &Setup| misplaced(&setup.folder, &setup.config, &setup.config.backup, &setup.fallback());
    let world = setup.files().join("world");
    assert_eq!(refused(&setup), None);
    for (place, word) in [(world.clone(), "「world」"), (world.join("region/還沒有"), "「world」"), (setup.files().join("舊世界"), "「舊世界」"), (setup.files().join("備份"), "移除伺服器")] {
        setup.config.backup.folder = Some(place.clone());
        assert!(refused(&setup).is_some_and(|reason| reason.contains(word)), "{}", place.display());
        // 同步資料夾也一樣；沒有選雲端時不看它。
        (setup.config.backup.folder, setup.config.backup.cloud_folder) = (None, Some(place));
        assert_eq!(refused(&setup), None);
        setup.config.backup.to = Place::CloudFolder;
        assert!(refused(&setup).is_some_and(|reason| reason.contains(word)));
        setup.config.backup = BackupPlan::default();
    }
    // 匯入的伺服器常常把備份放在世界旁邊，那沒有關係。
    let imported = setup.dir.path().join("匯入的");
    copy_tree(&setup.files(), &imported);
    setup.config.folder = Some(imported.clone());
    setup.config.backup.folder = Some(imported.join("backups"));
    assert_eq!(refused(&setup), None);
    (setup.config.folder, setup.config.backup.folder) = (None, None);

    // 以前已經這樣設定的：說明原因，不要一直做還原不了的備份。
    let before = snapshot(&world);
    for cloudy in [false, true] {
        if cloudy {
            (setup.config.backup.to, setup.config.backup.cloud_folder) = (Place::CloudFolder, Some(world.clone()));
        } else {
            setup.config.backup.folder = Some(world.clone());
        }
        let error = save(&setup.folder, &setup.config, "world", true, false, &setup.fallback(), &Cancel::default(), NOTHING);
        assert!(error.unwrap_err().to_string().contains("備份的位置"));
        assert_eq!(snapshot(&world), before);
        setup.config.backup = BackupPlan::default();
    }
    // 備份已經放在別的世界裡面：不能跟著那個世界一起刪掉。
    setup.config.backup.folder = Some(setup.files().join("舊世界"));
    let saved = setup.save(true).local.unwrap();
    let delete = || worlds::delete(&setup.folder, &setup.config, "舊世界", &|path| fs::remove_dir_all(path));
    assert!(delete().unwrap_err().to_string().contains("備份"));
    assert!(any_inside(&setup.folder, &[setup.folder.path().into()]));
    // 就放在要換掉的世界裡面，也還原得了。
    let inside = world.join("a.zip");
    fs::rename(&saved, &inside).unwrap();
    setup.restore(&inside, GO).unwrap();
    assert_eq!(snapshot(&world), before);
    delete().unwrap();
}

/// 這種設定不收：不管怎麼寫，也不管資料夾建立了沒有。
#[test]
fn the_cloud_folder_cannot_be_the_local_one() {
    let mut setup = Setup::new();
    let overlaps = |setup: &Setup| overlaps(&setup.folder, &setup.config.backup, &setup.fallback());
    assert!(!overlaps(&setup), "沒有選同步資料夾");
    for exists in [false, true] {
        if exists {
            fs::create_dir_all(setup.fallback().join("a")).unwrap();
        }
        let root = setup.dir.path().to_string_lossy().into_owned();
        for same in [
            format!("{root}/備份 資料夾"),
            format!("{}\\備份 資料夾\\", root.to_uppercase()),
            format!("{root}/x/../備份 資料夾/."),
        ] {
            setup.config.backup.cloud_folder = Some(same.clone().into());
            assert!(overlaps(&setup), "{same}");
        }
        setup.config.backup.cloud_folder = Some(setup.dir.path().join("備份 資料夾 2"));
        assert!(!overlaps(&setup));
    }
    // 自選的本機位置也一樣。
    let place = setup.dir.path().join("一起");
    (setup.config.backup.folder, setup.config.backup.cloud_folder) = (Some(place.clone()), Some(place));
    assert!(overlaps(&setup));
}

/// 兩台電腦的伺服器編號相同，又用同一個同步資料夾：同名的備份不能蓋掉另一台的。
#[test]
fn a_cloud_copy_never_replaces_another_one() {
    let mut setup = Setup::new();
    let cloud = setup.cloudy();
    let saved = setup.save(true);
    let theirs = cloud.join("a").join(&saved.file);
    fs::create_dir_all(theirs.parent().unwrap()).unwrap();
    fs::write(&theirs, "另一台電腦的").unwrap();
    assert_eq!(setup.settle(), (0, None));
    assert_eq!(fs::read_to_string(&theirs).unwrap(), "另一台電腦的");
    let mine = book(&setup.folder).saved[0].cloud.clone().unwrap();
    assert_ne!(mine, theirs);
    assert_eq!(sha256(&mine, &Cancel::default()).unwrap(), saved.sha256);
}

/// 使用者自己刪掉的備份沒有東西可以放上雲端，不能一直說還有一份沒放好。
#[test]
fn deleted_backups_are_not_waiting_for_the_cloud() {
    let mut setup = Setup::new();
    let gone = setup.save(true);
    setup.save(true);
    fs::remove_file(gone.local.unwrap()).unwrap();
    setup.cloudy();
    assert_eq!(setup.settle(), (0, None));
    assert_eq!(setup.count().1, 1);
    // 整個資料夾不在，可能只是磁碟沒有接上：還是要說。
    setup.save(true);
    fs::rename(setup.fallback(), setup.dir.path().join("拔掉")).unwrap();
    assert!(setup.settle().0 > 0);
}

/// 還原到一半就中斷、之後放回原來的世界：要留下說明，使用者才知道那次還原沒有生效。
#[test]
fn an_undone_restore_is_told() {
    let setup = Setup::new();
    cut_off(&setup);
    let told = || fs::read_to_string(setup.folder.events()).unwrap_or_default();
    sweep(&setup.folder, &setup.config, &setup.fallback()).unwrap();
    assert!(told().contains("restore_undone"), "{}", told());
    sweep(&setup.folder, &setup.config, &setup.fallback()).unwrap();
    assert_eq!(told().lines().count(), 1, "只說一次");
}

/// 紀錄讀不懂和備份失敗是兩件事：備份照樣做好了。
#[test]
fn unreadable_records_are_not_a_failed_backup() {
    let setup = Setup::new();
    fs::write(setup.folder.path().join("backups.json"), "{").unwrap();
    setup.save(true);
    let told = fs::read_to_string(setup.folder.events()).unwrap();
    assert!(told.contains("records_reset") && !told.contains("backup_failed"), "{told}");
}

/// 記號檔本身壞掉時程式不能猜；要說出是哪一個檔案，使用者才有辦法繼續。
#[test]
fn a_broken_restore_mark_is_named() {
    let setup = Setup::new();
    fs::write(setup.files().join(".anvilkit-restoring.json"), "").unwrap();
    let error = sweep(&setup.folder, &setup.config, &setup.fallback()).unwrap_err().to_string();
    assert!(error.contains(".anvilkit-restoring.json"), "{error}");
}

/// 核對雲端的那一份要讀完整個檔案，這時也能取消，而且不留下半成品。
#[test]
fn checking_the_cloud_copy_can_be_cancelled() {
    let mut setup = Setup::new();
    let cloud = setup.cloudy();
    fs::write(setup.files().join("world/big.dat"), vec![7u8; 80 << 20]).unwrap();
    let saved = setup.save(false);
    let place = cloud.join("a");
    let part = place.join(format!("{}.part", saved.file));
    let cancel = Cancel::default();
    let left = std::thread::scope(|scope| {
        scope.spawn(|| {
            // 複製完、開始核對了才取消。
            while fs::metadata(&part).map_or(0, |part| part.len()) < saved.size {
                std::thread::yield_now();
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
            cancel.now();
        });
        send(&setup.folder, &setup.config.backup, &cancel).0
    });
    assert_eq!((left, fs::read_dir(&place).unwrap().count()), (1, 0));
}

/// 匯入的伺服器可以把世界放在別的地方（`level-name` 是完整的路徑）：備份還是要放在選好的位置，
/// 雲端也要真的有一份。
#[test]
fn a_world_outside_the_server_is_backed_up_in_the_right_place() {
    let mut setup = Setup::new();
    let cloud = setup.cloudy();
    let outside = setup.dir.path().join("外面");
    setup.write("../../../../外面/world", "在外面");
    for name in ["../../../../外面/world".to_owned(), outside.join("world").to_string_lossy().replace('\\', "/")] {
        let world = setup.files().join(&name);
        assert!(world.join("level.dat").is_file());
        let saved =
            save(&setup.folder, &setup.config, &name, true, false, &setup.fallback(), &Cancel::default(), NOTHING)
                .unwrap();
        let local = saved.local.unwrap();
        assert_eq!(local.parent().unwrap(), setup.fallback().join("a"), "{name}");
        assert_eq!(setup.settle(), (0, None));
        let sent = book(&setup.folder).saved.last().unwrap().cloud.clone().unwrap();
        assert_eq!(sent.parent().unwrap(), cloud.join("a"), "{name}");
        assert_ne!(sent, local);
    }
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 1, "世界的旁邊不能多出東西");
}

/// 伺服器的資料夾搬走之後還原：不能在原來的位置另外做一個，再說還原好了。
#[test]
fn a_restore_needs_the_server_folder() {
    let setup = Setup::new();
    let zip = setup.save(true).local.unwrap();
    fs::rename(setup.files(), setup.dir.path().join("搬走了")).unwrap();
    assert!(setup.restore(&zip, GO).is_err());
    assert!(!setup.files().exists());
}

/// `level-name=./world` 和 `world` 是同一個位置，照樣可以還原。
#[test]
fn a_world_written_with_a_dot_can_be_restored() {
    let setup = Setup::new();
    let zip = setup.save(true).local.unwrap();
    setup.write("world", "第二版");
    restore(&zip, &setup.files(), "./world", Core::Vanilla, &Cancel::default(), NOTHING, GO).unwrap();
    assert_eq!(fs::read_to_string(setup.files().join("world/中文 😀.json")).unwrap(), "第一版");
}

/// 視窗和保管程序同時備份、放上雲端、刪舊的、改紀錄和改設定：誰改的都要留著，紀錄和檔案一致。
#[test]
fn everything_at_once_loses_nothing() {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    let times: usize = std::env::var("ANVILKIT_ROUNDS").ok().and_then(|text| text.parse().ok()).unwrap_or(1);
    let begin = std::time::Instant::now();
    for seed in 0..times as u64 {
        let mut setup = Setup::new();
        let cloud = setup.cloudy();
        setup.config.backup.keep = 3;
        setup.folder.save(&setup.config).unwrap();
        let setup = &setup;
        let (changed, manual, noted) = (AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0));
        // 保管程序一次只做一份備份，也只有一個執行緒在放上雲端和刪舊的；這兩件事會同時進行。
        let (packing, sending) = (&Mutex::new(()), &Mutex::new(()));
        std::thread::scope(|scope| {
            for thread in 0..4u64 {
                let (changed, manual, noted) = (&changed, &manual, &noted);
                scope.spawn(move || {
                    let mut random = (seed * 4 + thread + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
                    let mut next = |below: u64| {
                        random ^= random << 13;
                        random ^= random >> 7;
                        random ^= random << 17;
                        random % below
                    };
                    for _ in 0..12 {
                        match next(8) {
                            0 | 1 => {
                                setup.folder.change(|config| config.memory_mb += 1).unwrap();
                                changed.fetch_add(1, Relaxed);
                            }
                            2 | 3 => {
                                let by_hand = next(3) == 0;
                                let _one = packing.lock().unwrap();
                                setup.save(by_hand);
                                manual.fetch_add(by_hand.into(), Relaxed);
                            }
                            4 | 5 => {
                                let _one = sending.lock().unwrap();
                                assert_eq!(setup.settle(), (0, None));
                            }
                            _ => {
                                let number = noted.fetch_add(1, Relaxed);
                                change(&setup.folder, |book| book.waiting.push(format!("w{number}"))).unwrap();
                            }
                        }
                    }
                });
            }
        });
        assert_eq!(setup.settle(), (0, None), "第 {seed} 組");
        let book = book(&setup.folder);
        assert_eq!(setup.folder.config().unwrap().memory_mb, setup.config.memory_mb + changed.load(Relaxed));
        assert_eq!(book.waiting.len(), noted.load(Relaxed) as usize, "第 {seed} 組");
        assert_eq!(book.saved.iter().filter(|saved| saved.manual).count(), manual.load(Relaxed) as usize, "第 {seed} 組");
        assert!(book.saved.iter().filter(|saved| !saved.manual).count() <= 3, "第 {seed} 組");
        // 紀錄裡的檔案都在，磁碟上的檔案都有紀錄，也沒有半成品。
        let mut known: Vec<PathBuf> = book.saved.iter().flat_map(|saved| [saved.local.clone(), saved.cloud.clone()]).flatten().collect();
        let there = |place: PathBuf| fs::read_dir(place).into_iter().flatten().flatten().map(|entry| entry.path());
        let mut files: Vec<PathBuf> = there(setup.fallback().join("a")).chain(there(cloud.join("a"))).collect();
        known.sort();
        files.sort();
        assert_eq!(known, files, "第 {seed} 組");
    }
    assert!(begin.elapsed().as_secs() < 20 * times as u64, "太慢了：{:?}", begin.elapsed());
}

/// 在任何時候取消，壓縮都要馬上結束，而且沒有留下東西。
#[test]
fn cancelling_at_any_moment_leaves_nothing() {
    let setup = Setup::new();
    let world = setup.files().join("world");
    for number in 0..40 {
        fs::write(world.join(format!("{number}.json")), "{}").unwrap();
    }
    let rounds: u64 = std::env::var("ANVILKIT_ROUNDS").ok().and_then(|text| text.parse().ok()).unwrap_or(1);
    let mut stopped = 0;
    for round in 0..150 * rounds {
        let cancel = Cancel::default();
        let result = std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(std::time::Duration::from_micros(round * 7_919 % 12_000));
                cancel.now();
            });
            save(&setup.folder, &setup.config, "world", true, false, &setup.fallback(), &cancel, NOTHING)
        });
        match result {
            Ok(saved) => fs::remove_file(saved.local.unwrap()).unwrap(),
            Err(e) => {
                assert!(is_cancelled(&e), "{e}");
                stopped += 1;
            }
        }
        assert_eq!(fs::read_dir(setup.fallback().join("a")).map_or(0, Iterator::count), 0, "第 {round} 次");
    }
    assert!(stopped > 0);
}

/// 完整走過：備份到同步資料夾、兩個世界切換、補做、本機刪舊的、從任何一份還原，每一步都可能失敗。
/// 每個世界最後的內容任何時候都還在，列出來的每一份備份至少有一邊是完好的。
#[test]
fn worlds_and_backups_survive_every_failure() {
    use anvilkit_server::worlds;
    let mut restored = 0;
    for seed in 1..=12u64 {
        let mut random = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut next = |below: usize| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random >> 20) as usize % below
        };
        let mut setup = Setup::new();
        let cloud = setup.cloudy();
        setup.config.backup.keep = 2;
        setup.folder.save(&setup.config).unwrap();
        setup.write("other", "other 0");
        setup.write("world", "world 0");
        fs::write(setup.files().join("server.properties"), "level-name=world\n").unwrap();
        let text = |world: &str| fs::read_to_string(setup.files().join(world).join("中文 😀.json")).unwrap();
        let mut log = vec![];
        let mut inside = BTreeMap::new();
        for round in 1..=30 {
            let world = anvilkit_server::keeper::world(&setup.folder, &setup.config);
            let (what, fail) = (next(6), next(3) == 0);
            log.push((what, fail));
            let kept: Vec<String> = ["world", "other"].map(text).into();
            match what {
                // 玩過一輪：啟動前先補做切換走的世界。
                0 | 1 => {
                    worlds::sweep(&setup.folder, &setup.config).unwrap();
                    for left in left_behind(&setup.folder, &setup.config) {
                        let saved = save(&setup.folder, &setup.config, &left, false, false, &setup.fallback(), &Cancel::default(), NOTHING);
                        inside.insert(saved.unwrap().file, text(&left));
                    }
                    setup.write(&world, &format!("{world} {round}"));
                    change(&setup.folder, |book| book.dirty = true).unwrap();
                }
                2 => {
                    let cancel = Cancel::default();
                    let stop = |_: u64, _: u64| if fail { cancel.now() };
                    let saved = save(&setup.folder, &setup.config, &world, false, false, &setup.fallback(), &cancel, &stop);
                    assert_eq!(saved.is_err(), fail, "{seed} {log:?}");
                    assert!(fail || !book(&setup.folder).dirty);
                    if let Ok(saved) = saved {
                        inside.insert(saved.file, text(&world));
                    }
                }
                3 => {
                    // 失敗的方式：同步資料夾不見了，或是上次留下寫到一半的。
                    let away = setup.dir.path().join("拔掉");
                    if fail {
                        fs::rename(&cloud, &away).unwrap();
                    } else if let Some(saved) = book(&setup.folder).saved.last() {
                        fs::create_dir_all(cloud.join("a")).unwrap();
                        fs::write(cloud.join("a").join(format!("{}.part", saved.file)), "一半").unwrap();
                    }
                    let (left, _) = setup.settle();
                    if fail {
                        fs::rename(&away, &cloud).unwrap();
                    } else {
                        assert_eq!(left, 0, "{seed} {log:?}");
                    }
                }
                4 => {
                    let to = if world == "world" { "other" } else { "world" };
                    let at = [worlds::Stage::Saved, worlds::Stage::Marked, worlds::Stage::Icon, worlds::Stage::Switched][next(4)];
                    let was = book(&setup.folder);
                    let step = |stage| if fail && stage == at { Err(io::ErrorKind::Other.into()) } else { Ok(()) };
                    assert_eq!(worlds::switch(&setup.folder, &setup.config, to, &step).is_err(), fail);
                    let now = book(&setup.folder);
                    // 還沒備份的改變不管切換成不成功都記得。
                    assert!(!was.dirty || now.dirty || now.waiting.contains(&world), "{seed} {log:?}");
                }
                _ => {
                    let saved = book(&setup.folder).saved;
                    let Some(saved) = saved.get(next(saved.len().max(1))) else { continue };
                    let zip = [&saved.local, &saved.cloud].into_iter().flatten().find(|path| path.is_file()).unwrap();
                    let at = [Stage::Checked, Stage::Unpacked, Stage::Marked, Stage::MovedAway(0), Stage::MovedIn(0)][next(5)];
                    let step = |stage| if fail && stage == at { Err(io::ErrorKind::Other.into()) } else { Ok(()) };
                    let done = restore(zip, &setup.files(), &world, setup.config.core, &Cancel::default(), NOTHING, &step);
                    assert_eq!(done.is_err(), fail, "{seed} {log:?}");
                    if fail {
                        assert_eq!(["world", "other"].map(text), kept[..], "{seed} {log:?}");
                    } else {
                        restored += 1;
                        assert_eq!(text(&world), inside[&saved.file]);
                        change(&setup.folder, |book| book.dirty = true).unwrap();
                    }
                }
            }
            if what > 1 {
                let all: Vec<String> = fs::read_dir(setup.files())
                    .unwrap()
                    .flatten()
                    .filter_map(|entry| fs::read_to_string(entry.path().join("中文 😀.json")).ok())
                    .collect();
                assert!(kept.iter().all(|text| all.contains(text)), "{seed} {log:?}：{kept:?} {all:?}");
            }
            // 列出來的每一份都還原得回來。
            for saved in book(&setup.folder).saved {
                let good = [&saved.local, &saved.cloud]
                    .into_iter()
                    .flatten()
                    .any(|path| sha256(path, &Cancel::default()).is_ok_and(|sum| sum == saved.sha256));
                assert!(good, "{seed} {log:?}：{saved:?}");
            }
        }
    }
    assert!(restored > 20, "還原只成功 {restored} 次");
}
