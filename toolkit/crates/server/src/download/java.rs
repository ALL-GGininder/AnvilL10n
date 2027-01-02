//! 準備合適的 Java。順序：使用者指定的 → AnvilKit 自己的 → 從遊戲啟動器複製一份 → 下載。
//!
//! 不直接執行啟動器附的：伺服器會一直占用它的檔案，啟動器要更新時刪不掉，遊戲就開不起來。

use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::ptr::null;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::thread;
use std::time::{Duration, Instant};

use anvilkit_component::Home;
use windows_sys::Win32::Globalization::{CP_ACP, CP_UTF8, GetACP, WC_NO_BEST_FIT_CHARS, WideCharToMultiByte};

use crate::backup::retry;
use crate::fetch::{Cancel, FetchError, Sum, fetch, matches};
use crate::folder::{hold, read_json, write_json};
use crate::mojang::{self, Needs};

/// 微軟商店版的啟動器把 Java 放在自己的資料夾裡。
const STORE: &str = "Packages/Microsoft.4297127D64EC6_8wekyb3d8bbwe/LocalCache/Local/runtime";
/// 啟動器更新 Java 時才有的資料夾，在 `windows-x64` 旁邊。
const STAGING: &str = "windows-x64_staging";
/// 我們自己的 Java 裡，記下每個檔案多大的清單。
const LIST: &str = "anvilkit-files.json";
/// 同時下載幾個檔案。
const JOBS: usize = 6;
/// 啟動伺服器時，最多等別的視窗準備 Java 多久。
const TURN: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 10_000 });

/// Windows 最多只能在這麼多個字的資料夾裡執行程式。
const DEEPEST: usize = 258;

/// 能不能在這個資料夾執行伺服器。錯誤是給使用者看的原因。
pub fn runs_in(files: &Path) -> Result<(), String> {
    let length = files.as_os_str().encode_wide().count();
    if length > DEEPEST {
        return Err(format!("伺服器的路徑太長了（{length} 個字），Windows 只能在 {DEEPEST} 個字以內的資料夾執行程式。請用比較短的位置。"));
    }
    match files.to_string_lossy().chars().find(|c| *c > '\u{ffff}') {
        // Java 找裡面的 jar 時會認錯這種字。
        Some(c) => Err(format!("伺服器的路徑有「{c}」這種符號，Java 讀不到裡面的檔案。請改掉資料夾的名稱，或用別的位置。")),
        None => Ok(()),
    }
}

/// 能不能執行放在這裡的 Java：它用 Windows 的系統編碼找自己的檔案和讀參數，那個編碼沒有的字都不行。
/// 例如繁體中文的 Windows 上，使用者名稱有 `ü` 或韓文。
pub fn runs_from(place: &Path) -> Result<(), String> {
    let known = |c: &char| {
        let (mut unit, mut replaced) = ([0; 2], 0);
        let text = c.encode_utf16(&mut unit);
        // SAFETY: 只讀 `text`；沒有給放結果的地方，只問有沒有字被換掉。
        unsafe {
            GetACP() == CP_UTF8
                || (WideCharToMultiByte(CP_ACP, WC_NO_BEST_FIT_CHARS, text.as_ptr(), text.len() as i32, std::ptr::null_mut(), 0, null(), &mut replaced) > 0 && replaced == 0)
        }
    };
    match place.to_string_lossy().chars().find(|c| !c.is_ascii() && !known(c)) {
        Some(c) => Err(format!(
            "「{}」有 Java 讀不懂的字「{c}」，放在這裡的 Java 開不起來。這通常是 Windows 的使用者名稱。請用名稱沒有這種字的 Windows 帳號，或把環境變數 ANVILKIT_HOME 設成只有英文的資料夾，再重新開啟 AnvilKit。",
            place.display()
        )),
        None => Ok(()),
    }
}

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

/// 檔案的路徑（用 `/` 分隔）和大小。
type Sizes = BTreeMap<String, u64>;

/// 檔案都在，大小也對：防毒或清理軟體刪掉一個，Java 就開不起來。沒有清單的是以前裝的，看不出來。
fn whole(root: &Path) -> bool {
    let same = |(path, size): (&String, &u64)| fs::metadata(root.join(path)).is_ok_and(|now| now.is_file() && now.len() == *size);
    match read_json::<Sizes>(&root.join(LIST)) {
        Ok(Some(all)) => all.iter().all(same),
        Ok(None) => true,
        Err(_) => false,
    }
}

