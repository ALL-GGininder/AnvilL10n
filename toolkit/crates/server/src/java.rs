//! 找到或下載合適的 Java。順序：使用者指定的 → 遊戲啟動器附的 → AnvilKit 自己下載的。

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::thread;
use std::time::Duration;

use anvilkit_component::Home;

use crate::backup::retry;
use crate::fetch::{Cancel, FetchError, fetch};
use crate::folder::hold;
use crate::mojang::{self, Needs};

/// 微軟商店版的啟動器把 Java 放在自己的資料夾裡。
const STORE: &str = "Packages/Microsoft.4297127D64EC6_8wekyb3d8bbwe/LocalCache/Local/runtime";
/// 同時下載幾個檔案。
const JOBS: usize = 6;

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

/// 啟動器放 Java 的地方：`<根>/<名稱>/windows-x64/<名稱>`。
fn launcher(component: &str, local: Option<&OsStr>, roaming: Option<&OsStr>) -> Vec<PathBuf> {
    let roots = [roaming.map(|dir| Path::new(dir).join(".minecraft/runtime")), local.map(|dir| Path::new(dir).join(STORE))];
    roots.into_iter().flatten().map(|root| exe(&root.join(component).join("windows-x64").join(component))).collect()
}

/// 測試與開發用：代替 Java 的程式。發佈版沒有。
#[cfg(debug_assertions)]
pub const JAVA_ENV: &str = "ANVILKIT_JAVA";

/// 不必下載就能用的 Java。`chosen` 是使用者指定的；它的版本太舊時由啟動前的檢查說明，不會偷偷換掉。
pub fn find(home: &Home, needs: &Needs, chosen: Option<&Path>) -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    if let Some(java) = std::env::var_os(JAVA_ENV) {
        return Some(java.into());
    }
    if let Some(chosen) = chosen {
        return Some(chosen.into());
    }
    let (local, roaming) = (std::env::var_os("LOCALAPPDATA"), std::env::var_os("APPDATA"));
    let mut all = launcher(&needs.component, local.as_deref(), roaming.as_deref());
    all.push(exe(&own(home, &needs.component)));
    all.into_iter().find(|java| java.is_file() && major(java).is_some_and(|major| major >= needs.major_version))
}

/// 從 Mojang 下載。做完才換成正式的名稱，所以中途停止時不會留下不完整的 Java。
/// `progress` 收到（已經下載, 全部）的位元組。
pub fn install(
    home: &Home, needs: &Needs, cancel: &Cancel, progress: &(dyn Fn(u64, u64) + Sync),
) -> Result<PathBuf, FetchError> {
    let files = mojang::java(&needs.component, cancel)?;
    let total = files.iter().map(|file| file.remote.size).sum();
    let to = own(home, &needs.component);
    // 別的視窗正在下載同一種時等它做完，兩邊寫進同一個檔案會壞掉。
    fs::create_dir_all(home.path().join("java")).map_err(FetchError::Disk)?;
    let _turn = loop {
        cancel.check()?;
        match hold(&to.with_extension("lock")).map_err(FetchError::Disk)? {
            Some(held) => break held,
            None => thread::sleep(Duration::from_millis(100)),
        }
    };
    if major(&exe(&to)).is_some_and(|major| major >= needs.major_version) && exe(&to).is_file() {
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
    if to.exists() {
        fs::remove_dir_all(&to).map_err(FetchError::Disk)?;
    }
    retry(|| fs::rename(&part, &to)).map_err(FetchError::Disk)?;
    Ok(exe(&to))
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

    #[test]
    fn our_own_java_is_the_last_choice() {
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
