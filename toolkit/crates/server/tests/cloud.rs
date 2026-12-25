//! 直接上傳到 Google 的驗收（更新計畫 v6.1 的 P6-U7），用只在這台電腦開的假 Google。

mod common;
#[path = "common/google.rs"]
mod google;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anvilkit_component::Home;
use anvilkit_server::backup::{self, Saved};
use anvilkit_server::drive::Drive;
use anvilkit_server::fetch::Cancel;
use anvilkit_server::folder::{Config, Folder, Place, Servers};
use anvilkit_server::google::{Account, GOOGLE_ENV, Google, LOGIN, Trouble, account, link, unlink};
use anvilkit_server::journal;
use anvilkit_server::keeper::{Happened, What};
use anvilkit_server::uploader;
use google::{ACCESS, FakeGoogle, REFRESH, SESSION};

struct Setup {
    dir: tempfile::TempDir,
    home: Home,
    folder: Folder,
    config: Config,
    site: FakeGoogle,
}

impl Setup {
    /// 選了 Google、已經連結、有一個約 1 MB 的世界。
    fn new() -> Self {
        let setup = Self::unlinked();
        setup.link().unwrap();
        setup
    }

    fn unlinked() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home"));
        let folder = Servers::new(&home).folder("a").unwrap();
        let mut config = Config::new("甲", "1.21.11");
        config.backup.to = Place::Google;
        folder.save(&config).unwrap();
        let world = folder.files(&config).join("world/region");
        fs::create_dir_all(&world).unwrap();
        fs::write(world.join("../level.dat"), common::level(4_671)).unwrap();
        Self { dir, home, folder, config, site: FakeGoogle::open() }
    }

    fn google(&self) -> Google {
        Google::at(&self.site.url)
    }

    fn link(&self) -> Result<Account, Trouble> {
        self.link_for(LOGIN)
    }

    fn link_for(&self, limit: Duration) -> Result<Account, Trouble> {
        let google = self.google();
        link(&self.home, &google, &|url| google.browse(url), &Cancel::default(), limit)
    }

    /// 內容每次都不同，而且壓不小。
    fn save(&self, manual: bool) -> Saved {
        let mut seed = backup::book(&self.folder).saved.len() as u32 + 1;
        let noise: Vec<u8> = (0..1_000_000).map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 24) as u8
        }).collect();
        fs::write(self.folder.files(&self.config).join("world/region/r.0.0.mca"), noise).unwrap();
        self.save_as(manual, false)
    }

    fn save_as(&self, manual: bool, hold: bool) -> Saved {
        backup::save(&self.folder, &self.config, "world", manual, hold, &self.fallback(), &Cancel::default(), &|_, _| {}).unwrap()
    }

    fn fallback(&self) -> PathBuf {
        self.dir.path().join("備份")
    }

    fn work(&self) -> Result<(), Trouble> {
        uploader::work(&self.home, &self.folder, self.google(), &Cancel::default(), &|_| {})
    }

    /// 本機還在的 zip。
    fn here(&self) -> usize {
        fs::read_dir(self.fallback().join("a")).map_or(0, |all| all.count())
    }

    fn saved(&self) -> Vec<Saved> {
        backup::book(&self.folder).saved
    }

    fn reason(&self) -> String {
        uploader::look(&self.folder).1.reason.unwrap_or_default()
    }

    fn events(&self) -> Vec<Happened> {
        journal::read(&self.folder.events())
    }

    /// 真的開一個上傳的程序。
    fn process(&self) -> Child {
        let mut command = Command::new(env!("CARGO_BIN_EXE_test-keeper"));
        command.args(["server", "upload", "a"]).env("ANVILKIT_HOME", self.home.path()).env(GOOGLE_ENV, &self.site.url).spawn().unwrap()
    }
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let begin = Instant::now();
    while !done() {
        assert!(begin.elapsed() < Duration::from_secs(15), "等不到：{what}");
        sleep(Duration::from_millis(20));
    }
}

