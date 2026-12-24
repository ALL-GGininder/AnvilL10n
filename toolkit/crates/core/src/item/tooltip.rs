//! 遊戲說明框的內容：有哪幾行、每段字的顏色與樣式。
//!
//! 規則照 26.4.1 的 `ItemStack.getTooltipLines`（讀碼）：沒有按 F3+H、拿在玩家手上時的樣子。
//! 其他版本也用同一套；1.20.5、1.20.6 會把鋒利加進攻擊傷害，這裡不算。1.21 起，效率等附魔自己帶來的屬性
//! 會接在物品的屬性後面，隱藏附魔時仍然會顯示。
//!
//! 文字從使用者的語言檔讀。沒有遊戲時用這裡自己寫的說法，物品與附魔則顯示英文 ID。

use serde::Serialize;

use std::collections::BTreeMap;

use crate::data::{Operation, Rarity, Slot, Syntax, short_id};
use crate::item::compile::{final_enchantments, final_modifiers, hidden_id};
use crate::item::search::Names;
use crate::item::{Item, Text};
use crate::syntax::rules::{BASE_STATS, Kind, Modifier, SELF_HIDING, Target};
use crate::syntax::snbt;

/// 一段相同樣式的字。`color` 是遊戲的顏色名稱或 `#RRGGBB`。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Span {
    pub text: String,
    pub color: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub bold: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub italic: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub underlined: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub strikethrough: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub obfuscated: bool,
}

pub type Line = Vec<Span>;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Tooltip {
    /// 一個元素一行，空的是空行。整個說明框被隱藏時沒有任何一行。
    pub lines: Vec<Line>,
    /// 遊戲會顯示、但這裡畫不出來的內容，給人看。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing: Option<String>,
    /// 有沒有附魔光澤。
    pub glint: bool,
}

/// 說明框的內容；版本不支援時是 `None`。不合格的欄位照樣盡量顯示，錯誤由 `build_item` 回報。
pub fn tooltip(item: &Item, version: &str, names: Option<&Names>) -> Option<Tooltip> {
    let target = Target::new(version)?;
    let enchantments = final_enchantments(item, target);
    let writer = Writer { item, id: short_id(&item.id), target, words: Words(names), enchantments };
    let hidden = item.hide_tooltip || writer.extra("hide_tooltip").flatten().is_some();
    let lines = if hidden { vec![] } else { writer.lines() };
    Some(Tooltip { missing: writer.missing().filter(|_| !hidden), lines, glint: writer.glint() })
}

/// 會在說明框加上文字、但內容放在 `extra` 裡沒有解讀的元件。
const UNREAD: [&str; 37] = [
    "attribute_modifiers",
    "banner_patterns",
    "base_color",
    "bees",
    "block_entity_data",
    "block_state",
    "can_break",
    "can_place_on",
    "charged_projectiles",
    "container",
    "container_loot",
    "custom_name",
    "dyed_color",
    "enchantments",
    "entity_data",
    "firework_explosion",
    "fireworks",
    "hide_additional_tooltip",
    "instrument",
    "intangible_projectile",
    "item_name",
    "jukebox_playable",
    "lore",
    "map_id",
    "ominous_bottle_amplifier",
    "painting/variant",
    "pot_decorations",
    "potion_contents",
    "profile",
    "sign_text_back",
    "sign_text_front",
    "stored_enchantments",
    "sulfur_cube_content",
    "suspicious_stew_effects",
    "tooltip_display",
    "trim",
    "written_book_content",
];

/// 原版就有光澤的物品（26.4.1 的 `enchantment_glint_override`）。
const GLINTING: [&str; 7] = [
    "debug_stick",
    "enchanted_book",
    "enchanted_golden_apple",
    "end_crystal",
    "experience_bottle",
    "nether_star",
    "written_book",
];

const POTIONS: [&str; 4] = ["potion", "splash_potion", "lingering_potion", "tipped_arrow"];

/// 說明框裡部位的順序（`EquipmentSlotGroup`）。
const SLOTS: [Slot; 11] = [
    Slot::Any,
    Slot::Mainhand,
    Slot::Offhand,
    Slot::Hand,
    Slot::Feet,
    Slot::Legs,
    Slot::Chest,
    Slot::Head,
    Slot::Armor,
    Slot::Body,
    Slot::Saddle,
];

