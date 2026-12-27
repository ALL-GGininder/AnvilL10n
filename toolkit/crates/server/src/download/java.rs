//! 準備合適的 Java。順序：使用者指定的 → AnvilKit 自己的 → 從遊戲啟動器複製一份 → 下載。
//!
//! 不直接執行啟動器附的：伺服器會一直占用它的檔案，啟動器要更新時刪不掉，遊戲就開不起來。

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::thread;
use std::time::{Duration, Instant};

use anvilkit_component::Home;

use crate::backup::retry;
use crate::fetch::{Cancel, FetchError, Sum, fetch, matches};
use crate::folder::hold;
use crate::mojang::{self, Needs};

/// 微軟商店版的啟動器把 Java 放在自己的資料夾裡。
const STORE: &str = "Packages/Microsoft.4297127D64EC6_8wekyb3d8bbwe/LocalCache/Local/runtime";
/// 啟動器更新 Java 時才有的資料夾，在 `windows-x64` 旁邊。
const STAGING: &str = "windows-x64_staging";
/// 同時下載幾個檔案。
const JOBS: usize = 6;
/// 啟動伺服器時，最多等別的視窗準備 Java 多久。
const TURN: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 10_000 });

/// 一個 Java 是第幾版。讀安裝資料夾的 `release`，不必執行它。
pub fn major(java: &Path) -> Option<u32> {
    // …/bin/java.exe → …/release
    let text = fs::read_to_string(java.parent()?.parent()?.join("release")).ok()?;
    let version = text.lines().find_map(|line| line.strip_prefix("JAVA_VERSION="))?.trim().trim_matches('"');
    // 8 以前寫成 1.8。
    let version = version.strip_prefix("1.").unwrap_or(version);
    version.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

fn exe(root: &Path) -> PathBuf {
    root.join("bin").join("java.exe")
}

fn own(home: &Home, component: &str) -> PathBuf {
    home.path().join("java").join(component)
}

fn usable(java: &Path, needs: &Needs) -> bool {
    java.is_file() && major(java).is_some_and(|major| major >= needs.major_version)
}

/// 啟動器放 Java 的地方：`<根>/<名稱>/windows-x64/<名稱>`。
fn launcher(component: &str, local: Option<&OsStr>, roaming: Option<&OsStr>) -> Vec<PathBuf> {
    let roots = [roaming.map(|dir| Path::new(dir).join(".minecraft/runtime")), local.map(|dir| Path::new(dir).join(STORE))];
    roots.into_iter().flatten().map(|root| exe(&root.join(component).join("windows-x64").join(component))).collect()
}

fn launchers(component: &str) -> Vec<PathBuf> {
    let (local, roaming) = (std::env::var_os("LOCALAPPDATA"), std::env::var_os("APPDATA"));
    launcher(component, local.as_deref(), roaming.as_deref())
}

/// 測試與開發用：代替 Java 的程式。發佈版沒有。
#[cfg(debug_assertions)]
pub const JAVA_ENV: &str = "ANVILKIT_JAVA";

/// AnvilKit 自己的，可以馬上執行。
fn mine(home: &Home, needs: &Needs) -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    if let Some(java) = std::env::var_os(JAVA_ENV) {
        return Some(java.into());
    }
    Some(exe(&own(home, &needs.component))).filter(|java| usable(java, needs))
}

/// 不必下載就能用的 Java，啟動前的檢查用。可能是啟動器附的，**要執行時用 [`ready`]**。
/// `chosen` 是使用者指定的；它的版本太舊時由啟動前的檢查說明，不會偷偷換掉。
pub fn find(home: &Home, needs: &Needs, chosen: Option<&Path>) -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    if let Some(java) = std::env::var_os(JAVA_ENV) {
        return Some(java.into());
    }
    if let Some(chosen) = chosen {
        return Some(chosen.into());
    }
    mine(home, needs).or_else(|| launchers(&needs.component).into_iter().find(|java| usable(java, needs)))
}

/// 執行伺服器用的 Java。只有啟動器附的時先複製一份，不下載；錯誤是給使用者看的原因。
pub fn ready(home: &Home, needs: &Needs, chosen: Option<&Path>) -> Result<PathBuf, String> {
    ready_from(home, needs, chosen, &launchers(&needs.component))
}