/// 第 1 條：登入的每一種結果都有說明，也都可以再試一次。
#[test]
fn every_login_result_is_explained() {
    let setup = Setup::unlinked();
    let set = |how: &'static str| setup.site.state().login = how;
    set("deny");
    assert!(setup.link().unwrap_err().to_string().contains("沒有得到你的同意"));
    set("unchecked");
    assert!(setup.link().unwrap_err().to_string().contains("沒有得到你的同意"));
    set("silent");
    let begin = Instant::now();
    assert!(setup.link_for(Duration::from_millis(300)).unwrap_err().to_string().contains("太久沒有完成"));
    // 取消時馬上回來。
    let (google, cancel) = (setup.google(), Cancel::default());
    let stop = cancel.clone();
    let open = move |_: &str| {
        stop.now();
        Ok(())
    };
    assert!(matches!(link(&setup.home, &google, &open, &cancel, LOGIN), Err(Trouble::Cancelled)));
    assert!(begin.elapsed() < Duration::from_secs(3));
    let closed = |_: &str| Err(std::io::Error::other("沒有瀏覽器"));
    assert!(link(&setup.home, &google, &closed, &Cancel::default(), LOGIN).unwrap_err().to_string().contains("不能開啟瀏覽器"));
    setup.site.state().disabled = true;
    set("");
    assert!(setup.link().unwrap_err().to_string().contains("請告訴作者"));
    setup.site.state().disabled = false;
    assert!(account(&setup.home, &google).is_none(), "沒有成功的都不能留下帳號");
    // 別的程式先連進來、`state` 不對：不理它，真的來了照樣成功。
    set("strange");
    let linked = setup.link().unwrap();
    assert_eq!((linked.email.as_str(), linked.name.as_str(), linked.revoked), ("someone@example.com", "測試 使用者", false));
    assert_eq!(account(&setup.home, &google), Some(linked));
}

/// 第 1 條的連接埠：同時登入兩次各用各的，不會互相占用。
#[test]
fn two_logins_do_not_share_a_port() {
    let setup = Setup::unlinked();
    let google = setup.google();
    let ports = std::sync::Mutex::new(vec![]);
    let open = |url: &str| {
        ports.lock().unwrap().push(url.split("redirect_uri=").nth(1).unwrap().split('&').next().unwrap().to_owned());
        Ok(())
    };
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| link(&setup.home, &google, &open, &Cancel::default(), Duration::from_millis(500)));
        }
    });
    let ports = ports.into_inner().unwrap();
    assert!(ports.len() == 2 && ports[0] != ports[1], "{ports:?}");
}

/// 第 2 條：斷線後從收到的地方接著傳，內容相同；本機只留最新一份。
#[test]
fn a_broken_upload_goes_on_from_the_same_byte() {
    let setup = Setup::new();
    let first = setup.save(false);
    let second = setup.save(true);
    setup.site.state().cut_piece = Some(2);
    setup.work().unwrap();
    let state = setup.site.state();
    // 第 2 段只收到一半，所以每份至少 4 段的檔案只多傳了一段，沒有從頭來。
    let least = 2 * (first.size.div_ceil(256 << 10)) as u32;
    assert!(state.pieces > least && state.pieces <= least + 1, "{} 段，最少 {least}", state.pieces);
    let zips: Vec<_> = state.items.values().filter(|item| item.mime.is_empty()).collect();
    assert_eq!(zips.len(), 2);
    for (item, saved) in zips.iter().zip([&first, &second]) {
        assert_eq!((item.name.as_str(), item.bytes.len() as u64), (saved.file.as_str(), saved.size));
        let folder = &state.items[&item.parents[0]];
        assert_eq!((folder.name.as_str(), state.items[&folder.parents[0]].name.as_str()), ("甲（a）", "AnvilKit 備份"));
    }
    drop(state);
    assert_eq!(setup.here(), 1);
    assert!(!first.local.unwrap().exists() && second.local.unwrap().exists());
    assert!(setup.saved().iter().all(|saved| saved.google.is_some()));
    assert!(!setup.folder.path().join("uploads.bin").exists(), "傳完就不留續傳的網址");
    // 沒有新的就什麼都不做。
    let before = setup.site.state().asked.len();
    setup.work().unwrap();
    assert_eq!(setup.site.state().asked.len(), before);
}

