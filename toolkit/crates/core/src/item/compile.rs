//! 中介格式 → 指令。
//!
//! 每個欄位各自決定目標版本的寫法（計畫 G2）；版本的分界在 `Syntax`，名稱的對照在 `rules.rs`。

use std::collections::BTreeMap;

use crate::data::{self, ItemData, Operation, Slot, Syntax, short_id};
use crate::item::{BuildOptions, Built, FieldError, Item, Notice};
use crate::syntax::rules::{self, BASE_STATS, Kind, Missing, Modifier, SELF_HIDING, Target};
use crate::syntax::selector;
use crate::syntax::snbt::{self, SnbtError};
use crate::syntax::text;

/// 聊天欄的上限（讀碼：26.1、26.4.1）。
pub(crate) const CHAT_LIMIT: usize = 256;
/// 指令方塊的上限（讀碼：26.1、26.4.1）。
pub(crate) const COMMAND_BLOCK_LIMIT: usize = 32_500;
const MAX_ENCHANTMENT_LEVEL: u32 = 255;
const MAX_LORE_LINES: usize = 256;
/// 一疊最多幾個。實體寫法的 `count` 也是這個上限。
const MAX_STACK: u32 = 99;
/// `/give` 一次最多給幾疊。
const MAX_GIVE_STACKS: u32 = 100;

pub(crate) fn compile(item: &Item, version: &str, opts: &BuildOptions) -> Result<Built, Vec<FieldError>> {
    let Some(target) = Target::new(version) else {
        return Err(vec![FieldError { field: "version".into(), message: unsupported(version) }]);
    };
    Compiler { target, components: vec![], removed: vec![], hide: vec![], errors: vec![], warnings: vec![] }
        .run(item, opts)
}

/// 物品最後有哪些屬性：原生的加上使用者改的。說明框和指令用同一份，才不會互相對不上。
pub(crate) fn final_modifiers(item: &Item, target: Target) -> Vec<Modifier> {
    let natives = target.data.item(&item.id).map(|base| target.natives(base)).unwrap_or_default();
    Compiler { target, components: vec![], removed: vec![], hide: vec![], errors: vec![], warnings: vec![] }
        .merge_modifiers(item, &natives)
}

/// 指令真的會寫出的附魔：這個版本沒有的會省略。說明框也用這一份。
pub(crate) fn final_enchantments(item: &Item, target: Target) -> BTreeMap<&str, u32> {
    let all = item.enchantments.iter().map(|(id, &level)| (short_id(id), level));
    all.filter(|(id, _)| target.accepts(Kind::Enchantment, id)).collect()
}

/// 版本不支援時的說明，附上支援的版本。
pub(crate) fn unsupported(version: &str) -> String {
    let supported: Vec<_> = data::VERSIONS.iter().map(|v| v.version).collect();
    format!("不支援版本「{version}」。請改用：{}。", supported.join("、"))
}

/// 遊戲用 32 位元整數記錄這些數字。
fn quantity(value: u32, field: &str, errors: &mut Vec<FieldError>) {
    if i32::try_from(value).is_err() {
        errors.push(FieldError { field: field.into(), message: format!("數字太大，最多 {}。", i32::MAX) });
    }
}

struct Compiler {
    target: Target,
    /// 元件 ID 和它的值，照輸出順序。
    components: Vec<(String, String)>,
    removed: Vec<String>,
    /// 1.21.4 以前要寫 `show_in_tooltip:false` 的元件。
    hide: Vec<String>,
    errors: Vec<FieldError>,
    warnings: Vec<Notice>,
}

impl Compiler {
    fn error(&mut self, field: impl Into<String>, message: impl Into<String>) {
        self.errors.push(FieldError { field: field.into(), message: message.into() });
    }

    fn warn(&mut self, field: impl Into<String>, code: &str, message: impl Into<String>) {
        self.warnings.push(Notice { field: field.into(), code: code.into(), message: message.into() });
    }

