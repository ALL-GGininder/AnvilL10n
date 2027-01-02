//! 和元件子程序的連線：啟動、核對協定、呼叫、結束。

use std::fmt;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use anvilkit_component::{ComponentError, Home, Installed, Kind, Lock, Mode};
use rmcp::ServiceExt;
use rmcp::model::{CallToolRequestParams, CallToolResult, JsonObject, Tool};
use rmcp::service::{RoleClient, RunningService, ServiceError};
use serde::Serialize;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, ChildStderr, Command};
use tokio::sync::{Mutex, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, timeout, timeout_at};

/// 啟動後多久沒有回應就放棄，從啟動到確認協定合起來算。
const START_LIMIT: Duration = Duration::from_secs(30);
/// 「測試連線」最多等多久。要比主程式等元件的時間（啟動 30 秒＋結束 10 秒）長，才收得到真正的原因。
const PROBE_LIMIT: Duration = Duration::from_secs(45);
/// 介面的一次呼叫最多等多久。元件自己會在 45 秒內回答（計畫 4.2），超過就是卡住了。
const CALL_LIMIT: Duration = Duration::from_secs(90);
/// 告訴元件遊戲資料夾在哪裡（介面規格第 2 節）；沒有設定時元件自己找。
const GAME_ENV: &str = "ANVILL10N_MINECRAFT";
/// 關閉 stdin 後多久沒結束就強制停止（計畫 3.2）。
const EXIT_LIMIT: Duration = Duration::from_secs(10);

pub struct Link {
    service: RunningService<RoleClient, ()>,
    child: Mutex<Child>,
}

impl Link {
    /// 找到已安裝的元件並啟動，確認協定版本。
    async fn open(home: &Home, lock: &Lock, wanted: &Wanted, workspaces: &Path) -> Result<Self, ComponentError> {
        let mut command =
            Installed::find(home, lock)?.command(wanted.kind, wanted.mode, workspaces, wanted.fixed_name());
        // 官方譯名要從使用者選的遊戲資料夾讀。
        if let Some(folder) = home.settings().game_folder {
            command.env(GAME_ENV, folder);
        }
        std::fs::create_dir_all(workspaces)
            .map_err(|e| ComponentError::Folder(wanted.kind, workspaces.into(), e.to_string()))?;
        let deadline = Instant::now() + START_LIMIT;
        let link =
            Self::spawn(command.into(), home.open_log(&format!("{}-{}", wanted.kind.name(), wanted.mode.name())))
                .await
                .map_err(ComponentError::Broken)?;
        let reason = match timeout_at(deadline, link.call(CallToolRequestParams::new("component_info"))).await {
            Ok(Ok(info)) => match info.structured_content.as_ref().and_then(|info| info["protocol"].as_u64()) {
                Some(protocol) if protocol == u64::from(lock.protocol) => return Ok(link),
                Some(protocol) => format!("需要協定 {}，元件用的是 {protocol}", lock.protocol),
                None => "元件沒有回報協定版本".into(),
            },
            Ok(Err(e)) => format!("啟動後沒有正確回應（{e}）"),
            Err(_) => format!("啟動後 {} 秒沒有回應", START_LIMIT.as_secs()),
        };
        link.close().await;
        Err(ComponentError::Broken(reason))
    }

    /// 啟動一個 stdio 的 MCP 伺服器並完成連線。它的 stderr 會寫進 `log`。錯誤是給人看的原因。
    pub async fn spawn(mut command: Command, log: Option<File>) -> Result<Self, String> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("無法執行（{e}）"))?;
        let log = tokio::spawn(copy_log(child.stderr.take().expect("已設定 piped"), log));
        let pipes = (child.stdout.take().expect("已設定 piped"), child.stdin.take().expect("已設定 piped"));
        let reason = match timeout(START_LIMIT, ().serve(pipes)).await {
            Ok(Ok(service)) => return Ok(Self { service, child: Mutex::new(child) }),
            Ok(Err(e)) => format!("啟動後沒有正確回應（{e}）"),
            Err(_) => format!("啟動後 {} 秒沒有回應", START_LIMIT.as_secs()),
        };
        // 啟動不了的元件不必等它收尾。
        if timeout(Duration::from_secs(1), child.wait()).await.is_err() {
            let _ = child.kill().await;
        }
        // 元件自己說的原因比「連線中斷」有用。
        Err(last_line(log).await.unwrap_or(reason))
    }

    /// 元件已經結束，或連線已經中斷。
    pub fn is_closed(&self) -> bool {
        self.service.is_closed() || self.service.is_transport_closed()
    }

    pub async fn tools(&self) -> Result<Vec<Tool>, ServiceError> {
        self.service.list_all_tools().await
    }

    pub async fn call(&self, request: CallToolRequestParams) -> Result<CallToolResult, ServiceError> {
        self.service.call_tool(request).await
    }

    /// 關閉 stdin，等元件自己結束；逾時才強制停止。還沒回答的呼叫會得到連線中斷的錯誤。
    pub async fn close(&self) {
        self.service.cancellation_token().cancel();
        let mut child = self.child.lock().await;
        if timeout(EXIT_LIMIT, child.wait()).await.is_err() {
            eprintln!("翻譯元件沒有在 {} 秒內結束，已強制停止。", EXIT_LIMIT.as_secs());
            let _ = child.kill().await;
        }
    }
}

