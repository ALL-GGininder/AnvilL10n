//! 和元件子程序的連線：啟動、呼叫、結束。

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use anvilkit_component::{ComponentError, Home, Installed, Lock, Mode};
use rmcp::ServiceExt;
use rmcp::model::{CallToolRequestParams, CallToolResult, Tool};
use rmcp::service::{RoleClient, RunningService, ServiceError};
use tokio::process::{Child, Command};

/// 啟動後多久沒有回應就放棄。
const START_LIMIT: Duration = Duration::from_secs(30);
/// 關閉 stdin 後多久沒結束就強制停止（計畫 3.2）。
const EXIT_LIMIT: Duration = Duration::from_secs(10);

pub struct Link {
    service: RunningService<RoleClient, ()>,
    child: Child,
}

impl Link {
    /// 找到已安裝的元件並啟動。
    pub async fn open(home: &Home, lock: &Lock, mode: Mode, workspaces: &Path) -> Result<Self, ComponentError> {
        let command = Installed::find(home, lock)?.command(mode, workspaces);
        Self::spawn(command.into()).await
    }

    async fn spawn(mut command: Command) -> Result<Self, ComponentError> {
        let broken = |reason: String| ComponentError::Broken(reason);
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| broken(format!("無法執行（{e}）")))?;
        let pipes = (child.stdout.take().expect("已設定 piped"), child.stdin.take().expect("已設定 piped"));
        let reason = match tokio::time::timeout(START_LIMIT, ().serve(pipes)).await {
            Ok(Ok(service)) => return Ok(Self { service, child }),
            Ok(Err(e)) => format!("啟動後沒有正確回應（{e}）"),
            Err(_) => format!("啟動後 {} 秒沒有回應", START_LIMIT.as_secs()),
        };
        stop(child).await;
        Err(broken(reason))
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

    /// 關閉 stdin，等元件自己結束；逾時才強制停止。
    pub async fn close(mut self) {
        let _ = self.service.close().await;
        stop(self.child).await;
    }
}

async fn stop(mut child: Child) {
    if tokio::time::timeout(EXIT_LIMIT, child.wait()).await.is_err() {
        eprintln!("地圖翻譯沒有在 {} 秒內結束，已強制停止。", EXIT_LIMIT.as_secs());
        let _ = child.kill().await;
    }
}