    /// 有些字元打不進聊天欄和指令方塊。能跳脫的地方都已經跳脫，這裡提醒剩下的。
    fn typable(&mut self, field: &str, text: &str) {
        if text.chars().any(snbt::untypable) {
            let message =
                "內容有聊天欄和指令方塊打不出來的字元（「§」或換行），直接貼上會出錯。請刪掉；要用顏色請改填 color。";
            self.warn(field, "untypable", message);
        }
    }

    fn put(&mut self, id: &str, value: impl Into<String>) {
        self.components.push((id.into(), value.into()));
    }

    /// 確認 ID 可以用在這個版本。拼錯是錯誤；其他版本才有的只提醒，並省略那一項。
    fn known(&mut self, kind: Kind, id: &str, field: &str) -> bool {
        if self.target.is_from_datapack(kind, id) {
            self.warn(
                field,
                "unknown_namespace",
                format!("「{id}」不是原版的附魔，沒有核對；要有對應的資料包才能用。"),
            );
            return true;
        }
        match self.target.check(kind, id) {
            Ok(()) => return true,
            Err(Missing::OtherVersion(message)) => self.warn(field, "unsupported", format!("{message}已省略。")),
            Err(unknown) => self.error(field, unknown.message()),
        }
        false
    }

    fn run(mut self, item: &Item, opts: &BuildOptions) -> Result<Built, Vec<FieldError>> {
        if let Err(SnbtError { message, .. }) = selector::check(&opts.selector, self.target) {
            self.error("selector", message);
        }
        let id = short_id(&item.id);
        let base = self.target.data.item(id);
        if let Err(missing) = self.target.check(Kind::Item, id) {
            self.error("id", missing.message());
        }
        if let Some(message) = base.and_then(|base| rules::experimental(base, &self.target.data.version)) {
            self.warn("id", "experimental", message);
        }
        self.typable("selector", &opts.selector);
        let book = id == "enchanted_book";

        self.tooltip_targets(item, book);
        self.names(item);
        self.enchantments(item, book);
        self.modifiers(item, base);
        self.durability(item, base);
        self.count(item, base);
        self.model_data(item);
        if let Some(glint) = item.glint {
            self.put("enchantment_glint_override", glint.to_string());
        }
        self.tooltip(item, book);
        self.extra(item);

        let argument = self.argument(id);
        let count = if item.count == 1 { String::new() } else { format!(" {}", item.count) };
        let command = format!("/give {} {argument}{count}", opts.selector);
        let length_utf16 = command.encode_utf16().count();
        if length_utf16 > COMMAND_BLOCK_LIMIT {
            let message = format!(
                "指令有 {length_utf16} 個字元，超過指令方塊的上限 {COMMAND_BLOCK_LIMIT}。請縮短敘述或減少其他內容。"
            );
            self.error("", message);
        } else if length_utf16 > CHAT_LIMIT {
            let message = format!("指令有 {length_utf16} 個字元，超過聊天欄的上限 {CHAT_LIMIT}。請貼到指令方塊執行。");
            self.warn("", "use_command_block", message);
        }
        if !self.errors.is_empty() {
            return Err(self.errors);
        }
        let stack_snbt = if item.count > MAX_STACK { String::new() } else { self.stack(id, item.count) };
        Ok(Built { command, argument, stack_snbt, length_utf16, warnings: self.warnings })
    }

    fn argument(&self, id: &str) -> String {
        let set = self.components.iter().map(|(id, value)| format!("{id}={value}"));
        let removed = self.removed.iter().map(|id| format!("!{id}"));
        let all: Vec<String> = set.chain(removed).collect();
        if all.is_empty() { id.into() } else { format!("{id}[{}]", all.join(",")) }
    }

    fn stack(&self, id: &str, count: u32) -> String {
        let set = self.components.iter().map(|(id, value)| format!("{}:{value}", snbt::key(id)));
        let removed = self.removed.iter().map(|id| format!("{}:{{}}", snbt::quote_id(&format!("!{id}"))));
        let all: Vec<String> = set.chain(removed).collect();
        let components = if all.is_empty() { String::new() } else { format!(",components:{{{}}}", all.join(",")) };
        format!("{{id:{},count:{count}{components}}}", snbt::quote_id(id))
    }

