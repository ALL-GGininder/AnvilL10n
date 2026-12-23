//! 介面呼叫的 command。只包裝 `anvilkit-core` 等 crate，不寫指令語法。
//!
//! `items.rs` 由 T2 負責，`entities.rs`（村民商人與生怪磚）由 T4 負責，`map.rs`（地圖翻譯、設定、連接 Agent）由 J1 負責。新增後要登記到 `gui.rs`。

pub mod entities;
pub mod items;
pub mod map;

use anvilkit_component::Home;
use serde::Serialize;
use tauri::State;

use crate::theme;

#[derive(Serialize)]
pub struct AppInfo {
    version: &'static str,
    /// 設定與元件的資料夾。
    home: String,
    game: GameInfo,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum GameInfo {
    /// 介面材質使用的版本。
    Found { version: String },
    /// 給人看的原因和下一步。
    Missing { reason: String },
}

#[tauri::command(async)]
pub fn app_info(home: State<'_, Home>) -> AppInfo {
    let game = match theme::game() {
        Ok(game) => match game.latest_release() {
            Some(latest) => GameInfo::Found { version: latest.id },
            None => GameInfo::Missing {
                reason: "遊戲資料夾裡沒有正式版。請在啟動器安裝並啟動一次。".into()
            },
        },
        Err(e) => GameInfo::Missing { reason: e.to_string() },
    };
    AppInfo { version: env!("CARGO_PKG_VERSION"), home: home.path().display().to_string(), game }
}
