//! 一鍵最高附魔：生存模式拿得到的最高等級，互斥時照順序選（計畫 v4.2 第 4 節）。

use std::cmp::Reverse;
use std::collections::BTreeMap;

use crate::data::{EnchantmentData, short_id, version_data};
use crate::item::describe::{NotFound, describe_item};

/// 互斥的附魔：組名與預設順序，前面的優先。
const GROUPS: [(&str, &[&str]); 8] = [
    ("攻擊", &["sharpness", "density", "breach", "smite", "bane_of_arthropods", "impaling"]),
    ("防禦", &["protection", "projectile_protection", "blast_protection", "fire_protection"]),
    ("弓", &["mending", "infinity"]),
    ("弩", &["piercing", "multishot"]),
    ("三叉戟", &["loyalty", "channeling", "riptide"]),
    ("靴子", &["depth_strider", "frost_walker"]),
    ("工具", &["fortune", "silk_touch"]),
    // 以後的版本多了別的互斥關係時，放在這裡。
    ("其他", &[]),
];

/// 完整的先後：使用者的順序（重複的只看第一次），再來是預設順序，最後照 ID。
struct Order<'a>(Vec<&'a str>);

impl<'a> Order<'a> {
    fn new(chosen: &'a [String]) -> Self {
        Self(chosen.iter().map(|id| short_id(id)).chain(GROUPS.iter().flat_map(|(_, ids)| ids.iter().copied())).collect())
    }

    fn key<'b>(&self, id: &'b str) -> (usize, &'b str) {
        (self.0.iter().position(|known| *known == id).unwrap_or(usize::MAX), id)
    }
}

/// 兩個方向都查，只寫在一邊的也算互斥。
fn against(a: &EnchantmentData, b: &EnchantmentData) -> bool {
    a.exclusive.contains(&b.id) || b.exclusive.contains(&a.id)
}

/// 這個物品最好的一組附魔。附魔書是空的：一本書放全部附魔，在生存模式做不出來。
///
/// `order` 是使用者排的先後，可以是空的，也可以有不認得的 ID。
pub fn best_enchantments(id: &str, version: &str, order: &[String]) -> Result<BTreeMap<String, u32>, NotFound> {
    let item = describe_item(id, version, None)?;
    let data = version_data(version).expect("上面查過版本");
    if item.id == "enchanted_book" {
        return Ok(BTreeMap::new());
    }
    let order = Order::new(order);
    let mut usable: Vec<_> =
        item.enchantments.iter().filter_map(|e| data.enchantment(&e.id)).filter(|e| !e.curse).collect();
    usable.sort_by_key(|e| order.key(&e.id));
    let mut best: Vec<&EnchantmentData> = Vec::new();
    for enchantment in usable {
        if !best.iter().any(|taken| against(taken, enchantment)) {
            best.push(enchantment);
        }
    }
    Ok(best.into_iter().map(|e| (e.id.clone(), e.max_level)).collect())
}

/// 一組互斥的附魔。同一組裡不一定兩兩互斥，例如忠誠和引雷可以並存，但都不能和波濤並存。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnchantGroup {
    pub label: &'static str,
    pub ids: Vec<&'static str>,
}

