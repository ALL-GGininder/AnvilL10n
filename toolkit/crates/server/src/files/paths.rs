//! 比較位置。同一個資料夾有很多種寫法：大小寫、`..`、連結、磁碟機代號、網路路徑。

use std::ffi::OsString;
use std::fs::{self, File};
use std::mem::zeroed;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Component, Path, PathBuf, Prefix};

use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, GetFileInformationByHandle,
};

/// 看穿連結和 `..`：已經存在的部分，和後面還不存在的部分。
fn real(path: &Path) -> (PathBuf, PathBuf) {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.into());
    let found = path.ancestors().find_map(|up| Some((fs::canonicalize(up).ok()?, path.strip_prefix(up).ok()?.into())));
    found.unwrap_or_else(|| (path, PathBuf::new()))
}

/// 不分大小寫；用 `components` 重新組合，結尾有沒有 `\` 才會相同。
fn plain(path: &Path) -> String {
    path.components().collect::<PathBuf>().to_string_lossy().to_lowercase()
}

/// 檔案或資料夾在磁碟上的編號：本機路徑和網路路徑的寫法不同，編號相同。
fn number(path: &Path) -> Option<(u32, u64)> {
    let file = File::options().access_mode(0).share_mode(7).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(path).ok()?;
    // SAFETY: 全部是 0 的結構是有效的初值，只寫入區域變數；檔案在呼叫期間開著。
    let about = unsafe {
        let mut about: BY_HANDLE_FILE_INFORMATION = zeroed();
        if GetFileInformationByHandle(file.as_raw_handle(), &mut about) == 0 {
            return None;
        }
        about
    };
    let index = (u64::from(about.nFileIndexHigh) << 32) | u64::from(about.nFileIndexLow);
    // 有些網路磁碟不給編號，全部是 0。
    (index != 0).then_some((about.dwVolumeSerialNumber, index))
}

/// 兩個寫法是不是同一個位置。還不存在的部分照名稱比。
pub fn same(one: &Path, two: &Path) -> bool {
    let ((one, one_rest), (two, two_rest)) = (real(one), real(two));
    plain(&one.join(&one_rest)) == plain(&two.join(&two_rest))
        || (plain(&one_rest) == plain(&two_rest) && number(&one).is_some_and(|found| number(&two) == Some(found)))
}

/// `\\?\` 開頭的寫法，裡面的名稱完全照字面。一般的寫法會去掉結尾的點和空白，Windows 10 還會把
/// `aux.json` 當成裝置；這種檔案做得出來，遊戲也照常使用。
pub fn exact(path: &Path) -> PathBuf {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.into());
    let mut parts = path.components();
    let Some(Component::Prefix(prefix)) = parts.next() else { return path };
    let mut all = OsString::from(r"\\?\");
    match prefix.kind() {
        Prefix::Disk(_) => all.push(prefix.as_os_str()),
        Prefix::UNC(server, share) => [r"UNC\".as_ref(), server, r"\".as_ref(), share].iter().for_each(|part| all.push(part)),
        // 已經是這種寫法。
        _ => return path,
    }
    all.push(parts.as_path());
    all.into()
}

/// `inner` 在 `outer` 裡面，或就是它。
pub fn within(inner: &Path, outer: &Path) -> bool {
    let (there, rest) = real(inner);
    there.join(rest).ancestors().any(|up| same(up, outer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_paths_lead_to_the_same_place() {
        for (path, expected) in [
            (r"C:\a\b.", r"\\?\C:\a\b"),
            ("C:/a/../b", r"\\?\C:\b"),
            (r"C:\", r"\\?\C:\"),
            (r"\\nas\share\a", r"\\?\UNC\nas\share\a"),
            (r"\\?\C:\a.", r"\\?\C:\a."),
        ] {
            assert_eq!(exact(Path::new(path)), Path::new(expected), "{path}");
        }
        let dir = tempfile::tempdir().unwrap();
        // 一般的寫法做不出這幾個，或在有些 Windows 是別的東西。
        for name in ["aux.json", "點.", "空白 "] {
            fs::write(exact(dir.path()).join(name), name).unwrap();
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 3);
        assert!(same(&exact(dir.path()), dir.path()));
    }

    #[test]
    fn a_place_is_found_however_it_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let world = dir.path().join("World");
        fs::create_dir_all(world.join("region")).unwrap();
        fs::create_dir_all(dir.path().join("World 2")).unwrap();
        let plain = |path: &Path| path.to_string_lossy().replace('/', "\\");
        let link = dir.path().join("link");
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J", &plain(&link), &plain(&world.join("region"))]).output();
        assert!(made.unwrap().status.success());
        let upper = PathBuf::from(plain(&world).to_uppercase());
        let mut inside = vec![world.clone(), upper, world.join("還沒有/a"), world.join("region/../b"), link.join("c")];
        let network = PathBuf::from(plain(&world).replacen("C:", r"\\localhost\C$", 1));
        // 有些電腦不能用網路路徑連到自己。
        inside.extend(network.is_dir().then_some(network));
        for path in &inside {
            assert!(within(path, &world), "{}", path.display());
        }
        for path in [dir.path().join("World 2"), world.join(".."), world.join("../World3"), dir.path().into()] {
            assert!(!within(&path, &world), "{}", path.display());
        }
    }
}