    fn names(&mut self, item: &Item) {
        let modern = self.target.modern();
        let mut bad = Vec::new();
        if let Some(name) = &item.custom_name {
            text::bad_colors(name, "custom_name", &mut bad);
            self.put("custom_name", text::write(name, modern));
        }
        if !item.lore.is_empty() {
            for (at, line) in item.lore.iter().enumerate() {
                text::bad_colors(line, &format!("lore.{at}"), &mut bad);
            }
            let lines: Vec<_> = item.lore.iter().map(|line| text::write(line, modern)).collect();
            self.put("lore", format!("[{}]", lines.join(",")));
        }
        for field in bad {
            self.error(field, text::BAD_COLOR);
        }
        if item.lore.len() > MAX_LORE_LINES {
            self.error("lore", format!("敘述有 {} 行，最多 {MAX_LORE_LINES} 行。", item.lore.len()));
        }
    }

    fn enchantments(&mut self, item: &Item, book: bool) {
        let mut seen: Vec<&str> = Vec::new();
        for (id, &level) in &item.enchantments {
            let field = format!("enchantments.{id}");
            let id = short_id(id);
            if level == 0 || level > MAX_ENCHANTMENT_LEVEL {
                self.error(&field, format!("附魔等級要在 1～{MAX_ENCHANTMENT_LEVEL} 之間。"));
            }
            if !self.known(Kind::Enchantment, id, &field) {
                continue;
            }
            if seen.contains(&id) {
                self.error(&field, format!("附魔「{id}」重複了。"));
            }
            seen.push(id);
            let Some(info) = self.target.data.enchantment(id) else { continue };
            if level > info.max_level && level <= MAX_ENCHANTMENT_LEVEL {
                let message = format!("原版最高是 {} 級；指令可以超過，但生存模式拿不到。", info.max_level);
                self.warn(&field, "over_native_max", message);
            }
            if !book && !info.supported_items.iter().any(|supported| supported == short_id(&item.id)) {
                self.warn(&field, "not_applicable", "原版不能把這個附魔加在這種物品上；指令可以，但不一定有效果。");
            }
        }
        let levels = final_enchantments(item, self.target);
        // 互斥只需要提醒一次，所以每一對只看前面的那個。
        for (at, a) in levels.keys().enumerate() {
            for b in levels.keys().skip(at + 1) {
                let excludes = |a: &str, b: &str| {
                    self.target.data.enchantment(a).is_some_and(|info| info.exclusive.iter().any(|e| e == b))
                };
                if excludes(a, b) || excludes(b, a) {
                    let message = format!("原版不能同時有「{a}」和「{b}」；指令可以。");
                    self.warnings.push(Notice {
                        field: format!("enchantments.{b}"),
                        code: "exclusive".into(),
                        message,
                    });
                }
            }
        }
        if levels.is_empty() {
            return;
        }
        let list: Vec<_> = levels.iter().map(|(id, level)| format!("{}:{level}", snbt::key(id))).collect();
        let list = format!("{{{}}}", list.join(","));
        let id = if book { "stored_enchantments" } else { "enchantments" };
        let value = self.wrapped(id, "levels", list);
        self.put(id, value);
    }

    /// 1.21.4 以前，附魔與屬性多一層外殼，隱藏說明也寫在裡面。
    fn wrapped(&self, id: &str, field: &str, value: String) -> String {
        if self.target.modern() {
            return value;
        }
        let hidden = if self.hides(id) { ",show_in_tooltip:false" } else { "" };
        format!("{{{field}:{value}{hidden}}}")
    }

    fn hides(&self, id: &str) -> bool {
        self.hide.iter().any(|hidden| hidden == id)
    }