/// 把元件的記錄轉到自己的 stderr 與記錄檔，回傳最後一行。
async fn copy_log(stderr: ChildStderr, mut file: Option<File>) -> Option<String> {
    let mut lines = BufReader::new(stderr).split(b'\n');
    let mut last = None;
    while let Ok(Some(line)) = lines.next_segment().await {
        let line = String::from_utf8_lossy(&line).trim_end().to_owned();
        eprintln!("{line}");
        if let Some(file) = &mut file {
            let _ = writeln!(file, "{line}");
        }
        if !line.is_empty() {
            last = Some(line);
        }
    }
    last
}

async fn last_line(log: JoinHandle<Option<String>>) -> Option<String> {
    timeout(Duration::from_secs(1), log).await.ok()?.ok()?
}

/// 呼叫工具的錯誤，介面依 `kind` 決定要怎麼顯示。
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CallError {
    /// 工具拒絕這次操作，文字說明原因和下一步。
    Tool {
        message: String,
        /// 固定的錯誤代碼，與和它有關的工作區（介面規格第 3 節）；大多數錯誤沒有。
        #[serde(skip_serializing_if = "Option::is_none")]
        code: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        workspace: Option<String>,
    },
    /// 元件沒有安裝、當掉或啟動失敗。
    Component { message: String },
    /// 存放地圖的資料夾不能用。
    Folder { message: String },
}

impl CallError {
    fn component(message: impl Into<String>) -> Self {
        Self::Component { message: message.into() }
    }

    fn refused(result: &CallToolResult) -> Self {
        let detail = |key: &str| Some(result.structured_content.as_ref()?[key].as_str()?.to_owned());
        Self::Tool { message: text_of(result), code: detail("code"), workspace: detail("workspace") }
    }
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (Self::Tool { message, .. } | Self::Component { message } | Self::Folder { message }) = self;
        f.write_str(message)
    }
}

/// 啟動元件時用的資料夾；換了就要重新啟動。
#[derive(PartialEq)]
struct Folders {
    workspaces: PathBuf,
    game: Option<PathBuf>,
}

/// 要哪一種元件。
struct Wanted {
    kind: Kind,
    mode: Mode,
    /// 固定的工作區。執行中使用者換了地圖，也不會接著翻另一張。
    fixed: Option<PathBuf>,
}

impl Wanted {
    fn fixed_name(&self) -> Option<&str> {
        self.fixed.as_deref()?.file_name()?.to_str()
    }

    fn folder(&self, home: &Home) -> PathBuf {
        let fixed = self.fixed.as_deref().and_then(Path::parent);
        fixed.map_or_else(|| home.projects(self.kind), Path::to_owned)
    }
}

/// 一個模式的元件：用到才啟動，中斷、換了工作區或遊戲資料夾時重新啟動。
pub struct Session {
    home: Home,
    lock: Lock,
    wanted: Wanted,
    open: Mutex<Option<(Folders, Arc<Link>)>>,
    /// 每次關閉加一。還在啟動的看到就放棄，關閉不必等它啟動完。
    closed: watch::Sender<u64>,
}

impl Session {
    pub fn new(home: Home, lock: Lock, kind: Kind, mode: Mode) -> Self {
        Self::with(home, lock, Wanted { kind, mode, fixed: None })
    }

    /// 給 Agent 用、固定在一個工作區的元件；`workspace` 是完整路徑。
    pub fn fixed(home: Home, lock: Lock, kind: Kind, workspace: PathBuf) -> Self {
        Self::with(home, lock, Wanted { kind, mode: Mode::Agent, fixed: Some(workspace) })
    }

    fn with(home: Home, lock: Lock, wanted: Wanted) -> Self {
        Self { home, lock, wanted, open: Mutex::new(None), closed: watch::Sender::new(0) }
    }

    pub async fn link(&self) -> Result<Arc<Link>, ComponentError> {
        let mut closed = self.closed.subscribe();
        let now = Folders { workspaces: self.wanted.folder(&self.home), game: self.home.settings().game_folder };
        let mut open = self.open.lock().await;
        if let Some((_, link)) = open.as_ref().filter(|(folders, link)| *folders == now && !link.is_closed()) {
            // 元件看到空的資料夾只會說沒有地圖，使用者會以為地圖不見了。
            if !now.workspaces.is_dir() {
                return Err(ComponentError::Folder(self.wanted.kind, now.workspaces, "資料夾不見了".into()));
            }
            return Ok(link.clone());
        }
        if let Some((_, old)) = open.take() {
            old.close().await;
        }
        let link = tokio::select! {
            biased;
            // 放棄時子程序會跟著停止；它還沒開始做事，不用等它收尾。
            _ = closed.changed() => return Err(ComponentError::Broken("啟動時被關閉".into())),
            link = Link::open(&self.home, &self.lock, &self.wanted, &now.workspaces) => Arc::new(link?),
        };
        *open = Some((now, link.clone()));
        Ok(link)
    }

