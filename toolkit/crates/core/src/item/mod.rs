//! 物品中介格式（計畫 5.2）和兩個公開函式（介面規格第 6 節）。
//!
//! 介面和 Agent 都只填這個格式，不寫指令語法。JSON 欄位名稱就是這裡的欄位名稱。

pub mod best;
pub(crate) mod compare;
pub mod compile;
pub mod describe;
pub mod look;
pub mod parse;
pub mod search;
pub mod tooltip;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use crate::data::{Operation, Slot};

/// 一個物品。沒有填的欄位代表「照原版」。ID 可以帶或不帶 `minecraft:`。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Item {
    /// 物品 ID，例如 `minecraft:iron_sword`。
    pub id: String,
    /// 數量，預設 1。
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub count: u32,
    /// 自訂名稱。遊戲預設是斜體；不要斜體時把 `italic` 設成 `false`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_name: Option<Text>,
    /// 敘述，一個元素一行。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lore: Vec<Text>,
    /// 附魔 ID → 等級。附魔書也填這裡，編譯器會自動改用 `stored_enchantments`。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub enchantments: BTreeMap<String, u32>,
    /// 攻擊傷害與攻擊速度。
    #[serde(default, skip_serializing_if = "BaseStats::is_empty")]
    pub base_stats: BaseStats,
    /// 其他屬性加成。沒有指定的原生屬性一律保留；同一個 `id` 的加成視為取代。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<AttributeModifier>,
    /// 耐久上限。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_damage: Option<u32>,
    /// 已損耗的耐久。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub damage: Option<u32>,
    /// 無法破壞。
    #[serde(default, skip_serializing_if = "is_false")]
    pub unbreakable: bool,
    /// 堆疊上限，1～99；不能和耐久並用。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_stack_size: Option<u32>,
    /// 給材質包用的自訂模型資料。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_model_data: Option<CustomModelData>,
    /// 強制顯示（`true`）或隱藏（`false`）附魔光澤。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glint: Option<bool>,
    /// 隱藏整個說明框。
    #[serde(default, skip_serializing_if = "is_false")]
    pub hide_tooltip: bool,
    /// 在說明框裡隱藏的元件 ID，例如 `enchantments`、`attribute_modifiers`、`unbreakable`。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden: Vec<String>,
    /// 中介格式沒有對應欄位的元件：元件 ID → SNBT 原文，輸出時原樣放回。
    /// 值是 `null` 代表移除這個元件（指令裡的 `!元件`）。換目標版本時不保證有效。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, Option<String>>,
}

fn one() -> u32 {
    1
}

fn is_one(value: &u32) -> bool {
    *value == 1
}

fn is_false(value: &bool) -> bool {
    !value
}

/// 一段文字。只放工具能編輯的部分；含有翻譯鍵、點擊事件等其他內容的文字，匯入時整個元件放進 `extra`。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Text {
    pub text: String,
    /// 顏色名稱（`gold`）或 `#RRGGBB`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underlined: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strikethrough: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub obfuscated: Option<bool>,
    /// 接在後面的文字，沿用這一段的樣式。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra: Vec<Text>,
}

/// 填遊戲說明框顯示的最終值（不含附魔），由編譯器換算成加成。沒有原生屬性的物品也能填。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct BaseStats {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attack_damage: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attack_speed: Option<f64>,
}

impl BaseStats {
    pub fn is_empty(&self) -> bool {
        self.attack_damage.is_none() && self.attack_speed.is_none()
    }
}

/// 一條屬性加成。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AttributeModifier {
    /// 屬性 ID，例如 `max_health`。一律用沒有 `generic.` 前綴的新名稱。
    pub attribute: String,
    pub amount: f64,
    pub operation: Operation,
    #[serde(default)]
    pub slot: Slot,
    /// 修飾符 ID。和原生屬性的 ID 相同時取代那一條；不填時由編譯器產生不重複的 ID。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// 只有 1.20.5～1.20.6 的指令有這一項，遊戲裡看不到。匯入時保留原文用，平常不用填。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// 1.21.4 起是四個清單；更早的版本只有一個整數，用 `floats` 的第一個值。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct CustomModelData {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub floats: Vec<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flags: Vec<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub colors: Vec<i32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct BuildOptions {
    /// 給誰，預設 `@p`。
    pub selector: String,
}

