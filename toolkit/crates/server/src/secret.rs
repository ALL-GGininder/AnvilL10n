//! 用 Windows 的 DPAPI 加密要留在這台電腦的憑證，以及產生猜不到的亂數。
//!
//! 只有同一位 Windows 使用者、在同一台電腦才解得開。

use std::fs;
use std::io;
use std::path::Path;
use std::ptr::{null, null_mut};

use serde::Serialize;
use serde::de::DeserializeOwned;
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom, CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData,
    CryptUnprotectData,
};

use crate::folder::write_file;

/// 收下系統配置的內容，用完就還。
fn take(done: i32, out: CRYPT_INTEGER_BLOB) -> io::Result<Vec<u8>> {
    if done == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: 成功時 `pbData` 是系統用 LocalAlloc 配置的 `cbData` 個位元組，只在這裡釋放一次。
    unsafe {
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        Ok(bytes)
    }
}

fn blob(bytes: &[u8]) -> io::Result<CRYPT_INTEGER_BLOB> {
    let size = u32::try_from(bytes.len()).map_err(io::Error::other)?;
    // 系統只讀不寫，型別上才是可以改的指標。
    Ok(CRYPT_INTEGER_BLOB { cbData: size, pbData: bytes.as_ptr().cast_mut() })
}

pub fn seal(bytes: &[u8]) -> io::Result<Vec<u8>> {
    let from = blob(bytes)?;
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    // SAFETY: `from` 指向的內容活得比呼叫久；結果由 `take` 收下。
    let done = unsafe { CryptProtectData(&from, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) };
    take(done, out)
}

pub fn unseal(bytes: &[u8]) -> io::Result<Vec<u8>> {
    let from = blob(bytes)?;
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    // SAFETY: 同上。
    let done = unsafe { CryptUnprotectData(&from, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) };
    take(done, out)
}

/// 加密後存檔。
pub fn store(path: &Path, value: &impl Serialize) -> io::Result<()> {
    write_file(path, &seal(&serde_json::to_vec(value)?)?)
}

/// 沒有檔案、換了電腦或使用者而解不開時，都是 `None`。
pub fn load<T: DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&unseal(&fs::read(path).ok()?).ok()?).ok()
}

/// 猜不到的文字，32 個位元組。
pub fn random() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    // SAFETY: 長度就是陣列的長度。
    let status = unsafe { BCryptGenRandom(null_mut(), bytes.as_mut_ptr(), 32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    if status == 0 { Ok(base64url(&bytes)) } else { Err(io::Error::other(format!("產生不了亂數（{status}）"))) }
}

/// 網址裡能用的 base64，後面不補 `=`。
pub fn base64url(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut text = String::new();
    for three in bytes.chunks(3) {
        let bits = three.iter().fold(0u32, |all, byte| all << 8 | u32::from(*byte)) << (8 * (3 - three.len()));
        for at in 0..=three.len() {
            text.push(char::from(LETTERS[(bits >> (18 - 6 * at) & 63) as usize]));
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_files_do_not_show_the_content() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin");
        store(&path, &"猜不到 token-1234567890").unwrap();
        let bytes = fs::read(&path).unwrap();
        assert!(!bytes.windows(10).any(|part| part == b"1234567890"));
        assert_eq!(load::<String>(&path).unwrap(), "猜不到 token-1234567890");
        fs::write(&path, &bytes[..bytes.len() - 1]).unwrap();
        assert!(load::<String>(&path).is_none() && load::<String>(&dir.path().join("none")).is_none());
        assert_ne!(random().unwrap(), random().unwrap());
        assert_eq!(random().unwrap().len(), 43);
    }

    #[test]
    fn base64_has_no_padding() {
        for (bytes, text) in [(&b""[..], ""), (b"f", "Zg"), (b"fo", "Zm8"), (b"foo", "Zm9v"), (b"\xfb\xff", "-_8")] {
            assert_eq!(base64url(bytes), text);
        }
    }
}
