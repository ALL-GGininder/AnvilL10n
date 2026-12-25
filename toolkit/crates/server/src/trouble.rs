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
    /// 模組或外掛不相容、缺少前置，或啟動時當掉。
    Mods,
    #[serde(other)]
    Unknown,
}

/// 後面是檔名。外掛讀不到自己的檔案時也會這樣說，所以同一行要有 `level.dat` 才算。
const READING: &str = "Exception reading";

const SIGNS: [(&str, Trouble); 14] = [
    // Fabric Loader 0.20.1 的句子；啟動時固定用英文。
    ("Incompatible mods found!", Trouble::Mods),
    ("A mod crashed on startup!", Trouble::Mods),
    ("Could not execute entrypoint stage", Trouble::Mods),
    ("You need to agree to the EULA", Trouble::Eula),
    ("UnsupportedClassVersionError", Trouble::Java),
    ("FAILED TO BIND TO PORT", Trouble::Port),
    ("Address already in use", Trouble::Port),
    ("java.lang.OutOfMemoryError", Trouble::Memory),
    ("Could not reserve enough space for", Trouble::Memory),
    ("Invalid maximum heap size", Trouble::Memory),
    ("already locked (possibly by other Minecraft instance?)", Trouble::WorldUsed),
    (READING, Trouble::WorldBroken),
    ("The world upgrade failed while reading level.dat", Trouble::WorldBroken),
    ("Failed to load datapacks, can't proceed with server load", Trouble::WorldBroken),
];

/// 照出現的順序看，先發生的才是原因。
pub fn find<'a>(lines: impl IntoIterator<Item = &'a str>) -> Trouble {
    let has = |line: &str, sign: &str| line.contains(sign) && (sign != READING || line.contains("level.dat"));
    lines
        .into_iter()
        .find_map(|line| SIGNS.iter().find(|(sign, _)| has(line, sign)).map(|(_, trouble)| *trouble))
        .unwrap_or(Trouble::Unknown)
}

/// Fabric 說是哪幾個模組的問題：最多五行，例如
/// `Mod 'A' (a) 1.0 requires any version of fabric-api, which is missing!`。
pub fn blamed<'a>(lines: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    const WORDS: [&str; 5] = [" requires ", " is incompatible with ", " conflicts with ", "Could not execute entrypoint stage", "due to errors, provided by"];
    let clean = |line: &str| line.trim().trim_start_matches(['-', ' ', '\t']).chars().take(300).collect::<String>();
    let mut found: Vec<String> = Vec::new();
    for line in lines.into_iter().filter(|line| WORDS.iter().any(|word| line.contains(word))).map(clean) {
        if !found.contains(&line) && found.len() < 5 {
            found.push(line);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_sign_is_the_reason() {
        assert_eq!(find(["a", "**** FAILED TO BIND TO PORT!", "java.lang.OutOfMemoryError"]), Trouble::Port);
        assert_eq!(find(["Exception in thread \"main\" java.lang.UnsupportedClassVersionError: x"]), Trouble::Java);
        assert_eq!(find([]), Trouble::Unknown);
        let lines = ["Incompatible mods found!", "\t - Mod 'A' (a) 1.0 requires any version of fabric-api, which is missing!", "\t - Mod 'A' (a) 1.0 requires any version of fabric-api, which is missing!", "x"];
        assert_eq!(find(lines), Trouble::Mods);
        assert_eq!(blamed(lines), ["Mod 'A' (a) 1.0 requires any version of fabric-api, which is missing!"]);
    }
}
