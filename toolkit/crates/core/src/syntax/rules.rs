//! 編譯和匯入共用的版本規則：名稱對照、原生屬性、固定的修飾符 ID。

use crate::data::{self, ItemData, NativeAttribute, Operation, Slot, Syntax, VERSIONS, VersionData, short_id};
use crate::entity::mobs;
use crate::syntax::snbt;

/// 目標版本。找不到 ID 時會查其他版本，用來區分「拼錯」和「這個版本沒有」。
#[derive(Clone, Copy)]
pub(crate) struct Target {
    pub data: &'static VersionData,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Item,
    Enchantment,
    Attribute,
    Component,
    Mob,
    Effect,
    Profession,
    Biome,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Item => "物品",
            Self::Enchantment => "附魔",
            Self::Attribute => "屬性",
            Self::Component => "元件",
            Self::Mob => "生物",
            Self::Effect => "效果",
            Self::Profession => "職業",
            Self::Biome => "生態域",
        }
    }
}

/// 目標版本沒有某個 ID 的原因。
pub(crate) enum Missing {
    /// 其他版本有。
    OtherVersion(String),
    /// 每一版都沒有，附上最接近的 ID。
    Unknown { message: String, near: Option<String> },
}

impl Missing {
    pub fn message(self) -> String {
        match self {
            Self::OtherVersion(message) | Self::Unknown { message, .. } => message,
        }
    }
}

/// 只在執行時使用的元件，指令和存檔都不接受（vanilla-mcdoc 的 `PersistentDataComponent`）。
const TRANSIENT: [&str; 3] = ["additional_trade_cost", "creative_slot_lock", "map_post_processing"];

fn has(data: &VersionData, kind: Kind, id: &str) -> bool {
    match kind {
        Kind::Item => id != "air" && data.item(id).is_some(),
        Kind::Enchantment => data.enchantment(id).is_some(),
        Kind::Attribute => data.attribute(id).is_some(),
        Kind::Component => data.has_component(id) && !TRANSIENT.contains(&id),
        _ => mobs::has(data, kind, id),
    }
}

fn ids(data: &VersionData, kind: Kind) -> Vec<&str> {
    match kind {
        Kind::Item => data.items.iter().map(|i| i.id.as_str()).collect(),
        Kind::Enchantment => data.enchantments.iter().map(|e| e.id.as_str()).collect(),
        Kind::Attribute => data.attributes.iter().map(|a| a.id.as_str()).collect(),
        Kind::Component => data.components.iter().map(String::as_str).collect(),
        _ => mobs::ids(data, kind),
    }
}

impl Target {
    pub fn new(version: &str) -> Option<Self> {
        data::version_data(version).map(|data| Self { data })
    }

    pub fn syntax(&self) -> Syntax {
        self.data.syntax
    }

    /// 文字、附魔與屬性用 1.21.5 起的寫法。
    pub fn modern(&self) -> bool {
        self.data.syntax >= Syntax::V1_21_5
    }

    /// 26.4 起，損耗大於或等於耐久上限的物品，指令會被拒絕；無法破壞的除外。
    /// 依據：26.4、26.4.1 的 `ItemStack` 有這項檢查，26.1、26.2、26.3 沒有（讀碼）；26.4.1 用物品解析器試過。
    pub fn checks_damage(&self) -> bool {
        self.at_least("26.4")
    }

    pub fn at_least(&self, version: &str) -> bool {
        let order = |v: &str| VERSIONS.iter().position(|info| info.version == v);
        order(&self.data.version) >= order(version)
    }

    pub fn has(&self, kind: Kind, id: &str) -> bool {
        has(self.data, kind, short_id(id))
    }

    /// 1.21 起，資料包可以新增附魔，工具沒辦法核對其他命名空間的名稱。
    pub fn is_from_datapack(&self, kind: Kind, id: &str) -> bool {
        let id = short_id(id);
        kind == Kind::Enchantment && self.syntax() >= Syntax::V1_21 && id.contains(':') && valid_id(id)
    }

