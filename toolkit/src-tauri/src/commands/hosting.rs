//! 伺服器的設定、備份與換版本（P6-U2、P6-U3）。基本的啟動和主控台在 `server.rs`。

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use anvilkit_component::Home;
use anvilkit_server::backup::{self, Saved};
use anvilkit_server::check;
use anvilkit_server::console::Core;
use anvilkit_server::create::Step;
use anvilkit_server::fetch::Cancel;
use anvilkit_server::folder::{Awake, BackupPlan, Config, Folder, Place, Servers};
use anvilkit_server::keeper;
use anvilkit_server::mojang::Versions;
use anvilkit_server::settings::{self, Refused, View};
use anvilkit_server::upgrade::{self, Progress};
use anvilkit_server::worlds;
use serde::{Deserialize, Serialize};
use tauri::ipc::{Channel, Response};
use tauri::{AppHandle, Manager, State};

use super::cores::choose;
use super::server::{Desk, Refusal, Reply, configured, stopped};

/// 圖示的來源最大多少。
const PICTURE: u64 = 20 << 20;

#[derive(Serialize)]
pub struct Settings {
    #[serde(flatten)]
    view: View,
    #[serde(flatten)]
    machine: Machine,
    total_mb: u64,
    has_icon: bool,
}

/// AnvilKit 自己的設定，不在 `server.properties` 裡。
#[derive(Serialize, Deserialize)]
pub struct Machine {
    memory_mb: u32,
    /// `null` 是自動選。
    java: Option<PathBuf>,
    awake: Awake,
    /// 當掉後自動重開。
    restart: bool,
}

#[tauri::command(async)]
pub fn server_settings(id: String, home: State<'_, Home>) -> Reply<Settings> {
    let (folder, config) = configured(&home, &id)?;
    let view = settings::view(&folder, &config).map_err(|e| format!("讀不到 server.properties（{e}）。"))?;
    let has_icon = folder.files(&config).join("server-icon.png").is_file();
    let machine = Machine { memory_mb: config.memory_mb, java: config.java, awake: config.awake, restart: config.restart };
    Ok(Settings { view, machine, total_mb: check::memory(), has_icon })
}

/// `stamp` 是讀取時拿到的；`null` 是使用者決定蓋掉外面的修改。
#[tauri::command(async)]
pub fn server_save_settings(
    id: String, changes: BTreeMap<String, String>, stamp: Option<String>, home: State<'_, Home>,
) -> Result<(), Refused> {
    let (folder, config) = configured(&home, &id).map_err(|message| Refused::Failed { message })?;
    settings::save(&Servers::new(&home), &folder, &config, &changes, stamp.as_deref())
}

/// 改記憶體、Java、睡眠和自動重開。下次啟動才會用到。
#[tauri::command(async)]
pub fn server_configure(id: String, machine: Machine, home: State<'_, Home>) -> Reply<()> {
    let Machine { memory_mb, java, awake, restart } = machine;
    let (folder, _) = configured(&home, &id)?;
    let total = check::memory();
    if memory_mb < 1_024 || (total > 0 && u64::from(memory_mb) + 2_048 > total) {
        return Err("記憶體最少 1024 MB，而且要留 2 GB 給 Windows。".into());
    }
    if let Some(java) = &java
        && (!java.is_file() || !java.file_name().is_some_and(|name| name.eq_ignore_ascii_case("java.exe")))
    {
        return Err("請選 java.exe。".into());
    }
    let set = |config: &mut Config| {
        (config.memory_mb, config.java, config.awake, config.restart) = (memory_mb, java, awake, restart);
    };
    folder.change(set).map_err(|e| format!("沒有存檔（{e}）。"))
}

/// 目前的圖示（PNG）。沒有時是空的。
#[tauri::command(async)]
pub fn server_icon(id: String, home: State<'_, Home>) -> Reply<Response> {
    let (folder, config) = configured(&home, &id)?;
    Ok(Response::new(fs::read(folder.files(&config).join("server-icon.png")).unwrap_or_default()))
}

/// 使用者選的圖。縮小由畫面做，這裡只讀檔。
#[tauri::command(async)]
pub fn server_picture(path: PathBuf) -> Reply<Response> {
    let size = fs::metadata(&path).map_err(|e| format!("讀不到這張圖（{e}）。"))?.len();
    if size > PICTURE {
        return Err("這張圖超過 20 MB，請選小一點的。".into());
    }
    let bytes = fs::read(&path).map_err(|e| format!("讀不到這張圖（{e}）。"))?;
    let known = bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.starts_with(b"\xff\xd8\xff");
    if known { Ok(Response::new(bytes)) } else { Err("只能用 PNG 或 JPG 圖片。".into()) }
}

#[tauri::command(async)]
pub fn server_set_icon(id: String, png: Vec<u8>, home: State<'_, Home>) -> Reply<()> {
    let (folder, config) = configured(&home, &id)?;
    settings::set_icon(&folder, &config, &png).map_err(|e| format!("沒有換成新的圖示（{e}）。"))
}

