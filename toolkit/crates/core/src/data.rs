//! 各版本的遊戲資料。資料由官方資料產生器產生後隨程式附上（計畫 5.5），沒裝遊戲也能用。
//!
//! 內附檔是 `data/versions.zip`，用 `cargo run -p accept -- data` 重新產生。
//! 裡面只有 ID 和數值，沒有官方的文字、譯名或圖片。

use std::io::{self, Cursor, Read, Write};
use std::sync::OnceLock;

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

const fn verified(version: &'static str, syntax: Syntax) -> VersionInfo {
    VersionInfo { version, syntax, support: Support::Verified }
}

const fn inferred(version: &'static str, syntax: Syntax) -> VersionInfo {
    VersionInfo { version, syntax, support: Support::Inferred }
}

/// 支援的 21 個正式版，舊的在前。通過 `accept -- T1 --server` 和 `T4 --server` 後才能改成 `Verified`。
pub const VERSIONS: [VersionInfo; 21] = [
    inferred("1.20.5", Syntax::V1_20_5),
    verified("1.20.6", Syntax::V1_20_5),
    inferred("1.21", Syntax::V1_21),
    verified("1.21.1", Syntax::V1_21),
    inferred("1.21.2", Syntax::V1_21_2),
    verified("1.21.3", Syntax::V1_21_2),
    verified("1.21.4", Syntax::V1_21_4),
    inferred("1.21.5", Syntax::V1_21_5),
    inferred("1.21.6", Syntax::V1_21_5),
    inferred("1.21.7", Syntax::V1_21_5),
    verified("1.21.8", Syntax::V1_21_5),
    inferred("1.21.9", Syntax::V1_21_5),
    inferred("1.21.10", Syntax::V1_21_5),
    verified("1.21.11", Syntax::V1_21_5),
    verified("26.1", Syntax::V1_21_5),
    inferred("26.1.1", Syntax::V1_21_5),
    inferred("26.1.2", Syntax::V1_21_5),
    inferred("26.2", Syntax::V1_21_5),
    inferred("26.3", Syntax::V1_21_5),
    inferred("26.4", Syntax::V1_21_5),
    verified("26.4.1", Syntax::V1_21_5),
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
    /// 附魔的資料沿用哪一版。1.20.5、1.20.6 沒有附魔資料檔，沿用 `1.21`，只有互斥規則另外修正；其他版本是 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enchantments_from: Option<String>,
    /// 依 ID 排序。
    pub attributes: Vec<AttributeData>,
    /// 這個版本登錄的元件 ID，依 ID 排序，包含少數只在執行時使用、指令不接受的元件。用來指出拼錯的元件（附錄 A.6 的 P1、P2）。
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

/// 去掉 `minecraft:`；其他命名空間保留。只寫冒號（`:stone`）和遊戲一樣視為 `minecraft:`。
pub fn short_id(id: &str) -> &str {
    id.strip_prefix("minecraft:").or_else(|| id.strip_prefix(':')).unwrap_or(id)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ItemData {
    pub id: String,
    pub max_stack_size: u32,
    /// 沒有耐久的物品是 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_damage: Option<u32>,
    /// 要在建立世界時開實驗功能才能用；沒開的話，指令會說沒有這個物品。
    /// 只有 1.20.5～1.20.6 的 72 個（重錘等 1.21 內容）和 1.21.2～1.21.3 的 24 個（蒼白橡木等）。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub experimental: bool,
    /// 決定說明框裡名稱的顏色。
    #[serde(default)]
    pub rarity: Rarity,
    /// 原生屬性，照遊戲的順序。
    ///
    /// 1.21.1 以前，盔甲的這些值不在物品的 `attribute_modifiers` 元件裡（用 `data get` 看是空的），
    /// 但只要指令寫了自己的清單，遊戲就不再套用，所以一樣要補回。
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
///
/// 遊戲用單精度小數記錄，匯出後會變成 −2.4000000953674316；這裡存還原後的短寫，誤差小於 0.000001。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NativeAttribute {
    pub attribute: String,
    pub amount: f64,
    pub operation: Operation,
    pub slot: Slot,
    /// 修飾符 ID，例如 `base_attack_damage`。1.20.5～1.20.6 沒有，是 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// 說明框不顯示這一條（`display:{type:"hidden"}`），1.21.6 起的頭顱等物品才有。
    /// 保留原生屬性時要一起寫回，否則說明框會多出一行。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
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
    /// 附魔本身帶來的屬性，遊戲會接在物品的屬性後面顯示。1.20.5～1.20.6 還沒有這種寫法，是空的。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<EnchantmentAttribute>,
}

/// 附魔的一條屬性，例如效率的「挖掘效率」。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnchantmentAttribute {
    pub attribute: String,
    pub amount: LevelAmount,
    pub operation: Operation,
    pub slot: Slot,
}

/// 依附魔等級變動的數值。遊戲用單精度計算，這裡也一樣，四捨五入才會相同。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LevelAmount {
    Linear(LinearAmount),
    /// 等級的平方再加上這個數。
    LevelsSquared(f32),
    Fraction {
        numerator: LinearAmount,
        denominator: LinearAmount,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LinearAmount {
    /// 1 級的數值。
    pub base: f32,
    /// 之後每一級加多少。
    pub per_level: f32,
}

impl LinearAmount {
    fn at(self, level: u32) -> f32 {
        self.base + self.per_level * (level as f32 - 1.0)
    }
}

impl LevelAmount {
    pub fn at(self, level: u32) -> f64 {
        let value = match self {
            Self::Linear(amount) => amount.at(level),
            Self::LevelsSquared(added) => (level as f32).powi(2) + added,
            Self::Fraction { numerator, denominator } => match denominator.at(level) {
                0.0 => 0.0,
                denominator => numerator.at(level) / denominator,
            },
        };
        value.into()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AttributeData {
    pub id: String,
    /// 1.21.1 以前的完整寫法，例如 `generic.max_health`、`player.block_break_speed`。
    /// 前綴不只 `generic.` 一種，編譯器要照這裡輸出。1.21.2 起是 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_id: Option<String>,
    /// 玩家的基礎值，用來換算介面顯示的最終值（攻擊傷害 1、攻擊速度 4）。
    /// 說明框只有這兩種會換算，其他是 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player_base: Option<f64>,
}

static EMBEDDED: &[u8] = include_bytes!("../data/versions.zip");

/// 取得一個版本的資料，不支援時是 `None`。第一次使用某個版本時才解開它，之後重複使用。
pub fn version_data(version: &str) -> Option<&'static VersionData> {
    static LOADED: [OnceLock<VersionData>; VERSIONS.len()] = [const { OnceLock::new() }; VERSIONS.len()];
    let at = VERSIONS.iter().position(|v| v.version == version)?;
    // 內附檔在編譯時就固定，測試會讀過每一版，所以這裡不會失敗。
    Some(LOADED[at].get_or_init(|| Bundle::read(EMBEDDED).expect("內附的版本資料損壞").unpack(at)))
}

/// 內附檔的格式：相同的資料只存一次，用位元標示哪些版本有它（最低位元是第一個版本）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bundle {
    versions: Vec<BundleVersion>,
    items: Vec<(u32, ItemData)>,
    enchantments: Vec<(u32, EnchantmentData)>,
    attributes: Vec<(u32, AttributeData)>,
    components: Vec<(u32, String)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct BundleVersion {
    version: String,
    data_pack: PackFormat,
    syntax: Syntax,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    enchantments_from: Option<String>,
}

const BUNDLE_ENTRY: &str = "versions.json";

impl Bundle {
    /// 最多 32 個版本。
    pub fn pack(versions: &[VersionData]) -> Self {
        assert!(versions.len() <= 32, "位元不夠標示這麼多版本");
        Self {
            versions: versions
                .iter()
                .map(|v| BundleVersion {
                    version: v.version.clone(),
                    data_pack: v.data_pack,
                    syntax: v.syntax,
                    enchantments_from: v.enchantments_from.clone(),
                })
                .collect(),
            items: merge(versions, |v| &v.items, |i| &i.id),
            enchantments: merge(versions, |v| &v.enchantments, |e| &e.id),
            attributes: merge(versions, |v| &v.attributes, |a| &a.id),
            components: merge(versions, |v| &v.components, |c| c),
        }
    }

    /// 取出第 `at` 個版本。
    pub fn unpack(self, at: usize) -> VersionData {
        fn pick<T>(list: Vec<(u32, T)>, at: usize) -> Vec<T> {
            list.into_iter().filter(|(mask, _)| mask >> at & 1 == 1).map(|(_, value)| value).collect()
        }
        let info = self.versions[at].clone();
        VersionData {
            version: info.version,
            data_pack: info.data_pack,
            syntax: info.syntax,
            items: pick(self.items, at),
            enchantments: pick(self.enchantments, at),
            enchantments_from: info.enchantments_from,
            attributes: pick(self.attributes, at),
            components: pick(self.components, at),
        }
    }

    pub fn read(zip: &[u8]) -> io::Result<Self> {
        let mut json = Vec::new();
        zip::ZipArchive::new(Cursor::new(zip))?.by_name(BUNDLE_ENTRY)?.read_to_end(&mut json)?;
        Ok(serde_json::from_slice(&json)?)
    }

    /// 同樣的內容一定產生同樣的檔案。
    pub fn write(&self) -> io::Result<Vec<u8>> {
        let options = zip::write::SimpleFileOptions::default()
            .compression_level(Some(9))
            .last_modified_time(zip::DateTime::default());
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file(BUNDLE_ENTRY, options)?;
        zip.write_all(&serde_json::to_vec(self)?)?;
        Ok(zip.finish()?.into_inner())
    }
}

/// 合併各版本的清單。結果依 ID 排序，所以取出任何一版時也是排好的。
fn merge<T: Clone + PartialEq>(
    versions: &[VersionData],
    list: impl Fn(&VersionData) -> &Vec<T>,
    key: impl Fn(&T) -> &String,
) -> Vec<(u32, T)> {
    let mut merged: Vec<(u32, T)> = Vec::new();
    let mut by_id: std::collections::HashMap<String, Vec<usize>> = Default::default();
    for (at, version) in versions.iter().enumerate() {
        for value in list(version) {
            let same_id = by_id.entry(key(value).clone()).or_default();
            match same_id.iter().find(|&&i| merged[i].1 == *value) {
                Some(&i) => merged[i].0 |= 1 << at,
                None => {
                    same_id.push(merged.len());
                    merged.push((1 << at, value.clone()));
                }
            }
        }
    }
    merged.sort_by(|a, b| key(&a.1).cmp(key(&b.1)));
    merged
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
                    experimental: false,
                    rarity: Rarity::Common,
                    attributes: vec![],
                })
                .into(),
            enchantments: vec![],
            enchantments_from: None,
            attributes: vec![],
            components: vec!["custom_name".into(), "lore".into()],
        };
        assert_eq!(data.item("minecraft:iron_sword").unwrap().id, "iron_sword");
        assert_eq!(data.item("stone").unwrap().id, "stone");
        assert!(data.item("other:stone").is_none());
        assert!(data.has_component("minecraft:lore"));
        assert!(!data.has_component("attribute_modiifers"));
    }

    /// 各版的物品數，和官方登錄表相同；10 個版本另外和 mcmeta 比對過（`docs/acceptance/P3/T1-資料.md`）。
    const ITEM_COUNTS: [usize; VERSIONS.len()] = [
        1330, 1330, 1333, 1333, 1375, 1375, 1385, 1396, 1415, 1416, 1416, 1488, 1488, 1505, 1506, 1506, 1506, 1537,
        1658, 1686, 1686,
    ];

    fn sorted<T>(list: &[T], id: impl Fn(&T) -> &String) -> bool {
        !list.is_empty() && list.windows(2).all(|pair| id(&pair[0]) < id(&pair[1]))
    }

    #[test]
    fn every_version_is_embedded_and_consistent() {
        for (info, count) in VERSIONS.iter().zip(ITEM_COUNTS) {
            let data = version_data(info.version).unwrap();
            let version = info.version;
            assert_eq!((data.version.as_str(), data.syntax), (version, info.syntax));
            assert_eq!(data.items.len(), count, "{version}");
            assert!(sorted(&data.items, |i| &i.id), "{version}");
            assert!(sorted(&data.enchantments, |e| &e.id), "{version}");
            assert!(sorted(&data.attributes, |a| &a.id), "{version}");
            assert!(sorted(&data.components, |c| c), "{version}");
            for item in &data.items {
                assert!((1..=99).contains(&item.max_stack_size), "{version} {}", item.id);
                assert!(item.max_damage.is_none() || item.max_stack_size == 1, "{version} {}", item.id);
                for native in &item.attributes {
                    assert!(data.attribute(&native.attribute).is_some(), "{version} {}", item.id);
                    assert_eq!(native.legacy.is_some(), info.syntax == Syntax::V1_20_5, "{version} {}", item.id);
                    assert_eq!(native.id.is_none(), info.syntax == Syntax::V1_20_5, "{version} {}", item.id);
                }
            }
            for attribute in &data.attributes {
                assert_eq!(attribute.legacy_id.is_some(), info.syntax < Syntax::V1_21_2, "{version} {}", attribute.id);
            }
            for enchantment in &data.enchantments {
                let id = &enchantment.id;
                assert!((1..=255).contains(&enchantment.max_level), "{version} {id}");
                assert!(!enchantment.supported_items.is_empty(), "{version} {id}");
                assert!(enchantment.supported_items.iter().all(|i| data.item(i).is_some()), "{version} {id}");
                assert!(enchantment.tooltip_order.is_some(), "{version} {id}");
                for other in &enchantment.exclusive {
                    assert_ne!(other, id);
                    assert!(data.enchantment(other).unwrap().exclusive.contains(id), "{version} {id} {other}");
                }
            }
        }
        assert!(version_data("1.20.4").is_none());
    }

    #[test]
    fn known_values_match_the_game() {
        for info in &VERSIONS {
            let data = version_data(info.version).unwrap();
            let sword = data.item("minecraft:iron_sword").unwrap();
            assert_eq!((sword.max_stack_size, sword.max_damage), (1, Some(250)));
            let values: Vec<_> = sword.attributes.iter().map(|a| (a.attribute.as_str(), a.amount)).collect();
            assert_eq!(values, [("attack_damage", 5.0), ("attack_speed", -2.4)], "{}", info.version);
            assert_eq!(data.attribute("attack_damage").unwrap().player_base, Some(1.0));
            assert_eq!(data.attribute("attack_speed").unwrap().player_base, Some(4.0));

            let armor = data.item("iron_chestplate").unwrap();
            let values: Vec<_> = armor.attributes.iter().map(|a| (a.attribute.as_str(), a.amount, a.slot)).collect();
            assert_eq!(
                values,
                [("armor", 6.0, Slot::Chest), ("armor_toughness", 0.0, Slot::Chest)],
                "{}",
                info.version
            );

            let sharpness = data.enchantment("sharpness").unwrap();
            assert_eq!(sharpness.max_level, 5);
            assert!(sharpness.supported_items.iter().any(|id| id == "iron_sword"));
            assert!(sharpness.exclusive.iter().any(|id| id == "smite"));
            assert!(data.enchantment("binding_curse").unwrap().curse && !sharpness.curse);
            // 1.21.2 把金蘋果從稀有改成常見，確認各版的資料沒有混在一起。
            let rarity = if info.syntax < Syntax::V1_21_2 { Rarity::Rare } else { Rarity::Common };
            assert_eq!(data.item("golden_apple").unwrap().rarity, rarity, "{}", info.version);
            assert_eq!(data.item("ender_pearl").unwrap().max_stack_size, 16);
        }
    }

    #[test]
    fn oldest_modifiers_use_uuid_and_name() {
        let data = version_data("1.20.6").unwrap();
        let legacy = |item: &str, at: usize| data.item(item).unwrap().attributes[at].legacy.clone().unwrap();
        let sword = legacy("iron_sword", 0);
        assert_eq!(sword.uuid, [-885041709, 1683771192, -1533567981, -1556236849]);
        assert_eq!(sword.name, "Weapon modifier");
        // 9f3d476d-c118-4544-8365-64846904b48e
        let armor = legacy("iron_chestplate", 0);
        assert_eq!(armor.uuid.map(|part| format!("{part:08x}")), ["9f3d476d", "c1184544", "83656484", "6904b48e"]);
        assert_eq!(armor.name, "Armor modifier");
        assert_eq!(data.item("netherite_helmet").unwrap().attributes[2].amount, 0.1);
    }

    #[test]
    fn experimental_items_are_marked() {
        for info in &VERSIONS {
            let expected = match info.version {
                "1.20.5" | "1.20.6" => 72,
                "1.21.2" | "1.21.3" => 24,
                _ => 0,
            };
            let data = version_data(info.version).unwrap();
            assert_eq!(data.items.iter().filter(|i| i.experimental).count(), expected, "{}", info.version);
        }
        assert!(version_data("1.20.6").unwrap().item("mace").unwrap().experimental);
        assert!(!version_data("1.21").unwrap().item("mace").unwrap().experimental);
    }

    #[test]
    fn old_attribute_names_keep_their_own_prefix() {
        let data = version_data("1.21.1").unwrap();
        let old = |id: &str| data.attribute(id).unwrap().legacy_id.as_deref();
        assert_eq!(old("max_health"), Some("generic.max_health"));
        assert_eq!(old("block_break_speed"), Some("player.block_break_speed"));
        assert_eq!(old("spawn_reinforcements"), Some("zombie.spawn_reinforcements"));
    }

    #[test]
    fn only_the_first_two_versions_borrow_enchantments() {
        for info in &VERSIONS {
            let expected = (info.syntax == Syntax::V1_20_5).then_some("1.21");
            assert_eq!(version_data(info.version).unwrap().enchantments_from.as_deref(), expected, "{}", info.version);
        }
        // 除了互斥和附魔自己的屬性，其他都和 1.21 相同。
        let of = |version: &str| {
            let mut list = version_data(version).unwrap().enchantments.clone();
            list.iter_mut().for_each(|e| {
                e.exclusive.clear();
                e.attributes.clear();
            });
            list
        };
        assert_eq!(of("1.20.5"), of("1.21"));
        assert_eq!(of("1.20.6"), of("1.21"));
    }

    #[test]
    fn enchantments_bring_their_own_attributes_from_1_21() {
        for info in &VERSIONS {
            let data = version_data(info.version).unwrap();
            let with: Vec<_> =
                data.enchantments.iter().filter(|e| !e.attributes.is_empty()).map(|e| e.id.as_str()).collect();
            if info.syntax == Syntax::V1_20_5 {
                assert!(with.is_empty(), "{}", info.version);
                continue;
            }
            let expected = "aqua_affinity blast_protection depth_strider efficiency fire_protection respiration \
                            sweeping_edge swift_sneak";
            assert_eq!(with.join(" "), expected, "{}", info.version);
            for own in data.enchantments.iter().flat_map(|e| &e.attributes) {
                assert!(data.attribute(&own.attribute).is_some(), "{} {}", info.version, own.attribute);
            }
            let amount = |id: &str, level: u32| data.enchantment(id).unwrap().attributes[0].amount.at(level);
            assert_eq!(amount("efficiency", 5), 26.0);
            assert_eq!(amount("sweeping_edge", 3), 0.75);
            assert_eq!(amount("depth_strider", 3), 1.0);
        }
    }

    /// 1.20.6 的互斥規則和 1.21 有 9 種不同（從 1.20.6 的 jar 讀出 42 種附魔的相容表）。
    #[test]
    fn first_two_versions_have_their_own_exclusions() {
        let of = |version: &str, id: &str| version_data(version).unwrap().enchantment(id).unwrap().exclusive.join(" ");
        for version in ["1.20.5", "1.20.6"] {
            assert_eq!(of(version, "silk_touch"), "fortune looting luck_of_the_sea");
            assert_eq!(of(version, "looting"), "silk_touch");
            assert_eq!(of(version, "luck_of_the_sea"), "silk_touch");
            assert_eq!(of(version, "density") + &of(version, "breach"), "");
            assert_eq!(of(version, "sharpness"), "bane_of_arthropods impaling smite");
            assert_eq!(of(version, "smite"), "bane_of_arthropods impaling sharpness");
            assert_eq!(of(version, "bane_of_arthropods"), "impaling sharpness smite");
            assert_eq!(of(version, "impaling"), "bane_of_arthropods sharpness smite");
        }
        assert_eq!(of("1.21", "silk_touch"), "fortune");
        assert!(of("1.21", "density").contains("breach"));
    }

    /// 不能附官方文字（計畫 5.5、G11）。除了舊版修飾符的內部名稱，所有字串都必須是 ID。
    #[test]
    fn embedded_data_has_no_official_text() {
        fn walk(value: &serde_json::Value, names: &mut std::collections::BTreeSet<String>) {
            match value {
                serde_json::Value::String(text) => {
                    let id = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_./".contains(&b);
                    if !text.bytes().all(id) {
                        names.insert(text.clone());
                    }
                }
                serde_json::Value::Array(list) => list.iter().for_each(|v| walk(v, names)),
                serde_json::Value::Object(map) => map.values().for_each(|v| walk(v, names)),
                _ => {}
            }
        }
        let mut names = Default::default();
        walk(&serde_json::to_value(Bundle::read(EMBEDDED).unwrap()).unwrap(), &mut names);
        let allowed: Vec<_> = Bundle::read(EMBEDDED)
            .unwrap()
            .items
            .iter()
            .flat_map(|(_, item)| item.attributes.iter().filter_map(|a| Some(a.legacy.as_ref()?.name.clone())))
            .collect();
        assert!(names.iter().all(|name| allowed.contains(name)), "{names:?}");
        assert!(names.len() <= 8, "{names:?}");
    }

    #[test]
    fn bundle_shares_identical_entries() {
        let mut old = version_data("1.21").unwrap().clone();
        old.items.truncate(3);
        let mut new = old.clone();
        new.version = "next".into();
        new.items[1].max_stack_size = 7;
        let bundle = Bundle::pack(&[old.clone(), new.clone()]);
        assert_eq!(bundle.items.len(), 4);
        let bytes = bundle.write().unwrap();
        assert_eq!(bytes, bundle.write().unwrap());
        let read = Bundle::read(&bytes).unwrap();
        assert_eq!(read.clone().unpack(0), old);
        assert_eq!(read.unpack(1), new);
    }
}
