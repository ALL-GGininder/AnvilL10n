//! 資料包與資源包的驗收（更新計畫 v6.1 的 P6-U9）。執行中的操作在 `keeper.rs`。

mod common;
#[path = "common/site.rs"]
mod site;

use std::fs;
use std::io;
use std::path::PathBuf;

use anvilkit_component::Home;
use anvilkit_server::fetch::Cancel;
use anvilkit_server::folder::{Config, Folder, Servers};
use anvilkit_server::packs::*;
use site::Site;

struct Setup {
    dir: tempfile::TempDir,
    folder: Folder,
    config: Config,
}

const OLD: &str = r#"{"data":41,"resource":32}"#;
const NEW: &str = r#"{"data_major":94,"data_minor":1,"resource_major":75,"resource_minor":0}"#;

impl Setup {
    fn new(version: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let folder = Servers::new(&Home::at(dir.path().join("home"))).folder("a").unwrap();
        let config = Config::new("甲", "1.21.11");
        folder.save(&config).unwrap();
        let files = folder.files(&config);
        fs::create_dir_all(files.join("world/datapacks")).unwrap();
        fs::write(files.join("world/level.dat"), common::level(1)).unwrap();
        fs::write(files.join("server.jar"), common::zip(&[("version.json", format!(r#"{{"pack_version":{version}}}"#).as_bytes())])).unwrap();
        Self { dir, folder, config }
    }

    fn place(&self) -> PathBuf {
        self.folder.files(&self.config).join("world/datapacks")
    }

    fn list(&self) -> Vec<Pack> {
        list(&self.folder, &self.config).unwrap()
    }

    fn add(&self, name: &str, files: &[(&str, &[u8])]) -> io::Result<Pack> {
        let path = self.dir.path().join(name);
        fs::write(&path, common::zip(files)).unwrap();
        add(&self.folder, &self.config, &path, &Cancel::default())
    }
}

fn meta(pack: &str) -> String {
    format!(r#"{{"pack":{{"description":"說明",{pack}}}}}"#)
}

/// 第 1 條：能用的列出來，不能用的拒絕並說明，也不留下東西。
#[test]
fn only_real_packs_are_added() {
    let setup = Setup::new(OLD);
    let good = meta(r#""pack_format":41"#);
    let good = good.as_bytes();
    assert_eq!(setup.add("好的 包.zip", &[("pack.mcmeta", good), ("data/a/function/x.mcfunction", b"")]).unwrap().fits, Some(true));
    let folder = setup.dir.path().join("資料夾");
    fs::create_dir_all(folder.join("data/a/worldgen")).unwrap();
    fs::write(folder.join("pack.mcmeta"), good).unwrap();
    assert!(add(&setup.folder, &setup.config, &folder, &Cancel::default()).unwrap().terrain);
    assert!(folder.join("pack.mcmeta").is_file(), "原來的還在");
    let bomb = vec![0; 80 << 20];
    for (name, files, reason) in [
        ("沒有說明.zip", vec![("data/x", b"" as &[u8])], "沒有 pack.mcmeta"),
        ("多一層.zip", vec![("a/pack.mcmeta", good)], "多包了一層"),
        ("壞的.zip", vec![("pack.mcmeta", b"{")], "格式壞了"),
        ("沒有 pack.zip", vec![("pack.mcmeta", b"{}")], "沒有 pack"),
        ("外面.zip", vec![("pack.mcmeta", good), ("../x", b"")], "不能使用"),
        ("炸彈.zip", vec![("pack.mcmeta", good), ("x", &bomb)], "不合理"),
        ("好的 包.zip", vec![("pack.mcmeta", good)], "同名"),
    ] {
        let error = setup.add(name, &files).unwrap_err().to_string();
        assert!(error.contains(reason), "{name}：{error}");
    }
    let names: Vec<String> = setup.list().into_iter().map(|pack| pack.name).collect();
    assert_eq!(names, ["好的 包.zip", "資料夾"]);
    // 使用者自己放進去的壞檔案：列出來並說明。
    fs::write(setup.place().join("x.zip"), "x").unwrap();
    assert!(setup.list().iter().any(|pack| pack.name == "x.zip" && pack.problem.is_some()));
}

/// 第 2 條：新舊兩種版本的寫法。
#[test]
fn both_ways_to_write_the_versions() {
    let fits = |server: &str, pack: &str| {
        let setup = Setup::new(server);
        setup.add("a.zip", &[("pack.mcmeta", meta(pack).as_bytes())]).unwrap().fits
    };
    for (pack, old, new) in [
        (r#""pack_format":41"#, Some(true), Some(false)),
        (r#""pack_format":94"#, Some(false), Some(true)),
        (r#""pack_format":10,"supported_formats":[10,41]"#, Some(true), Some(false)),
        (r#""pack_format":10,"supported_formats":{"min_inclusive":41,"max_inclusive":100}"#, Some(true), Some(true)),
        (r#""pack_format":10,"supported_formats":41"#, Some(true), Some(false)),
        (r#""min_format":88,"max_format":94"#, None, Some(true)),
        (r#""min_format":[94,2],"max_format":[95,0]"#, None, Some(false)),
        (r#""min_format":[94,1],"max_format":[94,1]"#, None, Some(true)),
        // 舊的伺服器看舊的寫法，新的看新的。
        (r#""pack_format":41,"min_format":94,"max_format":94"#, Some(true), Some(true)),
        (r#""pack_format":"x""#, None, None),
    ] {
        assert_eq!((fits(OLD, pack), fits(NEW, pack)), (old, new), "{pack}");
    }
    // 官方的 jar：新舊兩種 `version.json` 都讀得到。
    let Some(folder) = std::env::var_os("ANVILKIT_SERVER_JARS") else { return };
    for version in fs::read_dir(folder).unwrap().flatten() {
        let jar = version.path().join("server.jar");
        if jar.is_file() {
            let formats = formats(&jar).unwrap();
            assert!(formats.data.0 >= 41 && formats.resource.0 >= 32, "{formats:?}");
        }
    }
}

/// 第 5 條：名稱不會變成別的指令。
#[test]
fn names_stay_inside_the_quotes() {
    let act = |name: &str| Act::Enable { name: name.into() };
    assert_eq!(act("我的 包 (1).zip").commands(), ["datapack enable \"file/我的 包 (1).zip\""]);
    let after = Act::Move { name: "a.zip".into(), after: Some("file/b c.zip".into()) };
    assert_eq!(after.commands(), ["datapack disable \"file/a.zip\"", "datapack enable \"file/a.zip\" after \"file/b c.zip\""]);
    assert_eq!(Act::Move { name: "a.zip".into(), after: None }.commands()[1], "datapack enable \"file/a.zip\" first");
    for bad in ["a\" stop", "a\nstop", "a\\", "../a", "", "a/b"] {
        assert!(act(bad).check().is_err(), "{bad:?}");
    }
    let mut seed = 9u32;
    for _ in 0..5_000 {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        let c = char::from_u32((seed >> 8) % 0x3000).unwrap_or(' ');
        let act = act(&format!("a{c}b"));
        if act.check().is_ok() {
            let command = &act.commands()[0];
            assert_eq!((command.matches('"').count(), command.chars().any(char::is_control)), (2, false), "{command:?}");
        }
    }
    assert_eq!(names("[vanilla (built-in)], [file/a b (1).zip (world)]"), ["vanilla", "file/a b (1).zip"]);
    assert!(names("").is_empty());
}

/// 第 6 條。
#[test]
fn only_files_can_be_removed() {
    let setup = Setup::new(OLD);
    let good = meta(r#""pack_format":41"#);
    setup.add("a.zip", &[("pack.mcmeta", good.as_bytes())]).unwrap();
    let gone = |name: &str| remove(&setup.folder, &setup.config, name, &|path| fs::remove_file(path));
    for bad in ["vanilla", "../level.dat", "..", "b.zip", ""] {
        assert!(gone(bad).is_err(), "{bad}");
    }
    assert!(remove(&setup.folder, &setup.config, "a.zip", &|_| Err(io::Error::other("x"))).is_err());
    assert_eq!(setup.list().len(), 1);
    gone("a.zip").unwrap();
    assert!(setup.list().is_empty());
}

/// 第 7、8 條：網址不能用時說得出原因；清空時舊的 SHA-1 和識別碼一起清掉。
#[test]
fn resource_pack_addresses_are_checked() {
    let site = Site::open();
    let check = |url: &str| check_resource(url, (75, 0), &Cancel::default(), &|_| {});
    let good = common::zip(&[("pack.mcmeta", meta(r#""pack_format":75"#).as_bytes())]);
    let url = site.put("/good.zip", &good);
    let checked = check(&url).unwrap();
    assert_eq!((checked.sha1.len(), checked.id.len(), checked.size, checked.fits), (40, 36, good.len() as u64, Some(true)));
    let before = site.asked.lock().unwrap().len();
    for bad in ["ftp://a/b.zip", "file:///C:/a.zip", "a.zip", "https://a b", "https://a\n"] {
        assert!(check(bad).unwrap_err().contains("http://"), "{bad}");
    }
    assert_eq!(site.asked.lock().unwrap().len(), before, "網址不對時不連線");
    for (path, body, reason) in [
        ("/page", &b"\n<!DOCTYPE html><html>"[..], "這是一個網頁"),
        ("/none", b"!404", "404"),
        ("/cut", b"!cut", "沒有下載到"),
        ("/text", b"hello", "不是 zip"),
        ("/zip", &common::zip(&[("a", b"")]), "沒有 pack.mcmeta"),
    ] {
        let error = check(&site.put(path, body)).unwrap_err();
        assert!(error.contains(reason), "{path}：{error}");
    }
    // 內容改變：SHA-1 和識別碼都不同。
    let other = check(&site.put("/good.zip", &common::zip(&[("pack.mcmeta", meta(r#""pack_format":1"#).as_bytes())]))).unwrap();
    assert!(other.sha1 != checked.sha1 && other.id != checked.id && other.fits == Some(false));
    assert_eq!(resource_settings(Some((&url, &checked)))["resource-pack-sha1"], checked.sha1);
    assert!(resource_settings(None).values().all(String::is_empty) && resource_settings(None).len() == 3);
}

/// 網站連上了卻不送資料時，按「取消」要馬上有反應。
#[test]
fn checking_a_stalled_address_can_be_cancelled() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/a.zip", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let _held: Vec<_> = listener.incoming().collect();
    });
    let cancel = Cancel::default();
    let (mine, (send, done)) = (cancel.clone(), std::sync::mpsc::channel());
    std::thread::spawn(move || send.send(check_resource(&url, (75, 0), &mine, &|_| {}).unwrap_err()));
    std::thread::sleep(std::time::Duration::from_millis(300));
    cancel.now();
    let error = done.recv_timeout(std::time::Duration::from_secs(5)).expect("取消之後 5 秒還沒有停");
    assert!(error.contains("已經取消"), "{error}");
}

/// 玩家的遊戲（Java）只跟著轉到同一種協定的網址，也不會把中文換成 `%E8…`。檢查的結果要和玩家一樣。
#[test]
fn resource_packs_are_fetched_like_the_game_does() {
    let site = Site::open();
    let pack = common::zip(&[("pack.mcmeta", meta(r#""min_format":75,"max_format":75"#).as_bytes())]);
    site.put("/%E8%B3%87%E6%BA%90%E5%8C%85.zip", &pack);
    let check = |url: &str| check_resource(url, (75, 0), &Cancel::default(), &|_| {});
    // 第一個要求轉到 `to`。
    let moved = |status: u32, to: String| {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/舊的.zip", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.read(&mut [0; 4_096]);
            let _ = write!(stream, "HTTP/1.1 {status} Moved\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        });
        url
    };
    let plain = format!("{}/資源包.zip", site.url);
    let checked = check(&plain).unwrap();
    let saved = format!("{}/%E8%B3%87%E6%BA%90%E5%8C%85.zip", site.url);
    assert_eq!(resource_settings(Some((&plain, &checked)))["resource-pack"], saved);
    let plain = saved;
    assert_eq!(check(&moved(302, plain.clone())).unwrap().sha1, checked.sha1);
    let secure = plain.replace("http://", "https://");
    let refused = check(&moved(301, secure)).unwrap_err();
    assert!(refused.contains("請改填：https://") && refused.ends_with("%E5%8C%85.zip"), "{refused}");
    assert!(check(&moved(308, plain)).unwrap_err().contains("請改填：http://"));
}

/// 1.21.9～1.21.11 的資源包格式是 69～75，已經用新的寫法。
#[test]
fn new_resource_packs_fit_new_servers() {
    let site = Site::open();
    for pack in [r#""min_format":69,"max_format":75"#, r#""pack_format":69,"min_format":[69,0],"max_format":[75,0]"#] {
        let url = site.put("/a.zip", &common::zip(&[("pack.mcmeta", meta(pack).as_bytes())]));
        for server in [(69, 0), (75, 0)] {
            assert_eq!(check_resource(&url, server, &Cancel::default(), &|_| {}).unwrap().fits, Some(true), "{pack} {server:?}");
        }
    }
}

/// 加入之後，伺服器真的讀得到；複製到一半的不能被當成資料包；選錯檔案時說得出怎麼辦。
#[test]
fn added_packs_are_seen_only_when_complete() {
    let setup = Setup::new(NEW);
    let good = meta(r#""min_format":94,"max_format":94"#);
    assert_eq!(setup.add("PACK.ZIP", &[("pack.mcmeta", good.as_bytes())]).unwrap().name, "PACK.zip");
    let from = setup.dir.path().join("資料夾");
    fs::create_dir_all(from.join("z")).unwrap();
    fs::write(from.join("pack.mcmeta"), &good).unwrap();
    (0..800).for_each(|at| fs::write(from.join(format!("z/{at}.txt")), "x").unwrap());
    std::thread::scope(|scope| {
        let adding = scope.spawn(|| add(&setup.folder, &setup.config, &from, &Cancel::default()).unwrap());
        while !adding.is_finished() {
            for entry in fs::read_dir(setup.place()).unwrap().flatten() {
                assert!(!entry.file_name().to_string_lossy().starts_with('.'), "伺服器會載入複製到一半的");
            }
        }
    });
    assert!(setup.place().join("資料夾/z/799.txt").is_file());
    // 函式常常叫 `aux`，在 zip 裡沒有關係。
    setup.add("保留名稱.zip", &[("pack.mcmeta", good.as_bytes()), ("data/x/function/aux.mcfunction", b"say 1")]).unwrap();
    let broken = setup.dir.path().join("壞的.zip");
    fs::write(&broken, [b"Rar!".as_slice(), &[7; 500]].concat()).unwrap();
    let reason = add(&setup.folder, &setup.config, &broken, &Cancel::default()).unwrap_err().to_string();
    assert!(reason.contains("重新下載") && !reason.contains("Zip"), "{reason}");
}
