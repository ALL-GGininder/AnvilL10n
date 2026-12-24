//! 村民商人與生怪磚的中介格式，和四個公開函式（T4）。
//!
//! 物品一律用 `Item`，由原來的編譯器輸出實體寫法，所以附魔、名稱、說明框等功能都相同。
//! 沒有填的欄位代表「照原版」。ID 可以帶或不帶 `minecraft:`。

mod build;
pub mod mobs;
mod parse;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::item::{FieldError, Item, Notice, ParseError, Text};

/// 一個有自訂交易的村民或流浪商人。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct Villager {
    /// `villager` 是村民，`wandering_trader` 是流浪商人。預設是村民。
    #[serde(skip_serializing_if = "is_default")]
    pub kind: Trader,
    /// 頭上的名稱，也是交易視窗的標題。預設不是斜體。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<Text>,
    /// 不必把準心對著它，名稱也看得到。
    #[serde(skip_serializing_if = "is_default")]
    pub name_visible: bool,
    /// 職業 ID，例如 `librarian`。不填是沒有職業，這時村民可能會就職，交易就會被換掉。流浪商人不用填。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profession: Option<String>,
    /// 衣服的樣子：`plains`、`desert`、`jungle`、`savanna`、`snow`、`swamp`、`taiga`。不填是平原。流浪商人不用填。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub biome: Option<String>,
    /// 職業等級，1（新手）～5（大師）。流浪商人不用填。
    #[serde(skip_serializing_if = "is_one")]
    pub level: u32,
    /// 交易，由上往下。都不填時，遊戲會產生原版的隨機交易。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub trades: Vec<Trade>,
    /// 面向的角度：0 是南、90 是西、180 是北、-90 是東。沒有勾 `no_ai` 時，它很快會自己轉頭。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub facing: Option<f64>,
    /// 不會動，也推不動；仍然可以交易。
    #[serde(skip_serializing_if = "is_default")]
    pub no_ai: bool,
    /// 不發出聲音。
    #[serde(skip_serializing_if = "is_default")]
    pub silent: bool,
    /// 不會受傷。創造模式的玩家和虛空仍然能殺死它。
    #[serde(skip_serializing_if = "is_default")]
    pub invulnerable: bool,
    /// 沒有對應欄位的 NBT：名稱 → SNBT 原文，例如 `{"Tags":"[\"shop\"]"}`。原樣輸出，不核對內容。
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, String>,
}

impl Default for Villager {
    fn default() -> Self {
        Self {
            kind: Trader::Villager,
            name: None,
            name_visible: false,
            profession: None,
            biome: None,
            level: 1,
            trades: vec![],
            facing: None,
            no_ai: false,
            silent: false,
            invulnerable: false,
            extra: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Trader {
    #[default]
    Villager,
    WanderingTrader,
}

impl Trader {
    pub fn id(self) -> &'static str {
        match self {
            Self::Villager => "villager",
            Self::WanderingTrader => "wandering_trader",
        }
    }
}

/// 一筆交易。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Trade {
    /// 玩家付出的物品。除了 ID 和數量，還填了其他設定時，玩家要拿設定完全相同的物品才能交易。
    pub buy: Item,
    /// 玩家付出的第二種物品。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buy_b: Option<Item>,
    /// 玩家得到的物品。
    pub sell: Item,
    /// 交易幾次後要等村民補貨。不填是不限次數。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_uses: Option<u32>,
    /// 交易一次，村民得到多少職業經驗。預設 0；經驗夠了會升級，並加上原版的交易。
    #[serde(default, skip_serializing_if = "is_default")]
    pub xp: u32,
    /// 交易後不掉經驗球給玩家。
    #[serde(default, skip_serializing_if = "is_default")]
    pub no_reward: bool,
    /// 價錢隨需求和名聲變動的幅度。預設 0，價錢固定；原版是 0.05 或 0.2。
    #[serde(default, skip_serializing_if = "is_default")]
    pub price_multiplier: f64,
}

/// 一個生怪磚。時間的單位是 tick，20 tick 是 1 秒。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct Spawner {
    /// 會生成的生物，至少一種。多於一種時，依 `weight` 隨機挑。
    pub mobs: Vec<Mob>,
    /// 放下後，第一次生成前要等多久。不填是 1 秒（20）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delay: Option<u32>,
    /// 兩次生成最短間隔，預設 200（10 秒）。
    #[serde(skip_serializing_if = "is_200")]
    pub min_delay: u32,
    /// 兩次生成最長間隔，預設 800（40 秒）。
    #[serde(skip_serializing_if = "is_800")]
    pub max_delay: u32,
    /// 每次嘗試生成幾隻，預設 4。
    #[serde(skip_serializing_if = "is_4")]
    pub count: u32,
    /// 生成的水平範圍，離生怪磚幾格，預設 4。
    #[serde(skip_serializing_if = "is_4")]
    pub range: u32,
    /// 附近已經有這麼多隻同種生物時暫停，預設 6。
    #[serde(skip_serializing_if = "is_6")]
    pub max_nearby: u32,
    /// 玩家在幾格內才會運作，預設 16；-1 是不限距離（生怪磚所在的區塊仍然要載入）。
    #[serde(skip_serializing_if = "is_16")]
    pub player_range: i32,
    /// 自訂生成的亮度。填了之後，不再檢查原版的亮度與地面等條件，所以怪物白天也能生成在任何方塊上。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub light: Option<Light>,
    /// 沒有對應欄位的 NBT：名稱 → SNBT 原文。原樣輸出，不核對內容。
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, String>,
}

