//! 伺服器管理（更新計畫 v6.1，P6）。
//!
//! | 檔案 | 內容 |
//! |---|---|
//! | `addons.rs` | Fabric 的模組、Paper 的外掛 |
//! | `backup.rs` | 備份、還原、保留份數、同步資料夾 |
//! | `check.rs` | 啟動前的檢查 |
//! | `cores.rs` | 各種伺服器要的檔案與啟動參數 |
//! | `create.rs` | 建立伺服器、同意 EULA |
//! | `deaths.rs` | 死亡紀錄 |
//! | `deliver.rs` | 把物品產生器的指令送進伺服器 |
//! | `drive.rs` | Google 雲端硬碟裡的檔案：續傳、核對、下載 |
//! | `google.rs` | 連結 Google 帳號 |
//! | `secret.rs` | 加密存在這台電腦的憑證、亂數 |
//! | `uploader.rs` | 上傳備份的背景程序 |
//! | `folder.rs` | 一個伺服器的資料夾與 `server.json` |
//! | `fetch.rs` | 下載一個檔案並核對雜湊，可以取消 |
//! | `mojang.rs` | Mojang 官方清單：`server.jar` 和 Java |
//! | `jar.rs` | `server.jar` 是哪個版本、需要哪種 Java |
//! | `java.rs` | 找到或下載合適的 Java |
//! | `console.rs` | 拆解主控台的一行 |
//! | `nbt.rs`、`level.rs` | 讀 `level.dat`，只讀不寫 |
//! | `trouble.rs` | 啟動失敗的原因 |
//! | `packs.rs` | 資料包與伺服器資源包 |
//! | `paper.rs` | Paper 的官方清單與檔案 |
//! | `players.rs` | 白名單、OP、封鎖與操作紀錄 |
//! | `power.rs` | 不讓電腦睡眠 |
//! | `phrases.rs` | 用遊戲語言檔的句子比對主控台的內容 |
//! | `properties.rs` | 讀寫 `server.properties`，沒有改的部分原樣保留 |
//! | `lang.rs` | 從 `server.jar` 讀語言檔 |
//! | `pipe.rs` | 視窗和保管程序之間的具名管道 |
//! | `process.rs` | 認出、啟動和結束別的程序 |
//! | `message.rs` | 視窗和保管程序之間的訊息 |
//! | `journal.rs` | 一行一筆的紀錄，例如事件 |
//! | `keeper.rs` | 保管程序：啟動 Java，收主控台、送指令 |
//! | `link.rs` | 視窗這一邊：啟動保管程序並連上它 |
//! | `schedule.rs` | 什麼時候該自動備份 |
//! | `settings.rs` | 伺服器設定的欄位表與存檔、圖示 |
//! | `upgrade.rs` | 換遊戲版本 |
//! | `usage.rs` | Java 用了多少 CPU 和記憶體 |
//! | `worlds.rs` | 一個伺服器裡的多個世界 |
//! | `unpack.rs` | 安全地解開 zip |
//! | `tray.rs` | 工作列右下角的圖示，以及登出、關機時先存檔 |

pub mod addons;
pub mod backup;
pub mod check;
pub mod console;
pub mod cores;
pub mod create;
pub mod deaths;
pub mod deliver;
pub mod drive;
pub mod fetch;
pub mod folder;
pub mod google;
pub mod jar;
pub mod java;
pub mod journal;
pub mod keeper;
pub mod lang;
pub mod level;
pub mod link;
pub mod message;
pub mod mojang;
pub mod nbt;
pub mod packs;
pub mod paper;
pub mod phrases;
pub mod pipe;
pub mod players;
pub mod power;
pub mod process;
pub mod properties;
pub mod schedule;
pub mod secret;
pub mod settings;
pub mod tray;
pub mod trouble;
pub mod unpack;
pub mod upgrade;
pub mod uploader;
pub mod usage;
pub mod worlds;