impl Default for BuildOptions {
    fn default() -> Self {
        Self { selector: "@p".into() }
    }
}

/// 編譯結果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Built {
    /// 完整指令，含開頭的 `/`。
    pub command: String,
    /// 指令裡的物品參數：`iron_sword[…]`。
    pub argument: String,
    /// 實體裡的寫法：`{id:…,count:…,components:{…}}`（計畫 G3）。
    /// 這種寫法一疊最多 99 個；`count` 超過時是空字串，並附上提醒。
    pub stack_snbt: String,
    /// `command` 的長度，以 UTF-16 單位計算（計畫 G10）。
    pub length_utf16: usize,
    pub warnings: Vec<Notice>,
}

/// 不阻擋輸出的提醒。`code` 給程式判斷，`message` 給人看。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notice {
    /// 欄位路徑，例如 `enchantments.sharpness`；和特定欄位無關時是空字串。
    pub field: String,
    pub code: String,
    pub message: String,
}

/// 會讓遊戲拒絕指令的錯誤。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldError {
    /// 欄位路徑，寫法和 `Notice` 相同。版本不支援時是 `version`。
    pub field: String,
    pub message: String,
}

/// 匯入結果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Parsed {
    pub item: Item,
    /// 指令裡的對象，例如 `@p`。只有物品參數時是 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
    pub warnings: Vec<Notice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParseError {
    /// 出錯的位置，從 0 起算，以 UTF-16 單位計算，介面可以直接拿來選取。和位置無關時是 `None`。
    pub position: Option<usize>,
    pub message: String,
    /// 其他同時找到的問題，照位置排列。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<Issue>,
}

/// `ParseError` 裡的另一個問題。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    pub position: usize,
    pub message: String,
}

/// 中介格式 → 指令。有任何錯誤就不輸出指令，並一次列出全部錯誤。
pub fn build_item(item: &Item, version: &str, opts: &BuildOptions) -> Result<Built, Vec<FieldError>> {
    crate::item::compile::compile(item, version, opts)
}

/// 指令 → 中介格式。接受完整的 `/give` 指令、單獨的物品參數，以及實體寫法 `{id:…,count:…,components:{…}}`。
pub fn parse_item(command: &str, version: &str) -> Result<Parsed, ParseError> {
    crate::item::parse::parse(command, version)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 計畫 5.2 的範例。
    const EXAMPLE: &str = r#"{
        "id": "minecraft:iron_sword",
        "custom_name": { "text": "王者之劍", "color": "gold", "italic": false },
        "enchantments": { "minecraft:sharpness": 5 },
        "base_stats": { "attack_damage": 7 }
    }"#;

    #[test]
    fn plan_example_round_trips() {
        let item: Item = serde_json::from_str(EXAMPLE).unwrap();
        assert_eq!(item.count, 1);
        assert_eq!(item.base_stats.attack_damage, Some(7.0));
        assert_eq!(item.custom_name.as_ref().unwrap().italic, Some(false));
        let expected: serde_json::Value = serde_json::from_str(EXAMPLE).unwrap();
        let mut actual = serde_json::to_value(&item).unwrap();
        // 數字 7 存成小數，比較前先統一。
        assert_eq!(actual["base_stats"]["attack_damage"].as_f64(), Some(7.0));
        actual["base_stats"]["attack_damage"] = 7.into();
        assert_eq!(actual, expected);
    }

    #[test]
    fn unknown_fields_are_rejected() {
        let error = serde_json::from_str::<Item>(r#"{"id":"stone","enchantment":{}}"#).unwrap_err();
        assert!(error.to_string().contains("enchantment"));
    }

    #[test]
    fn extra_can_remove_a_component() {
        let item: Item = serde_json::from_str(r#"{"id":"apple","extra":{"food":null,"rarity":"epic"}}"#).unwrap();
        assert_eq!(item.extra["food"], None);
        assert_eq!(item.extra["rarity"].as_deref(), Some("epic"));
    }
}