struct Writer<'a> {
    item: &'a Item,
    id: &'a str,
    target: Target,
    words: Words<'a>,
    enchantments: BTreeMap<&'a str, u32>,
}

impl Writer<'_> {
    fn book(&self) -> bool {
        self.id == "enchanted_book"
    }

    fn hides(&self, component: &str) -> bool {
        // 1.21.4 以前只有幾種可以單獨隱藏，而且要寫在欄位產生的元件裡；其他的指令會省略。
        let written = || {
            SELF_HIDING.contains(&component) && !self.item.extra.keys().any(|id| short_id(id) == component)
        };
        (self.target.modern() || written())
            && self.item.hidden.iter().any(|id| hidden_id(id, self.book()) == component)
    }

    /// `extra` 有沒有這個元件。`Some(None)` 是被移除。這個版本的指令會省略的不算。
    fn extra(&self, component: &str) -> Option<Option<&str>> {
        let (_, value) = self.item.extra.iter().find(|(id, _)| short_id(id) == component)?;
        let written = self.target.accepts(Kind::Component, component)
            && (value.is_some() || self.target.syntax() >= Syntax::V1_21);
        written.then_some(value.as_deref())
    }

    fn glint(&self) -> bool {
        let enchanted = !self.enchantments.is_empty() && !self.book();
        let own = match self.extra("enchantment_glint_override") {
            Some(value) => value.and_then(|raw| snbt::parse(raw, self.target.modern()).ok()?.bool()),
            None => GLINTING.contains(&self.id).then_some(true),
        };
        self.item.glint.or(own).unwrap_or(enchanted)
    }

    fn unbreakable(&self) -> bool {
        // 1.21.4 以前可以寫在自己的內容裡隱藏。
        let shown = |raw: &str| {
            let value = snbt::parse(raw, self.target.modern()).ok();
            value.and_then(|value| value.get("show_in_tooltip")?.bool()).unwrap_or(true)
        };
        !self.hides("unbreakable") && (self.item.unbreakable || self.extra("unbreakable").flatten().is_some_and(shown))
    }

    fn missing(&self) -> Option<String> {
        let unread: Vec<&str> = self
            .item
            .extra
            .keys()
            .map(|id| short_id(id))
            .filter(|id| UNREAD.contains(id) && !self.hides(id) && self.extra(id).flatten().is_some())
            .collect();
        if !unread.is_empty() {
            return Some(format!("說明框沒有顯示這些元件的文字：{}。", unread.join("、")));
        }
        let own = [
            "bee_nest",
            "beehive",
            "decorated_pot",
            "disc_fragment_5",
            "firework_rocket",
            "goat_horn",
            "ominous_bottle",
            "spawner",
            "trial_spawner",
        ];
        (own.contains(&self.id) || self.id.ends_with("_smithing_template"))
            .then(|| "這個物品在遊戲裡還有專屬的說明行，這裡沒有顯示。".into())
    }

    fn lines(&self) -> Vec<Line> {
        let mut lines = vec![self.name()];
        if POTIONS.contains(&self.id) && self.extra("potion_contents").is_none() && !self.hides("potion_contents") {
            lines.push(plain(self.words.get("effect.none", "沒有效果"), "gray"));
        }
        if let Some(song) = self.id.strip_prefix("music_disc_")
            && !self.hides("jukebox_playable")
            && self.extra("jukebox_playable").is_none()
        {
            let title = self.words.find(&format!("jukebox_song.minecraft.{song}"));
            lines.extend(title.map(|title| plain(title, "gray")));
        }
        self.enchantments(&mut lines);
        if !self.hides("lore") {
            let style = Span { color: "dark_purple".into(), italic: true, ..Span::default() };
            lines.extend(self.item.lore.iter().map(|text| spans(text, &style)));
        }
        self.attributes(&mut lines);
        if self.unbreakable() {
            lines.push(plain(self.words.get("item.unbreakable", "無法破壞"), "blue"));
        }
        lines
    }

    fn name(&self) -> Line {
        let color = match self.rarity() {
            Rarity::Common => "white",
            Rarity::Uncommon => "yellow",
            Rarity::Rare => "aqua",
            Rarity::Epic => "light_purple",
        };
        if let Some(name) = &self.item.custom_name {
            return spans(name, &Span { color: color.into(), italic: true, ..Span::default() });
        }
        let potion = POTIONS.contains(&self.id).then(|| self.potion()).flatten();
        plain(potion.or_else(|| self.words.item(self.id)).unwrap_or_else(|| self.id.into()), color)
    }

    /// 藥水的名稱依內容而不同；沒有內容時遊戲也有專用的名稱。
    fn potion(&self) -> Option<String> {
        let contents = self.extra("potion_contents").flatten().unwrap_or_default();
        // 內容可以只寫 ID，也可以寫成 `{potion:"minecraft:healing"}`。
        let name = match contents.trim().strip_prefix('{') {
            Some(fields) => fields.split_once("potion:").map_or("empty", |(_, rest)| rest),
            None if contents.trim().is_empty() => "empty",
            None => contents.trim(),
        };
        let name = short_id(name.trim_start().trim_start_matches(['"', '\'']));
        let end = name.find(|c: char| !(c.is_ascii_lowercase() || c == '_')).unwrap_or(name.len());
        let name = &name[..end];
        let name = name.strip_prefix("long_").or_else(|| name.strip_prefix("strong_")).unwrap_or(name);
        self.words.find(&format!("item.minecraft.{}.effect.{name}", self.id))
    }

    fn rarity(&self) -> Rarity {
        let native = || self.target.data.item(self.id).map_or(Rarity::Common, |base| base.rarity);
        let rarity = match self.extra("rarity").flatten().map(|raw| raw.trim().trim_matches(['"', '\''])) {
            Some("common") => Rarity::Common,
            Some("uncommon") => Rarity::Uncommon,
            Some("rare") => Rarity::Rare,
            Some("epic") => Rarity::Epic,
            _ => native(),
        };
        // 有附魔的物品，名稱的顏色會往上升；附魔書的附魔不算。
        match rarity {
            _ if self.enchantments.is_empty() || self.book() => rarity,
            Rarity::Common | Rarity::Uncommon => Rarity::Rare,
            Rarity::Rare | Rarity::Epic => Rarity::Epic,
        }
    }

    fn enchantments(&self, lines: &mut Vec<Line>) {
        if self.hides(if self.book() { "stored_enchantments" } else { "enchantments" }) {
            return;
        }
        let info = |id: &str| self.target.data.enchantment(id);
        let mut list: Vec<(&str, u32)> = self.enchantments.iter().map(|(&id, &level)| (id, level)).collect();
        list.sort_by_key(|(id, _)| info(id).and_then(|e| e.tooltip_order).unwrap_or(u32::MAX));
        for (id, level) in list {
            let mut text = self.words.enchantment(id);
            if level != 1 || info(id).is_none_or(|e| e.max_level != 1) {
                // 語言檔只有 I～X。更高的等級，遊戲直接顯示翻譯鍵。
                let key = format!("enchantment.level.{level}");
                let own = roman(level).map_or_else(|| key.clone(), str::to_owned);
                text += &format!(" {}", self.words.get(&key, &own));
            }
            lines.push(plain(text, if info(id).is_some_and(|e| e.curse) { "red" } else { "gray" }));
        }
    }

    fn attributes(&self, lines: &mut Vec<Line>) {
        let raw = self.extra("attribute_modifiers");
        if self.hides("attribute_modifiers") || raw.flatten().is_some() {
            return;
        }
        let mut all = if raw.is_some() { vec![] } else { final_modifiers(self.item, self.target) };
        all.extend(self.enchantment_modifiers());
        for slot in SLOTS {
            let shown: Vec<_> = all.iter().filter(|m| m.slot == slot && !m.hidden).collect();
            if shown.is_empty() {
                continue;
            }
            lines.push(vec![]);
            lines.push(plain(self.words.slot(slot), "gray"));
            lines.extend(shown.into_iter().filter_map(|m| self.attribute(m)));
        }
    }

    /// 附魔書裡的附魔還沒生效，不算。同一個部位有好幾種附魔時，遊戲的順序每次啟動都可能不同，這裡照 ID。
    fn enchantment_modifiers(&self) -> Vec<Modifier> {
        let active = self.enchantments.iter().filter(|_| !self.book());
        let found = active.filter_map(|(id, &level)| Some((self.target.data.enchantment(id)?, level)));
        found
            .flat_map(|(enchantment, level)| {
                enchantment.attributes.iter().map(move |own| Modifier {
                    attribute: own.attribute.clone(),
                    amount: own.amount.at(level),
                    operation: own.operation,
                    slot: own.slot,
                    id: format!("enchantment.{}", enchantment.id),
                    name: String::new(),
                    hidden: false,
                })
            })
            .collect()
    }

    fn attribute(&self, m: &Modifier) -> Option<Line> {
        let base = BASE_STATS.iter().find(|stat| stat.id == m.id);
        let mut amount = m.amount + base.map_or(0.0, |stat| self.target.player_base(stat));
        amount *= match m.operation {
            Operation::AddValue if m.attribute == "knockback_resistance" => 10.0,
            Operation::AddValue => 1.0,
            _ => 100.0,
        };
        let (kind, sign, color) = match base {
            Some(_) => ("equals", "", "dark_green"),
            None if amount > 0.0 => ("plus", "+", color(&m.attribute, true)),
            None if amount < 0.0 => ("take", "-", color(&m.attribute, false)),
            None => return None,
        };
        let value = short_number(if base.is_some() { amount } else { amount.abs() });
        let (number, percent) = match m.operation {
            Operation::AddValue => (0, ""),
            Operation::AddMultipliedBase => (1, "%%"),
            Operation::AddMultipliedTotal => (2, "%%"),
        };
        let template = self.words.get(&format!("attribute.modifier.{kind}.{number}"), &format!("{sign}%s{percent} %s"));
        let text = fill(&template, &[&value, &self.words.attribute(&m.attribute)]);
        // 基礎數值前面，遊戲會多空一格。
        Some(plain(if base.is_some() { format!(" {text}") } else { text }, color))
    }
}