    /// 指令會不會真的寫出這一項。
    pub fn accepts(&self, kind: Kind, id: &str) -> bool {
        self.is_from_datapack(kind, id) || self.has(kind, id)
    }

    /// 確認 `id` 存在；不存在時說明原因。
    pub fn check(&self, kind: Kind, id: &str) -> Result<(), Missing> {
        let id = short_id(id);
        if self.has(kind, id) {
            return Ok(());
        }
        let label = kind.label();
        let shown = shown(id);
        if kind == Kind::Item && id == "air" {
            let message = "空氣不能當成物品，遊戲會拒絕。請改用其他物品。".into();
            return Err(Missing::Unknown { message, near: None });
        }
        let elsewhere: Vec<&str> = VERSIONS
            .iter()
            .filter(|v| v.version != self.data.version)
            .filter(|v| data::version_data(v.version).is_some_and(|data| has(data, kind, id)))
            .map(|v| v.version)
            .collect();
        if let (Some(first), Some(last)) = (elsewhere.first(), elsewhere.last()) {
            let range = if first == last { (*first).to_owned() } else { format!("{first}～{last}") };
            let version = &self.data.version;
            return Err(Missing::OtherVersion(format!("{version} 沒有「{shown}」這個{label}，{range} 才有。")));
        }
        let near = nearest(id, ids(self.data, kind));
        let hint = near.as_ref().map(|near| format!("是不是「{near}」？")).unwrap_or_default();
        Err(Missing::Unknown { message: format!("沒有「{shown}」這個{label}。{hint}"), near })
    }

    /// 屬性在指令裡的名稱。1.21.1 以前有 `generic.`、`player.`、`zombie.` 前綴。
    pub fn attribute_name(&self, id: &str) -> String {
        if self.syntax() >= Syntax::V1_21_2 {
            return id.into();
        }
        match self.data.attribute(id).and_then(|a| a.legacy_id.as_deref()) {
            Some(legacy) => short_id(legacy).into(),
            None => format!("{}.{id}", legacy_prefix(id)),
        }
    }

    pub fn player_base(&self, stat: &BaseStat) -> f64 {
        self.data.attribute(stat.attribute).and_then(|a| a.player_base).unwrap_or(stat.player_base)
    }

    /// 物品原本的屬性。
    ///
    /// 1.21.1 以前，盔甲的防禦值寫在程式裡，不在物品元件裡，所以資料是空的。但只要自訂屬性，
    /// 遊戲就不再使用原本的防禦值（讀碼：1.20.6、1.21.1 的 `ItemStack`）。這時改用 1.21.2 的資料。
    pub fn natives(&self, item: &ItemData) -> Vec<Modifier> {
        let mut source = item.attributes.as_slice();
        if source.is_empty()
            && self.syntax() < Syntax::V1_21_2
            && let Some(later) = data::version_data("1.21.2").and_then(|data| data.item(&item.id))
            && later.attributes.iter().all(|a| a.id.as_deref().is_some_and(|id| short_id(id).starts_with("armor.")))
        {
            source = &later.attributes;
        }
        source.iter().map(|native| self.native(native)).collect()
    }

    fn native(&self, native: &NativeAttribute) -> Modifier {
        let attribute = short_id(&native.attribute).to_owned();
        let id = match (&native.id, &native.legacy) {
            (Some(id), _) => short_id(id).to_owned(),
            (None, Some(legacy)) => id_of_uuid(legacy.uuid),
            (None, None) => match BASE_STATS.iter().find(|s| s.attribute == attribute) {
                Some(stat) => stat.id.into(),
                None => attribute.clone(),
            },
        };
        let name = native.legacy.as_ref().map(|l| l.name.clone());
        Modifier {
            name: name.unwrap_or_else(|| legacy_name(&attribute, &id)),
            hidden: native.hidden,
            attribute,
            amount: native.amount,
            operation: native.operation,
            slot: native.slot,
            id,
        }
    }
}

