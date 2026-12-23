//! 使用者的設定，存在 `settings.json`。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::Home;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// 遊戲資料夾；`None` 是自動尋找。
    pub game_folder: Option<PathBuf>,
    /// 地圖工作區的資料夾；`None` 是預設位置。
    pub workspaces: Option<PathBuf>,
    /// 上次複製 Agent 設定時，主程式的位置。
    pub agent_exe: Option<PathBuf>,
    /// 介面大小；`None` 是自動，由介面依視窗大小決定。
    pub scale: Option<Scale>,
    pub table_font: TableFont,
    /// 看過「使用 Agent 時文字會送到哪裡」的說明。
    pub privacy_read: bool,
}

/// 固定的介面大小；只有 2 倍和 4 倍（計畫 3.5）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub enum Scale {
    Two,
    Four,
}

impl TryFrom<u8> for Scale {
    type Error = &'static str;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            2 => Ok(Self::Two),
            4 => Ok(Self::Four),
            _ => Err("介面大小只能是 2 或 4"),
        }
    }
}

impl From<Scale> for u8 {
    fn from(scale: Scale) -> Self {
        if scale == Scale::Two { 2 } else { 4 }
    }
}

/// 譯文表格的字型。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TableFont {
    #[default]
    System,
    Game,
}

impl Home {
    fn settings_file(&self) -> PathBuf {
        self.path().join("settings.json")
    }

    /// 還沒有設定或檔案損壞時是預設值，不能因此打不開程式。
    pub fn settings(&self) -> Settings {
        fs::read(self.settings_file()).ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default()
    }

    /// 改一部分設定。先寫到旁邊再換掉，中途當掉不會留下一半的檔案。
    pub fn change_settings(&self, change: impl FnOnce(&mut Settings)) -> io::Result<Settings> {
        let mut settings = self.settings();
        change(&mut settings);
        fs::create_dir_all(self.path())?;
        let file = self.settings_file();
        let draft = file.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&draft, serde_json::to_vec_pretty(&settings)?)?;
        fs::rename(&draft, &file)?;
        Ok(settings)
    }

    /// 工作區的資料夾。Agent 每次呼叫前都重讀，所以換了資料夾不必重新連線。
    pub fn workspaces(&self) -> PathBuf {
        self.settings().workspaces.unwrap_or_else(|| self.path().join("workspaces"))
    }
}

/// 使用者選的資料夾可不可以用。
pub fn check_writable(folder: &Path) -> Result<(), String> {
    if !folder.is_absolute() {
        return Err("請選擇完整的資料夾位置。".into());
    }
    try_write(folder).map_err(|e| format!("不能寫入這個資料夾（{e}）。請換一個資料夾。"))
}

/// 建立資料夾，並試著寫入一個檔案。
pub fn try_write(folder: &Path) -> io::Result<()> {
    let probe = folder.join(format!(".anvilkit-{}", std::process::id()));
    let tried = fs::create_dir_all(folder).and_then(|()| fs::write(&probe, b""));
    let _ = fs::remove_file(&probe);
    tried
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_what_was_not_changed() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("還沒有這個資料夾"));
        assert_eq!(home.workspaces(), home.path().join("workspaces"));
        home.change_settings(|s| s.workspaces = Some("W:/地圖".into())).unwrap();
        home.change_settings(|s| s.agent_exe = Some("C:/anvilkit.exe".into())).unwrap();
        home.change_settings(|s| (s.scale, s.table_font) = (Some(Scale::Four), TableFont::Game)).unwrap();
        assert_eq!(home.workspaces(), Path::new("W:/地圖"));
        assert_eq!(home.settings().agent_exe.as_deref(), Some(Path::new("C:/anvilkit.exe")));
        assert_eq!((home.settings().scale, home.settings().table_font), (Some(Scale::Four), TableFont::Game));
        let text = fs::read_to_string(home.settings_file()).unwrap();
        assert!(text.contains(r#""scale": 4"#) && text.contains(r#""table_font": "game""#), "{text}");
        assert_eq!(fs::read_dir(home.path()).unwrap().count(), 1, "暫存檔沒有清掉");
    }

    #[test]
    fn the_size_is_automatic_until_chosen() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        assert_eq!(home.settings().scale, None);
        fs::write(home.settings_file(), r#"{"scale": 2}"#).unwrap();
        assert_eq!(home.settings().scale, Some(Scale::Two), "舊版存的大小要照用");
        home.change_settings(|s| s.scale = None).unwrap();
        assert_eq!(home.settings().scale, None);
    }

    #[test]
    fn a_damaged_file_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        fs::write(home.settings_file(), "{壞掉").unwrap();
        assert_eq!(home.settings(), Settings::default());
        home.change_settings(|s| s.workspaces = Some("W:/a".into())).unwrap();
        assert_eq!(home.workspaces(), Path::new("W:/a"));
    }

    #[test]
    fn explains_a_folder_that_cannot_be_used() {
        let dir = tempfile::tempdir().unwrap();
        check_writable(&dir.path().join("新的/資料夾")).unwrap();
        assert!(check_writable(Path::new("maps")).unwrap_err().contains("完整"));
        fs::write(dir.path().join("檔案"), b"").unwrap();
        assert!(check_writable(&dir.path().join("檔案")).unwrap_err().contains("請換一個資料夾"));
    }
}