    fn modifiers(&mut self, item: &Item, base: Option<&ItemData>) {
        let natives = base.map(|base| self.target.natives(base)).unwrap_or_default();
        let list = self.merge_modifiers(item, &natives);
        // 效率這類附魔也會帶來屬性，就算物品自己沒有，也要寫一份空的才藏得起來。
        let enchanted = |(id, _): (&String, &u32)| {
            self.target.data.enchantment(short_id(id)).is_some_and(|enchantment| !enchantment.attributes.is_empty())
        };
        let hide = self.hides("attribute_modifiers") && (!list.is_empty() || item.enchantments.iter().any(enchanted));
        if list == natives && !hide {
            return;
        }
        let list: Vec<_> = list.iter().map(|m| self.modifier(m)).collect();
        let value = self.wrapped("attribute_modifiers", "modifiers", format!("[{}]", list.join(",")));
        self.put("attribute_modifiers", value);
    }

    /// 原生屬性加上使用者改的。
    fn merge_modifiers(&mut self, item: &Item, natives: &[Modifier]) -> Vec<Modifier> {
        let mut list = natives.to_vec();
        let mut set_by_stats = Vec::new();

        for stat in &BASE_STATS {
            let value = match stat.field {
                "attack_damage" => item.base_stats.attack_damage,
                _ => item.base_stats.attack_speed,
            };
            let Some(value) = value else { continue };
            if !value.is_finite() {
                self.error(format!("base_stats.{}", stat.field), "要是一般的數字。");
                continue;
            }
            set_by_stats.push(stat);
            let amount = rules::tidy(value - self.target.player_base(stat));
            match list.iter_mut().find(|m| m.same_key(stat.attribute, stat.id)) {
                Some(native) if rules::close(native.amount, amount) => {}
                Some(native) => native.amount = amount,
                None => list.push(Modifier {
                    attribute: stat.attribute.into(),
                    amount,
                    operation: Operation::AddValue,
                    slot: Slot::Mainhand,
                    id: stat.id.into(),
                    name: rules::legacy_name(stat.attribute, stat.id),
                    hidden: false,
                }),
            }
        }

        let mut used: Vec<(String, String)> = Vec::new();
        for (at, entry) in item.attributes.iter().enumerate() {
            let field = format!("attributes.{at}");
            let attribute = short_id(&entry.attribute);
            let attribute = rules::without_prefix(attribute).unwrap_or(attribute);
            if !entry.amount.is_finite() {
                self.error(format!("{field}.amount"), "要是一般的數字。");
            }
            if !self.known(Kind::Attribute, attribute, &format!("{field}.attribute")) {
                continue;
            }
            if entry.slot == Slot::Saddle && !self.target.modern() {
                self.warn(format!("{field}.slot"), "unsupported", "1.21.5 起才有「鞍」這個部位，已省略這條屬性。");
                continue;
            }
            let id = match &entry.id {
                Some(id) => short_id(id).to_owned(),
                None => self.new_id(item, &list),
            };
            if !rules::valid_id(&id) {
                self.error(format!("{field}.id"), "ID 只能用小寫英文、數字和 _ . - /。");
                continue;
            }
            if let Some(stat) = set_by_stats.iter().find(|s| s.attribute == attribute && s.id == id) {
                let label = if stat.field == "attack_damage" { "攻擊傷害" } else { "攻擊速度" };
                let message = format!("和「{label}」（base_stats.{}）是同一條屬性，請只填一個。", stat.field);
                self.error(format!("{field}.id"), message);
                continue;
            }
            let key = (attribute.to_owned(), id.clone());
            if used.contains(&key) {
                let message = "同一種屬性有兩條用了相同的 ID，遊戲只會套用其中一條。";
                self.warn(format!("{field}.id"), "duplicate_id", message);
            }
            let same = list.iter_mut().find(|m| m.same_key(attribute, &id)).filter(|_| !used.contains(&key));
            used.push(key);
            let name = entry.name.clone();
            match same {
                Some(native) => {
                    native.amount = entry.amount;
                    native.operation = entry.operation;
                    native.slot = entry.slot;
                    native.name = name.unwrap_or_else(|| native.name.clone());
                }
                None => list.push(Modifier {
                    name: name.unwrap_or_else(|| rules::legacy_name(attribute, &id)),
                    attribute: attribute.into(),
                    amount: entry.amount,
                    operation: entry.operation,
                    slot: entry.slot,
                    id,
                    hidden: false,
                }),
            }
        }
        list
    }

