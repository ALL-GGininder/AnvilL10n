//! 安裝、重新安裝、清理。下載用本機的假伺服器，經過真正的 WinHTTP。

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Child, Stdio};
use std::sync::Mutex;
use std::thread;

use anvilkit_component::{ComponentError, Home, InstallError, Installed, Installer, Kind, Lock, Mode, Source, clean, previous};
use anvilkit_core::{BuildOptions, Item, build_item};
use fake_component::{Package, sha256, write_zip};
use tempfile::TempDir;

fn lock(version: &str) -> Lock {
    Lock {
        name: "anvill10n".into(),
        version: version.into(),
        protocol: 1,
        url: String::new(),
        sha256: String::new(),
        size: 0,
    }
}

/// 計畫 5.2 的範例，指令要和標準答案逐字相同。
fn generator_works() {
    let item: Item = serde_json::from_value(serde_json::json!({
        "id": "minecraft:iron_sword",
        "custom_name": {"text": "王者之劍", "color": "gold", "italic": false},
        "enchantments": {"minecraft:sharpness": 5},
        "base_stats": {"attack_damage": 7},
    }))
    .unwrap();
    let built = build_item(&item, "26.4.1", &BuildOptions::default()).unwrap();
    assert_eq!(
        built.command,
        r#"/give @p iron_sword[custom_name={text:"王者之劍",color:"gold",italic:false},enchantments={sharpness:5},attribute_modifiers=[{type:"attack_damage",id:"base_attack_damage",amount:6,operation:"add_value",slot:"mainhand"},{type:"attack_speed",id:"base_attack_speed",amount:-2.4,operation:"add_value",slot:"mainhand"}]]"#
    );
}

struct Place {
    dir: TempDir,
    home: Home,
}

impl Place {
    fn new() -> Self {
        let dir = tempfile::Builder::new().prefix("元件 測試").tempdir().unwrap();
        let home = Home::at(dir.path().join("home"));
        Self { dir, home }
    }

    fn install_folder(&self, package: &Package, lock: &Lock) -> Result<(), InstallError> {
        let folder = self.dir.path().join("來源");
        let _ = fs::remove_dir_all(&folder);
        package.write_folder(&folder);
        Installer::new(&self.home, lock, &|_, _| {}).install(Source::Local(&folder))
    }

    /// 正式的資料夾不存在，暫存的東西也沒有留下；產生器照常。
    fn assert_nothing_installed(&self, lock: &Lock) {
        generator_works();
        assert_eq!(Installed::find(&self.home, lock).unwrap_err(), ComponentError::NotInstalled);
        assert_eq!(self.leftovers(), Vec::<String>::new());
    }

    fn leftovers(&self) -> Vec<String> {
        let names = fs::read_dir(self.home.path().join("components")).into_iter().flatten().flatten();
        names.map(|e| e.file_name().into_string().unwrap()).filter(|n| n.starts_with('.') && n != ".lock").collect()
    }

    fn versions(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(self.home.path().join("components/anvill10n"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

fn files(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, at: &Path, found: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(at).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, found);
            } else {
                let name = path.strip_prefix(root).unwrap().to_str().unwrap().replace('\\', "/");
                found.insert(name, fs::read(path).unwrap());
            }
        }
    }
    let mut found = BTreeMap::new();
    walk(root, root, &mut found);
    found
}

/// 只回答一次的 HTTP 伺服器，回傳網址。`claimed` 是標頭說的長度。
fn serve(status: &'static str, body: Vec<u8>, claimed: usize) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/files/anvill10n.zip?v=1", listener.local_addr().unwrap());
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut first = String::new();
        let mut lines = BufReader::new(stream.try_clone().unwrap());
        lines.read_line(&mut first).unwrap();
        assert!(first.starts_with("GET /files/anvill10n.zip?v=1 "), "{first}");
        let mut line = String::new();
        while lines.read_line(&mut line).unwrap() > 2 {
            line.clear();
        }
        let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {claimed}\r\nConnection: close\r\n\r\n");
        let _ = stream.write_all(&body);
    });
    url
}

