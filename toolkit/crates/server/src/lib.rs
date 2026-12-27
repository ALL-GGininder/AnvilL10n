//! 伺服器管理（更新計畫 v6.1，P6）。
//!
//! 依用途分成五個資料夾。外面和其他資料夾一律用 `crate::backup` 這種短的路徑，不寫資料夾，所以搬動檔案不影響用到它的地方。
//!
//! `running/`：執行中的伺服器：保管程序、和視窗的連線
//!
//! | 檔案 | 內容 |
//! |---|---|
//! | `check.rs` | 啟動前的檢查 |
//! | `keeper/` | 保管程序：啟動 Java，收主控台、送指令；備份、玩家、資料包、讀主控台、和視窗往來各一個檔案 |
//! | `link.rs` | 視窗這一邊：啟動保管程序並連上它 |
//! | `message.rs` | 視窗和保管程序之間的訊息 |
//! | `pipe.rs` | 視窗和保管程序之間的具名管道 |
//! | `power.rs` | 不讓電腦睡眠 |
//! | `process.rs` | 認出、啟動和結束別的程序 |
//! | `schedule.rs` | 什麼時候該自動備份 |
//! | `tray.rs` | 工作列右下角的圖示，以及登出、關機時先存檔 |
//! | `trouble.rs` | 啟動失敗的原因 |
//! | `usage.rs` | Java 用了多少 CPU 和記憶體 |
//!
//! `output/`：主控台說了什麼
//!
//! | 檔案 | 內容 |
//! |---|---|
//! | `console.rs` | 拆解主控台的一行 |
//! | `deaths.rs` | 死亡紀錄 |
//! | `lang.rs` | 從 `server.jar` 讀語言檔 |
//! | `phrases.rs` | 用遊戲語言檔的句子比對主控台的內容 |
//!
//! `download/`：官方檔案的清單與下載
//!
//! | 檔案 | 內容 |
//! |---|---|
//! | `cores.rs` | 各種伺服器要的檔案與啟動參數 |
//! | `fetch.rs` | 下載一個檔案並核對雜湊，可以取消 |
//! | `jar.rs` | `server.jar` 是哪個版本、需要哪種 Java |
//! | `java.rs` | 找到或下載合適的 Java |
//! | `mojang.rs` | Mojang 官方清單：`server.jar` 和 Java |
//! | `paper.rs` | Paper 的官方清單與檔案 |
//! | `unpack.rs` | 安全地解開 zip |
//!
//! `files/`：伺服器資料夾裡的檔案
//!
//! | 檔案 | 內容 |
//! |---|---|
//! | `folder.rs` | 一個伺服器的資料夾與 `server.json` |
//! | `journal.rs` | 一行一筆的紀錄，例如事件 |
//! | `nbt.rs`、`level.rs` | 讀 `level.dat`，只讀不寫 |
//! | `paths.rs` | 認出同一個位置的不同寫法 |
//! | `players.rs` | 白名單、OP、封鎖與操作紀錄 |
//! | `properties.rs` | 讀寫 `server.properties`，沒有改的部分原樣保留 |
//! | `settings.rs` | 伺服器設定的欄位表與存檔、圖示 |
//!
//! `manage/`：使用者做的事
//!
//! | 檔案 | 內容 |
//! |---|---|
//! | `addons.rs` | Fabric 的模組、Paper 的外掛 |
//! | `backup.rs` | 備份、還原、保留份數、同步資料夾 |
//! | `create.rs` | 建立伺服器、同意 EULA |
//! | `deliver.rs` | 把物品產生器的指令送進伺服器 |
//! | `packs.rs` | 資料包與伺服器資源包 |
//! | `upgrade.rs` | 換遊戲版本 |
//! | `worlds.rs` | 一個伺服器裡的多個世界 |

mod running {
    pub mod check;
    pub mod keeper;
    pub mod link;
    pub mod message;
    pub mod pipe;
    pub mod power;
    pub mod process;
    pub mod schedule;
    pub mod tray;
    pub mod trouble;
    pub mod usage;
}

mod output {
    pub mod console;
    pub mod deaths;
    pub mod lang;
    pub mod phrases;
}

mod download {
    pub mod cores;
    pub mod fetch;
    pub mod jar;
    pub mod java;
    pub mod mojang;
    pub mod paper;
    pub mod unpack;
}

mod files {
    pub mod folder;
    pub mod journal;
    pub mod level;
    pub mod nbt;
    pub mod paths;
    pub mod players;
    pub mod properties;
    pub mod settings;
}

mod manage {
    pub mod addons;
    pub mod backup;
    pub mod create;
    pub mod deliver;
    pub mod packs;
    pub mod upgrade;
    pub mod worlds;
}

pub use download::{cores, fetch, jar, java, mojang, paper, unpack};
pub use files::{folder, journal, level, nbt, paths, players, properties, settings};
pub use manage::{addons, backup, create, deliver, packs, upgrade, worlds};
pub use output::{console, deaths, lang, phrases};
pub use running::{check, keeper, link, message, pipe, power, process, schedule, tray, trouble, usage};
