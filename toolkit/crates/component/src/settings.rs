//! 使用者的設定，存在 `settings.json`。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::thread::sleep;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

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
    /// 一鍵最高附魔遇到互斥時的先後（附魔 ID）；`None` 是預設順序。
    ///
    /// 2.x 版不認得這一欄，用舊版改設定時會丟掉它。
    pub enchant_order: Option<Vec<String>>,
    /// 看過「使用 Agent 時文字會送到哪裡」的說明。
    pub privacy_read: bool,
    /// 看過「在這裡翻譯時，由你的 Claude Code 送出文字」的說明。和上面分開記，因為看過上面的人沒看過這個用途。
    pub agent_read: bool,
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

/// 讀不懂時，改設定之前先留一份原來的。
const BACKUP: &str = "settings.bak.json";

/// 讀懂多少算多少：一欄不認得只丟掉那一欄。第二個值是給人看的說明，都讀懂時是 `None`。
fn parse(text: &[u8]) -> (Settings, Option<String>) {
    // 用記事本改過的檔案，開頭可能有 BOM。
    let text = text.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(text);
    let Ok(Value::Object(all)) = serde_json::from_slice(text) else {
        let message = format!(
            "設定檔讀不懂，現在用的是預設值。換過地圖資料夾的話，請在「地圖翻譯」的「設定」重新選原來的資料夾，地圖都還在。改設定時，原來的設定檔會留在 {BACKUP}。"
        );
        return (Settings::default(), Some(message));
    };
    let fits = |key: &String, value: &Value| {
        let only = Map::from_iter([(key.clone(), value.clone())]);
        serde_json::from_value::<Settings>(Value::Object(only)).is_ok()
    };
    let (good, bad): (Map<_, _>, Map<_, _>) = all.into_iter().partition(|(key, value)| fits(key, value));
    let settings = serde_json::from_value(Value::Object(good)).unwrap_or_default();
    let bad: Vec<&str> = bad.keys().map(String::as_str).collect();
    let problem = (!bad.is_empty()).then(|| {
        format!("設定檔有讀不懂的項目（{}），那幾項用的是預設值，其他的照舊。", bad.join("、"))
    });
    (settings, problem)
}

/// 同一個程式裡一次只改一項，後改的才不會蓋掉先改的。
static CHANGING: Mutex<()> = Mutex::new(());

impl Home {
    fn settings_file(&self) -> PathBuf {
        self.path().join("settings.json")
    }

