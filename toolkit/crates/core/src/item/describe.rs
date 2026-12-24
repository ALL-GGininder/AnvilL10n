//! 查一個物品的原生數值與適用的附魔。介面和 `describe_item` 工具共用。
//!
//! 數值的欄位名稱和意義都和中介格式（`mod.rs`）相同，查到的數字可以直接改了再填回去。

use serde::Serialize;

use crate::data::{Operation, Rarity, Slot, short_id};
use crate::item::search::{Hit, Names, search_items};
use crate::item::{AttributeModifier, BaseStats};
use crate::syntax::rules::{self, BASE_STATS, Kind, Target};

/// 找不到物品時最多列幾個相近的。
const MAX_NEAR: usize = 5;

/// 一個物品的原版數值。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Description {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub version: String,
    pub rarity: Rarity,
    pub max_stack_size: u32,
    /// 沒有耐久的物品是 `None`。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_damage: Option<u32>,
    /// 說明框顯示的最終值，和 `Item::base_stats` 相同。
    #[serde(skip_serializing_if = "BaseStats::is_empty")]
    pub base_stats: BaseStats,
    /// 其他原生屬性，寫法和 `Item::attributes` 相同。沒有另外指定時，編譯器會全部保留。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<NativeModifier>,
    /// 原版可以加在這個物品上的附魔，依 ID 排序。附魔書是全部的附魔。
    pub enchantments: Vec<Enchantment>,
    /// 要開實驗功能才能用時的說明。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub experimental: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NativeModifier {
    #[serde(flatten)]
    pub modifier: AttributeModifier,
    /// 說明框不顯示這一條。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Enchantment {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 原版的上限；指令可以超過，最多 255。
    pub max_level: u32,
    /// 原版不能同時擁有的附魔 ID，只列出這個物品也能用的。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub exclusive: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NotFound {
    /// 原因，給人看。
    pub message: String,
    /// 相近的物品，最像的在前。版本不支援時是空的。
    pub near: Vec<Hit>,
}

