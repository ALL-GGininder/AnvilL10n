//! 介面的材質與字型，經由 `mcasset` 協定的 `/theme/…` 交給介面。
//!
//! 介面先讀 `theme.json`，這時才重新讀取遊戲；接著讀的樣式表與字型都出自同一份。
//! 使用者換了遊戲資料夾時，介面再讀一次 `theme.json` 就會更新，不必重開程式。

use std::sync::{Mutex, PoisonError};

use anvilkit_component::Home;
use anvilkit_core::game::{Game, GameError};
use anvilkit_theme::Theme;

#[derive(Default)]
pub struct Themes(Mutex<Option<Theme>>);

/// 使用者的遊戲：設定裡指定的資料夾，沒有指定時自動尋找。主程式都由這裡取得。
pub fn game() -> Result<Game, GameError> {
    Game::locate(Home::locate().settings().game_folder.as_deref())
}

impl Themes {
    /// 沒有這個檔案時是 `None`。
    pub fn read(&self, name: &str) -> Option<Vec<u8>> {
        // 前一次讀取當掉時，內容可以直接丟掉重讀。
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if name == "theme.json" {
            *kept = None;
        }
        let theme = kept.get_or_insert_with(|| Theme::load(game().ok().as_ref()));
        match name {
            "theme.json" => serde_json::to_vec(&theme.info).ok(),
            "theme.css" => Some(theme.css().into_bytes()),
            // 字型有好幾 MB，用到才產生，交出去就不留。
            "regular.ttf" => Some(theme.font(false)),
            "italic.ttf" => Some(theme.font(true)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serves_every_file_the_interface_asks_for() {
        let themes = Themes::default();
        let info: serde_json::Value = serde_json::from_slice(&themes.read("theme.json").unwrap()).unwrap();
        assert!(["vanilla", "builtin"].contains(&info["style"].as_str().unwrap()));
        let css = String::from_utf8(themes.read("theme.css").unwrap()).unwrap();
        assert!(css.contains("--u-button:url(data:image/png;base64,") && css.contains("--s-button:"));
        for font in ["regular.ttf", "italic.ttf"] {
            assert_eq!(themes.read(font).unwrap()[..4], [0, 1, 0, 0], "{font} 不是 TrueType");
        }
        assert!(themes.read("../secret").is_none());
    }
}
