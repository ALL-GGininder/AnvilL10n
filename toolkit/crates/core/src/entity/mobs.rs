//! 生物、職業、生態域與效果的清單，以及用中文或英文找生物。
//!
//! 能當成怪物生成的生物都有生怪蛋，所以清單直接從物品資料推出，不必另外存一份。
//! 其他清單各版本幾乎相同，寫在這裡；`accept -- T4 --server` 會和真正的伺服器核對。

use serde::Serialize;

use crate::data::{VersionData, short_id};
use crate::item::search::{Hit, Names, Query, SearchError};
use crate::syntax::rules::{Kind, Target};

const EGG: &str = "_spawn_egg";

/// 沒有生怪蛋、但生怪磚也能生成的東西。只列 21 個版本都有的。
const OTHERS: [&str; 41] = [
    "area_effect_cloud",
    "armor_stand",
    "arrow",
    "block_display",
    "breeze_wind_charge",
    "chest_minecart",
    "command_block_minecart",
    "dragon_fireball",
    "egg",
    "end_crystal",
    "ender_pearl",
    "evoker_fangs",
    "experience_bottle",
    "experience_orb",
    "eye_of_ender",
    "falling_block",
    "fireball",
    "firework_rocket",
    "furnace_minecart",
    "giant",
    "glow_item_frame",
    "hopper_minecart",
    "illusioner",
    "interaction",
    "item",
    "item_display",
    "item_frame",
    "lightning_bolt",
    "llama_spit",
    "marker",
    "minecart",
    "shulker_bullet",
    "small_fireball",
    "snowball",
    "spawner_minecart",
    "spectral_arrow",
    "text_display",
    "tnt",
    "tnt_minecart",
    "wind_charge",
    "wither_skull",
];

/// 照遊戲工作方塊的習慣排，介面用同一個順序。沒有職業和傻子在最後。
const PROFESSIONS: [&str; 15] = [
    "armorer",
    "butcher",
    "cartographer",
    "cleric",
    "farmer",
    "fisherman",
    "fletcher",
    "leatherworker",
    "librarian",
    "mason",
    "shepherd",
    "toolsmith",
    "weaponsmith",
    "nitwit",
    "none",
];

const BIOMES: [&str; 7] = ["plains", "desert", "jungle", "savanna", "snow", "swamp", "taiga"];

/// 效果和它從哪一版開始有。
const EFFECTS: [(&str, &str); 41] = [
    ("absorption", ""),
    ("bad_omen", ""),
    ("blindness", ""),
    ("breath_of_the_nautilus", "1.21.11"),
    ("conduit_power", ""),
    ("darkness", ""),
    ("dolphins_grace", ""),
    ("fire_resistance", ""),
    ("freezing", "26.4"),
    ("glowing", ""),
    ("haste", ""),
    ("health_boost", ""),
    ("hero_of_the_village", ""),
    ("hunger", ""),
    ("infested", ""),
    ("instant_damage", ""),
    ("instant_health", ""),
    ("invisibility", ""),
    ("jump_boost", ""),
    ("levitation", ""),
    ("luck", ""),
    ("mining_fatigue", ""),
    ("nausea", ""),
    ("night_vision", ""),
    ("oozing", ""),
    ("poison", ""),
    ("raid_omen", ""),
    ("regeneration", ""),
    ("resistance", ""),
    ("saturation", ""),
    ("slow_falling", ""),
    ("slowness", ""),
    ("speed", ""),
    ("strength", ""),
    ("trial_omen", ""),
    ("unluck", ""),
    ("water_breathing", ""),
    ("weakness", ""),
    ("weaving", ""),
    ("wind_charged", ""),
    ("wither", ""),
];

/// 原版一定會拿武器的生物。有自訂設定時遊戲不會給，要提醒使用者自己加。
const WEAPONS: [(&str, &str); 12] = [
    ("bogged", "bow"),
    ("illusioner", "bow"),
    ("parched", "bow"),
    ("piglin", "golden_sword"),
    ("piglin_brute", "golden_axe"),
    ("pillager", "crossbow"),
    ("skeleton", "bow"),
    ("stray", "bow"),
    ("vex", "iron_sword"),
    ("vindicator", "iron_axe"),
    ("wither_skeleton", "stone_sword"),
    ("zombified_piglin", "golden_sword"),
];

/// 幼年寫在 `IsBaby` 的生物。
const BABY_FLAG: [&str; 7] =
    ["drowned", "husk", "piglin", "zoglin", "zombie", "zombie_villager", "zombified_piglin"];