/// `id` 要是物品 ID，可以帶 `minecraft:`。填中文名稱時找不到，但會在 `near` 列出它的 ID。
pub fn describe_item(id: &str, version: &str, names: Option<&Names>) -> Result<Description, NotFound> {
    let Some(target) = Target::new(version) else {
        return Err(NotFound { message: crate::item::compile::unsupported(version), near: vec![] });
    };
    let id = short_id(id.trim());
    let item = match target.check(Kind::Item, id) {
        Ok(()) => target.data.item(id),
        Err(missing) => {
            let near = search_items(id, version, names, MAX_NEAR).map(|found| found.items).unwrap_or_default();
            return Err(NotFound { message: missing.message(), near });
        }
    };
    let Some(item) = item else {
        return Err(NotFound { message: format!("沒有「{id}」這個物品。"), near: vec![] });
    };

    let (mut base_stats, mut attributes) = (BaseStats::default(), Vec::new());
    for native in target.natives(item) {
        let plain = native.operation == Operation::AddValue && native.slot == Slot::Mainhand && !native.hidden;
        if let Some(stat) = BASE_STATS.iter().find(|s| plain && native.same_key(s.attribute, s.id)) {
            let value = Some(rules::tidy(native.amount + target.player_base(stat)));
            match stat.field {
                "attack_damage" => base_stats.attack_damage = value,
                _ => base_stats.attack_speed = value,
            }
            continue;
        }
        attributes.push(NativeModifier {
            hidden: native.hidden,
            modifier: AttributeModifier {
                attribute: native.attribute,
                amount: native.amount,
                operation: native.operation,
                slot: native.slot,
                id: Some(native.id),
                name: None,
            },
        });
    }

    let usable: Vec<_> = target
        .data
        .enchantments
        .iter()
        .filter(|e| id == "enchanted_book" || e.supported_items.iter().any(|supported| supported == id))
        .collect();
    let enchantments = usable
        .iter()
        .map(|e| Enchantment {
            id: e.id.clone(),
            name: names.and_then(|names| names.enchantment(&e.id)).map(str::to_owned),
            max_level: e.max_level,
            exclusive: e.exclusive.iter().filter(|id| usable.iter().any(|u| u.id == **id)).cloned().collect(),
        })
        .collect();

    Ok(Description {
        id: id.into(),
        name: names.and_then(|names| names.item(id)).map(str::to_owned),
        version: version.into(),
        rarity: item.rarity,
        max_stack_size: item.max_stack_size,
        max_damage: item.max_damage,
        base_stats,
        attributes,
        enchantments,
        experimental: rules::experimental(item, version),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{VERSIONS, version_data};
    use crate::item::{BuildOptions, Item, build_item};

    fn describe(id: &str, version: &str) -> Description {
        describe_item(id, version, None).unwrap_or_else(|e| panic!("{version} {id}：{e:?}"))
    }

    fn enchantment<'a>(item: &'a Description, id: &str) -> Option<&'a Enchantment> {
        item.enchantments.iter().find(|e| e.id == id)
    }

    #[test]
    fn numbers_are_the_ones_shown_in_the_game() {
        for info in &VERSIONS {
            let sword = describe("minecraft:iron_sword", info.version);
            // 計畫附錄 A.6：鐵劍顯示 6 和 1.6。
            let expected = BaseStats { attack_damage: Some(6.0), attack_speed: Some(1.6) };
            assert_eq!((sword.base_stats, sword.max_damage, sword.max_stack_size), (expected, Some(250), 1));
            assert!(sword.attributes.is_empty(), "{}", info.version);
            let armor = describe("iron_chestplate", info.version);
            assert!(armor.base_stats.is_empty());
            let first = &armor.attributes[0].modifier;
            assert_eq!((first.attribute.as_str(), first.amount, first.slot), ("armor", 6.0, Slot::Chest));
            assert_eq!(first.id.as_deref(), Some("armor.chestplate"), "{}", info.version);
        }
    }

    /// 查到的數字原樣填回去，等於沒有改；欄位名稱和意義不一致時這裡會失敗。
    #[test]
    fn filling_the_numbers_back_changes_nothing() {
        for version in ["1.20.6", "1.21.1", "1.21.4", "26.4.1"] {
            for item in version_data(version).unwrap().items.iter().filter(|i| !i.attributes.is_empty()) {
                let native = describe(&item.id, version);
                let same = Item {
                    id: native.id.clone(),
                    count: 1,
                    base_stats: native.base_stats.clone(),
                    attributes: native.attributes.iter().map(|a| a.modifier.clone()).collect(),
                    ..Item::default()
                };
                let built = build_item(&same, version, &BuildOptions::default()).unwrap();
                assert_eq!(built.argument, item.id, "{version}");
            }
        }
    }

    #[test]
    fn enchantments_have_limits_and_exclusions() {
        let sword = describe("iron_sword", "26.4.1");
        let sharpness = enchantment(&sword, "sharpness").unwrap();
        assert_eq!(sharpness.max_level, 5);
        assert!(sharpness.exclusive.contains(&"smite".into()));
        // 三叉戟才有的附魔和劍無關，不必列。
        assert!(!sharpness.exclusive.contains(&"impaling".into()) && enchantment(&sword, "impaling").is_none());
        assert!(describe("stick", "26.4.1").enchantments.is_empty());
        let book = describe("enchanted_book", "26.4.1");
        assert_eq!(book.enchantments.len(), version_data("26.4.1").unwrap().enchantments.len());
    }

    #[test]
    fn names_come_from_the_language_file() {
        let lang = [("item.minecraft.iron_sword", "鐵劍"), ("enchantment.minecraft.sharpness", "鋒利")];
        let names = Names::from_lang("98.2", lang.map(|(key, text)| (key.into(), text.into())).into());
        let sword = describe_item("iron_sword", "26.4.1", Some(&names)).unwrap();
        assert_eq!(sword.name.as_deref(), Some("鐵劍"));
        assert_eq!(enchantment(&sword, "sharpness").unwrap().name.as_deref(), Some("鋒利"));
        // 填中文時不猜，但把 ID 列出來。
        let error = describe_item("鐵劍", "26.4.1", Some(&names)).unwrap_err();
        assert_eq!(error.near[0].id, "iron_sword");
    }

    #[test]
    fn unknown_items_come_with_near_ids() {
        for (id, near) in
            [("iron_swrod", "iron_sword"), ("minecraft:dimond_axe", "diamond_axe"), ("sword", "iron_sword")]
        {
            let error = describe_item(id, "26.4.1", None).unwrap_err();
            assert_eq!(error.near[0].id, near, "{error:?}");
            assert!(error.near.len() <= MAX_NEAR);
        }
        let later = describe_item("copper_sword", "1.21.4", None).unwrap_err();
        assert!(later.message.contains("1.21.9～26.4.1 才有"), "{}", later.message);
        assert!(!later.near.is_empty() && later.near.iter().all(|hit| hit.id != "copper_sword"));
        let version = describe_item("stone", "1.20.4", None).unwrap_err();
        assert!(version.message.contains("1.20.5") && version.message.contains("26.4.1"), "{}", version.message);
    }

    #[test]
    fn experimental_items_say_so() {
        assert!(describe("mace", "1.20.6").experimental.unwrap().contains("實驗"));
        assert_eq!(describe("mace", "1.21").experimental, None);
    }
}