/// 一條要寫進指令的屬性。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Modifier {
    pub attribute: String,
    pub amount: f64,
    pub operation: Operation,
    pub slot: Slot,
    pub id: String,
    /// 只有 1.20.5～1.20.6 會寫出來。
    pub name: String,
    /// 說明框不顯示這一條（`display:{type:"hidden"}`）。
    pub hidden: bool,
}

impl Modifier {
    /// 遊戲用「屬性＋ID」判斷是不是同一條。
    pub fn same_key(&self, attribute: &str, id: &str) -> bool {
        self.attribute == attribute && self.id == id
    }
}

/// `base_stats` 的一個欄位。
pub(crate) struct BaseStat {
    pub field: &'static str,
    pub attribute: &'static str,
    pub id: &'static str,
    pub player_base: f64,
}

pub(crate) const BASE_STATS: [BaseStat; 2] = [
    BaseStat { field: "attack_damage", attribute: "attack_damage", id: "base_attack_damage", player_base: 1.0 },
    BaseStat { field: "attack_speed", attribute: "attack_speed", id: "base_attack_speed", player_base: 4.0 },
];

/// 1.20.5～1.20.6 的固定 UUID，和 1.21 起取代它的 ID。
///
/// 依據：1.20.6 的 `Item`、`ArmorItem` 裡的常數；1.21.1 升級舊存檔時用的對照表（`AttributeIdFix`，讀碼），
/// 七組完全相同。前兩組也和 mcmeta 的 1.20.5 物品元件相同。
const LEGACY_IDS: [(&str, [i32; 4]); 7] = [
    // CB3F55D3-645C-4F38-A497-9C13A33DB5CF
    ("base_attack_damage", [-885041709, 1683771192, -1533567981, -1556236849]),
    // FA233E1C-4180-4865-B01B-BCCE9785ACA3
    ("base_attack_speed", [-98353636, 1098926181, -1340359474, -1752847197]),
    // 2AD3F246-FEE1-4E67-B886-69FD380BB150
    ("armor.helmet", [718533190, -18788761, -1199150595, 940290384]),
    // 9F3D476D-C118-4544-8365-64846904B48E
    ("armor.chestplate", [-1623373971, -1055374012, -2090507132, 1761916046]),
    // D8499B04-0E66-4726-AB29-64469D734E0D
    ("armor.leggings", [-666264828, 241583910, -1423350714, -1653387763]),
    // 845DB27C-C624-495F-8C9F-6020A9A58B6B
    ("armor.boots", [-2074234244, -970700449, -1935712224, -1448768661]),
    // C1C72771-8B8E-BA4A-ACE0-81A93C8928B2
    ("armor.body", [-1043912847, -1953580470, -1394572887, 1015621810]),
];

/// 1.20.5～1.20.6 用的 UUID。不是固定的 ID 時：ID 本身是 UUID 就照用，否則由 ID 算出，結果固定不變。
pub(crate) fn uuid_of_id(id: &str) -> [i32; 4] {
    if let Some((_, uuid)) = LEGACY_IDS.iter().find(|(known, _)| *known == id) {
        return *uuid;
    }
    if let Some(uuid) = snbt::parse_uuid(id) {
        return uuid;
    }
    // FNV-1a，128 位元。標準程式庫的雜湊不保證各版相同，所以自己算。
    let hash = id.bytes().fold(0x6c62272e07bb014262b821756295c58d_u128, |hash, byte| {
        (hash ^ u128::from(byte)).wrapping_mul(0x0000000001000000000000000000013b)
    });
    [(hash >> 96) as i32, (hash >> 64) as i32, (hash >> 32) as i32, hash as i32]
}

/// 固定的 UUID 換成 1.21 起的 ID；其他寫成帶連字號的 UUID，和遊戲升級舊存檔的做法相同。
pub(crate) fn id_of_uuid(uuid: [i32; 4]) -> String {
    match LEGACY_IDS.iter().find(|(_, known)| *known == uuid) {
        Some((id, _)) => (*id).into(),
        None => snbt::format_uuid(uuid),
    }
}

