//! 伺服器管理的 command（P6）。做法都在 `anvilkit-server`，這裡只轉送。
//!
//! 不給 Agent 用：伺服器指令可以刪掉世界，所以 `mcp` 模式沒有任何相同的工具。

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::net::{IpAddr, UdpSocket};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use anvilkit_component::Home;
use anvilkit_component::library::recycle;
use anvilkit_server::backup;
use anvilkit_server::check::{self, Problem};
use anvilkit_server::console::Core;
use anvilkit_server::create::{self, CreateError, Step, Wish};
use anvilkit_server::fetch::Cancel;
use anvilkit_server::folder::{BackupPlan, Config, Folder, Servers};
use anvilkit_server::journal;
use anvilkit_server::keeper::Happened;
use anvilkit_server::link::{self, Link, Presence};
use anvilkit_server::message::{Ask, Status, Tell};
use anvilkit_server::mojang::Versions;
use anvilkit_server::players;
use anvilkit_server::properties::Properties;
use anvilkit_server::settings;
use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};

use super::hosting::work;

/// 等保管程序啟動多久；第一次可能要從 `server.jar` 讀語言檔。
const START: Duration = Duration::from_secs(30);
const SOON: Duration = Duration::from_secs(2);

/// 介面目前開著的連線，以及正在做的事（建立、備份、還原、換版本）。
#[derive(Default)]
pub struct Desk {
    next: AtomicU32,
    links: Mutex<HashMap<u32, Link>>,
    making: Mutex<Option<Cancel>>,
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Desk {
    /// 開始一個可以取消的工作。
    pub fn begin(&self) -> Result<Cancel, Refusal> {
        let mut making = lock(&self.making);
        if making.is_some() {
            return Err(Refusal::Failed("正在做別的事，請等它完成。".into()));
        }
        let cancel = Cancel::default();
        *making = Some(cancel.clone());
        Ok(cancel)
    }

    pub fn end(&self) {
        lock(&self.making).take();
    }
}

pub type Reply<T> = Result<T, String>;

fn folder(home: &Home, id: &str) -> Reply<Folder> {
    let folder = Servers::new(home).folder(id).filter(|folder| folder.path().is_dir());
    folder.ok_or_else(|| "找不到這個伺服器，可能已經被移走。".into())
}

pub fn configured(home: &Home, id: &str) -> Reply<(Folder, Config)> {
    let folder = folder(home, id)?;
    let config = folder.config().map_err(|e| e.to_string())?;
    Ok((folder, config))
}

/// 只有完全停止時才能做的事。
pub fn stopped(folder: &Folder) -> Reply<()> {
    match link::presence(folder) {
        Ok(Presence::Stopped) => Ok(()),
        Ok(_) => Err("請先停止伺服器。".into()),
        Err(e) => Err(format!("不能確認伺服器有沒有在執行（{e}）。")),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Condition {
    Stopped,
    Kept,
    /// 保管程序不見了，Java 還在。
    Lost,
    /// 世界正被別的程式使用。
    Outside,
    /// 設定檔讀不懂，或是新版做的。
    Unusable,
}

#[derive(Serialize)]
pub struct Card {
    id: String,
    name: String,
    version: String,
    core: Option<Core>,
    condition: Condition,
    /// 有保管程序時才有。
    status: Option<Status>,
    problem: Option<String>,
    /// 正在用的連接埠；設定檔讀不懂時是 `None`。
    port: Option<u16>,
}

/// Java 還在執行，或有保管程序。
pub(super) fn alive(folder: &Folder) -> bool {
    matches!(link::presence(folder), Ok(Presence::Kept | Presence::Lost(_)))
}

fn world(folder: &Folder, config: &Config) -> PathBuf {
    let files = folder.files(config);
    let properties = Properties::parse(&fs::read(files.join("server.properties")).unwrap_or_default());
    files.join(properties.get("level-name").filter(|name| !name.is_empty()).unwrap_or("world"))
}

fn card(folder: &Folder) -> Card {
    let config = match folder.config() {
        Ok(config) => config,
        Err(e) => {
            return Card {
                id: folder.id.clone(),
                name: folder.id.clone(),
                version: String::new(),
                core: None,
                condition: Condition::Unusable,
                status: None,
                problem: Some(e.to_string()),
                port: None,
            };
        }
    };
    let mut status = None;
    let condition = match link::presence(folder) {
        Ok(Presence::Kept) => {
            status = link::glance(folder, SOON);
            Condition::Kept
        }
        Ok(Presence::Lost(_)) => Condition::Lost,
        _ if check::world_used(&world(folder, &config)) => Condition::Outside,
        _ => Condition::Stopped,
    };
    let values = settings::in_use(folder, &config, matches!(condition, Condition::Kept | Condition::Lost));
    let port = Some(check::port(values.get("server-port").map(String::as_str)));
    let Config { name, version, core, .. } = config;
    Card { id: folder.id.clone(), name, version, core: Some(core), condition, status, problem: None, port }
}

#[tauri::command(async)]
pub fn server_list(home: State<'_, Home>) -> Vec<Card> {
    Servers::new(&home).list().iter().map(card).collect()
}

#[derive(Serialize)]
pub struct Choices {
    /// 可以建立的版本，新的在前。
    versions: Vec<String>,
    memory_mb: u32,
    /// 這台電腦有多少記憶體。
    total_mb: u64,
    /// 哪些版本可以設定指令方塊有沒有作用；之後的版本沒有這個欄位。
    command_blocks: Vec<String>,
    /// 各版本存的世界編號（`DataVersion`），用來比新舊。
    data_versions: BTreeMap<&'static str, i64>,
}

/// 只有核對過的版本：除了 1.20.5，都是從官方 `server.jar` 的 `version.json` 讀的；1.20.5 和元件的版本表
/// （`src/anvill10n/profiles.py`）相同。最舊和最新的一定要有。
const DATA_VERSIONS: [(&str, i64); 9] = [
    ("1.20.5", 3837),
    ("1.20.6", 3839),
    ("1.21.1", 3955),
    ("1.21.3", 4082),
    ("1.21.4", 4189),
    ("1.21.8", 4440),
    ("1.21.11", 4671),
    ("26.1", 4786),
    ("26.4.1", 5141),
];

/// 按了「建立伺服器」才呼叫：會連到 Mojang 看有哪些版本。
#[tauri::command(async)]
pub fn server_choices() -> Reply<Choices> {
    let list = Versions::fetch().map_err(|e| e.to_string())?;
    let versions: Vec<String> = list.supported().into_iter().map(str::to_owned).collect();
    let has = |version: &&String| settings::table(version).iter().any(|group| group.fields.iter().any(|field| field.key == "enable-command-block"));
    let command_blocks = versions.iter().filter(has).cloned().collect();
    let data_versions = DATA_VERSIONS.into();
    Ok(Choices {
        versions,
        memory_mb: create::suggested_memory(),
        total_mb: check::memory(),
        command_blocks,
        data_versions,
    })
}

#[derive(Deserialize)]
pub struct NewServer {
    core: Core,
    name: String,
    version: String,
    memory_mb: u32,
    folder: Option<PathBuf>,
    #[serde(default)]
    backup: BackupPlan,
    /// Paper：使用者勾選過測試版、要送匿名統計。
    #[serde(default)]
    test_build: bool,
    #[serde(default)]
    statistics: bool,
}

#[derive(Serialize)]
#[serde(tag = "kind", content = "message", rename_all = "snake_case")]
pub enum Refusal {
    Cancelled,
    /// 填的內容要改。
    Name(String),
    Failed(String),
}

impl From<CreateError> for Refusal {
    fn from(error: CreateError) -> Self {
        match error {
            CreateError::Cancelled => Self::Cancelled,
            CreateError::Name(reason) => Self::Name(reason),
            CreateError::Failed(reason) => Self::Failed(reason),
        }
    }
}

/// 做好才回來，傳回編號。一次只能建立一個。
#[tauri::command]
pub async fn server_create(app: AppHandle, wish: NewServer, progress: Channel<Step>) -> Result<String, Refusal> {
    let cancel = app.state::<Desk>().begin()?;
    let worker = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let NewServer { core, name, version, memory_mb, folder, backup, test_build, statistics } = wish;
        let wish = Wish { core, name, version, memory_mb, files: folder, backup, test_build, statistics };
        create::create(&worker.state::<Home>(), &wish, &cancel, &|step| _ = progress.send(step))
    })
    .await;
    app.state::<Desk>().end();
    match result {
        Ok(made) => made.map(|folder| folder.id).map_err(Refusal::from),
        Err(e) => Err(Refusal::Failed(format!("建立時程式出錯（{e}）。"))),
    }
}

#[tauri::command]
pub fn server_cancel(desk: State<'_, Desk>) {
    if let Some(cancel) = &*lock(&desk.making) {
        cancel.now();
    }
}

/// 匯入現有的伺服器。要連到官方網站核對，可能要等，所以可以取消。
#[tauri::command]
pub async fn server_adopt(app: AppHandle, name: String, path: PathBuf) -> Result<String, Refusal> {
    work(app, move |app, cancel| Ok(create::adopt_until(&app.state::<Home>(), &name, &path, cancel)?.id)).await
}

/// 使用者自己按了「我已閱讀並同意」。
#[tauri::command(async)]
pub fn server_accept_eula(id: String, home: State<'_, Home>) -> Reply<()> {
    create::accept_eula(&folder(&home, &id)?).map_err(|e| format!("沒有寫入 eula.txt（{e}）。"))
}

/// 在瀏覽器開啟官方的 EULA。網址是固定的，介面不能指定別的。
#[tauri::command(async)]
pub fn server_show_eula() -> Reply<()> {
    let page = "https://aka.ms/MinecraftEULA";
    let opened = Command::new("explorer.exe").arg(page).spawn();
    opened.map(drop).map_err(|e| format!("不能開啟瀏覽器（{e}）。網址是 {page}"))
}

#[tauri::command(async)]
pub fn server_check(id: String, home: State<'_, Home>) -> Reply<Vec<Problem>> {
    let (folder, config) = configured(&home, &id)?;
    Ok(check::check(&home, &folder, &config))
}

#[tauri::command(async)]
pub fn server_start(id: String, home: State<'_, Home>) -> Reply<()> {
    let (folder, _) = configured(&home, &id)?;
    let exe = std::env::current_exe().map_err(|e| format!("找不到主程式的位置（{e}）。請重新開啟程式。"))?;
    link::start(&home, &folder, &exe, &["server", "run"], START)
}

/// 介面收到的：保管程序說的話，最後是斷線。
#[derive(Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Heard {
    /// 第一則：這次執行的編號。它比 JavaScript 能精確表示的數字大，所以用文字。
    Run(String),
    Told(Tell),
    Gone,
}

