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
    /// `server-ip` 不是這台電腦的位址，或不是位址。
    Address,
    /// 這台電腦的記憶體不夠，設定要調低。
    Memory,
    /// 給伺服器的記憶體不夠，設定要調高。
    Heap,
    /// 世界正被別的程式使用。
    WorldUsed,
    WorldBroken,
    /// 世界是比較新的版本。
    WorldNewer,
    /// 模組或外掛不相容、缺少前置，或啟動時當掉。
    Mods,
    /// 資料包的內容壞了，載入不了。
    Pack,
    /// 執行中卡住太久，遊戲自己結束。
    Hung,
    #[serde(other)]
    Unknown,
}

/// 後面是檔名。外掛讀不到自己的檔案時也會這樣說，所以同一行要有 `level.dat` 才算。
const READING: &str = "Exception reading";
/// 載入不了資料包，或世界的設定壞了；要看前面的內容才分得出來，見 [`explain`]。
const PACKS: &str = "Failed to load datapacks, can't proceed with server load";
/// 後面一直到行尾是資料包的檔名，可以有空白和中文。
const FROM_PACK: &str = " from pack file/";

/// 伺服器自己的錯誤，等級是 ERROR，整行就是這一句。主執行緒接著存檔並結束；Java 有時會留著，不會自己結束。
pub const DYING: &str = "Encountered an unexpected exception";

/// 卡住太久時，另一個執行緒說的，等級是 ERROR，整行就是這一句；接著遊戲就自己結束。
/// 前一句是原版和 Fabric 的，後一句是 Paper 的；用真的 26.4.1 卡住過，1.20.6 和 1.21.11 的檔案裡也有。
pub const HUNG: [&str; 2] = [
    "Considering it to be crashed, server will forcibly shutdown.",
    "The server has stopped responding! This is (probably) not a Paper bug.",
];

const SIGNS: [(&str, Trouble); 17] = [
    // Fabric Loader 0.20.1 的句子；啟動時固定用英文。
    ("Incompatible mods found!", Trouble::Mods),
    ("A mod crashed on startup!", Trouble::Mods),
    ("Could not execute entrypoint stage", Trouble::Mods),
    ("You need to agree to the EULA", Trouble::Eula),
    ("UnsupportedClassVersionError", Trouble::Java),
    ("FAILED TO BIND TO PORT", Trouble::Port),
    ("Address already in use", Trouble::Port),
    // 這一種是 Windows 給不出記憶體，不是設定得太少。要在下一個之前。
    ("java.lang.OutOfMemoryError: unable to create", Trouble::Memory),
    ("java.lang.OutOfMemoryError", Trouble::Heap),
    ("There is insufficient memory for the Java Runtime Environment", Trouble::Memory),
    ("Could not reserve enough space for", Trouble::Memory),
    ("Invalid maximum heap size", Trouble::Memory),
    ("already locked (possibly by other Minecraft instance?)", Trouble::WorldUsed),
    (READING, Trouble::WorldBroken),
    ("The world upgrade failed while reading level.dat", Trouble::WorldBroken),
    ("World files may be corrupted. Shutting down.", Trouble::WorldBroken),
    (PACKS, Trouble::WorldBroken),
];

/// 照出現的順序看，先發生的才是原因。
pub fn find<'a>(lines: impl IntoIterator<Item = &'a str>) -> Trouble {
    let has = |line: &str, sign: &str| line.contains(sign) && (sign != READING || line.contains("level.dat"));
    let mut lines = lines.into_iter().peekable();
    while let Some(line) = lines.next() {
        // 平常連不上網路時也會說找不到主機，所以要緊接在當掉的那一句後面。
        if line.ends_with(DYING) && lines.peek().is_some_and(|next| next.starts_with("java.net.UnknownHostException")) {
            return Trouble::Address;
        }
        let Some((_, trouble)) = SIGNS.iter().find(|(sign, _)| has(line, sign)) else { continue };
        // 位址不對和被占用，第一句相同，後面才說是哪一種。
        let wrong = |line: &str| line.contains("Cannot assign requested address");
        return if *trouble == Trouble::Port && (wrong(line) || lines.take(3).any(wrong)) { Trouble::Address } else { *trouble };
    }
    Trouble::Unknown
}

/// 啟動失敗的原因，以及是哪幾個模組或資料包。`last` 是最後幾行；`all` 是這次啟動的全部，
/// 因為壞掉的資料包寫在很前面，後面跟著幾十行別的內容。
pub fn explain(last: &[&str], all: &[&str]) -> (Trouble, Vec<String>) {
    match find(last.iter().copied()) {
        Trouble::Mods => (Trouble::Mods, blamed(last.iter().copied())),
        Trouble::WorldBroken if last.iter().any(|line| line.contains(PACKS)) => {
            let mut packs: Vec<String> = Vec::new();
            for name in all.iter().filter_map(|line| Some(line.split_once(FROM_PACK)?.1.trim())) {
                if !packs.iter().any(|other| other == name) && packs.len() < 5 {
                    packs.push(name.chars().take(300).collect());
                }
            }
            // 世界自己的設定壞掉時，也是用 `PACKS` 那一句，但是前面沒有這一句。
            let broken = !packs.is_empty() || all.iter().any(|line| line.ends_with("Registry loading errors:"));
            if broken { (Trouble::Pack, packs) } else { (Trouble::WorldBroken, packs) }
        }
        trouble => (trouble, vec![]),
    }
}