fn zipped(package: &Package, prefix: &str) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    package.write_zip(&dir.path().join("a.zip"), prefix);
    fs::read(dir.path().join("a.zip")).unwrap()
}

fn lock_for(zip: &[u8], url: String) -> Lock {
    Lock { url, sha256: sha256(zip), size: zip.len() as u64, ..lock("1.0.0") }
}

fn download(place: &Place, lock: &Lock) -> Result<(), InstallError> {
    Installer::new(&place.home, lock, &|_, _| {}).install(Source::Download)
}

#[test]
fn installs_from_a_folder() {
    let place = Place::new();
    let mut package = Package::inert("1.0.0", 1);
    place.install_folder(&package, &lock("1.0.0")).unwrap();
    let found = Installed::find(&place.home, &lock("1.0.0")).unwrap();
    package.files.insert("component.json".into(), package.manifest.to_string().into_bytes());
    assert_eq!(files(&found.dir), package.files);
    assert_eq!(place.leftovers(), Vec::<String>::new());
}

#[test]
fn installs_from_a_local_zip() {
    let place = Place::new();
    let path = place.dir.path().join("元件 1.zip");
    let mut package = Package::inert("1.0.0", 1);
    package.write_zip(&path, "anvill10n/");
    let (home, lock) = (&place.home, &lock("1.0.0"));
    let installer = Installer::new(home, lock, &|_, _| {});
    installer.install(Source::Local(&path)).unwrap();
    package.files.insert("component.json".into(), package.manifest.to_string().into_bytes());
    assert_eq!(files(&Installed::find(home, lock).unwrap().dir), package.files);
    assert_eq!(place.leftovers(), Vec::<String>::new());

    let error = installer.install(Source::Local(&place.dir.path().join("不見了.zip"))).unwrap_err().to_string();
    assert!(error.contains("打不開") && error.contains("不見了.zip"), "{error}");
    fs::write(&path, "不是壓縮檔").unwrap();
    assert!(installer.install(Source::Local(&path)).unwrap_err().to_string().contains("壓縮檔損壞"));
    // 裝好的那一份沒有受影響。
    assert_eq!(files(&Installed::find(home, lock).unwrap().dir), package.files);
}

/// 發佈版只收發佈的那一個 zip：別的版本、被改過、只下載一半、資料夾都不行。
#[test]
fn a_release_only_accepts_the_published_zip() {
    let place = Place::new();
    let package = Package::inert("1.0.0", 1);
    let zip = zipped(&package, "");
    let lock = lock_for(&zip, "https://example.invalid/v1.0.0/anvill10n-component-1.0.0.zip".into());
    let installer = Installer::new(&place.home, &lock, &|_, _| {});
    let path = place.dir.path().join("下載的.zip");
    let mut changed = zip.clone();
    changed[100] ^= 1;
    // 內容一樣、只是重新壓縮的也不算，因為無法確認是誰做的。
    for bytes in [zipped(&package, "anvill10n/"), changed, zip[..zip.len() / 2].to_vec()] {
        fs::write(&path, bytes).unwrap();
        let error = installer.install(Source::Local(&path)).unwrap_err().to_string();
        assert!(error.contains("「下載的.zip」") && error.contains("「anvill10n-component-1.0.0.zip」"), "{error}");
        place.assert_nothing_installed(&lock);
    }
    let folder = place.dir.path().join("資料夾");
    package.write_folder(&folder);
    installer.install(Source::Local(&folder)).unwrap_err();
    place.assert_nothing_installed(&lock);

    fs::write(&path, &zip).unwrap();
    installer.install(Source::Local(&path)).unwrap();
    Installed::find(&place.home, &lock).unwrap();
}