/// 連上執行中的伺服器，傳回連線的編號。`run`、`after` 是上次收到哪裡。
#[tauri::command(async)]
pub fn server_open(
    id: String,
    run: String,
    after: u64,
    out: Channel<Heard>,
    app: AppHandle,
    home: State<'_, Home>,
    desk: State<'_, Desk>,
) -> Reply<u32> {
    let run = run.parse().unwrap_or(0);
    let (link, told) =
        Link::open(&folder(&home, &id)?, run, after, SOON).map_err(|e| format!("連不上伺服器（{e}）。"))?;
    let number = desk.next.fetch_add(1, Relaxed);
    lock(&desk.links).insert(number, link);
    thread::spawn(move || {
        for tell in told {
            let heard = match tell {
                Tell::Hello { run, .. } => Heard::Run(run.to_string()),
                other => Heard::Told(other),
            };
            if out.send(heard).is_err() {
                break;
            }
        }
        // 自己斷線時介面不會呼叫 `server_leave`，在這裡收掉。
        if let Some(link) = lock(&app.state::<Desk>().links).remove(&number) {
            link.close();
        }
        let _ = out.send(Heard::Gone);
    });
    Ok(number)
}

/// 送出一個要求；做到了沒有，由 `server_open` 的 `out` 收到 `answer`。
#[tauri::command(async)]
pub fn server_ask(link: u32, ask: Ask, desk: State<'_, Desk>) -> Reply<()> {
    let link = lock(&desk.links).get(&link).cloned().ok_or("已經沒有連線了。")?;
    link.send(&ask).map_err(|e| format!("沒有送出（{e}）。"))
}