/// 幼年寫在 `Age` 的生物：負數會慢慢長大。
const BABY_AGE: [&str; 28] = [
    "armadillo",
    "axolotl",
    "bee",
    "camel",
    "cat",
    "chicken",
    "cow",
    "donkey",
    "fox",
    "goat",
    "hoglin",
    "horse",
    "llama",
    "mooshroom",
    "mule",
    "ocelot",
    "panda",
    "pig",
    "polar_bear",
    "rabbit",
    "sheep",
    "sniffer",
    "strider",
    "trader_llama",
    "turtle",
    "villager",
    "wolf",
    "zombie_horse",
];

pub(crate) enum Baby {
    Flag,
    Age,
}

pub(crate) fn baby(mob: &str) -> Option<Baby> {
    let mob = short_id(mob);
    if BABY_FLAG.contains(&mob) {
        Some(Baby::Flag)
    } else {
        BABY_AGE.contains(&mob).then_some(Baby::Age)
    }
}

pub(crate) fn weapon(mob: &str) -> Option<&'static str> {
    WEAPONS.iter().find(|(id, _)| *id == short_id(mob)).map(|(_, item)| *item)
}

/// 會影響設定的特性。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct MobTraits {
    /// 原版一定會拿的武器。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weapon: Option<&'static str>,
    /// 有沒有幼年。
    pub baby: bool,
}

pub fn traits(mob: &str) -> MobTraits {
    MobTraits { weapon: weapon(mob), baby: baby(mob).is_some() }
}

/// 有生怪蛋的生物，依 ID 排序。
fn with_egg(data: &VersionData) -> impl Iterator<Item = &str> {
    data.items.iter().filter_map(|item| item.id.strip_suffix(EGG))
}

/// 這個版本生怪磚可以生成的全部 ID，包含沒有生怪蛋的。版本不支援時是空的。
pub fn spawnable(version: &str) -> Vec<&'static str> {
    Target::new(version).map(|target| ids(target.data, Kind::Mob)).unwrap_or_default()
}

/// 這個生物的生怪蛋，用來當圖示。
pub fn egg_of(mob: &str) -> String {
    format!("{}{EGG}", short_id(mob))
}

pub(crate) fn has(data: &VersionData, kind: Kind, id: &str) -> bool {
    match kind {
        Kind::Mob => data.item(&egg_of(id)).is_some() || OTHERS.contains(&id),
        Kind::Effect => effects(data).any(|effect| effect == id),
        Kind::Profession => PROFESSIONS.contains(&id),
        Kind::Biome => BIOMES.contains(&id),
        _ => false,
    }
}

pub(crate) fn ids(data: &VersionData, kind: Kind) -> Vec<&str> {
    match kind {
        Kind::Mob => with_egg(data).chain(OTHERS).collect(),
        Kind::Effect => effects(data).collect(),
        Kind::Profession => PROFESSIONS.to_vec(),
        Kind::Biome => BIOMES.to_vec(),
        _ => vec![],
    }
}

fn effects(data: &VersionData) -> impl Iterator<Item = &'static str> {
    let target = Target::new(&data.version);
    EFFECTS
        .into_iter()
        .filter(move |(_, since)| since.is_empty() || target.is_some_and(|target| target.at_least(since)))
        .map(|(id, _)| id)
}

/// 下拉選單用的一項。沒有語言檔時 `name` 是 `None`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Named {
    pub id: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// 村民與生怪磚的選單內容。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EntityCatalog {
    pub professions: Vec<Named>,
    pub biomes: Vec<Named>,
    pub effects: Vec<Named>,
}