/// 我們自己裝好、沒有少檔案的那一份。
fn installed(home: &Home, needs: &Needs) -> Option<PathBuf> {
    let root = own(home, &needs.component);
    Some(exe(&root)).filter(|java| usable(java, needs) && whole(&root))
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
    installed(home, needs)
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
    // 啟動器的少了檔案時不能複製；當成沒有，畫面才會有「下載」可以按。
    let there = |java: &PathBuf| usable(java, needs) && listed(java).is_some_and(|all| all.iter().all(|(path, _)| path.is_file()));
    mine(home, needs).or_else(|| launchers(&needs.component).into_iter().find(there))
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
///
/// 先拿，拿不到才問要不要再等：磁碟很慢時，還沒拿過就可能過了時限，那時並沒有別人占著。
fn turn<E>(
    home: &Home, needs: &Needs, waiting: impl Fn() -> Result<(), E>, disk: impl Fn(io::Error) -> E,
) -> Result<File, E> {
    fs::create_dir_all(home.path().join("java")).map_err(&disk)?;
    loop {
        if let Some(held) = hold(&own(home, &needs.component).with_extension("lock")).map_err(&disk)? {
            return Ok(held);
        }
        waiting()?;
        thread::sleep(Duration::from_millis(100));
    }
}

/// 把做好的換成正式的名稱。原來那一份少了檔案，但是可能還有伺服器正在用它：
/// 直接刪會刪掉一半，所以先整個改名，改不動就不換。
fn put(done: &Path, to: &Path) -> Result<PathBuf, FetchError> {
    let old = to.with_extension("old");
    if old.exists() {
        fs::remove_dir_all(&old).map_err(FetchError::Disk)?;
    }
    if to.exists() {
        let busy = |e: io::Error| io::Error::new(e.kind(), "要換掉不完整的 Java，但是還有伺服器正在用它，請先停止全部的伺服器");
        retry(|| fs::rename(to, &old)).map_err(|e| FetchError::Disk(busy(e)))?;
    }
    retry(|| fs::rename(done, to)).map_err(FetchError::Disk)?;
    let _ = fs::remove_dir_all(old);
    Ok(exe(to))
}

/// 從啟動器複製一份成自己的；沒有完整的可以複製時是 `None`。
fn copy(home: &Home, needs: &Needs, launchers: &[PathBuf], cancel: &Cancel) -> Result<Option<PathBuf>, FetchError> {
    let to = own(home, &needs.component);
    let part = to.with_extension("copy");
    let copied = || {
        for java in launchers.iter().filter(|java| usable(java, needs)) {
            // 上次沒做完的可能是別的版本，不能混在一起。
            if part.exists() {
                fs::remove_dir_all(&part).map_err(FetchError::Disk)?;
            }
            if copy_whole(java, &part, cancel)? {
                return put(&part, &to).map(Some);
            }
        }
        Ok(None)
    };
    let done = copied();
    if !matches!(done, Ok(Some(_))) {
        // 取消或失敗時不留下一百多 MB。
        let _ = fs::remove_dir_all(&part);
    }
    done
}

/// 啟動器附的 Java 有哪些檔案，以及各自的雜湊；程式和程式庫沒有雜湊，是空的。看不懂清單，或正在更新時是 `None`。
///
/// 清單是旁邊的 `<名稱>.sha1`，一行一個檔案：`路徑 /#// 雜湊 時間`。
fn listed(java: &Path) -> Option<Vec<(PathBuf, String)>> {
    // …/<名稱>/bin/java.exe → …/<名稱>
    let root = java.parent()?.parent()?;
    if root.parent()?.with_file_name(STAGING).exists() {
        return None;
    }
    let text = fs::read_to_string(root.with_extension("sha1")).ok()?;
    let one = |line: &str| {
        let (path, rest) = line.split_once(" /#// ")?;
        let inside = Path::new(path).components().all(|part| matches!(part, Component::Normal(_)));
        // 沒有雜湊時，中間空著，後面只剩時間。
        inside.then(|| (root.join(path), rest.split(' ').next().unwrap_or_default().to_owned()))
    };
    let all: Vec<_> = text.lines().filter(|line| !line.trim().is_empty()).map(one).collect::<Option<_>>()?;
    (!all.is_empty()).then_some(all)
}

/// 程式和程式庫沒有雜湊，只能看有沒有它自己說的那麼長：更新到一半或磁碟壞掉時會比較短。
/// 不是 Windows 的程式就看不出來。
fn is_cut(bytes: &[u8]) -> bool {
    let number = |at: usize, size: usize| {
        let bytes = bytes.get(at..at.checked_add(size)?)?;
        Some(bytes.iter().rev().fold(0, |all, byte| all << 8 | usize::from(*byte)))
    };
    // 開頭指到檔頭，檔頭後面是每一段的表：各有多長、從哪裡開始。
    let needed = || {
        let head = number(0x3c, 4)?;
        let (count, optional) = (number(head + 6, 2)?, number(head + 20, 2)?);
        let ends = (0..count).map(|at| head + 24 + optional + at * 40).map(|at| Some(number(at + 16, 4)? + number(at + 20, 4)?));
        ends.collect::<Option<Vec<_>>>().map(|ends| ends.into_iter().max().unwrap_or(0))
    };
    bytes.starts_with(b"MZ") && needed().is_none_or(|needed| bytes.len() < needed)
}

/// 照啟動器的清單複製並核對。`false` 是內容不完整，或複製時啟動器正在更新。
fn copy_whole(java: &Path, to: &Path, cancel: &Cancel) -> Result<bool, FetchError> {
    let (Some(all), Some(root)) = (listed(java), java.parent().and_then(Path::parent)) else { return Ok(false) };
    let mut sizes = Sizes::new();
    for (source, sum) in &all {
        cancel.check()?;
        let Ok(path) = source.strip_prefix(root) else { return Ok(false) };
        let target = to.join(path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(FetchError::Disk)?;
        }
        if !source.is_file() {
            return Ok(false);
        }
        let size = match fs::copy(source, &target) {
            Ok(size) => size,
            // 複製到一半被啟動器刪掉，不是這台電腦的磁碟有問題。
            Err(e) => return if source.is_file() { Err(FetchError::Disk(e)) } else { Ok(false) },
        };
        let library = path.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("dll"));
        let good = if !sum.is_empty() {
            matches(&target, &Sum::Sha1(sum.clone())).map_err(FetchError::Disk)?
        } else {
            !(library && size == 0) && !is_cut(&fs::read(&target).map_err(FetchError::Disk)?)
        };
        if !good {
            return Ok(false);
        }
        sizes.insert(path.to_string_lossy().replace('\\', "/"), size);
    }
    write_json(&to.join(LIST), &sizes).map_err(FetchError::Disk)?;
    Ok(exe(to).is_file() && listed(java).is_some_and(|now| now == all))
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
    if let Some(java) = installed(home, needs) {
        return Ok(java);
    }
    // 沒做完的留著，下次只下載還沒有的。
    let part = to.with_extension("part");
    let names: Vec<String> = files.iter().map(|file| file.path.clone()).collect();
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
    let size = |name: String| fs::metadata(part.join(&name)).map(|now| (name, now.len()));
    let sizes = names.into_iter().map(size).collect::<io::Result<Sizes>>();
    sizes.and_then(|sizes| keep_only(&part, &part, &sizes).and_then(|()| write_json(&part.join(LIST), &sizes))).map_err(FetchError::Disk)?;
    put(&part, &to)
}