    /// 遊戲用 ID 區分屬性。放進物品名稱，同時穿戴不同物品時才不會互相蓋掉。
    fn new_id(&self, item: &Item, list: &[Modifier]) -> String {
        let taken = |id: &str| {
            list.iter().any(|m| m.id == id) || item.attributes.iter().any(|a| a.id.as_deref().map(short_id) == Some(id))
        };
        (1..).map(|n| format!("{}.{n}", short_id(&item.id))).find(|id| !taken(id)).unwrap_or_default()
    }

    fn modifier(&mut self, m: &Modifier) -> String {
        let mut fields = vec![format!("type:{}", snbt::quote_id(&self.target.attribute_name(&m.attribute)))];
        if self.target.syntax() >= Syntax::V1_21 {
            fields.push(format!("id:{}", snbt::quote_id(&m.id)));
        } else {
            let [a, b, c, d] = rules::uuid_of_id(&m.id);
            fields.push(format!("uuid:[I;{a},{b},{c},{d}]"));
            fields.push(format!("name:{}", self.string(&m.name, "attributes")));
        }
        fields.push(format!("amount:{}", snbt::number(rules::shorten(m.amount))));
        fields.push(format!("operation:{}", snbt::quote_id(rules::operation_name(m.operation))));
        if m.slot != Slot::Any {
            fields.push(format!("slot:{}", snbt::quote_id(rules::slot_name(m.slot))));
        }
        if m.hidden {
            fields.push("display:{type:\"hidden\"}".into());
        }
        format!("{{{}}}", fields.join(","))
    }

    fn string(&mut self, text: &str, field: &str) -> String {
        if !self.target.modern() && text.contains('§') {
            self.typable(field, "§");
        }
        snbt::quote(text, self.target.modern()).unwrap_or_else(|_| {
            self.error(field, "1.21.4 以前的指令寫不出換行等控制字元，請刪掉。");
            String::new()
        })
    }

    fn durability(&mut self, item: &Item, base: Option<&ItemData>) {
        if let Some(max) = item.max_damage {
            quantity(max, "max_damage", &mut self.errors);
            if max == 0 {
                self.error("max_damage", "耐久上限至少是 1。");
            }
            self.put("max_damage", max.to_string());
        }
        if let Some(damage) = item.damage {
            quantity(damage, "damage", &mut self.errors);
            self.put("damage", damage.to_string());
        }
        if item.unbreakable {
            let hidden = !self.target.modern() && self.hides("unbreakable");
            self.put("unbreakable", if hidden { "{show_in_tooltip:false}" } else { "{}" });
        }
        if let Some(size) = item.max_stack_size {
            if size == 0 || size > MAX_STACK {
                self.error("max_stack_size", format!("堆疊上限要在 1～{MAX_STACK} 之間。"));
            }
            self.put("max_stack_size", size.to_string());
        }

        let Some(base) = base else { return };
        let max_damage = self.effective(item.max_damage, item, "max_damage", base.max_damage);
        let stack = self.effective(item.max_stack_size, item, "max_stack_size", Some(base.max_stack_size)).unwrap_or(1);
        if max_damage.is_some() && stack > 1 {
            let (field, fix) = if item.max_stack_size.is_some() {
                ("max_stack_size", "請把堆疊上限改成 1，或在「其他元件」（extra）移除 max_damage")
            } else {
                ("max_damage", "請同時把 max_stack_size 設成 1")
            };
            self.error(field, format!("有耐久的物品不能堆疊，現在的堆疊上限是 {stack}。{fix}。"));
        }
        let unbreakable =
            item.unbreakable || item.extra.iter().any(|(id, value)| short_id(id) == "unbreakable" && value.is_some());
        let damage = self.effective(item.damage, item, "damage", None);
        if let (Some(damage), Some(max), false) = (damage, max_damage, unbreakable)
            && damage >= max
            && i32::try_from(damage).is_ok()
        {
            let field = if item.damage.is_some() { "damage" } else { "extra.damage" };
            if self.target.checks_damage() {
                self.error(
                    field,
                    format!("26.4 起，損耗一定要小於耐久上限 {max}，否則遊戲會拒絕。最多填 {}。", max - 1),
                );
            } else {
                let message = format!("損耗已經達到耐久上限 {max}，用一次就會壞掉；26.4 起遊戲會拒絕。");
                self.warn(field, "over_max_damage", message);
            }
        }
        match (item.damage, max_damage) {
            (Some(_), None) => self.warn("damage", "no_durability", "這個物品沒有耐久，填了損耗也不會有作用。"),
            (None, Some(_)) if base.max_damage.is_none() && !item.extra.contains_key("damage") => {
                let message = "這個物品原本沒有耐久。要同時把 damage 設成 0，使用時才會損耗。";
                self.warn("max_damage", "needs_damage", message);
            }
            _ => {}
        }
    }

