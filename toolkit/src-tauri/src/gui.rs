//! 圖形介面的外殼。

use std::path::PathBuf;

use anvilkit_component::{Home, LOCK, Mode};
use anvilkit_mcp::link::Session;
use tauri::{Manager, RunEvent, WebviewUrl, WebviewWindowBuilder};

use crate::{commands, mcasset, theme};

pub fn run() -> tauri::Result<()> {
    let home = Home::locate();
    let webview: PathBuf = home.webview();
    tauri::Builder::default()
        .manage(mcasset::Assets::default())
        .manage(theme::Themes::default())
        .manage(commands::items::Translations::default())
        .manage(Session::new(home.clone(), LOCK.clone(), Mode::Ui))
        .manage(commands::map::Installing::default())
        .manage(home)
        .register_asynchronous_uri_scheme_protocol(mcasset::SCHEME, mcasset::handle)
        .invoke_handler(tauri::generate_handler![
            commands::app_info,
            commands::items::versions,
            commands::items::build_item,
            commands::items::parse_item,
            commands::items::preview_item,
            commands::items::item_catalog,
            commands::items::search_items,
            commands::items::describe_item,
            commands::map::component_status,
            commands::map::component_install,
            commands::map::component_call,
            commands::map::get_settings,
            commands::map::change_settings,
            commands::map::pick_path,
            commands::map::show_in_folder,
            commands::map::agent_setup,
            commands::map::agent_copied,
            commands::map::test_connection,
        ])
        .setup(|app| {
            // 清掉上次裝到一半的東西和舊版元件；檔案很多時要花一點時間，不擋住視窗。
            let home = app.state::<Home>().inner().clone();
            tauri::async_runtime::spawn_blocking(move || anvilkit_component::clean(&home, &LOCK));
            WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
                .title("AnvilKit")
                .inner_size(1280.0, 800.0)
                .min_inner_size(960.0, 540.0)
                // 和設定、元件放在同一個資料夾，移除時只要刪一個地方。
                .data_directory(webview)
                .build()?;
            Ok(())
        })
        .build(tauri::generate_context!())?
        .run(|app, event| {
            // 視窗已經關了，等元件自己結束；10 秒後強制停止。
            if let RunEvent::Exit = event {
                tauri::async_runtime::block_on(app.state::<Session>().close());
            }
        });
    Ok(())
}