/// 上次沒下載完、新的清單已經沒有的檔案不能混進來。
fn keep_only(root: &Path, folder: &Path, sizes: &Sizes) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        let name = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
        if path.is_dir() {
            keep_only(root, &path, sizes)?;
        } else if !sizes.contains_key(&name) {
            fs::remove_file(path)?;
        }
    }
    Ok(())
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
    fn places_java_cannot_use_are_explained() {
        let long = |length: usize| PathBuf::from(format!("C:\\{}", "長".repeat(length - 3)));
        assert_eq!(runs_in(&long(DEEPEST)), Ok(()));
        assert!(runs_in(&long(DEEPEST + 1)).unwrap_err().contains("太長"));
        assert_eq!(runs_in(Path::new("D:/한국어 é & 100%!")), Ok(()));
        assert!(runs_in(Path::new("D:/🎮 伺服器")).unwrap_err().contains("🎮"));
        assert_eq!(runs_from(Path::new("D:/a b/AnvilKit")), Ok(()));
        // SAFETY: 只讀系統的設定。
        if unsafe { GetACP() } != CP_UTF8 {
            assert!(runs_from(Path::new("D:/😀/AnvilKit")).unwrap_err().contains("ANVILKIT_HOME"));
        }
        // SAFETY: 同上。
        if unsafe { GetACP() } == 950 {
            assert_eq!(runs_from(Path::new("D:/中文/AnvilKit")), Ok(()));
            for name in ["Jürgen", "한국어", "简体"] {
                assert!(runs_from(&Path::new("D:/").join(name)).is_err(), "{name}");
            }
        }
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

    /// 只有檔頭和一段內容的程式庫。
    fn library() -> Vec<u8> {
        let mut bytes = vec![0; 0x200];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[0x3c] = 0x40;
        bytes[0x40..0x44].copy_from_slice(b"PE\0\0");
        // 一段，長 0x100，從 0x100 開始。
        (bytes[0x46], bytes[0x58 + 17], bytes[0x58 + 21]) = (1, 1, 1);
        bytes
    }

    /// 假的啟動器：`<根>/<名稱>/windows-x64/<名稱>`，旁邊有清單。
    fn fake_launcher(root: &Path, version: &str) -> PathBuf {
        let java = fake(&root.join("test-only-runtime/windows-x64/test-only-runtime"), version);
        let home = java.parent().unwrap().parent().unwrap();
        fs::create_dir_all(home.join("lib/a")).unwrap();
        fs::write(home.join("lib/a/b.txt"), "abc").unwrap();
        fs::write(home.join("bin/jvm.dll"), library()).unwrap();
        let list = "bin/java.exe /#//  17\nbin/jvm.dll /#//  17\nrelease /#//  17\nlib/a/b.txt /#// a9993e364706816aba3e25717850c26c9cd0d89d 17\n";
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

    /// 防毒或清理軟體刪掉一個檔案，Java 就開不起來：要看得出來，再準備一次；正在用的不能換到一半。
    #[test]
    fn a_java_with_a_lost_file_is_prepared_again() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home"));
        let needs = Needs { component: "test-only-runtime".into(), major_version: 21 };
        let java = [fake_launcher(dir.path(), "21.0.7")];
        let root = own(&home, &needs.component);
        let ready = || ready_from(&home, &needs, None, &java);
        let mine = ready().unwrap();
        let damages: [&dyn Fn(); 3] = [
            &|| fs::remove_file(root.join("lib/a/b.txt")).unwrap(),
            &|| fs::write(root.join("bin/jvm.dll"), "").unwrap(),
            &|| fs::write(root.join(LIST), "壞掉").unwrap(),
        ];
        for damage in damages {
            assert_eq!(find(&home, &needs, None), Some(mine.clone()));
            damage();
            assert_eq!(find(&home, &needs, None), None, "檢查要看得到，才會有「下載」可以按");
            let busy = File::open(root.join("release")).unwrap();
            let error = ready().unwrap_err();
            assert!(error.contains("停止全部的伺服器"), "{error}");
            assert!(mine.is_file() && root.join("release").is_file(), "正在用的一個都不能少");
            drop(busy);
            assert_eq!(ready(), Ok(mine.clone()));
            assert_eq!(fs::read(root.join("lib/a/b.txt")).unwrap(), b"abc");
        }
        // 以前裝的沒有清單，照舊能用。
        fs::remove_file(root.join(LIST)).unwrap();
        assert_eq!(find(&home, &needs, None), Some(mine));
        // 取消時不留下複製到一半的。
        let cancel = Cancel::default();
        cancel.now();
        assert!(matches!(copy(&home, &needs, &java, &cancel), Err(FetchError::Cancelled)));
        let left: Vec<_> = fs::read_dir(home.path().join("java")).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        assert_eq!(left, ["test-only-runtime", "test-only-runtime.lock"]);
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
    fn a_free_turn_is_taken_even_when_time_is_up() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        let needs = Needs { component: "test-only-runtime".into(), major_version: 21 };
        // 磁碟很慢時，第一次去拿之前就過了時限。沒有人占著，不能說別的視窗正在準備。
        let held = turn(&home, &needs, || Err("時限到了"), |_| "磁碟");
        assert!(held.is_ok(), "{held:?}");
        // 真的有人占著時才放棄。
        assert_eq!(turn(&home, &needs, || Err("時限到了"), |_| "磁碟").unwrap_err(), "時限到了");
    }

    #[test]
    fn a_half_updated_launcher_java_is_never_copied() {
        let needs = Needs { component: "test-only-runtime".into(), major_version: 21 };
        let breaks: [(&str, &dyn Fn(&Path)); 9] = [
            ("少一個檔案", &|java| fs::remove_file(java.join("lib/a/b.txt")).unwrap()),
            ("程式庫是空的", &|java| fs::write(java.join("bin/jvm.dll"), "").unwrap()),
            ("程式庫少了後面", &|java| fs::write(java.join("bin/jvm.dll"), &library()[..0x1ff]).unwrap()),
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