    /// 套用欄位和 `extra` 之後實際的數值；元件被移除時是 `None`。
    fn effective(&self, field: Option<u32>, item: &Item, component: &str, native: Option<u32>) -> Option<u32> {
        let extra = item.extra.iter().find(|(id, _)| short_id(id) == component);
        match (field, extra) {
            (Some(_), _) => field,
            (None, Some((_, Some(raw)))) => {
                let node = snbt::parse(raw, self.target.modern()).ok()?;
                node.int().and_then(|value| u32::try_from(value).ok())
            }
            (None, Some((_, None))) if self.target.syntax() >= Syntax::V1_21 => None,
            _ => native,
        }
    }

    fn count(&mut self, item: &Item, base: Option<&ItemData>) {
        let stack = self.effective(item.max_stack_size, item, "max_stack_size", base.map(|b| b.max_stack_size));
        let limit = stack.unwrap_or(1).clamp(1, MAX_STACK) * MAX_GIVE_STACKS;
        if item.count == 0 {
            self.error("count", "數量至少是 1。");
        } else if item.count > limit && base.is_some() {
            self.error("count", format!("/give 一次最多給 {MAX_GIVE_STACKS} 疊，這個物品是 {limit} 個。"));
        } else if item.count > MAX_STACK {
            let message = format!("實體寫法一疊最多 {MAX_STACK} 個，所以這次只有指令，沒有實體寫法。");
            self.warn("count", "no_stack_form", message);
        }
    }

    fn model_data(&mut self, item: &Item) {
        const FIELD: &str = "custom_model_data";
        let Some(data) = &item.custom_model_data else { return };
        if data.floats.iter().any(|v| !v.is_finite() || v.abs() > f32::MAX.into()) {
            self.error(format!("{FIELD}.floats"), "要是一般的數字。");
            return;
        }
        if self.target.syntax() >= Syntax::V1_21_4 {
            let mut fields = Vec::new();
            if !data.floats.is_empty() {
                fields.push(format!("floats:[{}]", snbt::numbers(&data.floats)));
            }
            if !data.flags.is_empty() {
                let flags: Vec<_> = data.flags.iter().map(bool::to_string).collect();
                fields.push(format!("flags:[{}]", flags.join(",")));
            }
            if !data.strings.is_empty() {
                let field = format!("{FIELD}.strings");
                let strings: Vec<_> = data.strings.iter().map(|s| self.string(s, &field)).collect();
                fields.push(format!("strings:[{}]", strings.join(",")));
            }
            if !data.colors.is_empty() {
                let colors: Vec<_> = data.colors.iter().map(i32::to_string).collect();
                fields.push(format!("colors:[{}]", colors.join(",")));
            }
            self.put(FIELD, format!("{{{}}}", fields.join(",")));
            return;
        }
        let whole = |v: &&f64| v.fract() == 0.0 && v.abs() <= f64::from(i32::MAX);
        let first = data.floats.first().filter(whole);
        if let Some(&number) = first {
            self.put(FIELD, snbt::number(number));
        }
        if first.is_none() || data.floats.len() > 1 || data.flags.len() + data.strings.len() + data.colors.len() > 0 {
            let kept = if first.is_some() { "只保留第一個數字" } else { "已省略" };
            self.warn(FIELD, "unsupported", format!("1.21.4 以前，自訂模型資料只能是一個整數；{kept}。"));
        }
    }