impl Default for Spawner {
    fn default() -> Self {
        Self {
            mobs: vec![],
            delay: None,
            min_delay: 200,
            max_delay: 800,
            count: 4,
            range: 4,
            max_nearby: 6,
            player_range: 16,
            light: None,
            extra: BTreeMap::new(),
        }
    }
}

/// 可以生成的亮度，0～15，兩端都包含。沒有填的一端不限制。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct Light {
    /// 方塊的光（例如火把）最低多少，預設 0。
    pub block_min: u32,
    /// 方塊的光最高多少，預設 15。
    pub block_max: u32,
    /// 天空的光最低多少，預設 0。
    pub sky_min: u32,
    /// 天空的光最高多少，預設 15。
    pub sky_max: u32,
}

/// 遊戲的最大亮度。
pub(crate) const MAX_LIGHT: u32 = 15;

impl Default for Light {
    fn default() -> Self {
        Self { block_min: 0, block_max: MAX_LIGHT, sky_min: 0, sky_max: MAX_LIGHT }
    }
}

/// 生怪磚裡的一種生物。
///
/// 只填 `id` 時和原版一樣，會有隨機的裝備。填了其他任何一項，遊戲就不會再給它原版的裝備，
/// 例如骷髏會沒有弓，要自己在 `equipment` 填。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Mob {
    /// 生物 ID，例如 `zombie`。
    pub id: String,
    /// 和其他生物比較的機率，預設 1。
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub weight: u32,
    /// 頭上的名稱。預設不是斜體。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<Text>,
    /// 不必把準心對著它，名稱也看得到。
    #[serde(default, skip_serializing_if = "is_default")]
    pub name_visible: bool,
    /// 血量，同時是血量上限。玩家是 20，最高 1024。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health: Option<f64>,
    /// 其他屬性的基礎值：屬性 ID → 數值，例如 `{"movement_speed":0.35}`。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub attributes: BTreeMap<String, f64>,
    /// 拿著和穿著的物品。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub equipment: BTreeMap<EquipSlot, Item>,
    /// 死亡時掉落裝備的機率，0～1。不填是原版的 0.085。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub drop_chances: BTreeMap<EquipSlot, f64>,
    /// 狀態效果，例如加速、抗火。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<Effect>,
    /// 幼年。只有殭屍類、豬布林和動物等生物有。
    #[serde(default, skip_serializing_if = "is_default")]
    pub baby: bool,
    /// 不會動。
    #[serde(default, skip_serializing_if = "is_default")]
    pub no_ai: bool,
    /// 不發出聲音。
    #[serde(default, skip_serializing_if = "is_default")]
    pub silent: bool,
    /// 不會受傷。創造模式的玩家和虛空仍然能殺死它。
    #[serde(default, skip_serializing_if = "is_default")]
    pub invulnerable: bool,
    /// 發光的外框，隔著牆也看得到。
    #[serde(default, skip_serializing_if = "is_default")]
    pub glowing: bool,
    /// 玩家走遠也不會消失。
    #[serde(default, skip_serializing_if = "is_default")]
    pub persistent: bool,
    /// 沒有對應欄位的 NBT：名稱 → SNBT 原文，例如苦力怕的 `{"powered":"1b"}`。原樣輸出，不核對內容。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, String>,
}