#[derive(Serialize)]
pub struct Backups {
    plan: BackupPlan,
    /// 本機的備份實際放在哪裡，以及它會不會被同步到雲端。
    folder: PathBuf,
    synced: bool,
    world: String,
    /// 使用中的世界放在伺服器的資料夾外面，備份之後不能直接還原。
    outside: bool,
    /// 新的在前。
    saved: Vec<Copy>,
    /// 換版本或種類之後還沒有成功啟動過，可以換回什麼。
    previous: Option<Before>,
    core: Core,
    build: Option<u32>,
}

#[derive(Serialize)]
struct Before {
    version: String,
    core: Core,
    build: Option<u32>,
}

#[derive(Serialize)]
struct Copy {
    #[serde(flatten)]
    saved: Saved,
    /// 檔案真的還在。
    here: bool,
    there: bool,
}

#[tauri::command(async)]
pub fn server_backups(id: String, home: State<'_, Home>) -> Reply<Backups> {
    let (folder, config) = configured(&home, &id)?;
    let place = backup::local_folder(&folder, &config.backup, &backup::fallback());
    backup::find_moved(&folder, &config.backup, &backup::fallback());
    let mut saved: Vec<Copy> = backup::book(&folder)
        .saved
        .into_iter()
        .map(|saved| Copy {
            here: saved.local.as_ref().is_some_and(|path| path.is_file()),
            there: saved.google.is_some() || saved.cloud.as_ref().is_some_and(|path| path.is_file()),
            saved,
        })
        .collect();
    saved.sort_by_key(|copy| std::cmp::Reverse(copy.saved.time));
    Ok(Backups {
        synced: backup::is_synced(&place),
        folder: place,
        outside: !backup::is_inside(&keeper::world(&folder, &config)),
        world: keeper::world(&folder, &config),
        saved,
        core: config.core,
        build: config.build,
        previous: config.previous.map(|before| Before { version: before.version, core: before.core.unwrap_or(config.core), build: before.build }),
        plan: config.backup,
    })
}

/// 改備份的方式。從本機改成雲端時，`bring` 是舊的要不要一起放上去；不要的一直留在本機。
#[tauri::command(async)]
pub fn server_backup_plan(id: String, plan: BackupPlan, bring: bool, home: State<'_, Home>) -> Reply<()> {
    let (folder, config) = configured(&home, &id)?;
    if plan.to == Place::CloudFolder && !plan.cloud_folder.as_ref().is_some_and(|folder| folder.is_dir()) {
        return Err("請先選同步資料夾。".into());
    }
    if plan.keep == 0 || plan.number > 1_000 {
        return Err("份數和間隔要大於 0。".into());
    }
    if let Some(reason) = backup::misplaced(&folder, &config, &plan, &backup::fallback()) {
        return Err(reason);
    }
    if plan.to == Place::CloudFolder && backup::overlaps(&folder, &plan, &backup::fallback()) {
        return Err("同步資料夾和本機的備份位置是同一個地方，這樣只會有一份。請換一個資料夾。".into());
    }
    backup::plan_changed(&folder, &config.backup, &plan, bring).map_err(|e| format!("沒有存檔（{e}）。"))?;
    folder.change(|config| config.backup = plan).map_err(|e| format!("沒有存檔（{e}）。"))
}

/// 做到哪裡。數字是位元組。
#[derive(Clone, Copy, Serialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum Doing {
    Backup { done: u64, total: u64 },
    Restore { done: u64, total: u64 },
    /// 複製要加入的世界。
    Import { done: u64, total: u64 },
    #[serde(untagged)]
    Fetch(Step),
}

/// 把換版本的進度送給畫面。
pub fn doing(progress: Channel<Doing>) -> impl Fn(Progress) + Sync {
    move |step| {
        _ = progress.send(match step {
            Progress::Backup(done, total) => Doing::Backup { done, total },
            Progress::Step(step) => Doing::Fetch(step),
        });
    }
}

/// 需要一段時間、可以取消的工作；一次只做一個。`server_cancel` 取消它。
pub async fn work<T: Send + 'static>(
    app: AppHandle, action: impl FnOnce(&AppHandle, &Cancel) -> Result<T, Refusal> + Send + 'static,
) -> Result<T, Refusal> {
    let cancel = app.state::<Desk>().begin()?;
    let worker = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || action(&worker, &cancel)).await;
    app.state::<Desk>().end();
    result.unwrap_or_else(|e| Err(Refusal::Failed(format!("程式出錯（{e}）。"))))
}