    /// 1.21.4 以前要先知道哪些元件要隱藏，因為要寫在元件自己裡面。
    fn tooltip_targets(&mut self, item: &Item, book: bool) {
        if self.target.modern() {
            return;
        }
        for id in &item.hidden {
            let id = hidden_id(id, book);
            if !SELF_HIDING.contains(&id) {
                if self.known(Kind::Component, id, "hidden") {
                    let message = format!(
                        "1.21.4 以前不能單獨隱藏「{id}」，已省略。可以在「其他元件」（extra）加上 hide_additional_tooltip，隱藏其他說明。"
                    );
                    self.warn("hidden", "unsupported", message);
                }
            } else if item.extra.keys().any(|extra| short_id(extra) == id) {
                let message = format!("「{id}」放在「其他元件」（extra），請直接在它的內容加上 show_in_tooltip:false。");
                self.warn("hidden", "unsupported", message);
            } else {
                self.hide.push(id.into());
            }
        }
    }

    fn tooltip(&mut self, item: &Item, book: bool) {
        if !self.target.modern() {
            if item.hide_tooltip {
                self.put("hide_tooltip", "{}");
            }
            return;
        }
        let mut fields = Vec::new();
        if item.hide_tooltip {
            fields.push("hide_tooltip:true".to_owned());
        }
        let mut hidden: Vec<String> = Vec::new();
        for id in &item.hidden {
            let id = snbt::quote_id(hidden_id(id, book));
            if self.known(Kind::Component, id.trim_matches('"'), "hidden") && !hidden.contains(&id) {
                hidden.push(id);
            }
        }
        if !hidden.is_empty() {
            fields.push(format!("hidden_components:[{}]", hidden.join(",")));
        }
        if !fields.is_empty() {
            self.put("tooltip_display", format!("{{{}}}", fields.join(",")));
        }
    }

    fn extra(&mut self, item: &Item) {
        let mut seen: Vec<&str> = Vec::new();
        for (id, value) in &item.extra {
            let field = format!("extra.{id}");
            let id = short_id(id);
            if !self.known(Kind::Component, id, &field) {
                continue;
            }
            if seen.contains(&id) || self.components.iter().any(|(used, _)| used == id) {
                self.error(&field, format!("「{id}」重複了：其他欄位已經會產生這個元件，請只留一個。"));
                continue;
            }
            seen.push(id);
            let Some(raw) = value else {
                if self.target.syntax() >= Syntax::V1_21 {
                    self.removed.push(id.into());
                } else {
                    self.warn(&field, "unsupported", format!("1.21 起的指令才能移除元件，已省略「!{id}」。"));
                }
                continue;
            };
            let raw = raw.trim();
            match snbt::parse(raw, self.target.modern()) {
                Err(error) => {
                    let at = raw[..error.at].encode_utf16().count() + 1;
                    self.error(&field, format!("第 {at} 個字元：{}", error.message));
                }
                Ok(_) => {
                    self.typable(&field, raw);
                    self.components.push((id.into(), raw.into()));
                    let message = format!("「{id}」照原文輸出，沒有核對內容；換成其他版本時不保證有效。");
                    self.warn(&field, "extra_not_checked", message);
                }
            }
        }
    }
}

/// 附魔書的附魔存在另一個元件裡，隱藏時也要用那個名稱。
pub(crate) fn hidden_id(id: &str, book: bool) -> &str {
    match short_id(id) {
        "enchantments" if book => "stored_enchantments",
        id => id,
    }
}

#[cfg(test)]
#[path = "compile_tests.rs"]
mod tests;
