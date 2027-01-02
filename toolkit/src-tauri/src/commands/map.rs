//! 地圖翻譯與連接 Agent 的 command（J1）。元件的工具一律經過 `component_call` 轉送，這裡不解讀內容。

use std::io::ErrorKind;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Mutex, PoisonError};

use anvilkit_agent::prompts;
use anvilkit_component::{
    ComponentError, Home, Installed, Installer, Kind, LOCK, Scale, Source, TableFont, check_writable,
};
use anvilkit_core::game::Game;
use anvilkit_mcp::link::{self, CallError, Sessions};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use tauri::{AppHandle, Manager, State, WebviewWindow};

use crate::mcasset::Assets;

/// 安裝的進度，與上次失敗的原因。
#[derive(Default)]
pub struct Installing(Mutex<Progress>);

#[derive(Default)]
struct Progress {
    running: Option<(String, u8)>,
    failure: Option<String>,
}

impl Installing {
    fn change<T>(&self, action: impl FnOnce(&mut Progress) -> T) -> T {
        action(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

#[derive(Serialize)]
pub struct ComponentStatus {
    state: &'static str,
    version: &'static str,
    /// 已經裝過的前一版；有的話是更新，不是第一次安裝。
    previous: Option<String>,
    size: u64,
    /// 發佈的檔名與網頁；測試版是空字串。
    file: &'static str,
    page: String,
    sources: &'static [&'static str],
    message: Option<String>,
    percent: Option<u8>,
}

#[tauri::command(async)]
pub fn component_status(home: State<'_, Home>, installing: State<'_, Installing>) -> ComponentStatus {
    let (running, failure) = installing.change(|now| (now.running.clone(), now.failure.clone()));
    let (state, message, percent) = match (running, Installed::find(&home, &LOCK)) {
        (Some((message, percent)), _) => ("installing", Some(message), Some(percent)),
        (None, Ok(_)) => ("ready", None, None),
        (None, Err(ComponentError::NotInstalled)) => ("missing", failure, None),
        (None, Err(reason)) => ("broken", failure.or_else(|| Some(reason.to_string())), None),
    };
    // 發佈版也可以選自己下載的 zip（連不上網路，或還沒公開時），但只收內容和發佈的相同的那一個。
    let sources = if LOCK.url.is_empty() { &["zip", "folder"] } else { &["download", "zip"] };
    ComponentStatus {
        state,
        version: &LOCK.version,
        previous: anvilkit_component::previous(&home, &LOCK),
        size: LOCK.size,
        file: LOCK.file_name(),
        page: LOCK.page(),
        sources,
        message,
        percent,
    }
}

#[tauri::command]
pub async fn component_install(app: AppHandle, path: Option<PathBuf>) -> Result<(), String> {
    let installing = app.state::<Installing>();
    let free = installing.change(|now| {
        let free = now.running.is_none();
        if free {
            *now = Progress { running: Some(("準備中".into(), 0)), failure: None };
        }
        free
    });
    if !free {
        return Err("正在安裝，請等它完成。".into());
    }
    let worker = app.clone();
    // 自己開的那一份和 Claude 用的那一份都要先結束，才移得開舊的資料夾。
    let ended = tauri::async_runtime::spawn_blocking(move || super::agent::end_all(&worker)).await;
    if let Err(reason) = ended.unwrap_or_else(|e| Err(e.to_string())) {
        installing.change(|now| *now = Progress { running: None, failure: Some(reason.clone()) });
        return Err(reason);
    }
    app.state::<Sessions>().close().await;
    let worker = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let installing = worker.state::<Installing>();
        let report = |message: &str, percent| installing.change(|now| now.running = Some((message.into(), percent)));
        let source = path.as_deref().map_or(Source::Download, Source::Local);
        Installer::new(&worker.state::<Home>(), &LOCK, &report).install(source).map_err(|e| e.to_string())
    })
    .await
    .unwrap_or_else(|e| Err(format!("安裝時程式出錯（{e}）。請重新開啟程式再試。")));
    installing.change(|now| *now = Progress { running: None, failure: result.clone().err() });
    result
}

#[tauri::command]
pub async fn component_call(
    sessions: State<'_, Sessions>,
    kind: Kind,
    tool: String,
    args: Map<String, Value>,
) -> Result<Value, CallError> {
    sessions.get(kind).call(tool, args).await
}

#[derive(Serialize)]
pub struct SettingsView {
    game_folder: Option<PathBuf>,
    workspaces: PathBuf,
    /// `null` 是自動。
    scale: Option<Scale>,
    table_font: TableFont,
    /// `null` 是預設順序。
    enchant_order: Option<Vec<String>>,
    privacy_read: bool,
    agent_read: bool,
}

impl SettingsView {
    fn of(home: &Home) -> Self {
        let settings = home.settings();
        Self {
            workspaces: home.workspaces(),
            game_folder: settings.game_folder,
            scale: settings.scale,
            table_font: settings.table_font,
            enchant_order: settings.enchant_order,
            privacy_read: settings.privacy_read,
            agent_read: settings.agent_read,
        }
    }
}

#[tauri::command(async)]
pub fn get_settings(home: State<'_, Home>) -> SettingsView {
    SettingsView::of(&home)
}

