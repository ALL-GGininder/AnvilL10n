//! `anvilkit.exe mcp items`、`mcp map`、`mcp mods`：stdio 上的 MCP 伺服器。
//!
//! stdout 只能有協定訊息，記錄一律寫到 stderr。
//!
//! | 檔案 | 內容 | 負責 |
//! |---|---|---|
//! | `items.rs` | 物品產生器的六個工具（計畫 5.4） | T3、T4 |
//! | `arguments.rs` | 依 schema 檢查工具的參數 | T3 |
//! | `input.rs` | 讀不懂的訊息也要回覆 | T3 |
//! | `map.rs` | 以 Agent 模式啟動元件並轉送 | J1 |
//! | `link.rs` | 和元件子程序的連線，外殼的介面模式也用它 | J1 |

mod arguments;
mod input;
pub mod items;
pub mod link;
pub mod map;

use std::error::Error;

use anvilkit_component::{Home, Kind, LOCK};
use anvilkit_core::game::GAME_DIR_ENV;
use rmcp::{ServerHandler, ServiceExt, transport::stdio};

/// 執行到 Agent 關閉 stdin 為止。
pub fn run_items() -> Result<(), Box<dyn Error>> {
    // 使用者在介面指定的遊戲資料夾；環境變數優先（介面規格第 5 節）。
    let chosen = Home::locate().settings().game_folder.filter(|_| std::env::var_os(GAME_DIR_ENV).is_none());
    block_on(serve(chosen.map(items::Items::with_game).unwrap_or_default()))
}

/// `mcp map`、`mcp mods`：執行到 Agent 關閉 stdin 為止，並讓元件跟著結束。`args` 是後面的參數。
pub fn run_translator(kind: Kind, args: &[&str]) -> Result<(), Box<dyn Error>> {
    let options = map::Options::parse(args)?;
    block_on(async {
        let map = std::sync::Arc::new(map::Map::new(Home::locate(), LOCK.clone(), kind, options));
        let result = serve(map.clone()).await;
        map.close().await;
        result
    })
}

async fn serve(server: impl ServerHandler) -> Result<(), Box<dyn Error>> {
    let (read, write) = stdio();
    server.serve(input::Checked::new(read, write)).await?.waiting().await?;
    Ok(())
}

fn block_on(future: impl Future<Output = Result<(), Box<dyn Error>>>) -> Result<(), Box<dyn Error>> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let result = runtime.block_on(future);
    // tokio 讀 stdin 的執行緒不能取消，不等它。
    runtime.shutdown_background();
    result
}