/// 第 2 條：續傳的網址失效就重新開始；憑證中途過期、Google 太忙都會自己再試。
#[test]
fn short_troubles_are_handled_alone() {
    let setup = Setup::new();
    setup.save(false);
    setup.site.state().expire_after = Some(2);
    setup.work().unwrap();
    assert_eq!(setup.site.count("POST /upload"), 2);
    setup.save(false);
    {
        let mut state = setup.site.state();
        state.busy = 3;
        // 現在的憑證全部失效，要再換一個。
        state.token += 10;
    }
    setup.work().unwrap();
    assert_eq!((setup.site.zips().len(), setup.reason()), (2, String::new()));
}

/// 第 2 條：做不到時說得出原因，而且本機的一份都不少。
#[test]
fn nothing_local_is_lost_when_it_cannot_upload() {
    let setup = Setup::new();
    for _ in 0..3 {
        setup.save(false);
    }
    let check = |expected: &str| {
        assert!(setup.work().is_err());
        assert!(setup.reason().contains(expected), "{expected}：{}", setup.reason());
        assert_eq!((setup.here(), uploader::waiting(&setup.folder).len()), (3, 3));
        let last = setup.events().pop().unwrap();
        assert!(last.what == What::CloudFailed && last.detail.contains(expected));
    };
    setup.site.state().full = true;
    check("空間不夠");
    let count = setup.events().len();
    check("空間不夠");
    assert_eq!(setup.events().len(), count, "同一個原因只記一次");
    setup.site.state().full = false;
    setup.site.state().busy = 1_000;
    check("太忙");
    setup.site.state().busy = 0;
    setup.site.state().disabled = true;
    check("請告訴作者");
    setup.site.state().disabled = false;
    // 沒有網路。
    let nowhere = Google::at("http://127.0.0.1:9");
    let done = uploader::work(&setup.home, &setup.folder, nowhere, &Cancel::default(), &|_| {});
    assert!(matches!(done, Err(Trouble::Offline(_))) && setup.reason().contains("連不上 Google"));
    assert_eq!(setup.here(), 3);
    // 其中一份在本機壞掉了：其他的照樣放上去，壞掉的不放、也不刪。
    let bad = setup.saved()[1].local.clone().unwrap();
    fs::write(&bad, "壞掉").unwrap();
    assert!(setup.work().is_err());
    assert!(setup.reason().contains("壞了"));
    assert_eq!(setup.site.zips().len(), 2);
    assert!(bad.exists() && setup.saved()[1].google.is_none());
}

/// 每個檔案的內容，含加密過的。
fn everything(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let (mut all, mut folders) = (vec![], vec![root.to_path_buf()]);
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap().flatten() {
            if entry.path().is_dir() {
                folders.push(entry.path());
            } else {
                all.push((entry.path(), fs::read(entry.path()).unwrap_or_default()));
            }
        }
    }
    all
}