/// 確認已經停止，並先整理上次還原到一半的世界，否則接下來的工作會以為沒有世界。
pub fn at_rest(app: &AppHandle, id: &str) -> Result<(Folder, Config), Refusal> {
    let (folder, config) = configured(&app.state::<Home>(), id).map_err(Refusal::Failed)?;
    stopped(&folder).map_err(Refusal::Failed)?;
    let _lock = folder.lock().ok().flatten().ok_or_else(|| Refusal::Failed("請先停止伺服器。".into()))?;
    backup::tidy(&folder, &config).map_err(|e| Refusal::Failed(format!("{e}。")))?;
    Ok((folder, config))
}

pub fn refused(what: &'static str) -> impl Fn(std::io::Error) -> Refusal {
    move |e| if backup::is_cancelled(&e) { Refusal::Cancelled } else { Refusal::Failed(format!("{what}（{e}）。")) }
}

/// 伺服器停止時手動備份。執行中的由保管程序做，見 `Ask::Backup`。
#[tauri::command]
pub async fn server_backup(app: AppHandle, id: String, progress: Channel<Doing>) -> Result<String, Refusal> {
    work(app, move |app, cancel| {
        let (folder, config) = at_rest(app, &id)?;
        let world = worlds::in_use(&folder, &config).map_err(refused("沒有備份"))?;
        let report = |done, total| _ = progress.send(Doing::Backup { done, total });
        let saved = backup::offline(&folder, &config, &world, true, false, cancel, &report);
        Ok(saved.map_err(refused("沒有備份"))?.file)
    })
    .await
}

/// 畫面上說會換掉 `world`；另一個視窗可能已經切換過，這時不能換掉別的。
fn still_used(folder: &Folder, config: &Config, world: &str) -> Result<(), Refusal> {
    let now = worlds::in_use(folder, config).map_err(refused("沒有還原"))?;
    if now == world {
        return Ok(());
    }
    Err(Refusal::Failed(format!("目前使用的世界已經換成「{now}」，所以沒有還原。請再按一次「還原」，看清楚會換掉哪一個。")))
}

/// 還原到目前使用的世界 `world`。現在的世界改名留著。
#[tauri::command]
pub async fn server_restore(
    app: AppHandle, id: String, file: String, world: String, progress: Channel<Doing>,
) -> Result<(), Refusal> {
    work(app, move |app, cancel| {
        let (folder, _) = at_rest(app, &id)?;
        let _lock = folder.lock().ok().flatten().ok_or_else(|| Refusal::Failed("請先停止伺服器。".into()))?;
        // 換回去做到一半時會記著「世界已經還原好」；世界要換成別的了，那個紀錄不能再用。
        upgrade::recover(&folder).map_err(refused("上次換到一半的檔案整理不好"))?;
        // 整理之後可能換成了另一個版本或種類。
        let (_, config) = configured(&app.state::<Home>(), &id).map_err(Refusal::Failed)?;
        still_used(&folder, &config, &world)?;
        let report = |done, total| _ = progress.send(Doing::Restore { done, total });
        backup::restore_saved(&folder, &config, &file, &world, cancel, &report)
            .map_err(refused("沒有還原，原來的世界還在"))?;
        // 換回舊的世界也算改變，下次照樣要備份。
        let _ = backup::change(&folder, |book| book.touch(&world));
        Ok(())
    })
    .await
}

/// 可以換成哪些版本。會連到 Mojang。
#[tauri::command(async)]
pub fn server_newer(id: String, home: State<'_, Home>) -> Reply<Vec<String>> {
    let (_, config) = configured(&home, &id)?;
    let list = Versions::fetch().map_err(|e| e.to_string())?;
    Ok(upgrade::newer(&list, &config).into_iter().map(str::to_owned).collect())
}

#[tauri::command]
pub async fn server_upgrade(
    app: AppHandle, id: String, version: String, test_build: bool, progress: Channel<Doing>,
) -> Result<(), Refusal> {
    work(app, move |app, cancel| {
        let (folder, config) = at_rest(app, &id)?;
        let build = choose(config.core, &version, test_build, cancel)?;
        Ok(upgrade::upgrade(&app.state::<Home>(), &folder, &version, build, cancel, &doing(progress))?)
    })
    .await
}

#[tauri::command]
pub async fn server_go_back(app: AppHandle, id: String, progress: Channel<Doing>) -> Result<(), Refusal> {
    work(app, move |app, cancel| {
        let (folder, _) = at_rest(app, &id)?;
        let report = |done, total| _ = progress.send(Doing::Restore { done, total });
        Ok(upgrade::go_back(&folder, cancel, &report)?)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restoring_checks_which_world_is_in_use() {
        let dir = tempfile::tempdir().unwrap();
        let folder = Servers::new(&Home::at(dir.path())).folder("a").unwrap();
        let config = Config::new("甲", "1.21.11");
        fs::create_dir_all(folder.files(&config)).unwrap();
        fs::write(folder.files(&config).join("server.properties"), "level-name=乙\n").unwrap();
        assert!(still_used(&folder, &config, "乙").is_ok());
        assert!(matches!(still_used(&folder, &config, "world"), Err(Refusal::Failed(reason)) if reason.contains("「乙」")));
    }
}
