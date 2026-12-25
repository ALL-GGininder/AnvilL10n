//! 指令 → 村民商人或生怪磚的中介格式。
//!
//! 有對應欄位的 NBT 讀進欄位，其他的原樣放進 `extra`。從 `data get` 複製的內容有 `UUID`，這時才略過執行中的
//! 資料（座標、著火時間等）；自己寫在指令裡的都是刻意設定的，要留著。

use std::collections::BTreeMap;

use crate::data::{Syntax, short_id};
use crate::entity::build::{ARMOR, HANDS, UNLIMITED, check_position, slot_name};
use crate::entity::mobs::{self, Baby};
use crate::entity::{Effect, EquipSlot, Light, MAX_LIGHT, Mob, ParsedEntity, Spawner, Trade, Trader, Villager};
use crate::item::compare::light_range;
use crate::item::compile::unsupported;
use crate::item::parse::{MAX_INPUT, end, is_id, read_selector};
use crate::item::{Issue, Item, Notice, ParseError, Text, parse_item};
use crate::syntax::rules::{self, Kind, Missing, Target};
use crate::syntax::snbt::{Node, Reader, SnbtError, Value};
use crate::syntax::text::{self, Read};

/// 遊戲執行時才有意義的資料。複製 `data get` 的結果時會一起出現，寫回指令沒有用，有的還會出錯。
const RUNTIME: [&str; 40] = [
    "Pos",
    "Motion",
    "UUID",
    "OnGround",
    "FallDistance",
    "fall_distance",
    "Fire",
    "Air",
    "PortalCooldown",
    "HurtTime",
    "HurtByTimestamp",
    "DeathTime",
    "FallFlying",
    "Brain",
    "Gossips",
    "FoodLevel",
    "Inventory",
    "LastRestock",
    "RestocksToday",
    "LastGossipDecay",
    "AssignProfessionWhenSpawned",
    "VillagerDataFinalized",
    "Leash",
    "leash",
    "DrownedConversionTime",
    "InWaterTime",
    "StrayConversionTime",
    "WorldUUIDLeast",
    "WorldUUIDMost",
    "SleepingX",
    "SleepingY",
    "SleepingZ",
    "last_hurt_by_player",
    "last_hurt_by_player_memory_time",
    "last_hurt_by_mob",
    "ticks_since_last_hurt_by_mob",
    "current_impulse_context_reset_grace_time",
    "ignore_fall_damage_from_current_explosion",
    "home_radius",
    "home_pos",
];

/// 每個生物都有，平常是 0；不是 0 時多半是刻意設定的，要留著。
const USUALLY_ZERO: [&str; 8] = [
    "AbsorptionAmount",
    "ForcedAge",
    "AgeLocked",
    "LeftHanded",
    "CanPickUpLoot",
    "DespawnDelay",
    "HasVisualFire",
    "CanBreakDoors",
];
/// 村民的等級；更高的和 5 相同，不會再升級。
const MAX_LEVEL: u32 = 5;

pub(crate) fn villager(command: &str, version: &str) -> Result<ParsedEntity<Villager>, ParseError> {
    let mut parser = Parser::new(command, version)?;
    let kinds = [Trader::Villager, Trader::WanderingTrader];
    let head = parser.head("summon", "entity_data", |id| {
        kinds.iter().any(|kind| id == kind.id() || id == mobs::egg_of(kind.id()))
    });
    let head = match head {
        Ok(head) => head,
        Err(error) => return Err(parser.fail(error)),
    };
    let mut villager = Villager::default();
    if head.id.as_deref().is_some_and(|id| id.starts_with("wandering_trader")) {
        villager.kind = Trader::WanderingTrader;
    }
    parser.villager(&head.nbt, &mut villager);
    parser.finish(head, villager)
}

