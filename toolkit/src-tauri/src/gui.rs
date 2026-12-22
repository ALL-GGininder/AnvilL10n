//! 圖形介面的外殼。

use std::path::PathBuf;

use anvilkit_component::Home;
use tauri::{WebviewUrl, WebviewWindowBuilder};

use crate::{commands, mcasset, theme};

pub fn run() -> tauri::Result<()> {
    let home = Home::locate();
    let webview: PathBuf = home.webview();
    tauri::Builder::default()
        .manage(mcasset::Assets::default())
        .manage(theme::Themes::default())
        .manage(home)
        .register_asynchronous_uri_scheme_protocol(mcasset::SCHEME, mcasset::handle)
        .invoke_handler(tauri::generate_handler![
            commands::app_info,
            commands::items::versions,
            commands::items::build_item,
            commands::items::parse_item,
        ])
        .setup(|app| {
            WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
                .title("AnvilKit")
                .inner_size(1280.0, 800.0)
                .min_inner_size(960.0, 540.0)
                // 和設定、元件放在同一個資料夾，移除時只要刪一個地方。
                .data_directory(webview)
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
}
