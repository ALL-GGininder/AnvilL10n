//! 指令 → 中介格式。
//!
//! 接受三種寫法：完整的 `/give`、單獨的物品參數，以及實體寫法 `{id:…,count:…,components:{…}}`。
//! 遊戲會拒絕的內容回報錯誤和位置，並盡量一次列出全部；遊戲看得懂、但沒有對應欄位的元件，原樣放進 `extra`。

use crate::compile::{COMMAND_BLOCK_LIMIT, unsupported};
use crate::data::{ItemData, Operation, Rarity, Slot, Syntax, short_id};
use crate::item::{AttributeModifier, CustomModelData, Issue, Item, Notice, ParseError, Parsed, Text};
use crate::rules::{self, BASE_STATS, Kind, Missing, Modifier, Target};
use crate::snbt::{Node, Reader, SnbtError, Value};
use crate::text::{self, Read};

/// 匯入內容的長度上限（UTF-16 單位）。指令方塊只能放 32,500；多留的部分給展開的寫法，例如 `data get` 的結果。
const MAX_INPUT: usize = 4 * COMMAND_BLOCK_LIMIT;

pub(crate) fn parse(command: &str, version: &str) -> Result<Parsed, ParseError> {
    let Some(target) = Target::new(version) else {
        return Err(ParseError { position: None, message: unsupported(version), more: vec![] });
    };
    let length = command.encode_utf16().count();
    if length > MAX_INPUT {
        let message = format!("內容有 {length} 個字元，太長了；最多 {MAX_INPUT}。請確認貼上的是一條指令。");
        return Err(ParseError { position: None, message, more: vec![] });
    }
    let mut parser = Parser {
        target,
        src: command,
        item: Item { count: 1, ..Item::default() },
        base: None,
        issues: vec![],
        notes: vec![],
        limits: None,
        damage: None,
        strict: false,
    };
    let selector = match parser.run() {
        Ok(selector) => selector,
        Err(SnbtError { at, message }) => {
            parser.issue(at, message);
            None
        }
    };
    parser.finish(selector)
}

/// 目標選擇器或玩家名稱；檢查有沒有剛好是一段。
pub(crate) fn check_selector(selector: &str) -> Result<(), String> {
    const HELP: &str = "請填 @p、@s 這類選擇器或玩家名稱。";
    let mut reader = Reader::new(selector, true);
    match read_selector(&mut reader) {
        Ok(_) if reader.peek().is_none() => Ok(()),
        Ok(_) => Err(format!("對象不能有空白或多餘的內容。{HELP}")),
        Err(error) => Err(format!("{}{HELP}", error.message)),
    }
}

fn read_selector<'a>(reader: &mut Reader<'a>) -> Result<&'a str, SnbtError> {
    let start = reader.at;
    if !reader.eat('@') {
        // 玩家名稱或 UUID。
        let name = reader.take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+'));
        return if name.is_empty() { reader.error("這裡應該是給予的對象。") } else { Ok(name) };
    }
    if reader.take_while(|c| c.is_ascii_lowercase()).is_empty() {
        return reader.error("「@」後面要有英文字母，例如 @p。");
    }
    if reader.peek() == Some('[') {
        let (mut depth, mut quote) = (0, None);
        loop {
            match (reader.next(), quote) {
                (None, _) => {
                    return Err(SnbtError { at: start, message: "選擇器的括號或引號沒有結尾。".into() });
                }
                (Some('\\'), Some(_)) => {
                    reader.next();
                }
                (Some(c), Some(open)) if c == open => quote = None,
                (Some(_), Some(_)) => {}
                (Some(c @ ('"' | '\'')), None) => quote = Some(c),
                (Some('[' | '{'), None) => depth += 1,
                (Some(']' | '}'), None) => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    Ok(&reader.src[start..reader.at])
}

fn is_id(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-' | '.' | '/' | ':')
}

/// 拿掉外殼的附魔或屬性。
struct Unwrapped<'n> {
    inner: &'n Node,
    hidden: bool,
    /// 外殼沒有其他欄位。有的話要原樣保留，但內容仍然要檢查。
    complete: bool,
}

struct Parser<'a> {
    target: Target,
    src: &'a str,
    item: Item,
    base: Option<&'static ItemData>,
    /// 遊戲會拒絕的問題。
    issues: Vec<(usize, String)>,
    /// 提醒和它的位置。
    notes: Vec<(usize, Notice)>,
    /// 最後一個耐久或堆疊元件的位置。
    limits: Option<usize>,
    /// 損耗的位置和數值。
    damage: Option<(usize, u32)>,
    /// 內容是指令的物品參數。實體寫法的檢查比較寬鬆。
    strict: bool,
}