#[tauri::command(async)]
pub fn server_leave(link: u32, desk: State<'_, Desk>) {
    if let Some(link) = lock(&desk.links).remove(&link) {
        link.close();
    }
}

/// 結束失去控制的 Java。`sure` 是使用者確認過了。
#[tauri::command(async)]
pub fn server_end_lost(id: String, sure: bool, home: State<'_, Home>) -> Reply<()> {
    if !sure {
        return Err("要先確認才能強制結束。".into());
    }
    link::end_lost(&folder(&home, &id)?)
}

#[derive(Serialize)]
pub struct Diary {
    /// 新的在前。
    events: Vec<Happened>,
    /// 上次當掉或啟動失敗時，主控台的最後幾行。
    last: String,
}

#[tauri::command(async)]
pub fn server_events(id: String, home: State<'_, Home>) -> Reply<Diary> {
    let folder = folder(&home, &id)?;
    let mut events: Vec<Happened> = journal::read(&folder.events());
    events.reverse();
    Ok(Diary { events, last: fs::read_to_string(folder.last_lines()).unwrap_or_default() })
}

#[derive(Serialize)]
pub struct Place {
    /// 區域網路的位址；沒有網路時是 `None`。
    lan: Option<String>,
    /// 正在用的：在設定裡換了之後，要重新啟動才會改變。
    port: u16,
    /// 白名單打開時裡面有幾個人；沒有打開是 `None`。
    allowed: Option<usize>,
    files: PathBuf,
    /// 看起來放在會同步到雲端的資料夾裡。
    synced: bool,
}