/// GitHub 的發佈檔案會轉到另一個網址。
#[test]
fn follows_a_redirect() {
    let place = Place::new();
    let zip = zipped(&Package::inert("1.0.0", 1), "");
    let target = serve("200 OK", zip.clone(), zip.len());
    let moved = format!("302 Found\r\nLocation: {target}");
    let lock = lock_for(&zip, serve(Box::leak(moved.into_boxed_str()), Vec::new(), 0));
    download(&place, &lock).unwrap();
    Installed::find(&place.home, &lock).unwrap();
}

#[test]
fn downloads_and_reports_progress() {
    for prefix in ["", "anvill10n/"] {
        let place = Place::new();
        let zip = zipped(&Package::inert("1.0.0", 1), prefix);
        let lock = lock_for(&zip, serve("200 OK", zip.clone(), zip.len()));
        let seen = Mutex::new(Vec::new());
        let report = |message: &str, percent: u8| seen.lock().unwrap().push((message.to_owned(), percent));
        Installer::new(&place.home, &lock, &report).install(Source::Download).unwrap();
        Installed::find(&place.home, &lock).unwrap();
        let seen = seen.into_inner().unwrap();
        assert!(seen.is_sorted_by_key(|(_, percent)| *percent), "{seen:?}");
        assert!(seen.contains(&("正在下載".into(), 70)) && seen.last().unwrap().1 == 99, "{seen:?}");
    }
}

#[test]
fn a_failed_download_installs_nothing() {
    let zip = zipped(&Package::inert("1.0.0", 1), "");
    let half = zip[..zip.len() / 2].to_vec();
    let mut changed = zip.clone();
    changed[100] ^= 1;
    let cases = [
        ("連線中斷", serve("200 OK", half.clone(), zip.len()), "下載沒有完成"),
        ("少了一段", serve("200 OK", half.clone(), half.len()), "下載沒有完成"),
        ("還沒公開", serve("404 Not Found", Vec::new(), 0), "發佈頁上找不到「anvill10n.zip?v=1」（伺服器回應 404）"),
        ("伺服器有問題", serve("503 Service Unavailable", Vec::new(), 0), "伺服器回應 503"),
        ("內容被改過", serve("200 OK", changed, zip.len()), "下載的檔案"),
        ("比預期大", serve("200 OK", [zip.clone(), vec![0; 9]].concat(), zip.len() + 9), "比預期大"),
        (
            "連不上",
            "http://127.0.0.1:9/a.zip".into(),
            "（連不上伺服器，可能被防火牆或代理伺服器擋住（12029））。請確認網路連線",
        ),
        ("沒有這個伺服器", "http://anvilkit.invalid/a.zip".into(), "（找不到伺服器，可能沒有連上網路（12007））。"),
        ("還沒有網址", String::new(), "從本機的元件壓縮檔或資料夾安裝"),
    ];
    for (name, url, expected) in cases {
        let place = Place::new();
        let lock = lock_for(&zip, url);
        let error = download(&place, &lock).unwrap_err().to_string();
        assert!(error.contains(expected), "{name}：{error}");
        place.assert_nothing_installed(&lock);
    }
}

#[test]
fn a_bad_package_installs_nothing() {
    let base = || Package::inert("1.0.0", 1);
    let mut wrong_hash = base();
    wrong_hash.files.insert("_internal/資料/說明.txt".into(), b"changed".to_vec());
    let mut missing = base();
    missing.files.remove("_internal/big.bin");
    let mut outside = base();
    outside.manifest["files"]["../../外面.txt"] = sha256(b"").into();
    let mut no_entry = base();
    no_entry.manifest["entry"] = "other.exe".into();
    let cases = [
        ("雜湊不符", wrong_hash, "說明.txt"),
        ("缺檔", missing, "缺少 _internal/big.bin"),
        ("寫到外面", outside, "不能使用"),
        ("沒有啟動檔", no_entry, "other.exe"),
        ("協定不合", Package::inert("1.0.0", 2), "協定 2"),
        ("版本不合", Package::inert("0.9.0", 1), "0.9.0"),
    ];
    for (name, package, expected) in cases {
        let place = Place::new();
        let error = place.install_folder(&package, &lock("1.0.0")).unwrap_err().to_string();
        assert!(error.contains(expected), "{name}：{error}");
        place.assert_nothing_installed(&lock("1.0.0"));

        // 下載的 zip 也一樣。
        let zip = zipped(&package, "");
        let lock = lock_for(&zip, serve("200 OK", zip.clone(), zip.len()));
        let error = download(&place, &lock).unwrap_err().to_string();
        assert!(error.contains(expected), "{name}：{error}");
        place.assert_nothing_installed(&lock);
    }
}