/// 1.20.5～1.20.6 必填的名稱，遊戲裡看不到。固定的 ID 用原版的名稱。
pub(crate) fn legacy_name(attribute: &str, id: &str) -> String {
    match (id, attribute) {
        ("base_attack_damage" | "base_attack_speed", _) => "Weapon modifier",
        (_, "armor") if id.starts_with("armor.") => "Armor modifier",
        (_, "armor_toughness") if id.starts_with("armor.") => "Armor toughness",
        (_, "knockback_resistance") if id.starts_with("armor.") => "Armor knockback resistance",
        _ => id,
    }
    .into()
}

/// 1.21.1 以前的前綴。依據：mcmeta 的 1.21.1 登錄表。
fn legacy_prefix(id: &str) -> &'static str {
    match id {
        "block_break_speed"
        | "block_interaction_range"
        | "entity_interaction_range"
        | "mining_efficiency"
        | "sneaking_speed"
        | "submerged_mining_speed"
        | "sweeping_damage_ratio" => "player",
        "spawn_reinforcements" => "zombie",
        _ => "generic",
    }
}

/// 去掉舊前綴。沒有前綴時是 `None`。
pub(crate) fn without_prefix(attribute: &str) -> Option<&str> {
    ["generic.", "player.", "zombie."].iter().find_map(|prefix| attribute.strip_prefix(prefix))
}

/// 說明框裡可以個別隱藏的元件，在 1.21.4 以前寫在元件自己的 `show_in_tooltip`。
pub(crate) const SELF_HIDING: [&str; 4] = ["enchantments", "stored_enchantments", "attribute_modifiers", "unbreakable"];

/// 命名空間可有可無的 ID。
pub(crate) fn valid_id(id: &str) -> bool {
    let (space, path) = id.split_once(':').unwrap_or(("minecraft", id));
    let part = |s: &str, more: &str| {
        !s.is_empty() && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || more.contains(c))
    };
    part(space, "_.-") && part(path, "_.-/")
}

pub(crate) fn slot_name(slot: Slot) -> &'static str {
    match slot {
        Slot::Any => "any",
        Slot::Hand => "hand",
        Slot::Mainhand => "mainhand",
        Slot::Offhand => "offhand",
        Slot::Armor => "armor",
        Slot::Head => "head",
        Slot::Chest => "chest",
        Slot::Legs => "legs",
        Slot::Feet => "feet",
        Slot::Body => "body",
        Slot::Saddle => "saddle",
    }
}

pub(crate) fn operation_name(operation: Operation) -> &'static str {
    match operation {
        Operation::AddValue => "add_value",
        Operation::AddMultipliedBase => "add_multiplied_base",
        Operation::AddMultipliedTotal => "add_multiplied_total",
    }
}

/// 從名稱讀回列舉值。
pub(crate) fn from_name<T: serde::de::DeserializeOwned>(name: &str) -> Option<T> {
    serde_json::from_value(name.into()).ok()
}

/// 讀回的小數容許的誤差（計畫 6.0）。
pub(crate) fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-6
}

/// 去掉加減造成的尾數，例如 1.6 − 4 = −2.4000000000000004。
pub(crate) fn tidy(value: f64) -> f64 {
    let rounded = (value * 1e9).round() / 1e9;
    if rounded.is_finite() && close(rounded, value) { rounded } else { value }
}

/// 遊戲用單精度記錄的數字，還原成短的寫法：−2.4000000953674316 → −2.4。
pub(crate) fn shorten(value: f64) -> f64 {
    /// 單精度在 1,024（屬性的上限）附近的誤差；更大的數字縮短之後會差太多。
    const ERROR: f64 = 1e-4;
    let single = value as f32;
    if f64::from(single) != value || value.fract() == 0.0 {
        return value;
    }
    single.to_string().parse().ok().filter(|&short: &f64| (short - value).abs() <= ERROR).unwrap_or(value)
}

/// 錯誤訊息裡的 ID，太長時只留開頭。
fn shown(id: &str) -> String {
    const LIMIT: usize = 60;
    match id.char_indices().nth(LIMIT) {
        Some((at, _)) => format!("{}…", &id[..at]),
        None => id.into(),
    }
}

