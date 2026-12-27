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
    /// 一共玩了幾刻。同一個世界只會變多，用來分辨是不是換了另一個。
    #[serde(skip)]
    pub ticks: Option<i64>,
}

pub fn read(world: &Path) -> io::Result<Level> {
    read_file(&world.join("level.dat"), world)
}

/// 先讀 `level.dat`，讀不懂才讀 `level.dat_old`，和遊戲一樣。兩個都不行時傳回第一個的錯誤。
pub fn read_any(world: &Path) -> io::Result<Level> {
    read(world).or_else(|e| read_file(&world.join("level.dat_old"), world).map_err(|_| e))
}

/// 遊戲會看的兩個檔案：第一個讀不懂時用第二個。
pub const FILES: [&str; 2] = ["level.dat", "level.dat_old"];

/// 這裡有沒有世界。停電可能剛好停在遊戲換 `level.dat` 的時候，只剩 `level.dat_old`；遊戲照樣打得開。
pub fn there(world: &Path) -> bool {
    FILES.iter().any(|name| world.join(name).is_file())
}

fn read_file(path: &Path, world: &Path) -> io::Result<Level> {
    let mut level = parse(&small(path)?)?;
    if level.seed.is_none() {
        // 26.1 起種子放在另一個檔案。
        let more = small(&world.join("data/minecraft/world_gen_settings.dat")).and_then(|bytes| nbt::read(&bytes));
        level.seed = more.ok().and_then(|tag| tag.number(&["data", "seed"])).map(|seed| seed.to_string());
    }
    Ok(level)
}

fn small(path: &Path) -> io::Result<Vec<u8>> {
    if fs::metadata(path)?.len() > LIMIT {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "level.dat 太大"));
    }
    fs::read(path)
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
        ticks: data.number(&["Time"]),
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

    /// 停電時可能只剩 `level.dat_old`，或 `level.dat` 只寫了一半。
    #[test]
    fn the_older_file_is_used_when_needed() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!there(dir.path()) && read_any(dir.path()).is_err());
        fake(dir.path(), 4671, "週末");
        fs::rename(dir.path().join("level.dat"), dir.path().join("level.dat_old")).unwrap();
        assert!(there(dir.path()) && read(dir.path()).is_err());
        assert_eq!(read_any(dir.path()).unwrap().data_version, Some(4671));
        fs::write(dir.path().join("level.dat"), "壞掉").unwrap();
        assert_eq!(read_any(dir.path()).unwrap().data_version, Some(4671));
        fs::write(dir.path().join("level.dat_old"), "").unwrap();
        assert_eq!(read_any(dir.path()).unwrap_err().to_string(), "開頭不是 NBT");
    }

    /// 26.1 起，種子在世界的另一個檔案。
    #[test]
    fn the_seed_can_be_in_its_own_file() {
        use crate::nbt::make::{gzip, int, long, map};
        let dir = tempfile::tempdir().unwrap();
        let level = map("", &[map("Data", &[int("DataVersion", 5141), long("Time", 40)])]);
        fs::write(dir.path().join("level.dat"), gzip(&level)).unwrap();
        let level = read(dir.path()).unwrap();
        assert_eq!((level.seed, level.ticks), (None, Some(40)));
        fs::create_dir_all(dir.path().join("data/minecraft")).unwrap();
        let more = map("", &[map("data", &[long("seed", -5)])]);
        fs::write(dir.path().join("data/minecraft/world_gen_settings.dat"), gzip(&more)).unwrap();
        assert_eq!(read(dir.path()).unwrap().seed.as_deref(), Some("-5"));
    }
}
