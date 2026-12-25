//! 伺服器啟動失敗的原因，從主控台的最後幾行看出來。
//!
//! 句子在 1.20.6、1.21.11、26.4.1 的官方檔案裡核對過；Java 的部分是 Java 自己的錯誤訊息。

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trouble {
    Eula,
    /// Java 太舊。
    Java,
    /// 連接埠被占用。
    Port,
    Memory,
    /// 世界正被別的程式使用。
    WorldUsed,
    WorldBroken,
    /// 世界是比較新的版本。
    WorldNewer,
    #[serde(other)]
    Unknown,
}

const SIGNS: [(&str, Trouble); 11] = [
    ("You need to agree to the EULA", Trouble::Eula),
    ("UnsupportedClassVersionError", Trouble::Java),
    ("FAILED TO BIND TO PORT", Trouble::Port),
    ("Address already in use", Trouble::Port),
    ("java.lang.OutOfMemoryError", Trouble::Memory),
    ("Could not reserve enough space for", Trouble::Memory),
    ("Invalid maximum heap size", Trouble::Memory),
    ("already locked (possibly by other Minecraft instance?)", Trouble::WorldUsed),
    ("Exception reading", Trouble::WorldBroken),
    ("The world upgrade failed while reading level.dat", Trouble::WorldBroken),
    ("Failed to load datapacks, can't proceed with server load", Trouble::WorldBroken),
];

/// 照出現的順序看，先發生的才是原因。
pub fn find<'a>(lines: impl IntoIterator<Item = &'a str>) -> Trouble {
    lines
        .into_iter()
        .find_map(|line| SIGNS.iter().find(|(sign, _)| line.contains(sign)).map(|(_, trouble)| *trouble))
        .unwrap_or(Trouble::Unknown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_sign_is_the_reason() {
        assert_eq!(find(["a", "**** FAILED TO BIND TO PORT!", "java.lang.OutOfMemoryError"]), Trouble::Port);
        assert_eq!(find(["Exception in thread \"main\" java.lang.UnsupportedClassVersionError: x"]), Trouble::Java);
        assert_eq!(find([]), Trouble::Unknown);
    }
}
