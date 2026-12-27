//! 資料包、伺服器資源包，以及看一眼要加入的世界（P6-U8、P6-U9）。

use std::path::PathBuf;

use anvilkit_component::Home;
use anvilkit_component::library::recycle;
use anvilkit_server::folder::Servers;
use anvilkit_server::link::{self, Presence};
use anvilkit_server::packs::{self, Act, Checked, Pack};
use anvilkit_server::players;
use anvilkit_server::settings::{self, Refused};
use anvilkit_server::worlds::{self, Peek};
use serde::Serialize;
use tauri::{AppHandle, State};

use super::hosting::{refused, work};
use super::server::{Refusal, Reply, configured, stopped};

#[derive(Serialize)]
pub struct Packs {
    world: String,
    packs: Vec<Pack>,
    /// 停止時從 `level.dat` 看到的；執行中要問伺服器。`None` 是看不出來。
    enabled: Option<Vec<String>>,
    /// 停用過的。兩邊都沒有的，下次啟動時遊戲會自己啟用。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    disabled: Vec<String>,
    /// 下次啟動後才會送出的。
    pending: Vec<Act>,
}

#[tauri::command(async)]
pub fn server_packs(id: String, home: State<'_, Home>) -> Reply<Packs> {
    let (folder, config) = configured(&home, &id)?;
    Ok(Packs {
        world: anvilkit_server::keeper::world(&folder, &config),
        packs: packs::list(&folder, &config).map_err(|e| format!("讀不到資料包（{e}）。"))?,
        enabled: packs::enabled(&folder, &config),
        disabled: packs::disabled(&folder, &config),
        pending: players::pending_packs(&folder),
    })
}

/// 複製一個資料包進來。執行中也可以；要不要先備份由畫面決定。
#[tauri::command]
pub async fn server_pack_add(app: AppHandle, id: String, path: PathBuf) -> Result<Pack, Refusal> {
    work(app, move |app, cancel| {
        let (folder, config) = configured(&tauri::Manager::state::<Home>(app), &id).map_err(Refusal::Failed)?;
        packs::add(&folder, &config, &path, cancel).map_err(|e| match e.kind() {
            std::io::ErrorKind::InvalidInput => Refusal::Failed(e.to_string()),
            _ => refused("沒有加入資料包")(e),
        })
    })
    .await
}

/// 停止時：記下來，下次啟動後送出。執行中用 `Ask::Pack`。
#[tauri::command(async)]
pub fn server_pack_later(id: String, act: Act, home: State<'_, Home>) -> Reply<()> {
    let (folder, _) = configured(&home, &id)?;
    stopped(&folder)?;
    act.check()?;
    players::change_pending_packs(&folder, |all| {
        // 同一個資料包只留最後決定的。
        all.retain(|other| other.name() != act.name());
        all.push(act);
    })
    .map_err(|e| format!("沒有記下來（{e}）。"))
}

/// 不要送出還在等的那一件。
#[tauri::command(async)]
pub fn server_pack_forget(id: String, act: Act, home: State<'_, Home>) -> Reply<()> {
    let (folder, _) = configured(&home, &id)?;
    players::change_pending_packs(&folder, |all| all.retain(|other| *other != act))
        .map_err(|e| format!("沒有取消（{e}）。"))
}

/// 移到資源回收筒。執行中要先由畫面停用。
#[tauri::command(async)]
pub fn server_pack_remove(id: String, name: String, home: State<'_, Home>) -> Reply<()> {
    let (folder, config) = configured(&home, &id)?;
    packs::remove(&folder, &config, &name, &recycle).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => e.to_string(),
        _ if matches!(link::presence(&folder), Ok(Presence::Kept)) => format!("沒有移除，伺服器可能正在使用它（{e}）。請停止伺服器再試。"),
        _ => format!("沒有移除，檔案還在（{e}）。"),
    })?;
    players::change_pending_packs(&folder, |all| all.retain(|act| act.name() != name)).map_err(|e| format!("沒有存檔（{e}）。"))
}

/// 下載資源包一次並檢查。只有使用者按「檢查」時才連到這個網址。
#[tauri::command]
pub async fn server_check_resource(app: AppHandle, id: String, url: String) -> Result<Checked, Refusal> {
    work(app, move |app, cancel| {
        let (folder, config) = configured(&tauri::Manager::state::<Home>(app), &id).map_err(Refusal::Failed)?;
        let formats = packs::formats(&folder.game_jar(&config)).map_err(refused("讀不到伺服器的版本"))?;
        packs::check_resource(&url, formats.resource, cancel, &|_| {}).map_err(|reason| if cancel.is() { Refusal::Cancelled } else { Refusal::Failed(reason) })
    })
    .await
}

/// 換資源包；`checked` 是剛才檢查的結果。兩個都是 `null` 時不用資源包。
#[tauri::command(async)]
pub fn server_set_resource(
    id: String, url: Option<String>, sha1: Option<String>, uuid: Option<String>, home: State<'_, Home>,
) -> Result<(), Refused> {
    let (folder, config) = configured(&home, &id).map_err(|message| Refused::Failed { message })?;
    let checked = match (&url, sha1, uuid) {
        (Some(_), Some(sha1), Some(id)) => Some(Checked { sha1, id, size: 0, about: String::new(), fits: None }),
        (None, ..) => None,
        _ => return Err(Refused::Failed { message: "請先檢查這個網址。".into() }),
    };
    let changes = packs::resource_settings(url.as_deref().zip(checked.as_ref()));
    settings::save(&Servers::new(&home), &folder, &config, &changes, None)
}

/// 建立伺服器之前，看一眼要用的世界是哪個版本。只讀不改。
#[tauri::command(async)]
pub fn server_peek(path: PathBuf) -> Reply<Peek> {
    worlds::peek(&path).map_err(|e| format!("不能使用這個世界：{e}"))
}