fn ready_from(home: &Home, needs: &Needs, chosen: Option<&Path>, launchers: &[PathBuf]) -> Result<PathBuf, String> {
    #[cfg(debug_assertions)]
    if let Some(java) = std::env::var_os(JAVA_ENV) {
        return Ok(java.into());
    }
    if let Some(java) = chosen.map(Into::into).or_else(|| mine(home, needs)) {
        return Ok(java);
    }
    if !launchers.iter().any(|java| usable(java, needs)) {
        return Err(format!("找不到 Java {}。", needs.major_version));
    }
    let begin = Instant::now();
    let failed = |e: FetchError| format!("不能準備 Java：{e}");
    let waiting = || if begin.elapsed() > TURN { Err("別的視窗正在準備 Java，請稍後再啟動。".into()) } else { Ok(()) };
    let _turn = turn(home, needs, waiting, |e| failed(FetchError::Disk(e)))?;
    if let Some(java) = mine(home, needs) {
        return Ok(java);
    }
    copy(home, needs, launchers, &Cancel::default()).map_err(failed)?.ok_or_else(|| {
        "Minecraft 啟動器的 Java 不完整，可能正在更新。請等遊戲開好之後再啟動伺服器，或到「設定」指定別的 Java。".into()
    })
}

/// 同一種 Java 一次只有一個程式在準備，兩邊寫進同一個檔案會壞掉。`waiting` 的錯誤是不等了。
fn turn<E>(
    home: &Home, needs: &Needs, waiting: impl Fn() -> Result<(), E>, disk: impl Fn(io::Error) -> E,
) -> Result<File, E> {
    fs::create_dir_all(home.path().join("java")).map_err(&disk)?;
    loop {
        waiting()?;
        match hold(&own(home, &needs.component).with_extension("lock")).map_err(&disk)? {
            Some(held) => return Ok(held),
            None => thread::sleep(Duration::from_millis(100)),
        }
    }
}

/// 把做好的換成正式的名稱。
fn put(done: &Path, to: &Path) -> Result<PathBuf, FetchError> {
    if to.exists() {
        fs::remove_dir_all(to).map_err(FetchError::Disk)?;
    }
    retry(|| fs::rename(done, to)).map_err(FetchError::Disk)?;
    Ok(exe(to))
}

/// 從啟動器複製一份成自己的；沒有完整的可以複製時是 `None`。
fn copy(home: &Home, needs: &Needs, launchers: &[PathBuf], cancel: &Cancel) -> Result<Option<PathBuf>, FetchError> {
    let to = own(home, &needs.component);
    let part = to.with_extension("copy");
    for java in launchers.iter().filter(|java| usable(java, needs)) {
        // …/<名稱>/bin/java.exe → …/<名稱>
        let Some(from) = java.parent().and_then(Path::parent) else { continue };
        // 上次沒做完的可能是別的版本，不能混在一起。
        if part.exists() {
            fs::remove_dir_all(&part).map_err(FetchError::Disk)?;
        }
        if copy_whole(from, &part, cancel)? {
            return put(&part, &to).map(Some);
        }
    }
    let _ = fs::remove_dir_all(&part);
    Ok(None)
}

/// 照啟動器的清單複製並核對。`false` 是內容不完整，或複製時啟動器正在更新。
///
/// 清單是旁邊的 `<名稱>.sha1`，一行一個檔案：`路徑 /#// 雜湊 時間`。程式庫沒有雜湊，
/// 所以另外看更新用的暫存資料夾在不在，以及清單有沒有改變。
fn copy_whole(from: &Path, to: &Path, cancel: &Cancel) -> Result<bool, FetchError> {
    let list = from.with_extension("sha1");
    let updating = || from.parent().is_some_and(|place| place.with_file_name(STAGING).exists());
    let Ok(text) = fs::read_to_string(&list) else { return Ok(false) };
    if updating() {
        return Ok(false);
    }
    let mut files = 0;
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        cancel.check()?;
        let Some((path, rest)) = line.split_once(" /#// ") else { return Ok(false) };
        let path = Path::new(path);
        if !path.components().all(|part| matches!(part, Component::Normal(_))) {
            return Ok(false);
        }
        let (source, target) = (from.join(path), to.join(path));
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(FetchError::Disk)?;
        }
        if !source.is_file() {
            return Ok(false);
        }
        if let Err(e) = fs::copy(&source, &target) {
            // 複製到一半被啟動器刪掉，不是這台電腦的磁碟有問題。
            return if source.is_file() { Err(FetchError::Disk(e)) } else { Ok(false) };
        }
        // 沒有雜湊時，中間空著，後面只剩時間。
        let sum = rest.split(' ').next().unwrap_or_default();
        if !sum.is_empty() && !matches(&target, &Sum::Sha1(sum.into())).map_err(FetchError::Disk)? {
            return Ok(false);
        }
        files += 1;
    }
    Ok(files > 0 && exe(to).is_file() && !updating() && fs::read_to_string(&list).is_ok_and(|now| now == text))
}

