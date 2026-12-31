//! 介面呼叫的 command。只包裝 `anvilkit-core` 等 crate，不寫指令語法。
//!
//! `items.rs` 由 T2 負責，`entities.rs`（村民商人與生怪磚）由 T4 負責，`map.rs`（地圖翻譯、設定、連接 Agent）由 J1 負責，`library.rs` 是存檔（P4-U1），`agent.rs` 是在這裡叫 Claude Code 翻譯（P4-U3），`server.rs`、`hosting.rs`、`cores.rs`、`packs.rs`、`people.rs`、`realms.rs` 是伺服器管理（P6）。新增後要登記到 `gui.rs`。

pub mod agent;
pub mod cores;
pub mod entities;
pub mod items;
pub mod library;
pub mod map;
pub mod hosting;
pub mod packs;
pub mod people;
pub mod realms;
pub mod server;
#[cfg(test)]
mod strange_tests;

use anvilkit_component::Home;
use serde::Serialize;
use tauri::{State, WebviewWindow};
use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

use crate::theme;

/// 使用者是不是正在用這個視窗。Tauri 的 `is_focused` 看的是外層視窗自己有沒有鍵盤焦點，
/// 焦點移進裡面的 WebView2 之後就可能回答沒有，所以直接問 Windows 哪個視窗在最前面。
#[tauri::command]
pub fn in_front(window: WebviewWindow) -> bool {
    // SAFETY: 只是查詢，沒有參數。
    window.hwnd().is_ok_and(|own| own.0 == unsafe { GetForegroundWindow() })
}

#[derive(Serialize)]
pub struct AppInfo {
    version: &'static str,
    /// 設定與元件的資料夾。
    home: String,
    game: GameInfo,
    /// 設定檔有讀不懂的地方時，給人看的說明。
    settings_problem: Option<String>,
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
    }
}