/// 要開實驗功能才能用的物品，提醒的說明。
pub(crate) fn experimental(item: &ItemData, version: &str) -> Option<String> {
    item.experimental.then(|| {
        format!(
            "「{}」在 {version} 還是實驗內容。建立世界時要開啟實驗功能才能用，一般的世界會說沒有這個物品。",
            item.id
        )
    })
}

/// 最接近的 ID；差太多時不提示。
pub(crate) fn nearest(id: &str, candidates: Vec<&str>) -> Option<String> {
    candidates.into_iter().filter_map(|other| Some((near(id, other)?, other))).min().map(|(_, other)| other.into())
}

/// 兩個 ID 或名稱差幾個字；差太多、不像是拼錯時是 `None`。
pub(crate) fn near(id: &str, candidate: &str) -> Option<usize> {
    let length = id.chars().count();
    let limit = (length / 3).clamp(1, 3);
    // 長度差太多就不必比，很長的輸入才不會卡住。
    (candidate.chars().count().abs_diff(length) <= limit)
        .then(|| distance(id, candidate))
        .filter(|&distance| distance <= limit)
}

/// 編輯距離。
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let changed = corner + usize::from(x != *y);
            corner = row[j + 1];
            row[j + 1] = changed.min(corner + 1).min(row[j] + 1);
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_ids_match_the_uuids_in_the_game() {
        // 1.20.6 的常數（讀碼）。
        let constants = [
            ("base_attack_damage", "CB3F55D3-645C-4F38-A497-9C13A33DB5CF"),
            ("base_attack_speed", "FA233E1C-4180-4865-B01B-BCCE9785ACA3"),
            ("armor.helmet", "2AD3F246-FEE1-4E67-B886-69FD380BB150"),
            ("armor.chestplate", "9F3D476D-C118-4544-8365-64846904B48E"),
            ("armor.leggings", "D8499B04-0E66-4726-AB29-64469D734E0D"),
            ("armor.boots", "845DB27C-C624-495F-8C9F-6020A9A58B6B"),
            ("armor.body", "C1C72771-8B8E-BA4A-ACE0-81A93C8928B2"),
        ];
        for (id, uuid) in constants {
            assert_eq!(uuid_of_id(id), snbt::parse_uuid(uuid).unwrap(), "{id}");
            assert_eq!(id_of_uuid(uuid_of_id(id)), id);
        }
        assert_eq!(constants.len(), LEGACY_IDS.len());
    }

    #[test]
    fn other_ids_get_a_stable_uuid() {
        let uuid = uuid_of_id("iron_sword.1");
        assert_eq!(uuid, uuid_of_id("iron_sword.1"));
        assert_ne!(uuid, uuid_of_id("iron_sword.2"));
        let text = id_of_uuid(uuid);
        assert_eq!(uuid_of_id(&text), uuid);
        assert!(valid_id(&text));
    }

    #[test]
    fn numbers_lose_only_the_noise() {
        assert_eq!(shorten(-2.4000000953674316), -2.4);
        assert_eq!(shorten(0.10000000149011612), 0.1);
        assert_eq!(shorten(-2.4), -2.4);
        assert_eq!(shorten(123456792.0), 123456792.0);
        for short in [100.1_f32, 223.8, 359.9, 1023.7] {
            assert_eq!(shorten(f64::from(short)).to_string(), short.to_string());
        }
        assert_eq!(shorten(1234567.875), 1234567.875);
        assert_eq!(tidy(1.6 - 4.0), -2.4);
        assert_eq!(tidy(1e300), 1e300);
    }

    #[test]
    fn nearest_id_is_only_offered_when_close() {
        let ids = || vec!["attribute_modifiers", "custom_name", "lore"];
        assert_eq!(nearest("attribute_modiifers", ids()).as_deref(), Some("attribute_modifiers"));
        assert_eq!(nearest("banana", ids()), None);
        assert_eq!(nearest(&"a".repeat(1_000_000), ids()), None);
    }
}