/// 加成的顏色：對玩家有利是藍色，不利是紅色。
fn color(attribute: &str, more: bool) -> &'static str {
    match attribute {
        "gravity" | "scale" | "waypoint_receive_range" | "waypoint_transmit_range" => "gray",
        "burning_time" | "fall_damage_multiplier" => ["blue", "red"][usize::from(more)],
        _ => ["red", "blue"][usize::from(more)],
    }
}

/// 遊戲的 `#.##`：最多兩位小數，去掉多餘的 0。
fn short_number(value: f64) -> String {
    // 很大的數字，遊戲用最短的寫法，後面補 0，不是印出浮點數的每一位。
    if value.abs() >= 1e15 {
        return value.to_string();
    }
    let text = format!("{value:.2}");
    text.trim_end_matches('0').trim_end_matches('.').into()
}

/// 把 `%s`、`%1$s` 換成內容，`%%` 換成 `%`。
fn fill(template: &str, values: &[&str]) -> String {
    let (mut text, mut rest, mut next) = (String::new(), template, 0);
    while let Some(at) = rest.find('%') {
        text += &rest[..at];
        rest = &rest[at + 1..];
        if let Some(after) = rest.strip_prefix('%') {
            text.push('%');
            rest = after;
        } else if let Some(after) = rest.strip_prefix('s') {
            text += values.get(next).unwrap_or(&"");
            next += 1;
            rest = after;
        } else if let (Some(digit @ b'1'..=b'9'), Some("$s")) = (rest.bytes().next(), rest.get(1..3)) {
            text += values.get(usize::from(digit - b'1')).unwrap_or(&"");
            rest = &rest[3..];
        } else {
            text.push('%');
        }
    }
    text + rest
}

