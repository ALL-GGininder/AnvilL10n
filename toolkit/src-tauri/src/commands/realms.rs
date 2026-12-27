//! 多個世界、死亡紀錄和用量（P6-U5、P6-U6）。

use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;

use anvilkit_component::Home;
use anvilkit_component::library::recycle;
use anvilkit_core::game::Lang;
use anvilkit_server::deaths::{self, Death};
use anvilkit_server::fetch::Cancel;
use anvilkit_server::folder::read_json;
use anvilkit_server::journal;
use anvilkit_server::keeper::Running;
use anvilkit_server::phrases;
use anvilkit_server::usage::{self, Usage};
use anvilkit_server::worlds::{self, World};
use serde::Serialize;
use tauri::ipc::Channel;
use tauri::{AppHandle, State};

use super::hosting::{Doing, at_rest, refused, work};
use super::server::{Refusal, Reply, configured, stopped};
use crate::theme;

fn failed(what: &'static str) -> impl Fn(io::Error) -> String {
    move |e| match e.kind() {
        // 這幾種的說明已經是完整的句子。
        io::ErrorKind::InvalidInput | io::ErrorKind::NotFound if e.get_ref().is_some() => e.to_string(),
        _ => format!("{what}（{e}）。"),
    }
}

#[tauri::command(async)]
pub fn server_worlds(id: String, home: State<'_, Home>) -> Reply<Vec<World>> {
    let (folder, config) = configured(&home, &id)?;
    // 上次加入或刪除到一半就被結束的，先整理好才列；正在執行或做別的事時不動。
    if let Ok(Some(_lock)) = folder.lock() {
        let _ = worlds::tidy(&folder, &config);
    }
    Ok(worlds::list(&folder, &config))
}

/// 一個世界多大（位元組）。檔案很多時要一點時間，所以清單先顯示，大小另外問。
#[tauri::command(async)]
pub fn server_world_size(id: String, world: String, home: State<'_, Home>) -> Reply<u64> {
    let (folder, config) = configured(&home, &id)?;
    worlds::size(&folder, &config, &world, &Cancel::default()).map_err(failed("算不出大小"))
}

#[tauri::command(async)]
pub fn server_world_switch(id: String, world: String, home: State<'_, Home>) -> Reply<()> {
    let (folder, config) = configured(&home, &id)?;
    stopped(&folder)?;
    let _lock = folder.lock().ok().flatten().ok_or("請先停止伺服器。")?;
    worlds::switch(&folder, &config, &world, &|_| Ok(())).map_err(failed("沒有切換"))
}

/// `settings` 是世界專屬的欄位。下次啟動時遊戲才會產生這個世界。
#[tauri::command(async)]
pub fn server_world_create(id: String, name: String, settings: BTreeMap<String, String>, home: State<'_, Home>) -> Reply<()> {
    let (folder, config) = configured(&home, &id)?;
    worlds::create(&folder, &config, &name, settings).map_err(failed("沒有建立"))
}

/// 從資料夾或 zip 加入世界。複製，原來的不動。
#[tauri::command]
pub async fn server_world_import(
    app: AppHandle, id: String, path: PathBuf, name: String, progress: Channel<Doing>,
) -> Result<(), Refusal> {
    work(app, move |app, cancel| {
        let (folder, config) = at_rest(app, &id)?;
        // 途中啟動伺服器的話，會清掉解到一半的資料夾。
        let _lock = folder.lock().ok().flatten().ok_or_else(|| Refusal::Failed("請先停止伺服器。".into()))?;
        let report = |done, total| _ = progress.send(Doing::Import { done, total });
        worlds::import(&folder, &config, &path, &name, cancel, &report).map_err(|e| match e.kind() {
            io::ErrorKind::InvalidInput => Refusal::Failed(e.to_string()),
            _ => refused("沒有加入世界")(e),
        })
    })
    .await
}

#[tauri::command(async)]
pub fn server_world_delete(id: String, world: String, home: State<'_, Home>) -> Reply<()> {
    let (folder, config) = configured(&home, &id)?;
    stopped(&folder)?;
    let _lock = folder.lock().ok().flatten().ok_or("請先停止伺服器。")?;
    worlds::delete(&folder, &config, &world, &recycle).map_err(failed("沒有刪除，檔案還在"))
}

#[derive(Serialize)]
pub struct Told {
    #[serde(flatten)]
    death: Death,
    /// 中文的句子；沒有中文語言檔時是英文原文。
    say: String,
}

/// 新的在前。
#[tauri::command(async)]
pub fn server_deaths(id: String, home: State<'_, Home>) -> Reply<Vec<Told>> {
    let (folder, config) = configured(&home, &id)?;
    // 先找同一個版本的，沒有安裝時用最新的；死亡訊息很少改。
    let lang: Option<Lang> = theme::game().ok().and_then(|game| {
        let latest = game.latest_release().map(|latest| latest.id);
        [Some(config.version.clone()), latest].into_iter().flatten().find_map(|version| game.lang(&version, "zh_tw").ok())
    });
    let mut all: Vec<Death> = journal::read(&deaths::file(&folder));
    all.reverse();
    Ok(all
        .into_iter()
        .map(|death| {
            let say = lang.as_ref().and_then(|lang| lang.get(&death.key)).map(|text| phrases::fill_in(text, &death.args));
            Told { say: say.unwrap_or_else(|| death.text.clone()), death }
        })
        .collect())
}

/// 執行中的 Java 用了多少。只有畫面正在看時才呼叫；沒有在執行時是 `null`。
#[tauri::command(async)]
pub fn server_usage(id: String, home: State<'_, Home>) -> Reply<Option<Usage>> {
    let (folder, _) = configured(&home, &id)?;
    let running: Option<Running> = read_json(&folder.run_file()).ok().flatten();
    Ok(running.and_then(|running| usage::read(running.java).ok()))
}