    /// 設定檔的內容；還沒有時是 `None`。別的程式正在讀寫時會短暫失敗，稍候再試。
    fn read_settings(&self) -> io::Result<Option<Vec<u8>>> {
        for left in (0..5).rev() {
            match fs::read(self.settings_file()) {
                Ok(text) => return Ok(Some(text)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(e) if left == 0 => return Err(e),
                Err(_) => sleep(Duration::from_millis(20)),
            }
        }
        unreachable!("最後一次一定會回傳")
    }

    /// 還沒有設定或檔案損壞時是預設值，不能因此打不開程式。
    pub fn settings(&self) -> Settings {
        self.checked_settings().0
    }

    /// 設定，以及要告訴使用者的問題。
    pub fn checked_settings(&self) -> (Settings, Option<String>) {
        match self.read_settings() {
            Ok(None) => (Settings::default(), None),
            Ok(Some(text)) => parse(&text),
            Err(e) => (Settings::default(), Some(format!("讀不到設定檔，現在用的是預設值（{e}）。"))),
        }
    }

    /// 改一部分設定。先寫到旁邊再換掉，中途當掉不會留下一半的檔案。
    pub fn change_settings(&self, change: impl FnOnce(&mut Settings)) -> io::Result<Settings> {
        let _one = CHANGING.lock().unwrap_or_else(PoisonError::into_inner);
        // 讀不到不等於沒有設定；當成預設值再寫回去，原來的就不見了。
        let (mut settings, problem) = self.read_settings()?.map_or_else(Default::default, |text| parse(&text));
        change(&mut settings);
        fs::create_dir_all(self.path())?;
        let file = self.settings_file();
        if problem.is_some() {
            fs::copy(&file, self.path().join(BACKUP))?;
        }
        let draft = file.with_extension(format!("{}.tmp", std::process::id()));
        let text = serde_json::to_vec_pretty(&settings)?;
        fs::write(&draft, text).and_then(|()| fs::rename(&draft, &file)).inspect_err(|_| {
            let _ = fs::remove_file(&draft);
        })?;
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
    fn the_enchantment_order_is_kept_and_can_go_back_to_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        // 舊版的設定檔沒有這一欄。
        fs::write(home.settings_file(), r#"{"scale": 2}"#).unwrap();
        assert_eq!(home.checked_settings(), (Settings { scale: Some(Scale::Two), ..Settings::default() }, None));
        let order = vec!["smite".to_owned(), "沒有這個".into()];
        home.change_settings(|s| s.enchant_order = Some(order.clone())).unwrap();
        assert_eq!(Home::at(dir.path()).settings().enchant_order, Some(order));
        home.change_settings(|s| s.enchant_order = None).unwrap();
        assert_eq!(home.settings().enchant_order, None);
    }

    #[test]
    fn a_damaged_file_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        fs::write(home.settings_file(), "{壞掉").unwrap();
        assert_eq!(home.settings(), Settings::default());
        home.change_settings(|s| s.workspaces = Some("W:/a".into())).unwrap();
        assert_eq!(home.workspaces(), Path::new("W:/a"));
        assert_eq!(fs::read_to_string(home.path().join(BACKUP)).unwrap(), "{壞掉", "原來的要留一份");
        assert_eq!(home.checked_settings().1, None);
    }

    #[test]
    fn one_bad_item_does_not_lose_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        for (bad, name) in [
            (r#""scale": 3"#, Some("scale")),
            (r#""table_font": "comic""#, Some("table_font")),
            (r#""privacy_read": "yes""#, Some("privacy_read")),
            (r#""enchant_order": "smite""#, Some("enchant_order")),
            (r#""new_in_the_future": [1]"#, None),
        ] {
            // 記事本存的 BOM 也要讀得懂。
            fs::write(home.settings_file(), format!("\u{feff}{{{bad}, \"workspaces\": \"W:/地圖\"}}")).unwrap();
            let (settings, problem) = home.checked_settings();
            assert_eq!(settings.workspaces.as_deref(), Some(Path::new("W:/地圖")), "{bad}");
            assert_eq!(problem.is_some(), name.is_some(), "{bad}");
            assert!(name.is_none_or(|name| problem.unwrap().contains(name)), "{bad}");
            home.change_settings(|s| s.privacy_read = true).unwrap();
            assert_eq!(home.workspaces(), Path::new("W:/地圖"), "{bad}");
        }
    }

    #[test]
    fn an_unreadable_file_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        // 資料夾讀不出內容，和被別的程式鎖住一樣是讀取失敗。
        fs::create_dir(home.settings_file()).unwrap();
        assert!(home.checked_settings().1.unwrap().contains("讀不到"));
        assert!(home.change_settings(|s| s.privacy_read = true).is_err());
        assert!(home.settings_file().is_dir());
    }

    #[test]
    fn changes_at_the_same_time_are_all_kept() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        for _ in 0..30 {
            home.change_settings(|s| *s = Settings::default()).unwrap();
            std::thread::scope(|scope| {
                scope.spawn(|| home.change_settings(|s| s.workspaces = Some("W:/a".into())).unwrap());
                scope.spawn(|| home.change_settings(|s| s.privacy_read = true).unwrap());
                scope.spawn(|| home.change_settings(|s| s.scale = Some(Scale::Two)).unwrap());
            });
            let now = home.settings();
            assert_eq!((now.workspaces.is_some(), now.privacy_read, now.scale), (true, true, Some(Scale::Two)));
        }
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
