//! 伺服器的種類：Paper 的版本、換種類、更新，以及模組和外掛（P6-U11、P6-U12）。

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use anvilkit_component::Home;
use anvilkit_component::library::recycle;
use anvilkit_server::addons::{self, Addon};
use anvilkit_server::console::Core;
use anvilkit_server::create::{CreateError, Step};
use anvilkit_server::fetch::Cancel;
use anvilkit_server::folder::{Config, Folder};
use anvilkit_server::paper::{self, Build, Builds};
use anvilkit_server::{jar, java, upgrade};
use serde::Deserialize;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};

use super::hosting::{Doing, at_rest, doing, refused, work};
use super::server::{Refusal, Reply, configured, stopped};

/// 哪些遊戲版本有 Paper。使用者選了 Paper 才會連到 PaperMC。
#[tauri::command(async)]
pub fn server_paper_versions() -> Reply<Vec<String>> {
    paper::versions().map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn server_paper_builds(version: String) -> Reply<Builds> {
    paper::builds(&version).map_err(|e| e.to_string())
}

/// 同一個遊戲版本有沒有比較新的 Paper。使用者按了才查。
#[tauri::command(async)]
pub fn server_paper_newer(id: String, home: State<'_, Home>) -> Reply<Option<Build>> {
    let (_, config) = configured(&home, &id)?;
    let builds = paper::builds(&config.version).map_err(|e| e.to_string())?;
    Ok(paper::newer(&config, &builds))
}

/// 要用哪一次建置。測試版要使用者勾選過才會用。
pub fn choose(core: Core, version: &str, test_build: bool, cancel: &Cancel) -> Result<Option<Build>, Refusal> {
    if core != Core::Paper {
        return Ok(None);
    }
    let builds = paper::builds_until(version, cancel).map_err(CreateError::from)?;
    let build = if test_build { builds.test.or(builds.stable) } else { builds.stable };
    build.map(Some).ok_or_else(|| Refusal::Failed(format!("{version} 的 Paper 還沒有穩定版。")))
}

/// 換成另一種伺服器。`statistics` 是要不要讓 Paper 送匿名統計。
#[tauri::command]
pub async fn server_switch_core(
    app: AppHandle, id: String, core: Core, test_build: bool, statistics: bool, progress: Channel<Doing>,
) -> Result<(), Refusal> {
    work(app, move |app, cancel| {
        let (folder, config) = at_rest(app, &id)?;
        let build = choose(core, &config.version, test_build, cancel)?;
        let files = folder.files(&config);
        let choice = files.join("plugins/bStats/config.yml");
        let fresh = core == Core::Paper && !statistics && !choice.exists();
        if core == Core::Paper && !statistics {
            paper::stop_statistics(&files).map_err(refused("沒有換"))?;
        }
        let switched = upgrade::switch_core(&app.state::<Home>(), &folder, core, build, cancel, &doing(progress));
        if switched.is_err() && fresh {
            // 沒有換成，剛才寫的也拿掉。資料夾是空的才刪得掉。
            let _ = fs::remove_file(&choice);
            let _ = fs::remove_dir(files.join("plugins/bStats"));
            let _ = fs::remove_dir(files.join("plugins"));
        }
        Ok(switched?)
    })
    .await
}

#[tauri::command]
pub async fn server_update_paper(app: AppHandle, id: String, progress: Channel<Doing>) -> Result<(), Refusal> {
    work(app, move |app, cancel| {
        let (folder, config) = at_rest(app, &id)?;
        let builds = paper::builds_until(&config.version, cancel).map_err(CreateError::from)?;
        let build = paper::newer(&config, &builds).ok_or_else(|| Refusal::Failed("已經是最新的 Paper。".into()))?;
        Ok(upgrade::update_paper(&app.state::<Home>(), &folder, build, cancel, &doing(progress))?)
    })
    .await
}

/// 找不到合適的 Java 時，準備這個伺服器需要的：啟動器有就複製，沒有才下載。進度和建立伺服器時相同。
#[tauri::command]
pub async fn server_install_java(app: AppHandle, id: String, progress: Channel<Step>) -> Result<(), Refusal> {
    work(app, move |app, cancel| {
        let home = app.state::<Home>();
        let (folder, config) = configured(&home, &id).map_err(Refusal::Failed)?;
        let about =
            jar::about(&folder.game_jar(&config)).map_err(refused("讀不到伺服器的 jar，不知道需要哪一種 Java"))?;
        let report = |done, total| _ = progress.send(Step::Java { done, total });
        java::prepare(&home, &about.java, cancel, &report).map_err(CreateError::from)?;
        Ok(())
    })
    .await
}

/// 伺服器自己的檔案不見或壞掉時，照現在的版本重新下載。世界、設定和模組都不動。
#[tauri::command]
pub async fn server_download_again(app: AppHandle, id: String, progress: Channel<Doing>) -> Result<(), Refusal> {
    work(app, move |app, cancel| {
        let (folder, _) = at_rest(app, &id)?;
        Ok(upgrade::repair(&folder, cancel, &doing(progress))?)
    })
    .await
}

#[tauri::command(async)]
pub fn server_addons(id: String, home: State<'_, Home>) -> Reply<Vec<Addon>> {
    let (folder, config) = configured(&home, &id)?;
    addons::list(&folder, &config).map_err(|e| e.to_string())
}

/// 改模組和外掛都要先停止：伺服器只在啟動時讀它們。
fn changeable(home: &Home, id: &str) -> Reply<(Folder, Config)> {
    let (folder, config) = configured(home, id)?;
    stopped(&folder)?;
    Ok((folder, config))
}

/// 複製進來。有好幾個時，不能用的跳過，其他的照樣加入；全部的原因一起說。
#[tauri::command(async)]
pub fn server_addon_add(id: String, paths: Vec<PathBuf>, home: State<'_, Home>) -> Reply<()> {
    let (folder, config) = changeable(&home, &id)?;
    let problems: Vec<String> =
        paths.iter().filter_map(|path| addons::add(&folder, &config, path).err()).map(|e| e.to_string()).collect();
    if problems.is_empty() { Ok(()) } else { Err(problems.join("\n")) }
}

#[tauri::command(async)]
pub fn server_addon_toggle(id: String, file: String, on: bool, home: State<'_, Home>) -> Reply<()> {
    let (folder, config) = changeable(&home, &id)?;
    addons::toggle(&folder, &config, &file, on).map_err(|e| format!("沒有改變（{e}）。"))
}

#[tauri::command(async)]
pub fn server_addon_remove(id: String, file: String, home: State<'_, Home>) -> Reply<()> {
    let (folder, config) = changeable(&home, &id)?;
    addons::remove(&folder, &config, &file, &recycle).map_err(|e| format!("沒有移除，檔案還在（{e}）。"))
}

/// 官方的說明頁。網址是固定的，介面不能指定別的。
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Page {
    FabricApi,
    PaperMigration,
}

#[tauri::command(async)]
pub fn server_show_page(page: Page) -> Reply<()> {
    let page = match page {
        Page::FabricApi => "https://modrinth.com/mod/fabric-api",
        Page::PaperMigration => "https://docs.papermc.io/paper/migration/",
    };
    let opened = Command::new("explorer.exe").arg(page).spawn();
    opened.map(drop).map_err(|e| format!("不能開啟瀏覽器（{e}）。網址是 {page}"))
}

/// Paper 自己的設定檔。AnvilKit 不改它們，只用記事本開啟。
const PAPER_FILES: [&str; 4] = ["config/paper-global.yml", "config/paper-world-defaults.yml", "bukkit.yml", "spigot.yml"];

/// 目前有哪些；第一次啟動之後才會有。
#[tauri::command(async)]
pub fn server_paper_files(id: String, home: State<'_, Home>) -> Reply<Vec<String>> {
    let (folder, config) = configured(&home, &id)?;
    let files = folder.files(&config);
    let there = |name: &&str| config.core == Core::Paper && files.join(name).is_file();
    Ok(PAPER_FILES.into_iter().filter(there).map(str::to_owned).collect())
}

#[tauri::command(async)]
pub fn server_open_paper_file(id: String, file: String, home: State<'_, Home>) -> Reply<()> {
    let (folder, config) = configured(&home, &id)?;
    let name = PAPER_FILES.into_iter().find(|name| *name == file).ok_or("不能開啟這個檔案。")?;
    let path = folder.files(&config).join(name.replace('/', "\\"));
    if !path.is_file() {
        return Err("還沒有這個檔案。先啟動一次伺服器。".into());
    }
    Command::new("notepad.exe").arg(path).spawn().map(drop).map_err(|e| format!("不能開啟記事本（{e}）。"))
}