impl Parser<'_> {
    fn issue(&mut self, at: usize, message: impl Into<String>) {
        self.issues.push((at, message.into()));
    }

    fn note(&mut self, at: usize, field: &str, code: &str, message: impl Into<String>) {
        self.notes.push((at, Notice { field: field.into(), code: code.into(), message: message.into() }));
    }

    fn finish(mut self, selector: Option<String>) -> Result<Parsed, ParseError> {
        if self.issues.is_empty() {
            self.check_limits();
            self.check_damage();
        }
        if self.issues.is_empty() {
            let warnings = self.notes.into_iter().map(|(_, notice)| notice).collect();
            return Ok(Parsed { item: self.item, selector, warnings });
        }
        // 已經有錯時，把「看起來會成功、結果卻不對」的提醒也一起列出。
        let json = self.notes.into_iter().filter(|(_, notice)| notice.code == "json_text");
        self.issues.extend(json.map(|(at, notice)| (at, notice.message)));
        self.issues.sort_by_key(|(at, _)| *at);
        self.issues.dedup();
        let position = |at: usize| self.src[..at].encode_utf16().count();
        let mut found =
            self.issues.iter().map(|(at, message)| Issue { position: position(*at), message: message.clone() });
        let first = found.next().unwrap_or(Issue { position: 0, message: String::new() });
        Err(ParseError { position: Some(first.position), message: first.message, more: found.collect() })
    }

    /// 有耐久的物品不能堆疊；只看指令裡有沒有改到這兩項。
    fn check_limits(&mut self) {
        let (Some(at), Some(base)) = (self.limits, self.base) else { return };
        let removed = |id: &str| self.item.extra.get(id).is_some_and(Option::is_none);
        let damageable = self.item.max_damage.is_some() || (base.max_damage.is_some() && !removed("max_damage"));
        let native = if removed("max_stack_size") { 1 } else { base.max_stack_size };
        let stack = self.item.max_stack_size.unwrap_or(native);
        if damageable && stack > 1 {
            self.issue(at, format!("有耐久的物品不能堆疊，現在的堆疊上限是 {stack}。請把 max_stack_size 設成 1。"));
        }
    }

    /// 26.4 起，指令裡的損耗要小於耐久上限。
    fn check_damage(&mut self) {
        let (Some((at, damage)), Some(base)) = (self.damage, self.base) else { return };
        let native = base.max_damage.filter(|_| !self.item.extra.contains_key("max_damage"));
        let unbreakable = self.item.unbreakable || self.item.extra.get("unbreakable").is_some_and(Option::is_some);
        if let Some(max) = self.item.max_damage.or(native)
            && self.strict
            && self.target.checks_damage()
            && damage >= max
            && !unbreakable
        {
            self.issue(at, format!("26.4 起，損耗一定要小於耐久上限 {max}，否則遊戲會拒絕。"));
        }
    }

    fn run(&mut self) -> Result<Option<String>, SnbtError> {
        let mut reader = Reader::new(self.src, self.target.modern());
        reader.skip_space();
        if reader.peek() == Some('{') {
            let node = reader.value()?;
            end(&mut reader)?;
            self.stack(&node);
            return Ok(None);
        }
        let selector = self.head(&mut reader)?;
        self.argument(&mut reader)?;
        reader.skip_space();
        if reader.peek().is_some() {
            let at = reader.at;
            let count = reader.take_while(|c| !c.is_whitespace());
            match count.parse::<i32>() {
                Ok(count) => self.count(at, count.into()),
                Err(_) => self.issue(at, format!("這裡應該是數量，卻是「{count}」。")),
            }
            end(&mut reader)?;
        }
        Ok(selector)
    }

    /// `/give 對象`。沒有這一段時就是單獨的物品參數。
    fn head(&mut self, reader: &mut Reader) -> Result<Option<String>, SnbtError> {
        let start = reader.at;
        let slash = reader.eat('/');
        let word = reader.take_while(|c| !c.is_whitespace() && c != '[' && c != '{');
        if matches!(word, "give" | "minecraft:give") && reader.peek().is_none_or(char::is_whitespace) {
            reader.skip_space();
            let selector = read_selector(reader)?.to_owned();
            if !reader.peek().is_none_or(char::is_whitespace) {
                return reader.error("對象和物品之間要有空白。");
            }
            reader.skip_space();
            return Ok(Some(selector));
        }
        if slash {
            let message = format!("只能匯入 /give 指令或單獨的物品參數，這是「/{word}」。");
            return Err(SnbtError { at: start, message });
        }
        reader.at = start;
        Ok(None)
    }

    fn argument(&mut self, reader: &mut Reader) -> Result<(), SnbtError> {
        self.strict = true;
        let at = reader.at;
        let id = reader.take_while(is_id);
        self.id(at, id);
        if reader.peek() == Some('{') {
            return reader.error("這是 1.20.4 以前的寫法。1.20.5 起要寫成 物品[元件=值]。");
        }
        if !reader.eat('[') {
            return Ok(());
        }
        if reader.eat(']') {
            return Ok(());
        }
        let mut seen: std::collections::HashSet<&str> = Default::default();
        loop {
            reader.skip_space();
            // 遊戲接受 `[]` 和結尾的逗號，但不接受只有空白的 `[ ]`。
            if !seen.is_empty() && reader.eat(']') {
                return Ok(());
            }
            let at = reader.at;
            let removed = reader.eat('!');
            let id_at = reader.at;
            let id = short_id(reader.take_while(is_id));
            if id.is_empty() {
                return reader.error("這裡應該是元件名稱。");
            }
            if !seen.insert(id) {
                self.issue(id_at, format!("元件「{id}」重複了。"));
            }
            reader.skip_space();
            if removed {
                if self.target.syntax() < Syntax::V1_21 {
                    self.issue(at, "1.21 起的指令才能用「!」移除元件。");
                }
                self.remove(id_at, id);
            } else {
                reader.expect('=')?;
                let value = reader.value()?;
                self.component(id_at, id, &value);
            }
            reader.skip_space();
            if !reader.eat(',') {
                return reader.expect(']');
            }
        }
    }

    fn stack(&mut self, node: &Node) {
        match node.get("id") {
            Some(id) => match id.str() {
                Some(text) => self.id(id.start, text),
                None => self.issue(id.start, "id 要是物品 ID。"),
            },
            None => self.issue(node.start, "少了 id。"),
        }
        if let Some(count) = node.get("count") {
            match count.int() {
                Some(number) if number <= 99 => self.count(count.start, number),
                _ => self.issue(count.start, "count 要在 1～99 之間。"),
            }
        }
        for (key, _) in node.entries().unwrap_or_default() {
            match key.text.as_str() {
                "id" | "count" | "components" => {}
                "tag" | "Count" => self.issue(key.start, "這是 1.20.4 以前的寫法，這裡不支援。"),
                other => {
                    let message = format!("「{other}」不是物品本身的資料，已略過。");
                    self.note(key.start, "", "ignored", message);
                }
            }
        }
        let Some(components) = node.get("components") else { return };
        let Some(entries) = components.entries() else {
            return self.issue(components.start, "components 要用大括號 {…}。");
        };
        for (at, (key, value)) in entries.iter().enumerate() {
            // 重複的鍵以最後一個為準。
            if entries[at + 1..].iter().any(|(later, _)| later.text == key.text) {
                continue;
            }
            match key.text.strip_prefix('!') {
                Some(id) => self.remove(key.start, short_id(id)),
                None => self.component(key.start, short_id(&key.text), value),
            }
        }
    }

    fn id(&mut self, at: usize, id: &str) {
        let id = short_id(id);
        if id.is_empty() {
            return self.issue(at, "這裡應該是物品 ID。");
        }
        match self.target.check(Kind::Item, id) {
            Ok(()) => {
                self.base = self.target.data.item(id);
                self.item.id = id.into();
                if let Some(message) = self.base.and_then(|base| rules::experimental(base, &self.target.data.version)) {
                    self.note(at, "id", "experimental", message);
                }
            }
            Err(missing) => self.issue(at, missing.message()),
        }
    }

    fn count(&mut self, at: usize, count: i64) {
        match u32::try_from(count) {
            Ok(count) if count > 0 => self.item.count = count,
            _ => self.issue(at, "數量至少是 1。"),
        }
    }

    fn remove(&mut self, at: usize, id: &str) {
        match self.target.check(Kind::Component, id) {
            Ok(()) => {
                if matches!(id, "max_damage" | "max_stack_size") {
                    self.limits = Some(at);
                }
                self.item.extra.insert(id.into(), None);
            }
            Err(missing) => self.issue(at, missing.message()),
        }
    }

    fn component(&mut self, at: usize, id: &str, value: &Node) {
        let known = match self.target.check(Kind::Component, id) {
            Ok(()) => id.to_owned(),
            Err(Missing::Unknown { message, near }) => {
                self.issue(at, message);
                // 多半只是拼錯，順便檢查內容，讓使用者一次看到全部問題。
                match near {
                    Some(near) => near,
                    None => return,
                }
            }
            Err(missing) => return self.issue(at, missing.message()),
        };
        // `None`：已經記下問題，或有內容放不進欄位。
        let taken = match known.as_str() {
            "custom_name" => self.custom_name(value),
            "lore" => self.lore(value),
            "enchantments" | "stored_enchantments" => self.enchantments(&known, value),
            "attribute_modifiers" => self.modifiers(value),
            "max_damage" => {
                self.limits = Some(at);
                self.number(value, "max_damage", 1, i32::MAX.into()).map(|n| self.item.max_damage = Some(n))
            }
            "max_stack_size" => {
                self.limits = Some(at);
                self.number(value, "max_stack_size", 1, 99).map(|n| self.item.max_stack_size = Some(n))
            }
            "damage" => self.number(value, "damage", 0, i32::MAX.into()).map(|n| {
                self.damage = Some((value.start, n));
                self.item.damage = Some(n);
            }),
            "unbreakable" => self.unbreakable(value),
            "custom_model_data" => self.model_data(value),
            "enchantment_glint_override" => match value.bool() {
                Some(glint) => {
                    self.item.glint = Some(glint);
                    Some(())
                }
                None => {
                    self.issue(value.start, "這裡要填 true 或 false。");
                    None
                }
            },
            "hide_tooltip" if value.entries().is_none() => {
                self.issue(value.start, "hide_tooltip 要寫成 {}。");
                None
            }
            "hide_tooltip" => {
                self.item.hide_tooltip = true;
                Some(())
            }
            "tooltip_display" => self.tooltip_display(value),
            "rarity" if value.str().and_then(rules::from_name::<Rarity>).is_none() => {
                return self.issue(value.start, "稀有度要是 common、uncommon、rare 或 epic。");
            }
            // 1.21 起，自訂資料也可以寫成字串。
            "custom_data"
                if value.entries().is_none() && (value.str().is_none() || self.target.syntax() < Syntax::V1_21) =>
            {
                return self.issue(value.start, "custom_data 要用大括號 {…}。");
            }
            _ => return self.keep(at, &known, value, "沒有對應的欄位"),
        };
        if taken.is_none() {
            self.keep(at, &known, value, "有些內容沒有對應的欄位");
        }
    }

    fn keep(&mut self, at: usize, id: &str, value: &Node, reason: &str) {
        self.item.extra.insert(id.into(), Some(self.src[value.start..value.end].into()));
        self.note(at, &format!("extra.{id}"), "kept_raw", format!("「{id}」{reason}，原樣保留。"));
    }

    /// 回傳 `None` 時，要嘛已經記下問題，要嘛由呼叫的一方原樣保留。
    fn number(&mut self, value: &Node, name: &str, min: i64, max: i64) -> Option<u32> {
        match value.int() {
            Some(number) if (min..=max).contains(&number) => u32::try_from(number).ok(),
            _ => {
                self.issue(value.start, format!("{name} 要是 {min}～{max} 的整數。"));
                None
            }
        }
    }

    fn text(&mut self, node: &Node, field: &str) -> Option<Text> {
        if self.target.modern() && text::looks_like_json(node) {
            let message = "1.21.5 起不再把文字包成 JSON 字串；加了引號，遊戲會把整串 JSON 當成文字顯示。";
            self.note(node.start, field, "json_text", message);
        }
        match text::read(node, self.target.modern()) {
            Read::Text(text) => Some(text),
            Read::Other => None,
            Read::Bad(at, message) => {
                self.issue(at, message);
                None
            }
        }
    }

    fn custom_name(&mut self, value: &Node) -> Option<()> {
        self.item.custom_name = Some(self.text(value, "custom_name")?);
        Some(())
    }

    fn lore(&mut self, value: &Node) -> Option<()> {
        let Some(lines) = value.list() else {
            self.issue(value.start, "敘述要用清單 […]，一個元素一行。");
            return None;
        };
        if lines.len() > 256 {
            self.issue(value.start, format!("敘述有 {} 行，最多 256 行。", lines.len()));
        }
        if lines.is_empty() {
            return None;
        }
        let texts: Vec<_> = lines.iter().enumerate().map(|(at, line)| self.text(line, &format!("lore.{at}"))).collect();
        self.item.lore = texts.into_iter().collect::<Option<_>>()?;
        Some(())
    }

    fn bool(&mut self, value: &Node, name: &str) -> Option<bool> {
        let read = value.bool();
        if read.is_none() {
            self.issue(value.start, format!("{name} 要填 true 或 false。"));
        }
        read
    }

    fn list<'n>(&mut self, value: &'n Node, name: &str) -> Option<&'n [Node]> {
        let read = value.list();
        if read.is_none() {
            self.issue(value.start, format!("{name} 要用清單 […]。"));
        }
        read
    }

    /// 說明框裡要不要顯示；沒寫就是要。
    fn shown(&mut self, value: &Node) -> Option<bool> {
        value.get("show_in_tooltip").map_or(Some(true), |shown| self.bool(shown, "show_in_tooltip"))
    }

    /// 1.21.4 以前的外殼：`{欄位:內容,show_in_tooltip:…}`，也可以省略。
    fn unwrapped<'n>(&mut self, value: &'n Node, field: &str) -> Option<Unwrapped<'n>> {
        let plain = |inner| Some(Unwrapped { inner, hidden: false, complete: true });
        let Some(inner) = value.get(field) else { return plain(value) };
        if self.target.modern() {
            let at = value.entries()?.iter().find(|(k, _)| k.text == field)?.0.start;
            self.issue(at, format!("1.21.5 起取消了「{field}」這一層，請直接寫裡面的內容。"));
            return plain(inner);
        }
        let known = |key: &str| key == field || key == "show_in_tooltip";
        let complete = value.entries()?.iter().all(|(k, _)| known(&k.text));
        Some(Unwrapped { inner, hidden: !self.shown(value)?, complete })
    }

    fn enchantments(&mut self, id: &str, value: &Node) -> Option<()> {
        let Unwrapped { inner: levels, hidden, complete } = self.unwrapped(value, "levels")?;
        let Some(entries) = levels.entries() else {
            self.issue(levels.start, "附魔要寫成 {附魔:等級}。");
            return None;
        };
        let mut found = std::collections::BTreeMap::new();
        let mut written: std::collections::HashMap<&str, &str> = Default::default();
        let mut has_zero = false;
        for (key, level) in entries {
            let enchantment = short_id(&key.text);
            // 寫法完全相同時以最後一個為準；有沒有 `minecraft:` 不同時，遊戲會拒絕。
            if written.insert(enchantment, &key.text).is_some_and(|other| other != key.text) {
                self.issue(key.start, format!("附魔「{enchantment}」重複了。"));
            }
            if self.target.is_from_datapack(Kind::Enchantment, enchantment) {
                let field = format!("enchantments.{enchantment}");
                self.note(
                    key.start,
                    &field,
                    "unknown_namespace",
                    format!("「{enchantment}」不是原版的附魔，沒有核對。"),
                );
            } else if let Err(missing) = self.target.check(Kind::Enchantment, enchantment) {
                self.issue(key.start, missing.message());
            }
            // 1.21.1 以前接受 0 級，等於沒有這個附魔。
            let least = if self.target.syntax() < Syntax::V1_21_2 { 0 } else { 1 };
            if let Some(level) = self.number(level, "附魔等級", least, 255) {
                has_zero |= level == 0;
                found.insert(enchantment.to_owned(), level);
            }
        }
        // 附魔書用 stored_enchantments，其他物品用 enchantments；反過來的情況沒有欄位可以放。
        let usual = if self.item.id == "enchanted_book" { "stored_enchantments" } else { "enchantments" };
        if id != usual || found.is_empty() || has_zero || !complete {
            return None;
        }
        self.item.enchantments = found;
        if hidden {
            self.item.hidden.push("enchantments".into());
        }
        Some(())
    }

    fn modifiers(&mut self, value: &Node) -> Option<()> {
        let Unwrapped { inner: list, hidden, complete } = self.unwrapped(value, "modifiers")?;
        let Some(list) = list.list() else {
            self.issue(list.start, "屬性要用清單 […]。");
            return None;
        };
        // 每一條都檢查完，才決定要不要原樣保留。
        let read: Vec<_> = list.iter().map(|node| self.modifier(node)).collect();
        let mut found = read.into_iter().collect::<Option<Vec<_>>>().filter(|_| complete)?;
        for (at, m) in found.iter().enumerate() {
            if found[..at].iter().any(|other| other.same_key(&m.attribute, &m.id)) {
                return None;
            }
        }

        // 指令裡的清單會整個取代原生屬性；中介格式則是「沒寫的原生屬性都保留」。
        let natives = self.base.map(|base| self.target.natives(base)).unwrap_or_default();
        let (mut stats, mut attributes, mut order) = (self.item.base_stats.clone(), Vec::new(), Vec::new());
        for native in &natives {
            let Some(at) = found.iter().position(|m| m.same_key(&native.attribute, &native.id)) else {
                let message = format!(
                    "指令移除了原本的「{}」屬性，沒有欄位可以表示，所以整個 attribute_modifiers 原樣保留。",
                    native.attribute
                );
                self.note(value.start, "extra.attribute_modifiers", "native_removed", message);
                return None;
            };
            let m = found.remove(at);
            order.push(at);
            if m.hidden != native.hidden {
                return None;
            }
            if rules::close(m.amount, native.amount) && (Modifier { amount: native.amount, ..m.clone() }) == *native {
                continue;
            }
            self.keep_modifier(m, Some(native), &mut stats, &mut attributes);
        }
        for m in found {
            if m.hidden {
                return None;
            }
            self.keep_modifier(m, None, &mut stats, &mut attributes);
        }
        if order.iter().any(|&at| at != 0) {
            let message = "屬性會照原版的順序排列，說明框裡的順序可能和原本的指令不同。";
            self.note(value.start, "attributes", "reordered", message);
        }
        (self.item.base_stats, self.item.attributes) = (stats, attributes);
        if hidden {
            self.item.hidden.push("attribute_modifiers".into());
        }
        Some(())
    }

    /// 攻擊傷害和攻擊速度放進 `base_stats`，其他放進 `attributes`。
    fn keep_modifier(
        &self,
        m: Modifier,
        native: Option<&Modifier>,
        stats: &mut crate::item::BaseStats,
        attributes: &mut Vec<AttributeModifier>,
    ) {
        let default_name = native.map_or_else(|| rules::legacy_name(&m.attribute, &m.id), |n| n.name.clone());
        let named = self.target.syntax() < Syntax::V1_21 && m.name != default_name;
        let plain = m.operation == Operation::AddValue && m.slot == Slot::Mainhand && !named;
        if let Some(stat) = BASE_STATS.iter().find(|s| plain && m.same_key(s.attribute, s.id)) {
            let value = Some(rules::tidy(rules::shorten(m.amount) + self.target.player_base(stat)));
            match stat.field {
                "attack_damage" => stats.attack_damage = value,
                _ => stats.attack_speed = value,
            }
            return;
        }
        attributes.push(AttributeModifier {
            attribute: m.attribute,
            amount: m.amount,
            operation: m.operation,
            slot: m.slot,
            id: Some(m.id),
            name: named.then_some(m.name),
        });
    }

    /// 讀一條屬性。`None` 代表已經記下問題，或有工具不認得的欄位。
    fn modifier(&mut self, node: &Node) -> Option<Modifier> {
        let legacy = self.target.syntax() < Syntax::V1_21;
        let Some(entries) = node.entries() else {
            self.issue(node.start, "每一條屬性要用大括號 {…}。");
            return None;
        };
        let id_fields: &[&str] = if legacy { &["uuid", "name"] } else { &["id"] };
        let mut complete = true;
        for field in ["type", "amount", "operation"].iter().chain(id_fields) {
            if node.get(field).is_none() {
                self.issue(node.start, format!("這條屬性少了必填的「{field}」。"));
                complete = false;
            }
        }

        for field in ["type", "operation", "slot", "id", "name"] {
            if let Some(value) = node.get(field).filter(|value| value.str().is_none()) {
                self.issue(value.start, format!("「{field}」要是文字。"));
            }
        }

        let string = |field: &str| node.get(field).and_then(|n| n.str().map(|s| (n.start, s.to_owned())));
        let attribute = string("type").and_then(|(at, name)| self.attribute(at, &name));
        let operation = string("operation").and_then(|(at, name)| {
            let operation = rules::from_name::<Operation>(&name);
            if operation.is_none() {
                let message =
                    format!("沒有「{name}」這種運算，要用 add_value、add_multiplied_base 或 add_multiplied_total。");
                self.issue(at, message);
            }
            operation
        });
        let slot = match string("slot") {
            None => Some(Slot::Any),
            Some((at, name)) => {
                let slot = rules::from_name::<Slot>(&name).filter(|s| *s != Slot::Saddle || self.target.modern());
                if slot.is_none() {
                    self.issue(at, format!("這個版本沒有「{name}」這個部位。"));
                }
                slot
            }
        };
        let amount = node.get("amount").and_then(Node::number);
        if let (None, Some(amount)) = (amount, node.get("amount")) {
            self.issue(amount.start, "amount 要是數字。");
        }

        let (id, name) = if legacy {
            let name = string("name").map(|(_, name)| name);
            let uuid = node.get("uuid").and_then(|n| self.uuid(n));
            match (uuid, name) {
                // 由 ID 算出的 UUID：名稱就是原本的 ID。
                (Some(uuid), Some(name)) if rules::uuid_of_id(&name) == uuid && rules::valid_id(&name) => {
                    (Some(name.clone()), Some(name))
                }
                (uuid, name) => (uuid.map(rules::id_of_uuid), name),
            }
        } else {
            let id = string("id").and_then(|(at, id)| {
                let valid = rules::valid_id(short_id(&id));
                if !valid {
                    self.issue(at, "屬性的 id 只能用小寫英文、數字和 _ . - /。");
                }
                valid.then(|| short_id(&id).to_owned())
            });
            (id, Some(String::new()))
        };

        let hidden = match node.get("display") {
            Some(display) if self.target.at_least("1.21.6") => {
                match display.get("type").and_then(Node::str).map(short_id) {
                    Some("default") => false,
                    Some("hidden") => true,
                    Some("override") if display.get("value").is_some() => return None,
                    _ => {
                        let message = "display 的 type 要是 default、hidden 或 override；override 還要有 value。";
                        self.issue(display.start, message);
                        return None;
                    }
                }
            }
            Some(_) => return None,
            None => false,
        };
        let known =
            |key: &str| ["type", "amount", "operation", "slot", "display"].contains(&key) || id_fields.contains(&key);
        if !complete || !entries.iter().all(|(k, _)| known(&k.text)) {
            return None;
        }
        let (attribute, id) = (attribute?, id?);
        // 1.21 起沒有名稱；填上預設值，和原生屬性比較時才會相同。
        let name = if legacy { name? } else { rules::legacy_name(&attribute, &id) };
        Some(Modifier { attribute, amount: amount?, operation: operation?, slot: slot?, id, name, hidden })
    }

    fn attribute(&mut self, at: usize, name: &str) -> Option<String> {
        let name = short_id(name);
        let bare = rules::without_prefix(name);
        let prefixed = self.target.syntax() < Syntax::V1_21_2;
        let id = bare.unwrap_or(name);
        if let Err(missing) = self.target.check(Kind::Attribute, id) {
            self.issue(at, missing.message());
            return None;
        }
        let expected = self.target.attribute_name(id);
        if name != expected {
            let since =
                if prefixed { "1.21.1 以前屬性名稱要有前綴" } else { "1.21.2 起屬性名稱沒有前綴" };
            self.issue(at, format!("{since}，「{name}」要寫成「{expected}」。"));
            return None;
        }
        Some(id.into())
    }

    fn uuid(&mut self, node: &Node) -> Option<[i32; 4]> {
        let parts: Option<Vec<i32>> = match &node.value {
            Value::Array('I', numbers) => numbers.iter().map(|&n| i32::try_from(n).ok()).collect(),
            Value::List(list) => list.iter().map(|n| n.int().and_then(|n| i32::try_from(n).ok())).collect(),
            _ => None,
        };
        let uuid = parts.and_then(|parts| parts.try_into().ok());
        if uuid.is_none() {
            self.issue(node.start, "uuid 要寫成四個整數，例如 [I;1,2,3,4]。");
        }
        uuid
    }

    fn unbreakable(&mut self, value: &Node) -> Option<()> {
        let Some(entries) = value.entries() else {
            self.issue(value.start, "unbreakable 要寫成 {}。");
            return None;
        };
        // 1.21.5 起沒有這個欄位，遊戲會略過，所以不檢查內容。
        if self.target.modern() && !entries.is_empty() {
            return None;
        }
        let shown = self.shown(value)?;
        if entries.iter().any(|(k, _)| k.text != "show_in_tooltip") {
            return None;
        }
        self.item.unbreakable = true;
        if !shown {
            self.item.hidden.push("unbreakable".into());
        }
        Some(())
    }

    fn model_data(&mut self, value: &Node) -> Option<()> {
        let Some(entries) = value.entries() else {
            if self.target.syntax() >= Syntax::V1_21_4 {
                self.issue(value.start, "1.21.4 起，自訂模型資料要寫成 {floats:[數字]}。");
                return None;
            }
            let Some(number) = value.int().and_then(|n| i32::try_from(n).ok()) else {
                self.issue(value.start, "自訂模型資料要是整數。");
                return None;
            };
            self.item.custom_model_data = Some(CustomModelData { floats: vec![number.into()], ..Default::default() });
            return Some(());
        };
        if self.target.syntax() < Syntax::V1_21_4 {
            self.issue(value.start, "1.21.4 以前，自訂模型資料只能是一個整數。");
            return None;
        }
        let mut data = CustomModelData::default();
        for (key, value) in entries {
            let name = key.text.as_str();
            if !matches!(name, "floats" | "flags" | "strings" | "colors") {
                return None;
            }
            let Some(elements) = value.elements() else {
                self.issue(value.start, format!("{name} 要用清單 […]。"));
                return None;
            };
            for node in elements {
                let (fits, kind) = match name {
                    "floats" => (node.number().map(|n| data.floats.push(rules::shorten(n))), "數字"),
                    "flags" => (node.bool().map(|flag| data.flags.push(flag)), "true 或 false"),
                    "strings" => (node.str().map(|text| data.strings.push(text.to_owned())), "文字"),
                    // 顏色也可以寫成三個小數，那種寫法原樣保留。
                    _ if node.list().is_some_and(|rgb| rgb.len() == 3 && rgb.iter().all(|n| n.number().is_some())) => {
                        return None;
                    }
                    _ => {
                        let color = node.int().and_then(|n| i32::try_from(n).ok());
                        (color.map(|color| data.colors.push(color)), "整數")
                    }
                };
                if fits.is_none() {
                    self.issue(node.start, format!("{name} 裡只能放{kind}。"));
                    return None;
                }
            }
        }
        self.item.custom_model_data = Some(data);
        Some(())
    }

    fn tooltip_display(&mut self, value: &Node) -> Option<()> {
        let Some(entries) = value.entries() else {
            self.issue(value.start, "tooltip_display 要用大括號 {…}。");
            return None;
        };
        let book = self.item.id == "enchanted_book";
        let (mut hide, mut hidden, mut fits) = (false, Vec::new(), !entries.is_empty());
        for (key, value) in entries {
            match key.text.as_str() {
                "hide_tooltip" => hide = self.bool(value, "hide_tooltip")?,
                "hidden_components" => {
                    for id in self.list(value, "hidden_components")? {
                        let Some(name) = id.str().map(short_id) else {
                            self.issue(id.start, "這裡應該是元件名稱。");
                            return None;
                        };
                        if let Err(missing) = self.target.check(Kind::Component, name) {
                            self.issue(id.start, missing.message());
                        }
                        // 附魔書的「附魔」欄位對應 stored_enchantments，另一個就沒有欄位可以放。
                        fits &= !(book && name == "enchantments");
                        let name = if book && name == "stored_enchantments" { "enchantments" } else { name };
                        hidden.push(name.to_owned());
                    }
                }
                _ => fits = false,
            }
        }
        if !fits {
            return None;
        }
        self.item.hide_tooltip = hide;
        self.item.hidden = hidden;
        Some(())
    }
}

fn end(reader: &mut Reader) -> Result<(), SnbtError> {
    reader.skip_space();
    if reader.peek().is_none() { Ok(()) } else { reader.error("後面有多餘的內容。") }
}

#[cfg(test)]
#[path = "parse_tests.rs"]
mod tests;