pub(crate) fn spawner(command: &str, version: &str) -> Result<ParsedEntity<Spawner>, ParseError> {
    let mut parser = Parser::new(command, version)?;
    let head = match parser.head("setblock", "block_entity_data", |id| id == "spawner") {
        Ok(head) => head,
        Err(error) => return Err(parser.fail(error)),
    };
    let mut spawner = Spawner::default();
    parser.spawner(&head.nbt, &mut spawner);
    parser.finish(head, spawner)
}

/// 指令裡 NBT 以外的部分。
struct Head {
    /// 指令寫的實體、物品或方塊；只有 NBT 時是 `None`。
    id: Option<String>,
    position: Option<String>,
    selector: Option<String>,
    nbt: Node,
}

struct Parser<'a> {
    target: Target,
    src: &'a str,
    /// 位元組位置和說明。
    issues: Vec<(usize, String)>,
    notes: Vec<Notice>,
    /// 略過的執行中資料。
    skipped: Vec<String>,
    /// 正在讀的生物是從遊戲複製來的。
    copied: bool,
}

type Extra = BTreeMap<String, String>;

impl<'a> Parser<'a> {
    fn new(src: &'a str, version: &str) -> Result<Self, ParseError> {
        let fail = |message| Err(ParseError { position: None, message, more: vec![] });
        let Some(target) = Target::new(version) else { return fail(unsupported(version)) };
        let length = src.encode_utf16().count();
        if length > MAX_INPUT {
            return fail(format!("內容有 {length} 個字元，太長了；最多 {MAX_INPUT}。請確認貼上的是一條指令。"));
        }
        Ok(Self { target, src, issues: vec![], notes: vec![], skipped: vec![], copied: false })
    }

    fn issue(&mut self, at: usize, message: impl Into<String>) {
        self.issues.push((at, message.into()));
    }

    fn note(&mut self, field: impl Into<String>, code: &str, message: impl Into<String>) {
        self.notes.push(Notice { field: field.into(), code: code.into(), message: message.into() });
    }

    fn fail(mut self, error: SnbtError) -> ParseError {
        self.issue(error.at, error.message);
        self.error()
    }

    fn error(mut self) -> ParseError {
        self.issues.sort_by_key(|(at, _)| *at);
        self.issues.dedup();
        let position = |at: usize| self.src[..at].encode_utf16().count();
        let mut all = self.issues.iter().map(|(at, message)| Issue { position: position(*at), message: message.clone() });
        let first = all.next().unwrap_or(Issue { position: 0, message: String::new() });
        ParseError { position: Some(first.position), message: first.message, more: all.collect() }
    }

    fn finish<T>(mut self, head: Head, value: T) -> Result<ParsedEntity<T>, ParseError> {
        if !self.skipped.is_empty() {
            /// 列得太多反而看不到重點。
            const SHOWN: usize = 8;
            let shown = self.skipped.iter().take(SHOWN).map(String::as_str).collect::<Vec<_>>().join("、");
            let more = if self.skipped.len() > SHOWN { format!(" 等 {} 項", self.skipped.len()) } else { String::new() };
            self.note("", "runtime", format!("略過了遊戲執行中才有的資料，這些不必寫進指令：{shown}{more}。"));
        }
        if self.issues.is_empty() {
            Ok(ParsedEntity { value, position: head.position, selector: head.selector, warnings: self.notes })
        } else {
            Err(self.error())
        }
    }

    // ---------- 指令的外殼 ----------

    /// `verb` 是 `summon` 或 `setblock`；`component` 是 `/give` 裡放 NBT 的元件。
    fn head(&mut self, verb: &str, component: &str, accepts: impl Fn(&str) -> bool) -> Result<Head, SnbtError> {
        let mut reader = Reader::new(self.src, self.target.modern());
        reader.skip_space();
        let start = reader.at;
        if reader.peek() == Some('{') {
            let nbt = reader.value()?;
            end(&mut reader)?;
            return Ok(Head { id: None, position: None, selector: None, nbt });
        }
        reader.eat('/');
        let word = short_id(reader.take_while(is_id));
        if word == verb {
            reader.skip_space();
            return self.placed(&mut reader, verb, accepts);
        }
        if word != "give" {
            let message = format!("這裡只能匯入 /{verb}、/give 指令，或單獨的 NBT {{…}}。請從「{verb}」或「give」開始貼。");
            return Err(SnbtError { at: start, message });
        }
        reader.skip_space();
        let selector = read_selector(&mut reader)?.to_owned();
        reader.skip_space();
        self.given(reader.at, selector, component, accepts)
    }

