//! 各版本的遊戲資料。資料由官方資料產生器產生後隨程式附上（計畫 5.5），沒裝遊戲也能用。

use serde::{Deserialize, Serialize};

/// 指令寫法的分段（計畫 5.6、附錄 A.6 的 P3）。順序就是新舊順序，可以直接比大小。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Syntax {
    /// 1.20.5～1.20.6：屬性用 `uuid`＋`name`，名稱有 `generic.` 前綴。
    #[serde(rename = "1.20.5")]
    V1_20_5,
    /// 1.21～1.21.1：`uuid`＋`name` 改成 `id`。
    #[serde(rename = "1.21")]
    V1_21,
    /// 1.21.2～1.21.3：去掉 `generic.` 前綴。
    #[serde(rename = "1.21.2")]
    V1_21_2,
    /// 1.21.4：`custom_model_data` 從整數改成結構。
    #[serde(rename = "1.21.4")]
    V1_21_4,
    /// 1.21.5 起：文字不再包成 JSON 字串，附魔與屬性取消外層，隱藏說明改用 `tooltip_display`。
    #[serde(rename = "1.21.5")]
    V1_21_5,
}

/// 這個版本的輸出有沒有用真正的伺服器驗證過。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Support {
    /// 介面標「已驗證」。
    Verified,
    /// 介面標「推定」。
    Inferred,
}

/// 支援的一個正式版。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct VersionInfo {
    pub version: &'static str,
    pub syntax: Syntax,
    pub support: Support,
}

const fn inferred(version: &'static str, syntax: Syntax) -> VersionInfo {
    VersionInfo { version, syntax, support: Support::Inferred }
}

/// 支援的 21 個正式版，舊的在前。通過伺服器驗證後才能改成 `Verified`。
pub const VERSIONS: [VersionInfo; 21] = [
    inferred("1.20.5", Syntax::V1_20_5),
    inferred("1.20.6", Syntax::V1_20_5),
    inferred("1.21", Syntax::V1_21),
    inferred("1.21.1", Syntax::V1_21),
    inferred("1.21.2", Syntax::V1_21_2),
    inferred("1.21.3", Syntax::V1_21_2),
    inferred("1.21.4", Syntax::V1_21_4),
    inferred("1.21.5", Syntax::V1_21_5),
    inferred("1.21.6", Syntax::V1_21_5),
    inferred("1.21.7", Syntax::V1_21_5),
    inferred("1.21.8", Syntax::V1_21_5),
    inferred("1.21.9", Syntax::V1_21_5),
    inferred("1.21.10", Syntax::V1_21_5),
    inferred("1.21.11", Syntax::V1_21_5),
    inferred("26.1", Syntax::V1_21_5),
    inferred("26.1.1", Syntax::V1_21_5),
    inferred("26.1.2", Syntax::V1_21_5),
    inferred("26.2", Syntax::V1_21_5),
    inferred("26.3", Syntax::V1_21_5),
    inferred("26.4", Syntax::V1_21_5),
    inferred("26.4.1", Syntax::V1_21_5),
];

/// 查一個版本；不支援時是 `None`。
pub fn version_info(version: &str) -> Option<&'static VersionInfo> {
    VERSIONS.iter().find(|v| v.version == version)
}

/// 資料包格式。1.21.9 起有次版號，之前的次版號是 0。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackFormat {
    pub major: u32,
    pub minor: u32,
}

/// 一個版本的全部資料。ID 一律不含 `minecraft:`；屬性一律用沒有 `generic.` 前綴的新名稱，
/// 舊寫法由編譯器補回。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VersionData {
    pub version: String,
    pub data_pack: PackFormat,
    pub syntax: Syntax,
    /// 依 ID 排序。
    pub items: Vec<ItemData>,
    /// 依 ID 排序。
    pub enchantments: Vec<EnchantmentData>,
    /// 依 ID 排序。
    pub attributes: Vec<AttributeData>,
    /// 這個版本認得的元件 ID，依 ID 排序。用來指出拼錯的元件（附錄 A.6 的 P1、P2）。
    pub components: Vec<String>,
}

impl VersionData {
    /// `id` 可以帶 `minecraft:`。
    pub fn item(&self, id: &str) -> Option<&ItemData> {
        find(&self.items, id, |i| &i.id)
    }

    pub fn enchantment(&self, id: &str) -> Option<&EnchantmentData> {
        find(&self.enchantments, id, |e| &e.id)
    }