/// 第 3 條：憑證、信箱和續傳的網址，在任何檔案和錯誤訊息裡都找不到。只要求 `drive.file` 由假網站檢查。
#[test]
fn secrets_never_reach_a_file_or_a_message() {
    let setup = Setup::new();
    setup.save(false);
    setup.save(false);
    let mut said = String::new();
    // 停在傳到一半：這時續傳的網址還存著。
    let cancel = Cancel::default();
    let stop = |percent: u64| if percent > 40 { cancel.now() };
    said += &uploader::work(&setup.home, &setup.folder, setup.google(), &cancel, &stop).unwrap_err().to_string();
    assert!(setup.folder.path().join("uploads.bin").exists());
    let look = |said: &str| {
        for secret in [REFRESH, ACCESS, SESSION, "someone@example.com", "fake-secret", "good/code"] {
            assert!(!said.contains(secret), "{said}");
            for (path, bytes) in everything(setup.dir.path()) {
                assert!(!bytes.windows(secret.len()).any(|part| part == secret.as_bytes()), "{secret} 在 {}", path.display());
            }
        }
    };
    look(&said);
    setup.site.state().linked = false;
    said += &setup.work().unwrap_err().to_string();
    said += &format!("{:?}{:?}", setup.events(), setup.link_for(Duration::ZERO));
    look(&said);
}

/// 第 4 條：只處理自己放的自動備份，而且是移到垃圾桶；手動的、別人的不動。
#[test]
fn old_automatic_copies_go_to_the_trash() {
    let mut setup = Setup::new();
    setup.config.backup.keep = 2;
    setup.folder.save(&setup.config).unwrap();
    let manual = setup.save(true);
    let autos: Vec<Saved> = (0..4).map(|_| setup.save(false)).collect();
    let own = google::Item { name: "使用者的.zip".into(), ..Default::default() };
    setup.site.state().items.insert("own".into(), own);
    setup.work().unwrap();
    let trashed: Vec<String> = setup.site.zips().into_iter().filter(|(_, trashed)| *trashed).map(|(name, _)| name).collect();
    assert_eq!(trashed, [autos[0].file.clone(), autos[1].file.clone()]);
    assert_eq!(setup.site.count("DELETE"), 0, "不直接永久刪除");
    let left: Vec<String> = setup.saved().into_iter().map(|saved| saved.file).collect();
    assert_eq!(left, [manual.file, autos[2].file.clone(), autos[3].file.clone()]);
    assert_eq!(setup.here(), 1);
    // 改回本機：雲端的都不動，也還在清單裡。
    setup.config.backup = anvilkit_server::folder::BackupPlan { keep: 1, ..Default::default() };
    setup.folder.save(&setup.config).unwrap();
    let new = setup.save(false);
    backup::prune(&setup.folder, &setup.config.backup).unwrap();
    assert_eq!(setup.site.zips().iter().filter(|(_, trashed)| *trashed).count(), 2);
    let now = setup.saved();
    assert_eq!(now.len(), 4);
    assert!(now[..3].iter().all(|saved| saved.google.is_some() && saved.local.is_none()) && new.local.unwrap().exists());
}

/// 第 10 條：Google 算的不同、或沒有說時，當成沒有傳完並重傳，本機的不刪。
#[test]
fn only_a_matching_sum_counts() {
    let setup = Setup::new();
    setup.save(false);
    setup.save(false);
    // 錯一次：同一次裡就重傳，錯的那一份進垃圾桶。
    setup.site.state().wrong_sums = 1;
    setup.work().unwrap();
    assert_eq!(setup.site.zips().iter().filter(|(_, trashed)| *trashed).count(), 1);
    assert_eq!(setup.here(), 1);
    setup.save(false);
    setup.site.state().no_sums = true;
    assert!(matches!(setup.work(), Err(Trouble::Mismatch)));
    assert_eq!((setup.here(), uploader::waiting(&setup.folder).len()), (2, 1), "沒有確認的不刪");
    setup.site.state().no_sums = false;
    setup.work().unwrap();
    assert_eq!((setup.here(), uploader::waiting(&setup.folder).len()), (1, 0));
    let good = setup.site.zips().iter().filter(|(_, trashed)| !trashed).count();
    assert_eq!(good, 3, "每份只留一個好的");
}