/// 版本不支援時是 `None`。
pub fn entity_catalog(version: &str, names: Option<&Names>) -> Option<EntityCatalog> {
    let target = Target::new(version)?;
    let named = |key: &'static str| {
        move |id: &'static str| Named {
            id,
            name: names.and_then(|names| names.text(&format!("{key}.{id}"))).map(str::to_owned),
        }
    };
    Some(EntityCatalog {
        professions: PROFESSIONS.into_iter().map(named("entity.minecraft.villager")).collect(),
        // 遊戲沒有生態域種類的譯名。
        biomes: BIOMES.into_iter().map(|id| Named { id, name: None }).collect(),
        effects: effects(target.data).map(named("effect.minecraft")).collect(),
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct FoundMobs {
    pub total: usize,
    /// `true` 代表沒有真正符合的，`mobs` 只是相近的猜測。
    pub approximate: bool,
    pub mobs: Vec<Hit>,
}

/// 用中文名稱或英文 ID 找有生怪蛋的生物。沒有填時列出全部。
pub fn search_mobs(
    query: &str, version: &str, names: Option<&Names>, limit: usize,
) -> Result<FoundMobs, SearchError> {
    let Some(target) = Target::new(version) else {
        return Err(SearchError::Invalid(crate::item::compile::unsupported(version)));
    };
    let all = || with_egg(target.data).map(|id| (id, names.and_then(|names| names.entity(id))));
    let (total, approximate, mut mobs) = if query.trim().is_empty() {
        let hits: Vec<Hit> = all().map(|(id, name)| Hit { id: id.into(), name: name.map(str::to_owned) }).collect();
        (hits.len(), false, hits)
    } else {
        Query::new(query)?.find(all, names.is_some())?
    };
    mobs.truncate(limit);
    Ok(FoundMobs { total, approximate, mobs })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::VERSIONS;

    fn names() -> Names {
        let lang = [
            ("entity.minecraft.zombie", "殭屍"),
            ("entity.minecraft.zombie_villager", "殭屍村民"),
            ("entity.minecraft.skeleton", "骷髏"),
            ("entity.minecraft.villager.farmer", "農夫"),
            ("effect.minecraft.speed", "加速"),
        ];
        Names::from_lang("26.4.1", lang.into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect())
    }

    #[test]
    fn every_version_has_the_common_mobs() {
        for info in VERSIONS {
            let target = Target::new(info.version).unwrap();
            let mobs: Vec<_> = with_egg(target.data).collect();
            assert!(mobs.len() >= 80, "{} 只有 {} 種", info.version, mobs.len());
            for (id, _) in WEAPONS {
                assert!(target.has(Kind::Mob, id) || id == "parched", "{} {id}", info.version);
            }
            for id in BABY_FLAG.iter().chain(&BABY_AGE) {
                assert!(target.has(Kind::Mob, id), "{} {id}", info.version);
            }
            for (_, item) in WEAPONS {
                assert!(target.has(Kind::Item, item));
            }
            // 有生怪蛋的不必再列一次。
            assert!(OTHERS.iter().all(|id| target.data.item(&egg_of(id)).is_none()), "{}", info.version);
        }
    }

    #[test]
    fn new_effects_only_exist_in_new_versions() {
        let has = |version: &str, id: &str| Target::new(version).unwrap().has(Kind::Effect, id);
        assert!(!has("1.21.10", "breath_of_the_nautilus") && has("1.21.11", "breath_of_the_nautilus"));
        assert!(!has("26.3", "freezing") && has("26.4", "freezing"));
        assert!(has("1.20.5", "minecraft:infested"));
    }

    #[test]
    fn mobs_are_found_by_either_language() {
        let names = names();
        let found = |query: &str| search_mobs(query, "26.4.1", Some(&names), 5).unwrap();
        assert_eq!(found("殭屍").mobs[0].id, "zombie");
        assert_eq!(found("zombie").mobs[0].id, "zombie");
        assert_eq!(found("minecraft:skeleton").mobs[0].name.as_deref(), Some("骷髏"));
        let near = found("skeletn");
        assert!(near.approximate && near.mobs[0].id == "skeleton", "{near:?}");
        let all = found(" ");
        assert_eq!((all.mobs.len(), all.approximate), (5, false));
        assert!(all.total >= 89);
        assert_eq!(search_mobs("殭屍", "26.4.1", None, 5), Err(SearchError::NoNames));
        assert!(matches!(search_mobs("zombie", "1.8", None, 5), Err(SearchError::Invalid(_))));
    }

    #[test]
    fn menus_use_the_names_of_the_game() {
        let catalog = entity_catalog("1.21.4", Some(&names())).unwrap();
        let name = |list: &[Named], id: &str| list.iter().find(|n| n.id == id).unwrap().name.clone();
        assert_eq!(name(&catalog.professions, "farmer").as_deref(), Some("農夫"));
        assert_eq!(name(&catalog.effects, "speed").as_deref(), Some("加速"));
        assert_eq!((catalog.professions.len(), catalog.biomes.len(), catalog.effects.len()), (15, 7, 39));
        assert_eq!(entity_catalog("1.8", None), None);
    }
}
