//! 比較位置。同一個資料夾有很多種寫法：大小寫、`..`、連結、磁碟機代號、網路路徑。

use std::fs::{self, File};
use std::mem::zeroed;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};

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
