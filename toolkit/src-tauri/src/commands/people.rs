//! 玩家管理（P6-U4）。執行中的動作由保管程序送，見 `Ask::Player`；這裡是停止時的，以及清單和紀錄。

use anvilkit_component::Home;
use anvilkit_server::journal;
use anvilkit_server::link::{self, Presence};
use anvilkit_server::players::{self, Act, Done, Overview};
use anvilkit_server::properties::Properties;
use anvilkit_server::settings;
use tauri::State;

use super::server::{Reply, configured, stopped};

#[tauri::command(async)]
pub fn server_players(id: String, home: State<'_, Home>) -> Reply<Overview> {
    let (folder, config) = configured(&home, &id)?;
    // 執行中的伺服器不會重讀設定檔，要看它正在用的，才知道現在是不是任何人都進得來。
    let values = if matches!(link::presence(&folder), Ok(Presence::Kept | Presence::Lost(_))) {
        settings::running(&folder)
    } else {
        let text = std::fs::read(folder.files(&config).join("server.properties")).unwrap_or_default();
        Properties::parse(&text).all()
    };
    Ok(Overview {
        lists: players::read_patiently(&folder, &config),
        pending: players::pending(&folder),
        whitelist: values.get("white-list").is_some_and(|value| value == "true"),
    })
}

/// 停止時的動作。傳回 `true` 是做好了，`false` 是下次啟動後才會送出。
/// 執行中只收 OP 的等級：指令做不到，記下來等下次啟動之前改。
#[tauri::command(async)]
pub fn server_player_act(id: String, act: Act, home: State<'_, Home>) -> Reply<bool> {
    let (folder, config) = configured(&home, &id)?;
    if matches!(act, Act::Level { .. }) && matches!(link::presence(&folder), Ok(Presence::Kept)) {
        act.check()?;
        let later = players::change_pending(&folder, |all| {
            all.acts.retain(|other| !matches!(other, Act::Level { name, .. } if name.eq_ignore_ascii_case(act.who())));
            all.acts.push(act);
        });
        return later.map(|()| false).map_err(|e| format!("沒有記下來（{e}）。"));
    }
    stopped(&folder)?;
    players::offline(&folder, &config, &act).map_err(|e| e.to_string())
}

/// 不要送出還在等的那一件。
#[tauri::command(async)]
pub fn server_player_forget(id: String, act: Act, home: State<'_, Home>) -> Reply<()> {
    let (folder, _) = configured(&home, &id)?;
    players::change_pending(&folder, |all| all.acts.retain(|other| *other != act))
        .map_err(|e| format!("沒有取消（{e}）。"))
}

/// 新的在前。
#[tauri::command(async)]
pub fn server_history(id: String, home: State<'_, Home>) -> Reply<Vec<Done>> {
    let (folder, _) = configured(&home, &id)?;
    let mut all: Vec<Done> = journal::read(&players::history(&folder));
    all.reverse();
    Ok(all)
}

/// 修復清單檔，傳回原檔的副本在哪裡。`remove` 是 `null` 時整個檔案換成空的。
#[tauri::command(async)]
pub fn server_repair(id: String, file: String, remove: Option<Vec<usize>>, home: State<'_, Home>) -> Reply<String> {
    let (folder, config) = configured(&home, &id)?;
    stopped(&folder)?;
    let copy = players::repair(&folder, &config, &file, remove.as_deref()).map_err(|e| format!("沒有修好（{e}）。"))?;
    Ok(copy.display().to_string())
}