/// 刪本機的之前再看一次：雲端的被使用者刪掉了，就重新放上去，不刪本機的。
#[test]
fn a_copy_deleted_in_the_cloud_is_uploaded_again() {
    let setup = Setup::new();
    let first = setup.save(false);
    setup.work().unwrap();
    for item in setup.site.state().items.values_mut().filter(|item| item.mime.is_empty()) {
        item.trashed = true;
    }
    setup.save(false);
    setup.work().unwrap();
    // 第一輪發現不見了，第二輪已經補上並確認。
    assert_eq!(setup.site.zips().iter().filter(|(name, trashed)| *name == first.file && !trashed).count(), 1);
    assert!(uploader::waiting(&setup.folder).is_empty());
    assert_eq!(setup.here(), 1);
}

/// 第 11 條：中斷連結或授權被撤銷，之後的備份留在本機；雲端的不刪；重新連結後接著上傳。
#[test]
fn unlinking_keeps_everything() {
    let setup = Setup::new();
    setup.save(false);
    setup.work().unwrap();
    assert!(unlink(&setup.home, &setup.google()).unwrap());
    assert!(!setup.site.state().linked && account(&setup.home, &setup.google()).is_none());
    assert!(!setup.home.path().join("google.bin").exists());
    setup.save(false);
    setup.save(false);
    assert!(matches!(setup.work(), Err(Trouble::Unlinked)));
    assert!(setup.reason().contains("還沒有連結"));
    assert_eq!((setup.here(), setup.site.zips().len()), (3, 1));
    setup.link().unwrap();
    setup.work().unwrap();
    assert_eq!((setup.here(), setup.site.zips().len(), setup.reason()), (1, 3, String::new()));
    // 使用者在 Google 那邊移除了。
    setup.site.state().linked = false;
    setup.save(false);
    assert!(matches!(setup.work(), Err(Trouble::Revoked)));
    assert!(account(&setup.home, &setup.google()).unwrap().revoked);
    let asked = setup.site.state().asked.len();
    assert!(matches!(setup.work(), Err(Trouble::Revoked)));
    assert_eq!(setup.site.state().asked.len(), asked, "知道失效之後就不再問");
    assert_eq!(setup.here(), 2);
    setup.link().unwrap();
    setup.work().unwrap();
    assert_eq!((setup.here(), setup.site.zips().len()), (1, 4));
    // 已經失效時中斷連結也算做到；連不上時要說沒有撤銷，但這台電腦的照樣刪掉。
    setup.site.state().linked = false;
    assert!(unlink(&setup.home, &setup.google()).unwrap());
    setup.link().unwrap();
    assert!(!unlink(&setup.home, &Google::at("http://127.0.0.1:9")).unwrap());
    assert!(!setup.home.path().join("google.bin").exists());
}

/// 第 6 條：下載到一半斷線會接著下載；內容壞掉時不留下檔案。
#[test]
fn a_bad_download_is_never_used() {
    let setup = Setup::new();
    setup.save(false);
    setup.save(false);
    setup.work().unwrap();
    let old = setup.saved().remove(0);
    let (id, to) = (old.google.clone().unwrap(), setup.dir.path().join("回來/a.zip"));
    let google = setup.google();
    let drive = Drive::new(&setup.home, google);
    let get = |cancel: &Cancel, progress: &dyn Fn(u64)| drive.download(&id, &old, &to, cancel, progress);
    let left = || fs::read_dir(to.parent().unwrap()).map_or(0, |all| all.count());
    setup.site.state().broken_download = true;
    assert!(matches!(get(&Cancel::default(), &|_| {}), Err(Trouble::Mismatch)));
    setup.site.state().broken_download = false;
    let cancel = Cancel::default();
    assert!(matches!(get(&cancel, &|_| cancel.now()), Err(Trouble::Cancelled)));
    assert_eq!(left(), 0);
    setup.site.state().cut_download = true;
    get(&Cancel::default(), &|_| {}).unwrap();
    assert_eq!((left(), fs::metadata(&to).unwrap().len()), (1, old.size));
    let world = setup.folder.files(&setup.config);
    backup::restore(&to, &world, "world", setup.config.core, &Cancel::default(), &|_, _| {}, &|_| Ok(())).unwrap();
    assert!(matches!(drive.download("none", &old, &to, &Cancel::default(), &|_| {}), Err(Trouble::Missing)));
}