/// 依互斥關係分組，每一組照 `order` 排。不支援的版本是 `None`。
pub fn enchant_groups(version: &str, order: &[String]) -> Option<Vec<EnchantGroup>> {
    let data = version_data(version)?;
    let order = Order::new(order);
    let mut left: Vec<&'static EnchantmentData> = data.enchantments.iter().collect();
    let mut groups = Vec::new();
    while let Some(first) = left.pop() {
        let mut group = vec![first];
        // 一直找和組裡任何一個互斥的，直到沒有新的。
        let mut at = 0;
        while at < group.len() {
            let (joined, rest): (Vec<_>, Vec<_>) = left.into_iter().partition(|e| against(group[at], e));
            group.extend(joined);
            left = rest;
            at += 1;
        }
        if group.len() < 2 {
            continue;
        }
        let place = GROUPS.iter().position(|(_, ids)| group.iter().any(|e| ids.contains(&e.id.as_str())));
        let place = place.unwrap_or(GROUPS.len() - 1);
        let mut ids: Vec<_> = group.iter().map(|e| e.id.as_str()).collect();
        ids.sort_by_key(|id| order.key(id));
        groups.push((place, Reverse(ids.len()), EnchantGroup { label: GROUPS[place].0, ids }));
    }
    groups.sort_by(|a, b| (a.0, a.1, &a.2.ids).cmp(&(b.0, b.1, &b.2.ids)));
    Some(groups.into_iter().map(|(_, _, group)| group).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::VERSIONS;

    fn best(id: &str, version: &str, order: &[&str]) -> Vec<String> {
        let order: Vec<_> = order.iter().map(ToString::to_string).collect();
        best_enchantments(id, version, &order).unwrap().into_keys().collect()
    }

    /// 每個版本的每個物品都查一次。
    #[test]
    fn every_item_in_every_version_gets_a_full_set() {
        let mut checked = 0;
        for info in &VERSIONS {
            let data = version_data(info.version).unwrap();
            // 空氣不能當成物品，附魔書另外測。
            for item in data.items.iter().filter(|i| !matches!(i.id.as_str(), "air" | "enchanted_book")) {
                let at = format!("{} {}", info.version, item.id);
                let best = best_enchantments(&item.id, info.version, &[]).unwrap();
                let chosen: Vec<_> = best.keys().map(|id| data.enchantment(id).unwrap()).collect();
                for (i, a) in chosen.iter().enumerate() {
                    assert!(!a.curse, "{at} {}", a.id);
                    assert_eq!(best[&a.id], a.max_level, "{at} {}", a.id);
                    assert!(a.supported_items.contains(&item.id), "{at} {}", a.id);
                    assert!(chosen[i + 1..].iter().all(|b| !against(a, b)), "{at} {}", a.id);
                }
                // 沒有選的都是因為互斥，不是漏掉。
                for other in data.enchantments.iter().filter(|e| !e.curse && e.supported_items.contains(&item.id)) {
                    assert!(
                        best.contains_key(&other.id) || chosen.iter().any(|a| against(a, other)),
                        "{at} 漏了 {}",
                        other.id
                    );
                }
                checked += usize::from(!best.is_empty());
            }
        }
        assert!(checked > 21 * 50, "只查到 {checked} 個有附魔的物品");
    }

    #[test]
    fn the_default_order_picks_the_usual_ones() {
        let has = |item: &str, version: &str| best(item, version, &[]).join(" ");
        let latest = VERSIONS.last().unwrap().version;
        for version in ["1.20.5", "1.21.4", latest] {
            let sword = has("iron_sword", version);
            assert!(sword.contains("sharpness") && !sword.contains("smite"), "{version} {sword}");
            let bow = has("bow", version);
            assert!(bow.contains("mending") && !bow.contains("infinity"), "{version} {bow}");
            let trident = has("trident", version);
            assert!(trident.contains("loyalty") && trident.contains("channeling"), "{version} {trident}");
            assert!(!trident.contains("riptide"), "{version} {trident}");
        }
        for version in ["1.21", latest] {
            let mace = has("mace", version);
            assert!(mace.contains("density") && !mace.contains("breach") && !mace.contains("smite"), "{version} {mace}");
        }
        // 這兩版的緻密、破甲、不死剋星不互斥。
        for version in ["1.20.5", "1.20.6"] {
            let mace = has("mace", version);
            assert!(["density", "breach", "smite"].iter().all(|id| mace.contains(id)), "{version} {mace}");
        }
    }

    #[test]
    fn the_chosen_order_wins_and_odd_input_is_harmless() {
        let sword = |order: &[&str]| best("iron_sword", "1.21.4", order);
        assert!(sword(&["smite"]).contains(&"smite".into()));
        assert!(sword(&["minecraft:smite", "sharpness"]).contains(&"smite".into()));
        // 重複的只看第一次；不認得的略過；沒列出的照預設順序。
        assert!(sword(&["bane_of_arthropods", "smite", "bane_of_arthropods"]).contains(&"bane_of_arthropods".into()));
        assert_eq!(sword(&["沒有這個", "mod:thing", ""]), sword(&[]));
        assert_eq!(sword(&["looting"]), sword(&[]));
        assert!(best("bow", "1.21.4", &["infinity"]).contains(&"infinity".into()));
        assert!(best("trident", "1.21.4", &["riptide"]).contains(&"riptide".into()));
        assert!(!best("trident", "1.21.4", &["riptide"]).contains(&"loyalty".into()));
    }

    #[test]
    fn books_and_plain_items_get_nothing_and_unknown_ones_are_explained() {
        assert!(best("enchanted_book", "1.21.4", &[]).is_empty());
        assert!(best("minecraft:stone", "1.21.4", &[]).is_empty());
        assert!(best_enchantments("沒有這個", "1.21.4", &[]).is_err());
        assert!(best_enchantments("iron_sword", "1.8", &[]).unwrap_err().message.contains("不支援"));
    }

    #[test]
    fn groups_cover_every_exclusive_enchantment_once() {
        let latest = VERSIONS.last().unwrap().version;
        let groups = enchant_groups(latest, &[]).unwrap();
        // 最新版的互斥關係都在預設的表裡，順序也相同。
        let expected: Vec<_> = GROUPS.iter().filter(|(_, ids)| !ids.is_empty()).collect();
        assert_eq!(groups.len(), expected.len());
        for (group, (label, ids)) in groups.iter().zip(expected) {
            assert_eq!((group.label, group.ids.as_slice()), (*label, *ids));
        }
        for info in &VERSIONS {
            let mut listed: Vec<_> =
                enchant_groups(info.version, &[]).unwrap().into_iter().flat_map(|g| g.ids).collect();
            let data = version_data(info.version).unwrap();
            let alone = |e: &&EnchantmentData| data.enchantments.iter().any(|other| against(e, other));
            let mut all: Vec<_> = data.enchantments.iter().filter(alone).map(|e| e.id.as_str()).collect();
            listed.sort_unstable();
            all.sort_unstable();
            assert_eq!(listed, all, "{}", info.version);
        }
        let order = ["smite".to_string(), "silk_touch".into()];
        let groups = enchant_groups(latest, &order).unwrap();
        assert_eq!(groups[0].ids[..2], ["smite", "sharpness"]);
        assert_eq!(groups.last().unwrap().ids, ["silk_touch", "fortune"]);
        assert_eq!(enchant_groups("1.8", &[]), None);
    }
}