/// 執行中當掉，是不是記憶體的問題。別的句子在啟動之後都不算原因。
pub fn memory(lines: &[&str]) -> Option<Trouble> {
    let is = |trouble: &Trouble| matches!(trouble, Trouble::Memory | Trouble::Heap);
    lines.iter().map(|line| find([*line])).find(is)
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
        let busy = "The exception was: java.net.BindException: Address already in use: bind";
        assert_eq!(find(["**** FAILED TO BIND TO PORT!", busy, "Perhaps a server is already running on that port?"]), Trouble::Port);
        assert_eq!(find(["Exception in thread \"main\" java.lang.UnsupportedClassVersionError: x"]), Trouble::Java);
        assert_eq!(find([]), Trouble::Unknown);
        let lines = ["Incompatible mods found!", "\t - Mod 'A' (a) 1.0 requires any version of fabric-api, which is missing!", "\t - Mod 'A' (a) 1.0 requires any version of fabric-api, which is missing!", "x"];
        assert_eq!(find(lines), Trouble::Mods);
        assert_eq!(blamed(lines), ["Mod 'A' (a) 1.0 requires any version of fabric-api, which is missing!"]);
    }

    /// 1.20.6、1.21.11、26.4.1 的真伺服器都是這幾行。
    #[test]
    fn a_wrong_address_is_not_a_busy_port() {
        let port = "[05:18:14] [Server thread/WARN]: **** FAILED TO BIND TO PORT!";
        let why = "[05:18:14] [Server thread/WARN]: The exception was: java.net.BindException: Cannot assign requested address: bind";
        assert_eq!(find([port, why, "[05:18:14] [Server thread/WARN]: Perhaps a server is already running on that port?"]), Trouble::Address);
        let died = "[05:18:22] [Server thread/ERROR]: Encountered an unexpected exception";
        let host = "java.net.UnknownHostException: 無法識別這台主機。 (no such host)";
        assert_eq!(find([died, host, "\tat java.base/java.net.InetAddress.getByName(InetAddress.java:1492)"]), Trouble::Address);
        // 連不上網路時，別的地方也會說找不到主機。
        assert_eq!(find(["Failed to fetch keys", host, died, "java.lang.IllegalStateException: x"]), Trouble::Unknown);
    }

    /// 兩種的做法相反：一種要調高，一種要調低。
    #[test]
    fn two_kinds_of_memory_trouble() {
        for text in ["java.lang.OutOfMemoryError: Java heap space", "Caused by: java.lang.OutOfMemoryError: GC overhead limit exceeded"] {
            assert_eq!(find([text]), Trouble::Heap, "{text}");
            assert_eq!(memory(&["Address already in use", "a", text]), Some(Trouble::Heap));
        }
        for text in [
            "Could not reserve enough space for 8388608KB object heap",
            // Java 25 在這台電腦印出來的。
            "# There is insufficient memory for the Java Runtime Environment to continue.",
            "java.lang.OutOfMemoryError: unable to create native thread: possibly out of memory or process/resource limits reached",
        ] {
            assert_eq!(find([text]), Trouble::Memory, "{text}");
        }
        assert_eq!(memory(&["Address already in use", "Incompatible mods found!"]), None);
    }

    /// 檔名在很前面，後面有幾十行堆疊。三個版本的句子都一樣，檔名可以有空白和中文。
    #[test]
    fn a_broken_pack_is_named() {
        let named = "java.lang.IllegalStateException: Failed to parse x:worldgen/biome/a.json from pack file/壞的 包";
        let failed = "[05:21:45] [ServerMain/WARN]: Failed to load datapacks, can't proceed with server load. You can either fix your datapacks or reset to vanilla with --safeMode";
        let stack = vec!["\tat a.b(SourceFile:1)"; 60];
        let all = [&["[05:21:45] [ServerMain/ERROR]: Registry loading errors:", named, named][..], &stack, &[failed]].concat();
        assert_eq!(explain(&all[all.len() - 50..], &all), (Trouble::Pack, vec!["壞的 包".into()]));
        // 看不出是哪一個，也不是世界壞了。
        let all = ["[05:21:45] [ServerMain/ERROR]: Registry loading errors:", "> Errors in registry x:", failed];
        assert_eq!(explain(&all, &all), (Trouble::Pack, vec![]));
        // 世界的設定檔壞掉。
        let all = [failed, "java.lang.IllegalStateException: Overworld settings missing"];
        assert_eq!(explain(&all, &all).0, Trouble::WorldBroken);
    }

    /// `level.dat` 和 `level.dat_old` 都壞了。
    #[test]
    fn a_world_that_cannot_be_read_is_broken() {
        for text in [
            r"[05:22:13] [ServerMain/ERROR]: Failed to load world data from .\world\level.dat and .\world\level.dat_old. World files may be corrupted. Shutting down.",
            "[05:18:29] [ServerMain/ERROR]: Failed to load world data. World files may be corrupted. Shutting down.",
        ] {
            assert_eq!(find([text]), Trouble::WorldBroken, "{text}");
        }
    }
}
