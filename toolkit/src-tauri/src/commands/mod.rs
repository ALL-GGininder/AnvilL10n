//! 介面呼叫的 command。只包裝 `anvilkit-core` 等 crate，不寫指令語法。
//!
//! `items.rs` 由 T2 負責，`entities.rs`（村民商人與生怪磚）由 T4 負責，`map.rs`（地圖翻譯、設定、連接 Agent）由 J1 負責，`library.rs` 是存檔（P4-U1），`agent.rs` 是在這裡叫 Claude Code 翻譯（P4-U3），`server.rs`、`hosting.rs`、`cores.rs`、`packs.rs`、`people.rs`、`realms.rs` 是伺服器管理（P6，做完之前用 feature `servers` 關著）。新增後要登記到 `gui.rs`。

pub mod agent;
#[cfg(feature = "servers")]
pub mod cores;
pub mod entities;
pub mod items;
pub mod library;
pub mod map;
#[cfg(feature = "servers")]
pub mod hosting;
#[cfg(feature = "servers")]
pub mod packs;
#[cfg(feature = "servers")]
pub mod people;
#[cfg(feature = "servers")]
pub mod realms;
#[cfg(feature = "servers")]
pub mod server;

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
    /// 設定檔有讀不懂的地方時，給人看的說明。
    settings_problem: Option<String>,
    /// 有沒有伺服器管理（P6）。
    servers: bool,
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
            None if game.versions().iter().any(|version| version.release) => GameInfo::Missing {
                reason: "已安裝的遊戲檔案都打不開，可能損壞了。請在啟動器重新安裝，並啟動一次。".into(),
            },
            None => GameInfo::Missing {
                reason: "遊戲資料夾裡沒有正式版。請在啟動器安裝並啟動一次。".into()
            },
        },
        Err(e) => GameInfo::Missing { reason: e.to_string() },
    };
    let settings_problem = home.checked_settings().1;
    AppInfo {
        version: env!("CARGO_PKG_VERSION"),
        home: home.path().display().to_string(),
        game,
        settings_problem,
        servers: cfg!(feature = "servers"),
    }
}