    fn placed(&mut self, reader: &mut Reader, verb: &str, accepts: impl Fn(&str) -> bool) -> Result<Head, SnbtError> {
        let block = verb == "setblock";
        let mut id = None;
        if !block {
            id = Some(self.id(reader, &accepts)?);
        }
        let mut position = None;
        reader.skip_space();
        if reader.peek().is_some_and(|c| c != '{') {
            let at = reader.at;
            let mut parts = Vec::new();
            for _ in 0..3 {
                reader.skip_space();
                parts.push(reader.take_while(|c| !c.is_whitespace() && c != '{'));
            }
            let text = parts.join(" ");
            check_position(&text, block).map_err(|message| SnbtError { at, message })?;
            position = Some(text);
            reader.skip_space();
        }
        if block {
            id = Some(self.id(reader, &accepts)?);
        }
        reader.skip_space();
        let nbt = match reader.peek() {
            Some('{') => reader.value()?,
            _ => Node { value: Value::Compound(vec![]), start: reader.at, end: reader.at },
        };
        reader.skip_space();
        if block {
            let at = reader.at;
            let mode = reader.take_while(is_id);
            if !matches!(mode, "" | "replace" | "keep" | "destroy" | "strict") {
                return Err(SnbtError { at, message: format!("這裡不應該有「{mode}」。") });
            }
        }
        end(reader)?;
        Ok(Head { id, position, selector: None, nbt })
    }

    fn id(&self, reader: &mut Reader, accepts: impl Fn(&str) -> bool) -> Result<String, SnbtError> {
        let at = reader.at;
        let id = short_id(reader.take_while(is_id)).to_owned();
        if accepts(&id) {
            return Ok(id);
        }
        let message = format!("這裡只能匯入村民、流浪商人或生怪磚裡目前正在編輯的那一種，不是「{id}」。");
        Err(SnbtError { at, message })
    }

    /// 給予的物品。交給物品的匯入處理，再從元件的原文讀 NBT。
    fn given(
        &mut self, at: usize, selector: String, component: &str, accepts: impl Fn(&str) -> bool,
    ) -> Result<Head, SnbtError> {
        let mut reader = Reader::new(self.src, self.target.modern());
        reader.at = at;
        let id = self.id(&mut reader, accepts)?;
        let item = self.item_at(at, self.src.len(), "")?;
        for key in item.extra.keys().filter(|key| *key != component) {
            self.note("", "ignored", format!("物品上的「{key}」和這裡無關，已略過。"));
        }
        let own = [
            (item.count != 1, "數量"),
            (item.custom_name.is_some(), "名稱"),
            (!item.lore.is_empty(), "敘述"),
            (!item.enchantments.is_empty(), "附魔"),
            (item.glint.is_some(), "光澤"),
        ];
        let own: Vec<&str> = own.into_iter().filter(|(set, _)| *set).map(|(_, label)| label).collect();
        if !own.is_empty() {
            let message = format!("物品本身的{}已略過，這裡只讀它裡面的設定。", own.join("、"));
            self.note("", "ignored", message);
        }
        let nbt = match item.extra.get(component).and_then(Option::as_ref) {
            Some(raw) => {
                // 元件的內容是原文的一段，找得到才能指出錯誤的位置。
                let start = self.src[at..].find(raw.as_str()).map_or(at, |found| at + found);
                let mut reader = Reader::new(&self.src[..start + raw.len()], self.target.modern());
                reader.at = start;
                reader.value()?
            }
            None => Node { value: Value::Compound(vec![]), start: at, end: at },
        };
        Ok(Head { id: Some(id), position: None, selector: Some(selector), nbt })
    }

