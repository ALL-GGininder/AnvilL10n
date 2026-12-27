//! 一個世界的 `level.dat`。

use std::fs;
use std::io;
use std::path::Path;

use serde::Serialize;

use crate::nbt::{self, Tag};

/// 檔案本身通常只有幾 KB。
const LIMIT: u64 = 32 << 20;

/// 讀不到的欄位是 `None`：不同版本放的位置不一樣。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Level {
    /// 遊戲內部的世界版本，用來比新舊。
    pub data_version: Option<i64>,
    /// 例如 `1.21.11`。
    pub version: Option<String>,
    pub name: Option<String>,
    /// 0 生存、1 創造、2 冒險、3 旁觀。
    pub mode: Option<i64>,
    pub difficulty: Option<i64>,
    pub hardcore: Option<bool>,
    /// 用文字，JavaScript 的數字放不下。
    pub seed: Option<String>,
    /// 1970 年起的毫秒數。
    pub played: Option<i64>,
}

pub fn read(world: &Path) -> io::Result<Level> {
    let path = world.join("level.dat");
    if fs::metadata(&path)?.len() > LIMIT {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "level.dat 太大"));
    }
    parse(&fs::read(path)?)
}

pub fn parse(bytes: &[u8]) -> io::Result<Level> {
    let tag = nbt::read(bytes)?;
    let Some(data @ Tag::Map(_)) = tag.get(&["Data"]) else {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "level.dat 裡沒有 Data"));
    };
    let seed = data.number(&["WorldGenSettings", "seed"]).or_else(|| data.number(&["RandomSeed"]));
    Ok(Level {
        data_version: data.number(&["DataVersion"]),
        version: data.text(&["Version", "Name"]).map(str::to_owned),
        name: data.text(&["LevelName"]).map(str::to_owned),
        mode: data.number(&["GameType"]),
        difficulty: data.number(&["Difficulty"]),
        hardcore: data.number(&["hardcore"]).map(|value| value != 0),
        seed: seed.map(|seed| seed.to_string()),
        played: data.number(&["LastPlayed"]),
    })
}

/// 測試用：寫一個最小的世界。
#[cfg(test)]
pub fn fake(world: &Path, data_version: i32, name: &str) {
    use crate::nbt::make::{byte, gzip, int, long, map, text};
    let data = map("Data", &[
        int("DataVersion", data_version),
        text("LevelName", name),
        int("GameType", 1),
        byte("Difficulty", 2),
        byte("hardcore", 0),
        long("LastPlayed", 5),
        map("Version", &[text("Name", "1.21.11")]),
        map("WorldGenSettings", &[long("seed", -9_007_199_254_740_993)]),
    ]);
    fs::create_dir_all(world).unwrap();
    fs::write(world.join("level.dat"), gzip(&map("", &[data]))).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fields_we_show() {
        let dir = tempfile::tempdir().unwrap();
        fake(dir.path(), 4671, "週末");
        let level = read(dir.path()).unwrap();
        assert_eq!((level.data_version, level.version.as_deref()), (Some(4671), Some("1.21.11")));
        assert_eq!((level.name.as_deref(), level.mode, level.difficulty), (Some("週末"), Some(1), Some(2)));
        assert_eq!((level.seed.as_deref(), level.hardcore), (Some("-9007199254740993"), Some(false)));
        assert!(read(&dir.path().join("none")).is_err());
        fs::write(dir.path().join("level.dat"), nbt::make::map("", &[])).unwrap();
        assert!(read(dir.path()).is_err());
    }
}