/// 只在雲端的先下載回本機的備份資料夾；已經有同名的檔案時不蓋掉。
#[test]
fn a_cloud_copy_comes_back_to_the_backup_folder() {
    let mut setup = Setup::new();
    setup.config.backup.folder = Some(setup.fallback().join("a"));
    setup.folder.save(&setup.config).unwrap();
    setup.save(true);
    setup.save(false);
    setup.work().unwrap();
    let old = setup.saved().remove(0);
    assert!(old.local.is_none());
    let get = || uploader::bring(&setup.home, &setup.folder, setup.google(), &old, &Cancel::default(), &|_, _| {});
    let path = get().unwrap();
    assert_eq!((path.clone(), setup.saved()[0].local.clone(), setup.here()), (setup.fallback().join("a").join(&old.file), Some(path.clone()), 2));
    fs::write(&path, "改過").unwrap();
    assert!(get().is_err() && fs::read_to_string(&path).unwrap() == "改過");
}

/// 第 5 條：上傳是自己的程序，做完才結束；叫它停就馬上停，下次從停下的地方接著傳。
#[test]
fn the_process_stops_at_once_and_goes_on_later() {
    let setup = Setup::new();
    setup.save(false);
    setup.site.state().slow = Duration::from_millis(2_000);
    let mut first = setup.process();
    wait("收到第一段", || setup.site.state().pieces >= 2);
    // 第二個看到已經有人在做，自己結束。
    assert!(setup.process().wait().unwrap().success());
    assert!(uploader::look(&setup.folder).0);
    let begin = Instant::now();
    assert!(uploader::halt(&setup.folder));
    assert!(begin.elapsed() < Duration::from_secs(4));
    first.wait().unwrap();
    assert!(!uploader::look(&setup.folder).0 && setup.site.zips().is_empty() && setup.here() == 1);
    let pieces = setup.site.state().pieces;
    setup.site.state().slow = Duration::ZERO;
    assert!(setup.process().wait().unwrap().success());
    let all = setup.saved()[0].size.div_ceil(256 << 10) as u32;
    assert!(setup.site.state().pieces - pieces < all, "不能從頭來");
    assert_eq!((setup.site.zips().len(), setup.site.count("POST /upload")), (1, 1));
}

/// 真的連到 Google，用不存在的用戶端代碼和授權：確認網址、連線方式和看懂錯誤的方法都對。
/// `cargo test -p anvilkit-server --test cloud -- --ignored`。
#[test]
#[ignore = "要網路"]
fn the_real_google_answers_as_expected() {
    let setup = Setup::new();
    let real = Google::real("fake-client", "fake-secret");
    setup.save(false);
    let done = uploader::work(&setup.home, &setup.folder, real.clone(), &Cancel::default(), &|_| {});
    assert!(matches!(&done, Err(Trouble::Setup(code)) if code == "invalid_client"), "{done:?}");
    assert_eq!(setup.here(), 1);
    assert!(unlink(&setup.home, &real).unwrap(), "不存在的授權，Google 會說 invalid_token");
}

/// 第 7 條：沒有用戶端代碼的版本不會連線，也不會登入。
#[test]
fn a_build_without_a_client_never_connects() {
    let setup = Setup::new();
    setup.save(false);
    let before = setup.site.state().asked.len();
    let mut command = Command::new(env!("CARGO_BIN_EXE_test-keeper"));
    let done = command.args(["server", "upload", "a"]).env("ANVILKIT_HOME", setup.home.path()).env(GOOGLE_ENV, "").output().unwrap();
    assert!(!done.status.success() && String::from_utf8_lossy(&done.stderr).contains("沒有直接上傳"));
    assert_eq!((setup.site.state().asked.len(), setup.here()), (before, 1));
}