    /// 讀一段物品寫法，位置換算回整條指令。
    fn item_at(&mut self, start: usize, end: usize, path: &str) -> Result<Item, SnbtError> {
        let src = &self.src[start..end];
        match parse_item(src, &self.target.data.version) {
            Ok(parsed) => {
                let at = |field: &str| match (path, field) {
                    ("", _) => field.to_owned(),
                    (_, "") => path.to_owned(),
                    _ => format!("{path}.{field}"),
                };
                if !path.is_empty() {
                    self.notes.extend(parsed.warnings.into_iter().map(|n| Notice { field: at(&n.field), ..n }));
                }
                Ok(parsed.item)
            }
            Err(error) => {
                let byte = |utf16: usize| {
                    let mut left = utf16;
                    let found = src.char_indices().find(|(_, c)| {
                        let here = left == 0;
                        left = left.saturating_sub(c.len_utf16());
                        here
                    });
                    start + found.map_or(src.len(), |(at, _)| at)
                };
                for issue in &error.more {
                    self.issues.push((byte(issue.position), issue.message.clone()));
                }
                Err(SnbtError { at: byte(error.position.unwrap_or(0)), message: error.message })
            }
        }
    }

    // ---------- 共用的欄位 ----------

    fn raw(&self, node: &Node) -> String {
        self.src[node.start..node.end].to_owned()
    }

