//! 圖形介面的外殼。

use std::path::PathBuf;

use anvilkit_agent::{Runner, Terminal};
use anvilkit_component::{Home, LOCK, try_write};
use anvilkit_mcp::link::Sessions;
use tauri::{Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use crate::{closing, commands, mcasset, theme};

/// WebView2 平常會在背景連到 Microsoft（更新瀏覽器零件、實驗設定、使用統計）。介面用不到，全部關掉，
/// 程式才像「關於」裡寫的那樣不連網路。設定這個會蓋掉 Tauri 的預設值，所以第一項照抄。
const BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
    --disable-background-networking --disable-component-update";

/// 還沒有視窗時，用系統的訊息視窗說明，否則程式會無聲無息地消失。
pub fn alert(message: &str) {
    eprintln!("{message}");
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("AnvilKit 無法啟動")
        .set_description(message)
        .show();
}

/// 設定、元件和介面的暫存都要寫進這個資料夾，不能寫就開不了視窗。
fn unusable(home: &Home) -> Option<String> {
    let reason = try_write(home.path()).err()?;
    Some(format!(
        "AnvilKit 不能寫入自己的資料夾：\n{}\n\n原因：{reason}\n\n請確認磁碟還有空間、這個位置不是檔案，而且你的帳號可以寫入，再重新開啟。",
        home.path().display()
    ))
}

pub fn run() -> Result<(), String> {
    let home = Home::locate();
    if let Some(message) = unusable(&home) {
        return Err(message);
    }
    if tauri::webview_version().is_err() {
        return Err("找不到 Microsoft Edge WebView2 Runtime，AnvilKit 要用它顯示畫面。\n\n請到 https://developer.microsoft.com/microsoft-edge/webview2/ 下載「常青版」並安裝，再重新開啟。".into());
    }
    let webview: PathBuf = home.webview();
    let exe = std::env::current_exe().map_err(|e| format!("找不到主程式的位置（{e}）。請重新開啟。"))?;
    let builder = tauri::Builder::default();
    #[cfg(feature = "servers")]
    let builder = builder.manage(commands::server::Desk::default());
    builder
        .manage(mcasset::Assets::default())
        .manage(theme::Themes::default())
        .manage(commands::items::Translations::default())
        .manage(Sessions::new(&home, &LOCK))
        .manage(Runner::new(home.clone(), exe.clone()))
        .manage(Terminal::new(home.clone(), exe))
        .manage(commands::map::Installing::default())
        .manage(closing::Closing::default())
        .manage(home)
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event
                && closing::ask(window)
            {
                api.prevent_close();
            }
        })
        .register_asynchronous_uri_scheme_protocol(mcasset::SCHEME, mcasset::handle)
        .invoke_handler(tauri::generate_handler![
            closing::answer_close,
            commands::app_info,
            commands::items::versions,
            commands::items::build_item,
            commands::items::parse_item,
            commands::items::preview_item,
            commands::items::item_catalog,
            commands::items::search_items,
            commands::items::describe_item,
            commands::items::best_enchantments,
            commands::items::enchant_groups,
            commands::entities::preview_villager,
            commands::entities::preview_spawner,
            commands::entities::parse_villager,
            commands::entities::parse_spawner,
            commands::entities::entity_catalog,
            commands::entities::search_mobs,
            commands::entities::describe_mob,
            commands::library::library_list,
            commands::library::library_load,
            commands::library::library_save,
            commands::library::library_rename,
            commands::library::library_delete,
            commands::agent::agent_check,
            commands::agent::agent_start,
            commands::agent::agent_state,
            commands::agent::agent_stop,
            commands::agent::terminal_open,
            commands::agent::terminal_write,
            commands::agent::terminal_resize,
            commands::agent::terminal_close,
            commands::map::component_status,
            commands::map::component_install,
            commands::map::component_call,
            commands::map::get_settings,
            commands::map::change_settings,
            commands::map::pick_path,
            commands::map::pick_files,
            commands::map::show_in_folder,
            commands::map::agent_setup,
            commands::map::agent_copied,
            commands::map::test_connection,
            #[cfg(feature = "servers")]
            commands::server::server_list,
            #[cfg(feature = "servers")]
            commands::server::server_choices,
            #[cfg(feature = "servers")]
            commands::server::server_create,
            #[cfg(feature = "servers")]
            commands::server::server_cancel,
            #[cfg(feature = "servers")]
            commands::server::server_adopt,
            #[cfg(feature = "servers")]
            commands::server::server_accept_eula,
            #[cfg(feature = "servers")]
            commands::server::server_show_eula,
            #[cfg(feature = "servers")]
            commands::server::server_check,
            #[cfg(feature = "servers")]
            commands::server::server_start,
            #[cfg(feature = "servers")]
            commands::server::server_open,
            #[cfg(feature = "servers")]
            commands::server::server_ask,
            #[cfg(feature = "servers")]
            commands::server::server_leave,
            #[cfg(feature = "servers")]
            commands::server::server_end_lost,
            #[cfg(feature = "servers")]
            commands::server::server_events,
            #[cfg(feature = "servers")]
            commands::server::server_place,
            #[cfg(feature = "servers")]
            commands::server::server_rename,
            #[cfg(feature = "servers")]
            commands::server::server_remove,
            #[cfg(feature = "servers")]
            commands::hosting::server_settings,
            #[cfg(feature = "servers")]
            commands::hosting::server_save_settings,
            #[cfg(feature = "servers")]
            commands::hosting::server_configure,
            #[cfg(feature = "servers")]
            commands::hosting::server_icon,
            #[cfg(feature = "servers")]
            commands::hosting::server_picture,
            #[cfg(feature = "servers")]
            commands::hosting::server_set_icon,
            #[cfg(feature = "servers")]
            commands::hosting::server_backups,
            #[cfg(feature = "servers")]
            commands::hosting::server_backup_plan,
            #[cfg(feature = "servers")]
            commands::hosting::server_backup,
            #[cfg(feature = "servers")]
            commands::hosting::server_restore,
            #[cfg(feature = "servers")]
            commands::hosting::server_newer,
            #[cfg(feature = "servers")]
            commands::hosting::server_upgrade,
            #[cfg(feature = "servers")]
            commands::hosting::server_go_back,
            #[cfg(feature = "servers")]
            commands::people::server_players,
            #[cfg(feature = "servers")]
            commands::people::server_player_act,
            #[cfg(feature = "servers")]
            commands::people::server_player_forget,
            #[cfg(feature = "servers")]
            commands::people::server_history,
            #[cfg(feature = "servers")]
            commands::people::server_repair,
            #[cfg(feature = "servers")]
            commands::realms::server_worlds,
            #[cfg(feature = "servers")]
            commands::realms::server_world_size,
            #[cfg(feature = "servers")]
            commands::realms::server_world_switch,
            #[cfg(feature = "servers")]
            commands::realms::server_world_create,
            #[cfg(feature = "servers")]
            commands::realms::server_world_import,
            #[cfg(feature = "servers")]
            commands::realms::server_world_delete,
            #[cfg(feature = "servers")]
            commands::realms::server_deaths,
            #[cfg(feature = "servers")]
            commands::realms::server_usage,
            #[cfg(feature = "servers")]
            commands::packs::server_packs,
            #[cfg(feature = "servers")]
            commands::packs::server_pack_add,
            #[cfg(feature = "servers")]
            commands::packs::server_pack_later,
            #[cfg(feature = "servers")]
            commands::packs::server_pack_remove,
            #[cfg(feature = "servers")]
            commands::packs::server_check_resource,
            #[cfg(feature = "servers")]
            commands::packs::server_set_resource,
            #[cfg(feature = "servers")]
            commands::packs::server_peek,
            #[cfg(feature = "servers")]
            commands::cores::server_paper_versions,
            #[cfg(feature = "servers")]
            commands::cores::server_paper_builds,
            #[cfg(feature = "servers")]
            commands::cores::server_paper_newer,
            #[cfg(feature = "servers")]
            commands::cores::server_switch_core,
            #[cfg(feature = "servers")]
            commands::cores::server_update_paper,
            #[cfg(feature = "servers")]
            commands::cores::server_addons,
            #[cfg(feature = "servers")]
            commands::cores::server_addon_add,
            #[cfg(feature = "servers")]
            commands::cores::server_addon_toggle,
            #[cfg(feature = "servers")]
            commands::cores::server_addon_remove,
            #[cfg(feature = "servers")]
            commands::cores::server_show_page,
            #[cfg(feature = "servers")]
            commands::cores::server_paper_files,
            #[cfg(feature = "servers")]
            commands::cores::server_open_paper_file,
        ])
        .setup(|app| {
            closing::watch();
            // 清掉上次裝到一半的東西和舊版元件；檔案很多時要花一點時間，不擋住視窗。
            let home = app.state::<Home>().inner().clone();
            tauri::async_runtime::spawn_blocking(move || anvilkit_component::clean(&home, &LOCK));
            let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
                .title("AnvilKit")
                .inner_size(1280.0, 800.0)
                .min_inner_size(960.0, 540.0)
                // 和設定、元件放在同一個資料夾，移除時只要刪一個地方。
                .data_directory(webview)
                .additional_browser_args(BROWSER_ARGS)
                .build();
            match window {
                Ok(window) => closing::ready(&window),
                Err(error) => {
                    // 從這裡回傳錯誤時 Tauri 會直接當掉，所以自己說明、自己結束。
                    alert(&format!(
                        "視窗開不起來：{error}\n\n請重新開啟；一直失敗時，請重新安裝 Microsoft Edge WebView2 Runtime。"
                    ));
                    std::process::exit(1);
                }
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .map_err(|error| format!("視窗開不起來：{error}"))?
        .run(|app, event| {
            // 視窗已經關了：先停下 Claude，再等元件自己結束；10 秒後強制停止。
            if let RunEvent::Exit = event {
                if let Err(e) = commands::agent::end_all(app) {
                    eprintln!("{e}");
                }
                tauri::async_runtime::block_on(app.state::<Sessions>().close());
            }
        });
    Ok(())
}