fn roman(level: u32) -> Option<&'static str> {
    const NUMBERS: [&str; 10] = ["I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X"];
    (level as usize).checked_sub(1).and_then(|at| NUMBERS.get(at)).copied()
}

fn plain(text: impl Into<String>, color: &str) -> Line {
    vec![Span { text: text.into(), color: color.into(), ..Span::default() }]
}

/// 攤平成一段一段；沒有指定的樣式沿用上一層。
fn spans(text: &Text, outer: &Span) -> Line {
    let style = Span {
        text: text.text.clone(),
        color: text.color.clone().unwrap_or_else(|| outer.color.clone()),
        bold: text.bold.unwrap_or(outer.bold),
        italic: text.italic.unwrap_or(outer.italic),
        underlined: text.underlined.unwrap_or(outer.underlined),
        strikethrough: text.strikethrough.unwrap_or(outer.strikethrough),
        obfuscated: text.obfuscated.unwrap_or(outer.obfuscated),
    };
    let rest: Line = text.extra.iter().flat_map(|part| spans(part, &style)).collect();
    [style].into_iter().filter(|span| !span.text.is_empty()).chain(rest).collect()
}

/// 遊戲的文字，沒有語言檔時用自己的說法。
pub(crate) struct Words<'a>(pub Option<&'a Names>);