#[test]
fn a_damaged_zip_installs_nothing() {
    let zip = zipped(&Package::inert("1.0.0", 1), "");
    let mut inside = zip.clone();
    // 目錄還在，但其中一個檔案的內容壞了：解到一半才會發現。
    let at = zip.len() / 2;
    inside[at..at + 64].fill(0xa5);
    let empty = {
        let dir = tempfile::tempdir().unwrap();
        write_zip(&dir.path().join("a.zip"), [("readme.txt".to_owned(), &b"x"[..])]);
        fs::read(dir.path().join("a.zip")).unwrap()
    };
    for (bytes, expected) in
        [(inside, "big.bin"), (zip[..zip.len() - 200].to_vec(), "壓縮檔損壞"), (empty, "component.json")]
    {
        let place = Place::new();
        let lock = lock_for(&bytes, serve("200 OK", bytes.clone(), bytes.len()));
        let error = download(&place, &lock).unwrap_err().to_string();
        assert!(error.contains(expected), "{error}");
        place.assert_nothing_installed(&lock);
    }
}

#[test]
fn checks_the_disk_space_first() {
    let place = Place::new();
    let folder = place.dir.path().join("來源");
    Package::inert("1.0.0", 1).write_folder(&folder);
    let (home, lock) = (&place.home, &lock("1.0.0"));
    let installer = Installer { free: |_| Ok(5000), ..Installer::new(home, lock, &|_, _| {}) };
    let error = installer.install(Source::Local(&folder)).unwrap_err();
    assert!(matches!(error, InstallError::NoSpace { need: 300_000.., free: 5000 }), "{error:?}");
    assert!(error.to_string().contains("請清出空間"));
    place.assert_nothing_installed(lock);

    // 下載前就檢查，不會先下載一份才說不夠；所以這個連不上的網址不會被用到。
    let zip = zipped(&Package::inert("1.0.0", 1), "");
    let lock = lock_for(&zip, "http://127.0.0.1:9/a.zip".into());
    let installer = Installer { free: |_| Ok(5000), ..Installer::new(home, &lock, &|_, _| {}) };
    assert!(matches!(installer.install(Source::Download), Err(InstallError::NoSpace { .. })));
    place.assert_nothing_installed(&lock);
}

#[test]
fn reinstalls_when_a_file_is_gone() {
    let place = Place::new();
    let lock = lock("1.0.0");
    let package = Package::inert("1.0.0", 1);
    place.install_folder(&package, &lock).unwrap();
    let dir = place.home.component(&lock);
    fs::remove_file(dir.join("_internal/big.bin")).unwrap();
    let error = Installed::find(&place.home, &lock).unwrap_err().to_string();
    assert!(error.contains("缺少 _internal/big.bin") && error.contains("重新安裝"), "{error}");
    generator_works();

    place.install_folder(&package, &lock).unwrap();
    Installed::find(&place.home, &lock).unwrap();
    assert_eq!(place.leftovers(), Vec::<String>::new());

    // 新的那一份有問題時，原來的不動。
    let mut bad = Package::inert("1.0.0", 1);
    bad.files.insert("fake.json".into(), b"changed".to_vec());
    place.install_folder(&bad, &lock).unwrap_err();
    Installed::find(&place.home, &lock).unwrap();
}

