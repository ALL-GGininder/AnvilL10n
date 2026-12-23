//! 工具包的核心：物品中介格式、編譯器、解析、版本資料、讀取遊戲檔案。
//!
//! 圖形介面和 MCP 都只包裝這裡的函式，不另外寫指令語法（計畫 G1）。
//!
//! 各檔案的負責人（要改別人的檔案時，先在回報裡說明）：
//!
//! | 檔案 | 內容 | 負責 |
//! |---|---|---|
//! | `data.rs` | 版本資料的型別與內附資料 | T1 |
//! | `item.rs` | 中介格式的型別與兩個公開函式 | T1（T2、T3 只使用） |
//! | `compile.rs` | 中介格式 → 指令 | T1 |
//! | `search.rs` | 中文名稱、用中文或英文找物品 | T3（T2 只使用） |
//! | `describe.rs` | 查物品的原生數值與適用附魔 | T3（T2 只使用） |
//! | `tooltip.rs` | 說明框的內容、附魔與屬性清單 | T2 |
//! | `look.rs` | 物品的貼圖、是不是平面的 | T2 |
//! | `game.rs` | 找遊戲資料夾、讀 jar 與語言檔 | T1（S1 只使用） |
//! | `parse.rs` | 指令 → 中介格式 | T3 |
//! | `compare.rs` | 比對兩個物品（讀回相符） | T1（T3 只使用） |
//! | `entity.rs` | 村民商人與生怪磚的中介格式和四個公開函式 | T4 |
//! | `entity_build.rs`、`entity_parse.rs` | 村民商人與生怪磚：中介格式 ↔ 指令 | T4 |
//! | `mobs.rs` | 生物、職業、生態域與效果的清單，找生物 | T4 |
//! | `snbt.rs`、`text.rs`、`rules.rs`、`selector.rs` | 編譯與匯入共用：SNBT、文字元件、版本規則、給予的對象 | T1、T3 |

mod compare;
pub mod compile;
pub mod data;
pub mod describe;
pub mod entity;
mod entity_build;
mod entity_parse;
pub mod game;
pub mod item;
pub mod look;
pub mod mobs;
pub mod parse;
mod rules;
pub mod search;
mod selector;
mod snbt;
mod text;
pub mod tooltip;

pub use compare::{compare_items, compare_nbt};
pub use describe::describe_item;
pub use entity::{
    EntityBuilt, EntityOptions, Mob, ParsedEntity, Spawner, Trade, Villager, build_spawner, build_villager, parse_spawner,
    parse_villager,
};
pub use item::{BuildOptions, Built, FieldError, Issue, Item, Notice, ParseError, Parsed, build_item, parse_item};
pub use search::search_items;