/// 還沒有自己的 Java 時準備一份：啟動器有就複製，沒有才下載。
pub fn prepare(
    home: &Home, needs: &Needs, cancel: &Cancel, progress: &(dyn Fn(u64, u64) + Sync),
) -> Result<PathBuf, FetchError> {
    if let Some(java) = mine(home, needs) {
        return Ok(java);
    }
    {
        let _turn = turn(home, needs, || cancel.check(), FetchError::Disk)?;
        if let Some(java) = mine(home, needs) {
            return Ok(java);
        }
        if let Some(java) = copy(home, needs, &launchers(&needs.component), cancel)? {
            return Ok(java);
        }
    }
    install(home, needs, cancel, progress)
}

/// 從 Mojang 下載。做完才換成正式的名稱，所以中途停止時不會留下不完整的 Java。
/// `progress` 收到（已經下載, 全部）的位元組。
pub fn install(
    home: &Home, needs: &Needs, cancel: &Cancel, progress: &(dyn Fn(u64, u64) + Sync),
) -> Result<PathBuf, FetchError> {
    let files = mojang::java(&needs.component, cancel)?;
    let total = files.iter().map(|file| file.remote.size).sum();
    let to = own(home, &needs.component);
    let _turn = turn(home, needs, || cancel.check(), FetchError::Disk)?;
    if usable(&exe(&to), needs) {
        return Ok(exe(&to));
    }
    // 沒做完的留著，下次只下載還沒有的。
    let part = to.with_extension("part");
    let (queue, done) = (Mutex::new(files.into_iter().collect::<VecDeque<_>>()), AtomicU64::new(0));
    let failed: Mutex<Option<FetchError>> = Mutex::new(None);
    progress(0, total);
    thread::scope(|scope| {
        for _ in 0..JOBS {
            scope.spawn(|| {
                while let Some(file) = { queue.lock().ok().and_then(|mut queue| queue.pop_front()) } {
                    match fetch(&file.remote, &part.join(&file.path), cancel, &|_| {}) {
                        Ok(()) => progress(done.fetch_add(file.remote.size, Relaxed) + file.remote.size, total),
                        Err(e) => {
                            // 一個失敗，其他的也不用下載了。
                            if let Ok(mut queue) = queue.lock() {
                                queue.clear();
                            }
                            if let Ok(mut failed) = failed.lock() {
                                failed.get_or_insert(e);
                            }
                        }
                    }
                }
            });
        }
    });
    if let Some(e) = failed.into_inner().ok().flatten() {
        return Err(e);
    }
    put(&part, &to)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake(root: &Path, version: &str) -> PathBuf {
        fs::create_dir_all(root.join("bin")).unwrap();
        fs::write(root.join("bin/java.exe"), "").unwrap();
        fs::write(root.join("release"), format!("IMPLEMENTOR=\"x\"\r\nJAVA_VERSION=\"{version}\"\r\n")).unwrap();
        exe(root)
    }

    #[test]
    fn versions_are_read_from_the_release_file() {
        let dir = tempfile::tempdir().unwrap();
        for (text, expected) in [("21.0.7", 21), ("25", 25), ("1.8.0_402", 8), ("26-ea", 26)] {
            assert_eq!(major(&fake(&dir.path().join(text), text)), Some(expected));
        }
        assert_eq!(major(&fake(&dir.path().join("x"), "x")), None);
        assert_eq!(major(&dir.path().join("none/bin/java.exe")), None);
    }

    /// 假的啟動器：`<根>/<名稱>/windows-x64/<名稱>`，旁邊有清單。
    fn fake_launcher(root: &Path, version: &str) -> PathBuf {
        let java = fake(&root.join("test-only-runtime/windows-x64/test-only-runtime"), version);
        let home = java.parent().unwrap().parent().unwrap();
        fs::create_dir_all(home.join("lib/a")).unwrap();
        fs::write(home.join("lib/a/b.txt"), "abc").unwrap();
        let list = "bin/java.exe /#//  17\nrelease /#//  17\nlib/a/b.txt /#// a9993e364706816aba3e25717850c26c9cd0d89d 17\n";
        fs::write(home.with_extension("sha1"), list).unwrap();
        java
    }

    #[test]
    fn the_launchers_java_is_copied_before_it_runs() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home"));
        let needs = Needs { component: "test-only-runtime".into(), major_version: 21 };
        let ready = |launchers: &[PathBuf]| ready_from(&home, &needs, None, launchers);
        assert_eq!(ready(&[]), Err("找不到 Java 21。".into()));
        let old = fake_launcher(&dir.path().join("old"), "17.0.1");
        assert_eq!(ready(&[old.clone()]), Err("找不到 Java 21。".into()), "太舊的不複製");

        let java = fake_launcher(&dir.path().join("new"), "21.0.7");
        let mine = exe(&own(&home, &needs.component));
        // 上次做到一半留下的不能混進來。
        let part = own(&home, &needs.component).with_extension("copy");
        fs::create_dir_all(&part).unwrap();
        fs::write(part.join("old.dll"), "").unwrap();
        assert_eq!(ready(&[old, java.clone()]), Ok(mine.clone()));
        let copied = own(&home, &needs.component);
        assert_eq!(fs::read(copied.join("lib/a/b.txt")).unwrap(), b"abc");
        assert!(!copied.join("old.dll").exists() && !part.exists());
        // 之後一直用自己的，啟動器的不見了也沒關係。
        fs::remove_dir_all(dir.path().join("new")).unwrap();
        assert_eq!((ready(&[java]), find(&home, &needs, None)), (Ok(mine.clone()), Some(mine)));
        let chosen = Path::new("使用者/選的.exe");
        assert_eq!(ready_from(&home, &needs, Some(chosen), &[]), Ok(chosen.into()));
    }

    #[test]
    fn the_reason_is_clear_when_another_window_is_busy() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home"));
        let needs = Needs { component: "test-only-runtime".into(), major_version: 21 };
        let java = fake_launcher(dir.path(), "21.0.7");
        let busy = turn(&home, &needs, || Ok(()), FetchError::Disk).unwrap();
        let reason = "別的視窗正在準備 Java，請稍後再啟動。";
        assert_eq!(ready_from(&home, &needs, None, &[java.clone()]), Err(reason.into()));
        drop(busy);
        assert!(ready_from(&home, &needs, None, &[java]).is_ok());
    }

    #[test]
    fn a_half_updated_launcher_java_is_never_copied() {
        let needs = Needs { component: "test-only-runtime".into(), major_version: 21 };
        let breaks: [(&str, &dyn Fn(&Path)); 7] = [
            ("少一個檔案", &|java| fs::remove_file(java.join("lib/a/b.txt")).unwrap()),
            ("內容不同", &|java| fs::write(java.join("lib/a/b.txt"), "abd").unwrap()),
            ("正在更新", &|java| fs::create_dir_all(java.parent().unwrap().with_file_name(STAGING)).unwrap()),
            ("沒有清單", &|java| fs::remove_file(java.with_extension("sha1")).unwrap()),
            ("空的清單", &|java| fs::write(java.with_extension("sha1"), "").unwrap()),
            ("看不懂的清單", &|java| fs::write(java.with_extension("sha1"), "bin/java.exe").unwrap()),
            ("跑到外面", &|java| {
                fs::write(java.with_file_name("x"), "").unwrap();
                fs::write(java.with_extension("sha1"), "bin/java.exe /#//  1\n../x /#//  1\n").unwrap();
            }),
        ];
        for (what, damage) in breaks {
            let dir = tempfile::tempdir().unwrap();
            let home = Home::at(dir.path().join("home"));
            let java = fake_launcher(dir.path(), "21.0.7");
            damage(java.parent().unwrap().parent().unwrap());
            let error = ready_from(&home, &needs, None, &[java.clone()]).unwrap_err();
            assert!(error.contains("可能正在更新"), "{what}：{error}");
            let left: Vec<_> = fs::read_dir(home.path().join("java")).unwrap().map(|entry| entry.unwrap().file_name()).collect();
            assert_eq!(left, ["test-only-runtime.lock"], "{what}：留下了不完整的 Java");
        }
    }

    #[test]
    fn our_own_java_is_used_when_nothing_is_chosen() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        let needs = Needs { component: "test-only-runtime".into(), major_version: 21 };
        assert_eq!(find(&home, &needs, None), None);
        let old = fake(&own(&home, &needs.component), "17.0.1");
        assert_eq!(find(&home, &needs, None), None, "太舊的不能用");
        assert_eq!(find(&home, &needs, Some(&old)), Some(old), "使用者指定的照樣傳回，由檢查說明");
        let own = fake(&own(&home, &needs.component), "21.0.7");
        assert_eq!(find(&home, &needs, None), Some(own));

        let paths = launcher("java-runtime-delta", Some("L".as_ref()), Some("R".as_ref()));
        assert_eq!(paths.len(), 2);
        assert!(paths[0].starts_with("R/.minecraft/runtime/java-runtime-delta") && paths[1].starts_with("L/Packages"));
        assert!(paths.iter().all(|path| path.ends_with("windows-x64/java-runtime-delta/bin/java.exe")));
    }
}