    /// 重複的鍵以最後一個為準。
    fn entries<'n>(&mut self, node: &'n Node) -> Vec<(&'n str, &'n Node)> {
        let Some(entries) = node.entries() else {
            self.issue(node.start, "這裡要用大括號 {…}。");
            return vec![];
        };
        let later = |at: usize, key: &str| entries[at + 1..].iter().any(|(other, _)| other.text == key);
        let last = entries.iter().enumerate().filter(|(at, (key, _))| !later(*at, &key.text));
        last.map(|(_, (key, value))| (key.text.as_str(), value)).collect()
    }

    fn number(&mut self, node: &Node) -> Option<f64> {
        let number = node.number();
        if number.is_none() {
            self.issue(node.start, "這裡應該是數字。");
        }
        number.map(rules::shorten)
    }

    /// `least` 以上的整數。
    fn whole(&mut self, node: &Node, least: i64) -> Option<u32> {
        self.number(node)?;
        let number = node.int().filter(|&number| number >= least).and_then(|number| u32::try_from(number).ok());
        if number.is_none() {
            self.issue(node.start, format!("這裡要是 {least} 以上的整數。"));
        }
        number
    }

    fn flag(&mut self, node: &Node) -> bool {
        self.number(node).is_some_and(|number| number != 0.0)
    }

    fn list<'n>(&mut self, node: &'n Node) -> &'n [Node] {
        match node.list() {
            Some(list) => list,
            None => {
                self.issue(node.start, "這裡要用中括號 […]。");
                &[]
            }
        }
    }

    /// 這個版本的 ID。拼錯或版本不同時記下問題。
    fn known(&mut self, kind: Kind, node: &Node) -> Option<String> {
        let Some(id) = node.str().map(short_id) else {
            self.issue(node.start, "這裡應該是 ID，要用文字。");
            return None;
        };
        if let Err(missing) = self.target.check(kind, id) {
            self.issue(node.start, Missing::message(missing));
            return None;
        }
        Some(id.into())
    }

    /// 名稱含有工具沒有欄位的內容時，整個放進 `extra`。
    fn name(&mut self, node: &Node, name: &mut Option<Text>, extra: &mut Extra) {
        match text::read(node, self.target.modern()) {
            Read::Text(text) => *name = Some(text),
            Read::Other => self.keep("CustomName", node, extra),
            Read::Bad(at, message) => self.issue(at, message),
        }
    }

    fn keep(&mut self, key: &str, node: &Node, extra: &mut Extra) {
        if (self.copied && RUNTIME.contains(&key)) || (USUALLY_ZERO.contains(&key) && node.number() == Some(0.0)) {
            self.skip(key);
        } else {
            extra.insert(key.into(), self.raw(node));
        }
    }

    fn skip(&mut self, key: &str) {
        if !self.skipped.iter().any(|known| known == key) {
            self.skipped.push(key.into());
        }
    }

    fn item(&mut self, node: &Node, path: &str) -> Item {
        match self.item_at(node.start, node.end, path) {
            Ok(item) => item,
            Err(SnbtError { at, message }) => {
                self.issue(at, message);
                Item::default()
            }
        }
    }

    // ---------- 村民商人 ----------

    fn villager(&mut self, node: &Node, out: &mut Villager) {
        self.copied = node.get("UUID").is_some();
        for (key, value) in self.entries(node) {
            match key {
                "id" => match value.str().map(short_id) {
                    Some("villager") => out.kind = Trader::Villager,
                    Some("wandering_trader") => out.kind = Trader::WanderingTrader,
                    _ => self.issue(value.start, "這裡只能匯入 villager 或 wandering_trader。"),
                },
                "CustomName" => self.name(value, &mut out.name, &mut out.extra),
                "CustomNameVisible" => out.name_visible = self.flag(value),
                "NoAI" => out.no_ai = self.flag(value),
                "Silent" => out.silent = self.flag(value),
                "Invulnerable" => out.invulnerable = self.flag(value),
                "VillagerData" => {
                    for (key, value) in self.entries(value) {
                        match key {
                            "profession" => {
                                out.profession = self.known(Kind::Profession, value).filter(|id| id != "none");
                            }
                            "type" => out.biome = self.known(Kind::Biome, value),
                            "level" => {
                                let level = self.whole(value, 1).unwrap_or(1);
                                out.level = level.min(MAX_LEVEL);
                                if level > MAX_LEVEL {
                                    let message = format!("村民最高 {MAX_LEVEL} 級，已經把 {level} 改成 {MAX_LEVEL}。");
                                    self.note("level", "ignored", message);
                                }
                            }
                            _ => self.note("profession", "ignored", format!("VillagerData 的「{key}」已略過。")),
                        }
                    }
                }
                "Offers" => self.offers(value, out),
                "Rotation" => match self.list(value) {
                    [yaw, pitch] if pitch.number() == Some(0.0) => out.facing = self.number(yaw),
                    _ => self.keep(key, value, &mut out.extra),
                },
                _ => self.keep(key, value, &mut out.extra),
            }
        }
        // 編譯時會自動加上，不必讓使用者看到。
        let employed = out.profession.as_deref().is_some_and(|id| id != "nitwit");
        if employed && out.level == 1 && out.extra.get("Xp").is_some_and(|raw| raw == "1") {
            out.extra.remove("Xp");
        }
    }

    fn offers(&mut self, node: &Node, out: &mut Villager) {
        let list = match node.get("Recipes") {
            Some(list) => self.list(list),
            None => &[],
        };
        // 空的清單代表不能交易，和沒有寫不同。
        if list.is_empty() {
            return self.keep("Offers", node, &mut out.extra);
        }
        for (at, node) in list.iter().enumerate() {
            let path = format!("trades.{at}");
            // 沒有寫的欄位，遊戲用這些數值。
            let mut trade = Trade { max_uses: Some(4), xp: 1, ..Trade::default() };
            for needed in ["buy", "sell"] {
                if node.entries().is_some() && node.get(needed).is_none() {
                    self.issue(node.start, format!("第 {} 筆交易少了 {needed}。", at + 1));
                }
            }
            for (key, value) in self.entries(node) {
                match key {
                    "buy" => trade.buy = self.item(value, &format!("{path}.buy")),
                    "buyB" => trade.buy_b = Some(self.item(value, &format!("{path}.buy_b"))),
                    "sell" => trade.sell = self.item(value, &format!("{path}.sell")),
                    "maxUses" => trade.max_uses = self.whole(value, 1).filter(|&uses| uses != UNLIMITED),
                    "xp" => trade.xp = self.whole(value, 0).unwrap_or(0),
                    "rewardExp" => trade.no_reward = !self.flag(value),
                    "priceMultiplier" => trade.price_multiplier = self.number(value).unwrap_or(0.0),
                    // 已經交易的次數與價錢的變動，重新召喚時要從頭算。
                    "uses" | "demand" | "specialPrice" => {
                        if value.number() != Some(0.0) {
                            self.skip(key);
                        }
                    }
                    _ => self.note(&path, "ignored", format!("交易的「{key}」沒有對應的設定，已略過。")),
                }
            }
            out.trades.push(trade);
        }
    }

    // ---------- 生怪磚 ----------

    fn spawner(&mut self, node: &Node, out: &mut Spawner) {
        let mut first = None;
        let mut potentials: &[Node] = &[];
        for (key, value) in self.entries(node) {
            match key {
                "id" if value.str().map(short_id) == Some("mob_spawner") => {}
                "id" => self.issue(value.start, "這裡只能匯入 mob_spawner。"),
                "Delay" => out.delay = self.number(value).filter(|&ticks| ticks >= 0.0).map(|ticks| ticks as u32),
                "MinSpawnDelay" => out.min_delay = self.whole(value, 0).unwrap_or(out.min_delay),
                "MaxSpawnDelay" => out.max_delay = self.whole(value, 0).unwrap_or(out.max_delay),
                "SpawnCount" => out.count = self.whole(value, 1).unwrap_or(out.count),
                "SpawnRange" => out.range = self.whole(value, 0).unwrap_or(out.range),
                "MaxNearbyEntities" => out.max_nearby = self.whole(value, 1).unwrap_or(out.max_nearby),
                "RequiredPlayerRange" => out.player_range = self.number(value).map_or(16, |range| (range as i32).max(-1)),
                "SpawnData" => first = Some(value),
                "SpawnPotentials" => potentials = self.list(value),
                "x" | "y" | "z" | "keepPacked" | "components" => self.skip(key),
                _ => self.keep(key, value, &mut out.extra),
            }
        }
        // 生成的內容以清單為準；`SpawnData` 是下一次要生成的，已經包含在裡面。
        let mut lights = Vec::new();
        if potentials.is_empty() {
            if let Some(data) = first {
                let mob = self.data(data, 1, 0, &mut lights);
                out.mobs.extend(mob);
            }
        }
        for (at, entry) in potentials.iter().enumerate() {
            let weight = entry.get("weight").map_or(Some(1), |weight| self.whole(weight, 1)).unwrap_or(1);
            match entry.get("data") {
                Some(data) => {
                    let mob = self.data(data, weight, at, &mut lights);
                    out.mobs.extend(mob);
                }
                None => self.issue(entry.start, format!("第 {} 種生物少了 data。", at + 1)),
            }
        }
        if let (Some(data), false) = (first, potentials.is_empty()) {
            // 平常是清單裡的一種；自己寫的指令才會另外指定第一次生成什麼。只比對，不重複記下問題。
            let (issues, notes) = (self.issues.len(), self.notes.len());
            let next = self.data(data, 1, 0, &mut Vec::new());
            self.issues.truncate(issues);
            self.notes.truncate(notes);
            if let Some(next) = next
                && !out.mobs.iter().any(|mob| Mob { weight: 1, ..mob.clone() } == next)
            {
                let message = format!("第一次會生成的「{}」不在清單裡，已略過；之後只會生成清單裡的生物。", next.id);
                self.note("mobs", "ignored", message);
            }
        }
        if let [only] = out.mobs.as_mut_slice() {
            only.weight = 1;
        }
        out.light = lights.first().copied().flatten();
        if lights.iter().any(|light| *light != out.light) {
            self.note("light", "ignored", "每種生物的亮度條件不同；這裡只能設定一種，已改用第一種生物的。");
        }
    }

    fn data(&mut self, node: &Node, weight: u32, at: usize, lights: &mut Vec<Option<Light>>) -> Option<Mob> {
        let mut mob = None;
        let mut light = None;
        for (key, value) in self.entries(node) {
            match key {
                "entity" if value.entries().is_some_and(<[_]>::is_empty) => {}
                "entity" => mob = Some(self.mob(value, weight, &format!("mobs.{at}."))),
                "custom_spawn_rules" => light = Some(self.light(value)),
                _ => self.note(format!("mobs.{at}"), "ignored", format!("生怪磚的「{key}」沒有對應的設定，已略過。")),
            }
        }
        if mob.is_some() {
            lights.push(light);
        }
        mob
    }

    fn light(&mut self, node: &Node) -> Light {
        let mut light = Light::default();
        for (key, value) in self.entries(node) {
            let (least, most) = match key {
                "block_light_limit" => (&mut light.block_min, &mut light.block_max),
                "sky_light_limit" => (&mut light.sky_min, &mut light.sky_max),
                _ => continue,
            };
            match light_range(value) {
                Some((a, b)) if 0 <= a && a <= b && b <= MAX_LIGHT.into() => (*least, *most) = (a as u32, b as u32),
                _ => self.issue(value.start, "亮度要在 0～15 之間，而且最低不能超過最高。"),
            }
        }
        light
    }

    fn mob(&mut self, node: &Node, weight: u32, path: &str) -> Mob {
        let mut mob = Mob { weight, ..Mob::default() };
        self.copied = node.get("UUID").is_some();
        match node.get("id") {
            Some(id) => mob.id = self.known(Kind::Mob, id).unwrap_or_default(),
            None => self.issue(node.start, "這個生物少了 id。"),
        }
        let mut health = None;
        for (key, value) in self.entries(node) {
            match key {
                "id" => {}
                "CustomName" => self.name(value, &mut mob.name, &mut mob.extra),
                "CustomNameVisible" => mob.name_visible = self.flag(value),
                "NoAI" => mob.no_ai = self.flag(value),
                "Silent" => mob.silent = self.flag(value),
                "Invulnerable" => mob.invulnerable = self.flag(value),
                "Glowing" => mob.glowing = self.flag(value),
                "PersistenceRequired" => mob.persistent = self.flag(value),
                "Health" => health = Some((self.number(value), value)),
                "attributes" | "Attributes" => self.attributes(key, value, &mut mob),
                "active_effects" => self.effects(value, &mut mob, path),
                "equipment" if self.target.modern() => {
                    for (slot, value) in self.entries(value) {
                        match rules::from_name::<EquipSlot>(slot) {
                            Some(slot) => {
                                let item = self.item(value, &format!("{path}equipment.{}", slot_name(slot)));
                                mob.equipment.insert(slot, item);
                            }
                            None => self.unknown_slot(slot, path),
                        }
                    }
                }
                "drop_chances" if self.target.modern() => {
                    for (slot, value) in self.entries(value) {
                        match rules::from_name::<EquipSlot>(slot) {
                            Some(slot) => self.chance(value, slot, &mut mob, path),
                            None => self.unknown_slot(slot, path),
                        }
                    }
                }
                "HandItems" | "ArmorItems" if !self.target.modern() => {
                    let slots: &[EquipSlot] = if key == "HandItems" { &HANDS } else { &ARMOR };
                    for (value, &slot) in self.list(value).iter().zip(slots) {
                        if value.entries().is_some_and(|entries| !entries.is_empty()) {
                            let item = self.item(value, &format!("{path}equipment.{}", slot_name(slot)));
                            mob.equipment.insert(slot, item);
                        }
                    }
                }
                "HandDropChances" | "ArmorDropChances" if !self.target.modern() => {
                    let slots: &[EquipSlot] = if key == "HandDropChances" { &HANDS } else { &ARMOR };
                    for (value, &slot) in self.list(value).iter().zip(slots) {
                        self.chance(value, slot, &mut mob, path);
                    }
                }
                "IsBaby" if matches!(mobs::baby(&mob.id), Some(Baby::Flag)) => mob.baby = self.flag(value),
                "Age" if matches!(mobs::baby(&mob.id), Some(Baby::Age)) => {
                    mob.baby = self.number(value).is_some_and(|age| age < 0.0);
                }
                _ => self.keep(key, value, &mut mob.extra),
            }
        }
        // 血量和上限相同時才是一個欄位。
        if let Some((health, value)) = health {
            if health.is_some() && mob.attributes.get("max_health") == health.as_ref() {
                mob.attributes.remove("max_health");
                mob.health = health;
            } else {
                self.keep("Health", value, &mut mob.extra);
            }
        }
        mob
    }

    fn unknown_slot(&mut self, slot: &str, path: &str) {
        self.note(format!("{path}equipment"), "ignored", format!("裝備的「{slot}」沒有對應的設定，已略過。"));
    }

    /// 原版的機率不必記下來。
    fn chance(&mut self, node: &Node, slot: EquipSlot, mob: &mut Mob, path: &str) {
        let Some(chance) = self.number(node) else { return };
        if rules::close(chance, 0.085) {
            return;
        }
        if chance > 1.0 {
            let message = "掉落機率大於 1 時，掉落的裝備不會損壞；這裡改成 1，一定會掉落。";
            self.note(format!("{path}drop_chances.{}", slot_name(slot)), "ignored", message);
        }
        mob.drop_chances.insert(slot, chance.clamp(0.0, 1.0));
    }

    fn attributes(&mut self, key: &str, node: &Node, mob: &mut Mob) {
        let new = self.target.syntax() >= Syntax::V1_21;
        let (name, base) = if new { ("id", "base") } else { ("Name", "Base") };
        let simple = (key == "attributes") == new
            && node.list().is_some_and(|list| {
                list.iter().all(|node| {
                    let known = |key: &str| key == name || key == base;
                    node.entries().is_some_and(|all| {
                        all.iter().all(|(key, value)| {
                            known(&key.text) || value.list().is_some_and(<[_]>::is_empty)
                        })
                    }) && node.get(name).is_some_and(|id| id.str().is_some())
                        && node.get(base).is_some_and(|base| base.number().is_some())
                })
            });
        // 有加成的屬性沒有對應的欄位，整份照原文保留。
        if !simple {
            return self.keep(key, node, &mut mob.extra);
        }
        for node in node.list().unwrap_or_default() {
            let (Some(id), Some(value)) = (node.get(name), node.get(base).and_then(Node::number)) else { continue };
            let short = id.str().map(short_id).unwrap_or_default();
            let short = rules::without_prefix(short).unwrap_or(short);
            match self.target.check(Kind::Attribute, short) {
                Ok(()) => {
                    mob.attributes.insert(short.into(), rules::shorten(value));
                }
                Err(missing) => self.issue(id.start, missing.message()),
            }
        }
    }

    fn effects(&mut self, node: &Node, mob: &mut Mob, path: &str) {
        for (at, node) in self.list(node).iter().enumerate() {
            let field = format!("{path}effects.{at}");
            let mut effect = Effect { level: 1, ..Effect::default() };
            for (key, value) in self.entries(node) {
                match key {
                    "id" => effect.id = self.known(Kind::Effect, value).unwrap_or_default(),
                    // 遊戲記錄成有正負號的一個位元組：-56 是 200。
                    "amplifier" => effect.level = self.number(value).map_or(1, |n| u32::from(n as i64 as u8) + 1),
                    "duration" => {
                        let ticks = self.number(value).unwrap_or(-1.0);
                        effect.duration = (ticks >= 0.0).then_some(ticks as u32);
                    }
                    "show_particles" => effect.hide_particles = !self.flag(value),
                    // 和粒子一起開關。
                    "show_icon" => {}
                    "ambient" if value.number() == Some(0.0) => {}
                    _ => self.note(&field, "ignored", format!("效果的「{key}」沒有對應的設定，已略過。")),
                }
            }
            if node.entries().is_some() && node.get("id").is_none() {
                self.issue(node.start, "這個效果少了 id。");
            }
            mob.effects.push(effect);
        }
    }
}