#[derive(Deserialize)]
pub struct SettingsChange {
    /// 沒有這一欄是不改；`null` 是改回自動尋找。
    #[serde(default, deserialize_with = "present")]
    game_folder: Option<Option<PathBuf>>,
    workspaces: Option<PathBuf>,
    /// 沒有這一欄是不改；`null` 是改回自動。
    #[serde(default, deserialize_with = "present")]
    scale: Option<Option<Scale>>,
    table_font: Option<TableFont>,
    /// 沒有這一欄是不改；`null` 是恢復預設。
    #[serde(default, deserialize_with = "present")]
    enchant_order: Option<Option<Vec<String>>>,
    privacy_read: Option<bool>,
    agent_read: Option<bool>,
}

fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(value: D) -> Result<Option<Option<T>>, D::Error> {
    Option::deserialize(value).map(Some)
}

#[tauri::command(async)]
pub fn change_settings(
    app: AppHandle,
    home: State<'_, Home>,
    assets: State<'_, Assets>,
    changes: SettingsChange,
) -> Result<SettingsView, String> {
    if let Some(Some(folder)) = &changes.game_folder {
        Game::open(folder).map_err(|e| e.to_string())?;
    }
    if let Some(folder) = &changes.workspaces {
        check_writable(folder)?;
        // 正在翻的地圖在原來的資料夾。
        super::agent::end_all(&app)?;
    }
    let game_changed = changes.game_folder.is_some();
    home.change_settings(|settings| {
        if let Some(folder) = changes.game_folder {
            settings.game_folder = folder;
        }
        if let Some(folder) = changes.workspaces {
            settings.workspaces = Some(folder);
        }
        settings.scale = changes.scale.unwrap_or(settings.scale);
        settings.table_font = changes.table_font.unwrap_or(settings.table_font);
        if let Some(order) = changes.enchant_order {
            settings.enchant_order = order;
        }
        settings.privacy_read = changes.privacy_read.unwrap_or(settings.privacy_read);
        settings.agent_read = changes.agent_read.unwrap_or(settings.agent_read);
    })
    .map_err(|e| match e.kind() {
        // 唯讀、被別的程式開著，或是那個名稱其實是資料夾。
        ErrorKind::PermissionDenied => {
            format!(
                "設定沒有存檔（{e}）。請確認 {} 裡的 settings.json 不是唯讀，也沒有被別的程式開著。",
                home.path().display()
            )
        }
        _ => format!("設定沒有存檔（{e}）。請確認磁碟空間後再試。"),
    })?;
    if game_changed {
        assets.forget();
    }
    Ok(SettingsView::of(&home))
}

#[derive(Deserialize)]
pub struct PickOptions {
    kind: PickKind,
    title: String,
    name: Option<String>,
    extensions: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum PickKind {
    Open,
    Save,
    Folder,
}

/// 開啟 Windows 的選擇視窗；取消時是 `None`。
#[tauri::command(async)]
pub fn pick_path(window: WebviewWindow, options: PickOptions) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new().set_parent(&window).set_title(options.title);
    if let Some(name) = options.name {
        dialog = dialog.set_file_name(name);
    }
    if let Some(extensions) = options.extensions {
        dialog = dialog.add_filter(extensions.join("、"), &extensions);
    }
    match options.kind {
        PickKind::Open => dialog.pick_file(),
        PickKind::Save => dialog.save_file(),
        PickKind::Folder => dialog.pick_folder(),
    }
}

/// 一次選好幾個檔案；取消時是空的。
#[tauri::command(async)]
pub fn pick_files(window: WebviewWindow, title: String, extensions: Vec<String>) -> Vec<PathBuf> {
    let dialog = rfd::FileDialog::new().set_parent(&window).set_title(title);
    dialog.add_filter(extensions.join("、"), &extensions).pick_files().unwrap_or_default()
}

#[tauri::command(async)]
pub fn show_in_folder(path: PathBuf) -> Result<(), String> {
    if !path.is_absolute() || !path.exists() {
        return Err(format!("找不到 {}，可能已經被移走。", path.display()));
    }
    // 檔案總管只認得 `/select,"路徑"` 這種寫法；Windows 的路徑裡不會有引號。
    Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{}\"", path.display()))
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("不能開啟檔案總管（{e}）。檔案在 {}", path.display()))
}

#[derive(Serialize)]
pub struct AgentSetup {
    exe: PathBuf,
    moved: bool,
    prompts: AgentPrompts,
}

/// 接好之後貼進 Agent 對話的提示詞。
#[derive(Serialize)]
pub struct AgentPrompts {
    map: String,
    mods: String,
}

fn this_exe() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| format!("找不到主程式的位置（{e}）。請重新開啟程式。"))
}

#[tauri::command(async)]
pub fn agent_setup(home: State<'_, Home>) -> Result<AgentSetup, String> {
    let exe = this_exe()?;
    // Windows 的路徑不分大小寫。
    let same = |old: PathBuf| old.to_string_lossy().to_lowercase() == exe.to_string_lossy().to_lowercase();
    let moved = home.settings().agent_exe.is_some_and(|old| !same(old));
    let prompts = AgentPrompts { map: prompts::outside(Kind::Map), mods: prompts::outside(Kind::Mods) };
    Ok(AgentSetup { exe, moved, prompts })
}

#[tauri::command(async)]
pub fn agent_copied(home: State<'_, Home>) -> Result<(), String> {
    let exe = this_exe()?;
    home.change_settings(|settings| settings.agent_exe = Some(exe)).map(|_| ()).map_err(|e| e.to_string())
}

#[derive(Serialize)]
pub struct Tested {
    ok: bool,
    message: String,
}

#[tauri::command]
pub async fn test_connection(server: String) -> Result<Tested, String> {
    let result = link::probe(&this_exe()?, &server).await;
    Ok(Tested { ok: result.is_ok(), message: result.unwrap_or_else(|reason| reason) })
}
