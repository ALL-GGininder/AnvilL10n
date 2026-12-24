//! 在 AnvilKit 裡啟動使用者自己安裝、自己登入的 Claude Code（計畫 v4.2 第 5 節）。
//!
//! 不改使用者的 Claude 設定，也不使用任何略過權限的參數：Agent 只有元件的 5 個翻譯工具可用。
//!
//! | 檔案 | 內容 |
//! |---|---|
//! | `claude.rs` | 找 `claude`、登入狀態、啟動參數、`mcp.json` |
//! | `events.rs` | 讀懂 `stream-json` 的事件與錯誤 |
//! | `prompts.rs` | 固定的提示 |
//! | `job.rs` | Job Object：一起結束 `claude` 和它開的程序 |
//! | `runner.rs` | 背景執行，一段接一段直到這個階段做完 |
//! | `terminal.rs` | 終端機：和 Claude 對話、登入 |

pub mod claude;
pub mod events;
mod job;
pub mod prompts;
mod runner;
mod terminal;

use std::fs::{self, File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::path::PathBuf;

use anvilkit_component::{Home, Kind, Task};

pub use claude::{Auth, Billing};
pub use runner::{Active, Outcome, Report, Runner};
pub use terminal::{Opened, Screen, Terminal};

/// 要翻哪一個專案、哪一個階段。
#[derive(Debug, Clone)]
pub struct Order {
    pub kind: Kind,
    /// 專案的完整路徑。
    pub at: PathBuf,
    /// 只做這個階段；終端機對話時是 `None`。
    pub task: Option<Task>,
    /// 沒有選時用帳號的預設。
    pub model: Option<String>,
}

pub const BUSY: &str = "另一個視窗或終端機正在翻譯。請先停止它，再試一次。";

/// `Home/agent/`：`claude` 的工作資料夾，只有 `mcp.json` 和 `lock`。
fn folder(home: &Home) -> PathBuf {
    home.path().join("agent")
}

/// 同一時間只有一個在翻譯，包括另一個 AnvilKit 視窗。當掉時系統會放開。
struct Turn {
    _file: File,
}

impl Turn {
    fn take(home: &Home) -> Result<Self, String> {
        let folder = folder(home);
        fs::create_dir_all(&folder).map_err(|e| format!("不能建立 {}（{e}）。", folder.display()))?;
        let file = OpenOptions::new().write(true).create(true).truncate(false).share_mode(0).open(folder.join("lock"));
        file.map(|file| Self { _file: file }).map_err(|_| BUSY.into())
    }
}