    pub fn attribute(&self, id: &str) -> Option<&AttributeData> {
        find(&self.attributes, id, |a| &a.id)
    }

    pub fn has_component(&self, id: &str) -> bool {
        find(&self.components, id, |c| c).is_some()
    }
}

fn find<'a, T>(list: &'a [T], id: &str, key: impl Fn(&T) -> &String) -> Option<&'a T> {
    let id = short_id(id);
    list.binary_search_by(|entry| key(entry).as_str().cmp(id)).ok().map(|at| &list[at])
}

/// 去掉 `minecraft:`；其他命名空間保留。
pub fn short_id(id: &str) -> &str {
    id.strip_prefix("minecraft:").unwrap_or(id)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ItemData {
    pub id: String,
    pub max_stack_size: u32,
    /// 沒有耐久的物品是 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_damage: Option<u32>,
    /// 決定說明框裡名稱的顏色。
    #[serde(default)]
    pub rarity: Rarity,
    /// 原生屬性，照遊戲的順序。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<NativeAttribute>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rarity {
    #[default]
    Common,
    Uncommon,
    Rare,
    Epic,
}

/// 物品原本就有的一條屬性。`amount` 是加在玩家基礎值上的數字（鐵劍是 5 和 −2.4）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NativeAttribute {
    pub attribute: String,
    pub amount: f64,
    pub operation: Operation,
    pub slot: Slot,
    /// 修飾符 ID，例如 `base_attack_damage`。1.20.5～1.20.6 沒有，是 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// 只有 1.20.5～1.20.6 才有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy: Option<LegacyModifier>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LegacyModifier {
    pub uuid: [i32; 4],
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    /// 直接相加（介面的 `+`）。
    AddValue,
    /// 依基礎值加上百分比（`%`）。
    AddMultipliedBase,
    /// 依最後結果加上百分比（`×%`）。
    AddMultipliedTotal,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Slot {
    #[default]
    Any,
    Hand,
    Mainhand,
    Offhand,
    Armor,
    Head,
    Chest,
    Legs,
    Feet,
    /// 馬鎧、狼鎧。
    Body,
    /// 1.21.5 起才有。
    Saddle,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnchantmentData {
    pub id: String,
    /// 原生上限。超過只提醒；格式上限 255 由編譯器檢查（計畫 G7）。
    pub max_level: u32,
    /// 適用的物品 ID，標籤已經展開，依 ID 排序。
    pub supported_items: Vec<String>,
    /// 不能同時擁有的附魔 ID，標籤已經展開，不含自己，依 ID 排序。
    pub exclusive: Vec<String>,
    /// 詛咒在說明框裡是紅字。
    #[serde(default)]
    pub curse: bool,
    /// 說明框裡的順序（`tooltip_order` 標籤），小的在前。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tooltip_order: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AttributeData {
    pub id: String,
    /// 玩家的基礎值，用來換算介面顯示的最終值（攻擊傷害 1、攻擊速度 4）。不適用時是 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player_base: Option<f64>,
}

/// 取得一個版本的資料。不支援，或資料還沒內附時是 `None`。
///
/// 內附資料由 T1 加入；在那之前一律是 `None`。
pub fn version_data(_version: &str) -> Option<&'static VersionData> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_unique_and_ordered_by_syntax() {
        for pair in VERSIONS.windows(2) {
            assert_ne!(pair[0].version, pair[1].version);
            assert!(pair[0].syntax <= pair[1].syntax);
        }
        assert_eq!(version_info("1.21.4").unwrap().syntax, Syntax::V1_21_4);
        assert!(version_info("1.20.4").is_none());
    }

    #[test]
    fn lookup_accepts_namespaced_ids() {
        let data = VersionData {
            version: "26.4.1".into(),
            data_pack: PackFormat { major: 1, minor: 0 },
            syntax: Syntax::V1_21_5,
            items: ["apple", "iron_sword", "stone"]
                .map(|id| ItemData {
                    id: id.into(),
                    max_stack_size: 64,
                    max_damage: None,
                    rarity: Rarity::Common,
                    attributes: vec![],
                })
                .into(),
            enchantments: vec![],
            attributes: vec![],
            components: vec!["custom_name".into(), "lore".into()],
        };
        assert_eq!(data.item("minecraft:iron_sword").unwrap().id, "iron_sword");
        assert_eq!(data.item("stone").unwrap().id, "stone");
        assert!(data.item("other:stone").is_none());
        assert!(data.has_component("minecraft:lore"));
        assert!(!data.has_component("attribute_modiifers"));
    }
}