/// 生物身上放裝備的位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum EquipSlot {
    Mainhand,
    Offhand,
    Head,
    Chest,
    Legs,
    Feet,
}

/// 一個狀態效果。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Effect {
    /// 效果 ID，例如 `speed`。
    pub id: String,
    /// 等級，1～256，預設 1。
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub level: u32,
    /// 持續多久，單位是 tick（20 是 1 秒）。不填是永久。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<u32>,
    /// 不顯示粒子。
    #[serde(default, skip_serializing_if = "is_default")]
    pub hide_particles: bool,
}

fn one() -> u32 {
    1
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

fn is_one(value: &u32) -> bool {
    *value == 1
}

fn is_4(value: &u32) -> bool {
    *value == 4
}

fn is_6(value: &u32) -> bool {
    *value == 6
}

fn is_200(value: &u32) -> bool {
    *value == 200
}

fn is_800(value: &u32) -> bool {
    *value == 800
}

fn is_16(value: &i32) -> bool {
    *value == 16
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct EntityOptions {
    /// 召喚或放置的座標。預設 `~ ~1 ~`：從指令方塊執行時，剛好在它的上面。
    pub position: String,
    /// 給予指令的對象，預設 `@p`。
    pub selector: String,
}

impl Default for EntityOptions {
    fn default() -> Self {
        Self { position: "~ ~1 ~".into(), selector: "@p".into() }
    }
}

/// 編譯結果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntityBuilt {
    /// `/summon …` 或 `/setblock …`。
    pub command: String,
    /// `/give …` 生怪蛋或生怪磚。生怪磚要由創造模式的管理員放置，設定才會生效。
    pub give: String,
    /// 只有 NBT，含 `id`。
    pub nbt: String,
    /// `command` 的長度，以 UTF-16 單位計算。
    pub length_utf16: usize,
    pub warnings: Vec<Notice>,
}

/// 匯入結果。沒有寫在指令裡的座標或對象是 `None`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParsedEntity<T> {
    pub value: T,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
    pub warnings: Vec<Notice>,
}

/// 村民商人 → 指令。有任何錯誤就不輸出指令，並一次列出全部錯誤。
pub fn build_villager(
    villager: &Villager, version: &str, opts: &EntityOptions,
) -> Result<EntityBuilt, Vec<FieldError>> {
    crate::entity::build::villager(villager, version, opts)
}

/// 生怪磚 → 指令。
pub fn build_spawner(spawner: &Spawner, version: &str, opts: &EntityOptions) -> Result<EntityBuilt, Vec<FieldError>> {
    crate::entity::build::spawner(spawner, version, opts)
}

/// 指令 → 村民商人。接受 `/summon`、給予生怪蛋的 `/give`，以及單獨的 NBT `{…}`。
pub fn parse_villager(command: &str, version: &str) -> Result<ParsedEntity<Villager>, ParseError> {
    crate::entity::parse::villager(command, version)
}

/// 指令 → 生怪磚。接受 `/setblock`、給予生怪磚的 `/give`，以及單獨的 NBT `{…}`。
pub fn parse_spawner(command: &str, version: &str) -> Result<ParsedEntity<Spawner>, ParseError> {
    crate::entity::parse::spawner(command, version)
}
