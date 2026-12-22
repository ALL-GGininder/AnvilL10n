//! 物品產生器的 MCP。目前沒有工具，計畫 5.4 的四個工具由 T3 加入。

use rmcp::ServerHandler;
use rmcp::model::{Implementation, ServerCapabilities, ServerConfig};

#[derive(Debug, Clone)]
pub struct Items;

impl ServerHandler for Items {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("anvilkit-items", env!("CARGO_PKG_VERSION")))
            .with_instructions("產生 Minecraft Java 版的物品指令。只要填物品的設定，不必自己寫指令語法。")
    }
}