impl Words<'_> {
    fn find(&self, key: &str) -> Option<String> {
        self.0.and_then(|names| names.text(key)).map(str::to_owned)
    }

    /// `own` 只在沒有語言檔時使用；有語言檔卻沒有這一條時，和遊戲一樣顯示翻譯鍵。
    fn get(&self, key: &str, own: &str) -> String {
        match self.0 {
            Some(_) => self.find(key).unwrap_or_else(|| key.into()),
            None => own.into(),
        }
    }

    fn item(&self, id: &str) -> Option<String> {
        self.0.and_then(|names| names.item(id)).map(str::to_owned)
    }

    fn enchantment(&self, id: &str) -> String {
        self.0.and_then(|names| names.enchantment(id)).unwrap_or(id).into()
    }

    fn slot(&self, slot: Slot) -> String {
        let own = match slot {
            Slot::Any => "帶在身上時：",
            Slot::Hand => "拿在手上時：",
            Slot::Mainhand => "拿在主手時：",
            Slot::Offhand => "拿在副手時：",
            Slot::Armor => "穿戴時：",
            Slot::Head => "戴在頭上時：",
            Slot::Chest => "穿在身上時：",
            Slot::Legs => "穿在腿上時：",
            Slot::Feet => "穿在腳上時：",
            Slot::Body => "給動物裝備時：",
            Slot::Saddle => "當成鞍裝備時：",
        };
        self.get(&format!("item.modifiers.{}", crate::syntax::rules::slot_name(slot)), own)
    }

    /// 1.21.1 以前的語言檔有 `generic.` 之類的前綴。
    pub fn attribute(&self, id: &str) -> String {
        // 只有這一個屬性，遊戲的翻譯鍵和 ID 不同。
        let id = if id == "name_tag_distance" { "nameplate_distance" } else { id };
        let keys = ["", "generic.", "player.", "zombie."].map(|prefix| format!("attribute.name.{prefix}{id}"));
        if let Some(name) = keys.iter().find_map(|key| self.find(key)) {
            return name;
        }
        match id {
            "attack_damage" => "攻擊傷害",
            "attack_speed" => "攻擊速度",
            "armor" => "防禦",
            "armor_toughness" => "盔甲強度",
            "knockback_resistance" => "抗擊退",
            "max_health" => "生命上限",
            "movement_speed" => "移動速度",
            "nameplate_distance" => "name_tag_distance",
            id => id,
        }
        .into()
    }
}

/// 一個版本可以選的附魔與屬性，給介面列清單。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Catalog {
    /// 照說明框的順序，詛咒在最後。
    pub enchantments: Vec<CatalogEnchantment>,
    pub attributes: Vec<CatalogAttribute>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CatalogEnchantment {
    pub id: String,
    /// 沒有語言檔時是 ID。
    pub name: String,
    pub max_level: u32,
    pub curse: bool,
    pub exclusive: &'static [String],
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CatalogAttribute {
    pub id: String,
    pub name: String,
}

/// 版本不支援時是 `None`。
pub fn catalog(version: &str, names: Option<&Names>) -> Option<Catalog> {
    let data = Target::new(version)?.data;
    let words = Words(names);
    let mut enchantments: Vec<_> = data.enchantments.iter().collect();
    enchantments.sort_by_key(|e| (e.curse, e.tooltip_order.unwrap_or(u32::MAX)));
    Some(Catalog {
        enchantments: enchantments
            .into_iter()
            .map(|e| CatalogEnchantment {
                id: e.id.clone(),
                name: words.enchantment(&e.id),
                max_level: e.max_level,
                curse: e.curse,
                exclusive: &e.exclusive,
            })
            .collect(),
        attributes: data
            .attributes
            .iter()
            .map(|a| CatalogAttribute { id: a.id.clone(), name: words.attribute(&a.id) })
            .collect(),
    })
}

#[cfg(test)]
#[path = "tooltip_tests.rs"]
mod tests;