/// 啟動元件，像 Agent 一樣一直開著。
fn running(home: &Home, lock: &Lock) -> Child {
    let installed = Installed::find(home, lock).unwrap();
    let mut child = installed
        .command(Kind::Map, Mode::Agent, &home.workspaces(), None)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.as_mut().unwrap(), r#"{{"jsonrpc":"2.0","id":1,"method":"ping"}}"#).unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.as_mut().unwrap()).read_line(&mut line).unwrap();
    assert!(line.contains("\"id\":1"), "{line}");
    child
}

#[test]
fn leaves_a_component_alone_while_an_agent_uses_it() {
    let place = Place::new();
    let lock = lock("1.0.0");
    let package = Package::new("1.0.0", 1);
    place.install_folder(&package, &lock).unwrap();
    let dir = place.home.component(&lock);
    fs::remove_file(dir.join("_internal/big.bin")).unwrap();
    let before = files(&dir);
    fs::write(dir.join("_internal/big.bin"), b"").unwrap();
    let mut agent = running(&place.home, &lock);
    fs::remove_file(dir.join("_internal/big.bin")).unwrap();

    let error = place.install_folder(&package, &lock).unwrap_err();
    assert_eq!(error, InstallError::InUse);
    assert!(error.to_string().contains("請先關閉 Agent"));
    assert_eq!(files(&dir), before);
    assert_eq!(place.leftovers(), Vec::<String>::new());

    drop(agent.stdin.take());
    agent.wait().unwrap();
    place.install_folder(&package, &lock).unwrap();
    Installed::find(&place.home, &lock).unwrap();
}

#[test]
fn start_up_removes_leftovers_and_old_versions() {
    let place = Place::new();
    for version in ["1.2.0", "1.9.0", "1.10.0", "1.11.0"] {
        place.install_folder(&Package::new(version, 1), &lock(version)).unwrap();
    }
    // 上次安裝到一半，程式被強制結束。
    let half = place.home.path().join("components/.new-1-0/ready");
    fs::create_dir_all(&half).unwrap();
    fs::write(half.join("anvill10n-component.exe"), b"half").unwrap();

    // 沒有目前這一版時，才需要說是從哪一版更新的。
    assert_eq!(previous(&place.home, &lock("1.12.0")).as_deref(), Some("1.11.0"));
    assert_eq!(previous(&place.home, &lock("1.11.0")).as_deref(), Some("1.10.0"));
    assert_eq!(previous(&Place::new().home, &lock("1.11.0")), None);

    let mut agent = running(&place.home, &lock("1.2.0"));
    let before = files(&place.home.component(&lock("1.2.0")));
    clean(&place.home, &lock("1.11.0"));
    // 1.10.0 是前一版；1.2.0 正在使用，一個檔案都不能少。
    assert_eq!(place.versions(), ["1.10.0", "1.11.0", "1.2.0"]);
    assert_eq!(files(&place.home.component(&lock("1.2.0"))), before);
    assert_eq!(place.leftovers(), Vec::<String>::new());

    drop(agent.stdin.take());
    agent.wait().unwrap();
    clean(&place.home, &lock("1.11.0"));
    assert_eq!(place.versions(), ["1.10.0", "1.11.0"]);

    // 換回舊的主程式，仍能用它自己的那一版。
    clean(&place.home, &lock("1.10.0"));
    Installed::find(&place.home, &lock("1.10.0")).unwrap();
}

#[test]
fn two_windows_cannot_install_at_once() {
    use std::os::windows::fs::OpenOptionsExt;
    let place = Place::new();
    let components = place.home.path().join("components");
    fs::create_dir_all(components.join(".new-1-0")).unwrap();
    let other =
        fs::File::options().write(true).create(true).truncate(false).share_mode(0).open(components.join(".lock"));
    let package = Package::inert("1.0.0", 1);
    assert_eq!(place.install_folder(&package, &lock("1.0.0")).unwrap_err(), InstallError::Busy);
    clean(&place.home, &lock("1.0.0"));
    assert!(components.join(".new-1-0").exists(), "不能刪掉別人安裝到一半的東西");
    drop(other);
    place.install_folder(&package, &lock("1.0.0")).unwrap();
}
