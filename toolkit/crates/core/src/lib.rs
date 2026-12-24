//! 工具包的核心：物品中介格式、編譯器、解析、版本資料、讀取遊戲檔案。
//!
//! 圖形介面和 MCP 都只包裝這裡的函式，不另外寫指令語法（計畫 G1）。
//!
//! 依功能分成三個資料夾。各檔案的負責人（要改別人的檔案時，先在回報裡說明）：
//!
//! | 檔案 | 內容 | 負責 |
//! |---|---|---|
//! | `data.rs` | 版本資料的型別與內附資料 | T1 |
//! | `game.rs` | 找遊戲資料夾、讀 jar 與語言檔 | T1（S1 只使用） |
//! | `item/mod.rs` | 物品中介格式的型別與兩個公開函式 | T1（T2、T3 只使用） |
//! | `item/compile.rs` | 中介格式 → 指令 | T1 |
//! | `item/parse.rs` | 指令 → 中介格式 | T3 |
//! | `item/compare.rs` | 比對兩個物品（讀回相符） | T1（T3 只使用） |
//! | `item/search.rs` | 中文名稱、用中文或英文找物品 | T3（T2 只使用） |
//! | `item/best.rs` | 一鍵最高附魔、互斥附魔的分組與順序 | T2 |
//! | `item/describe.rs` | 查物品的原生數值與適用附魔 | T3（T2 只使用） |
//! | `item/tooltip.rs` | 說明框的內容、附魔與屬性清單 | T2 |
//! | `item/look.rs` | 物品的貼圖、是不是平面的 | T2 |
//! | `entity/mod.rs` | 村民商人與生怪磚的中介格式和四個公開函式 | T4 |
//! | `entity/build.rs`、`entity/parse.rs` | 村民商人與生怪磚：中介格式 ↔ 指令 | T4 |
//! | `entity/mobs.rs` | 生物、職業、生態域與效果的清單，找生物 | T4 |
//! | `syntax/` | 編譯與匯入共用：`snbt.rs` 是 SNBT、`text.rs` 是文字元件、`rules.rs` 是版本規則、`selector.rs` 是給予的對象 | T1、T3 |

pub mod data;
pub mod entity;
pub mod game;
pub mod item;
mod syntax;

pub use entity::mobs;
pub use entity::{
    EntityBuilt, EntityOptions, Mob, ParsedEntity, Spawner, Trade, Villager, build_spawner, build_villager, parse_spawner,
    parse_villager,
};
pub use item::best::{EnchantGroup, best_enchantments, enchant_groups};
pub use item::compare::{compare_items, compare_nbt};
pub use item::describe::describe_item;
pub use item::search::search_items;
pub use item::{BuildOptions, Built, FieldError, Issue, Item, Notice, ParseError, Parsed, build_item, parse_item};
pub use item::{compile, describe, look, parse, search, tooltip};