#[tauri::command(async)]
pub fn server_place(id: String, home: State<'_, Home>) -> Reply<Place> {
    let (folder, config) = configured(&home, &id)?;
    let files = folder.files(&config);
    let values = settings::in_use(&folder, &config, alive(&folder));
    Ok(Place {
        lan: lan(),
        port: check::port(values.get("server-port").map(String::as_str)),
        allowed: settings::whitelist(&values, &config.version).then(|| players::read(&folder, &config).allowed.len()),
        synced: backup::is_synced(&files),
        files,
    })
}

/// 這台電腦在區域網路的位址。UDP 的「連線」只決定要走哪一張網路卡，不會送出任何資料。
fn lan() -> Option<String> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    match socket.local_addr().ok()?.ip() {
        // 公開的位址不是區域網路，給別人反而有風險。
        IpAddr::V4(address) if address.is_private() => Some(address.to_string()),
        _ => None,
    }
}

#[tauri::command(async)]
pub fn server_rename(id: String, name: String, home: State<'_, Home>) -> Reply<()> {
    let (folder, _) = configured(&home, &id)?;
    let name = create::check_name(&name).map_err(|e| e.to_string())?.to_owned();
    folder.change(|config| config.name = name).map_err(|e| format!("沒有存檔（{e}）。"))
}

/// 移到資源回收筒。檔案放在別的位置時（匯入的，或自己選的資料夾），只從清單拿掉，不動那些檔案。
#[tauri::command(async)]
pub fn server_remove(id: String, home: State<'_, Home>) -> Reply<()> {
    let folder = folder(&home, &id)?;
    stopped(&folder)?;
    if backup::any_inside(&folder, &[folder.path().into()]) {
        return Err("備份放在這個伺服器的資料夾裡，移除會一起不見。請先把備份的檔案移到別的地方。".into());
    }
    recycle(folder.path()).map_err(|e| format!("沒有移除，檔案還在（{e}）。"))
}

#[cfg(test)]
mod tests {
    use anvilkit_core::data::VERSIONS;

    use super::*;

    #[test]
    fn worlds_can_be_compared_with_the_oldest_and_newest_version() {
        let [oldest, .., newest] = DATA_VERSIONS;
        assert_eq!((oldest.0, newest.0), (VERSIONS[0].version, VERSIONS[VERSIONS.len() - 1].version));
        assert!(DATA_VERSIONS.is_sorted_by_key(|(_, number)| *number));
    }

    #[test]
    fn world_numbers_agree_with_the_component() {
        let table = include_str!("../../../../src/anvill10n/profiles.py");
        for (version, number) in DATA_VERSIONS {
            assert!(table.contains(&format!("(\"{version}\", {number}, ")), "{version}");
        }
    }
}