    /// 呼叫工具，成功時是它回傳的 JSON 物件。
    pub async fn call(&self, tool: String, arguments: JsonObject) -> Result<Value, CallError> {
        let link = self.link().await.map_err(|e| match e {
            ComponentError::Folder(..) => CallError::Folder { message: e.to_string() },
            _ => CallError::component(e.to_string()),
        })?;
        let mut request = CallToolRequestParams::new(tool);
        request.arguments = Some(arguments);
        let Ok(answer) = timeout(CALL_LIMIT, link.call(request)).await else {
            link.close().await;
            return Err(CallError::component(format!(
                "{} {} 秒沒有回應，已經停止它。請再試一次。",
                self.wanted.kind.title(),
                CALL_LIMIT.as_secs()
            )));
        };
        let result = answer.map_err(|e| match e {
            ServiceError::McpError(e) => {
                CallError::Tool { message: e.message.into_owned(), code: None, workspace: None }
            }
            e => {
                eprintln!("呼叫{}失敗：{e}", self.wanted.kind.title());
                CallError::component(stopped(self.wanted.kind))
            }
        })?;
        if result.is_error == Some(true) {
            return Err(CallError::refused(&result));
        }
        result.structured_content.ok_or_else(|| CallError::component("翻譯元件的回答看不懂。請重新安裝。"))
    }

    /// 結束元件；下次呼叫會再啟動。
    pub async fn close(&self) {
        self.closed.send_modify(|times| *times += 1);
        if let Some((_, link)) = self.open.lock().await.take() {
            link.close().await;
        }
    }
}

/// 介面的兩個元件：地圖翻譯與模組翻譯。用到才啟動，各自只看得到自己的專案。
pub struct Sessions {
    map: Session,
    mods: Session,
}

impl Sessions {
    pub fn new(home: &Home, lock: &Lock) -> Self {
        let open = |kind| Session::new(home.clone(), lock.clone(), kind, Mode::Ui);
        Self { map: open(Kind::Map), mods: open(Kind::Mods) }
    }

    pub fn get(&self, kind: Kind) -> &Session {
        match kind {
            Kind::Map => &self.map,
            Kind::Mods => &self.mods,
        }
    }

    /// 同時結束兩個，不必一個等完再等另一個。
    pub async fn close(&self) {
        tokio::join!(self.map.close(), self.mods.close());
    }
}

/// 元件當掉，或連線中斷。
pub fn stopped(kind: Kind) -> String {
    format!("{}中途停止了。請再試一次；一直失敗時，請在工具包裡重新安裝。", kind.title())
}

/// 結果裡的文字。
pub fn text_of(result: &CallToolResult) -> String {
    result.content.iter().filter_map(|block| block.as_text()).map(|text| text.text.as_str()).collect()
}

/// 「測試連線」：照 Agent 的方式啟動主程式，呼叫一次工具。成功時是一句說明，失敗時是原因和下一步。
pub async fn probe(exe: &Path, server: &str) -> Result<String, String> {
    let (tool, arguments) = match server {
        "map" | "mods" => ("component_info", serde_json::json!({})),
        "items" => ("build_item", serde_json::json!({"item": {"id": "minecraft:iron_sword"}, "version": "26.4.1"})),
        _ => return Err(format!("沒有這個工具：{server}")),
    };
    let mut command = Command::new(exe);
    command.args(["mcp", server]);
    #[cfg(windows)]
    command.creation_flags(anvilkit_component::CREATE_NO_WINDOW);
    let link = Link::spawn(command, None).await.map_err(|e| format!("主程式沒有回應：{e}"))?;
    let mut request = CallToolRequestParams::new(tool);
    request.arguments = arguments.as_object().cloned();
    let answer = timeout(PROBE_LIMIT, link.call(request)).await;
    link.close().await;
    match answer {
        Ok(Ok(result)) if result.is_error == Some(true) => Err(text_of(&result)),
        Ok(Ok(_)) => Ok("工具有正確回答。這只測了 AnvilKit，Agent 有沒有連上，要到 Agent 裡看。".into()),
        Ok(Err(e)) => Err(format!("主程式沒有正確回答（{e}）。請重新開啟程式再試。")),
        Err(_) => Err(format!("等了 {} 秒沒有回答。請重新開啟程式再試。", PROBE_LIMIT.as_secs())),
    }
}
