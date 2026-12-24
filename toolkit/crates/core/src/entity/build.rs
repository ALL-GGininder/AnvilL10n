//! 村民商人與生怪磚：中介格式 → 指令。
//!
//! 遊戲讀實體和方塊的 NBT 時，寫錯的欄位多半只是被忽略，不會報錯。所以會讓結果和預期不同的地方，
//! 這裡要自己檢查並提醒。

use std::collections::BTreeMap;

use crate::data::{Syntax, short_id};
use crate::entity::mobs::{self, Baby};
use crate::entity::{
    Effect, EntityBuilt, EntityOptions, EquipSlot, Light, MAX_LIGHT, Mob, Spawner, Trade, Trader, Villager,
};
use crate::item::compile::{CHAT_LIMIT, COMMAND_BLOCK_LIMIT, compile, unsupported};
use crate::item::{BuildOptions, FieldError, Item, Notice, Text};
use crate::syntax::rules::{self, Kind, Missing, Target};
use crate::syntax::selector;
use crate::syntax::snbt;
use crate::syntax::text;

/// 一格最多幾個。
const MAX_STACK: u32 = 99;
/// 生怪磚用 16 位元整數記錄這些數字。
const MAX_SHORT: u32 = i16::MAX as u32;
/// 血量上限這個屬性的最大值。
const MAX_HEALTH: f64 = 1024.0;
/// 遊戲用 0～255 記錄效果的等級。
const MAX_EFFECT_LEVEL: u32 = 256;
/// 不限次數。
pub(crate) const UNLIMITED: u32 = i32::MAX as u32;
/// 原版掉落裝備的機率。1.21.4 以前一次要寫滿同一組的全部位置，沒有填的用它。
pub(crate) const DROP_CHANCE: &str = "0.085f";

pub(crate) fn villager(
    villager: &Villager, version: &str, opts: &EntityOptions,
) -> Result<EntityBuilt, Vec<FieldError>> {
    let mut builder = Builder::new(version)?;
    let id = villager.kind.id();
    let fields = builder.villager(villager);
    builder.finish(
        opts,
        false,
        |position, nbt| format!("/summon {id} {position} {nbt}"),
        |nbt| format!("{}[entity_data={nbt}]", mobs::egg_of(id)),
        id,
        fields,
    )
}

pub(crate) fn spawner(spawner: &Spawner, version: &str, opts: &EntityOptions) -> Result<EntityBuilt, Vec<FieldError>> {
    let mut builder = Builder::new(version)?;
    let fields = builder.spawner(spawner);
    let message = "給予的生怪磚，要由創造模式的管理員放置，設定才會生效；生存模式放下去是空的。";
    builder.warn("give", "op_only", message);
    builder.finish(
        opts,
        true,
        |position, nbt| format!("/setblock {position} spawner{nbt}"),
        |nbt| format!("spawner[block_entity_data={nbt}]"),
        "mob_spawner",
        fields,
    )
}

/// 檢查座標：三個數字，可以用 `~` 或 `^`。方塊的絕對座標要是整數。
pub(crate) fn check_position(position: &str, block: bool) -> Result<(), String> {
    let parts: Vec<&str> = position.split_whitespace().collect();
    if parts.len() != 3 {
        return Err("座標要有三個數字，用空白分開，例如 ~ ~1 ~ 或 100 64 -20。".into());
    }
    let carets = parts.iter().filter(|part| part.starts_with('^')).count();
    if carets != 0 && carets != 3 {
        return Err("「^」要三個一起用，不能和「~」或一般數字混用。".into());
    }
    for part in parts {
        let number = part.strip_prefix(['~', '^']);
        let relative = number.is_some();
        let number = number.unwrap_or(part);
        if relative && number.is_empty() {
            continue;
        }
        let plain = number.chars().all(|c| c.is_ascii_digit() || matches!(c, '-' | '.'));
        if !plain || number.parse::<f64>().is_err() {
            return Err(format!("「{part}」不是座標。請填數字，或用 ~ 代表目前的位置。"));
        }
        if block && !relative && number.parse::<i32>().is_err() {
            return Err(format!("方塊的座標要是整數，不能用「{part}」。"));
        }
    }
    Ok(())
}

/// 照輸出順序的欄位。
type Fields = Vec<(String, String)>;

fn compound(fields: &[(String, String)]) -> String {
    let all: Vec<String> = fields.iter().map(|(key, value)| format!("{}:{value}", snbt::key(key))).collect();
    format!("{{{}}}", all.join(","))
}

fn put(out: &mut Fields, key: &str, value: impl Into<String>) {
    out.push((key.into(), value.into()));
}

fn flag(out: &mut Fields, key: &str, on: bool) {
    if on {
        put(out, key, "1b");
    }
}

struct Builder {
    target: Target,
    errors: Vec<FieldError>,
    warnings: Vec<Notice>,
}

impl Builder {
    fn new(version: &str) -> Result<Self, Vec<FieldError>> {
        match Target::new(version) {
            Some(target) => Ok(Self { target, errors: vec![], warnings: vec![] }),
            None => Err(vec![FieldError { field: "version".into(), message: unsupported(version) }]),
        }
    }

    fn error(&mut self, field: impl Into<String>, message: impl Into<String>) {
        self.errors.push(FieldError { field: field.into(), message: message.into() });
    }

    fn warn(&mut self, field: impl Into<String>, code: &str, message: impl Into<String>) {
        self.warnings.push(Notice { field: field.into(), code: code.into(), message: message.into() });
    }

    fn finish(
        mut self,
        opts: &EntityOptions,
        block: bool,
        command: impl Fn(&str, &str) -> String,
        argument: impl Fn(&str) -> String,
        id: &str,
        fields: Fields,
    ) -> Result<EntityBuilt, Vec<FieldError>> {
        if let Err(message) = check_position(&opts.position, block) {
            self.error("position", message);
        }
        if let Err(error) = selector::check(&opts.selector, self.target) {
            self.error("selector", error.message);
        } else if opts.selector.chars().any(snbt::untypable) {
            self.untypable("selector");
        }
        let body = if fields.is_empty() { String::new() } else { compound(&fields) };
        let position = opts.position.split_whitespace().collect::<Vec<_>>().join(" ");
        let command = command(&position, &body).trim_end().to_owned();
        let mut whole = vec![("id".to_owned(), snbt::quote_id(id))];
        whole.extend(fields);
        let nbt = compound(&whole);
        let give = format!("/give {} {}", opts.selector, argument(&nbt));
        let length_utf16 = command.encode_utf16().count();
        let longest = length_utf16.max(give.encode_utf16().count());
        if longest > COMMAND_BLOCK_LIMIT {
            let message = format!(
                "指令有 {longest} 個字元，超過指令方塊的上限 {COMMAND_BLOCK_LIMIT}。請減少交易、生物或物品的設定。"
            );
            self.error("", message);
        } else if length_utf16 > CHAT_LIMIT {
            let message = format!("指令有 {length_utf16} 個字元，超過聊天欄的上限 {CHAT_LIMIT}。請貼到指令方塊執行。");
            self.warn("", "use_command_block", message);
        }
        if !self.errors.is_empty() {
            return Err(self.errors);
        }
        Ok(EntityBuilt { command, give, nbt, length_utf16, warnings: self.warnings })
    }

    // ---------- 共用的欄位 ----------

    fn untypable(&mut self, field: &str) {
        let message = "內容有聊天欄和指令方塊打不出來的字元（「§」或換行），直接貼上會出錯。請刪掉。";
        self.warn(field, "untypable", message);
    }

    /// 確認 ID 存在。這個版本沒有時也是錯誤，因為少了它就不是使用者要的東西。
    fn known(&mut self, kind: Kind, id: &str, field: &str) -> bool {
        let checked = self.target.check(kind, id).map_err(Missing::message);
        checked.map_err(|message| self.error(field, message)).is_ok()
    }

    /// 其他版本才有的只提醒並省略，拼錯才是錯誤。
    fn known_or_skipped(&mut self, kind: Kind, id: &str, field: &str) -> bool {
        match self.target.check(kind, id) {
            Ok(()) => return true,
            Err(Missing::OtherVersion(message)) => self.warn(field, "unsupported", format!("{message}已省略。")),
            Err(unknown) => self.error(field, unknown.message()),
        }
        false
    }

    fn name(&mut self, out: &mut Fields, name: Option<&Text>, visible: bool, path: &str) {
        if let Some(name) = name {
            let mut bad = Vec::new();
            text::bad_colors(name, &format!("{path}name"), &mut bad);
            for field in bad {
                self.error(field, text::BAD_COLOR);
            }
            put(out, "CustomName", text::write(name, self.target.modern()));
        }
        flag(out, "CustomNameVisible", visible);
    }

    fn extra(&mut self, out: &mut Fields, extra: &BTreeMap<String, String>, path: &str) {
        for (key, raw) in extra {
            let field = format!("{path}extra.{key}");
            if key.trim().is_empty() || key.chars().any(snbt::untypable) {
                self.error(&field, "NBT 的名稱是空的，或有打不出來的字元。");
                continue;
            }
            if out.iter().any(|(used, _)| used == key) || key == "id" {
                self.error(&field, format!("「{key}」重複了：其他欄位已經會產生它，請只留一個。"));
                continue;
            }
            let raw = raw.trim();
            match snbt::parse(raw, self.target.modern()) {
                Err(error) => {
                    let at = raw[..error.at].encode_utf16().count() + 1;
                    self.error(&field, format!("第 {at} 個字元：{}", error.message));
                }
                Ok(_) => {
                    if raw.chars().any(snbt::untypable) {
                        self.untypable(&field);
                    }
                    put(out, key, raw);
                    let message = format!("「{key}」照原文輸出，沒有核對內容；換成其他版本時不保證有效。");
                    self.warn(&field, "extra_not_checked", message);
                }
            }
        }
    }

    /// 物品的實體寫法。錯誤和提醒的欄位前面加上 `path`。
    fn stack(&mut self, item: &Item, path: &str) -> String {
        if item.id.trim().is_empty() {
            self.error(format!("{path}.id"), "還沒選物品。");
            return String::new();
        }
        if item.count > MAX_STACK {
            self.error(format!("{path}.count"), format!("一格最多 {MAX_STACK} 個。"));
            return String::new();
        }
        let at = |field: &str| if field.is_empty() { path.to_owned() } else { format!("{path}.{field}") };
        match compile(item, &self.target.data.version, &BuildOptions::default()) {
            Ok(built) => {
                // 單獨一個物品的指令多長，和這裡沒有關係。
                let kept = built.warnings.into_iter().filter(|notice| notice.code != "use_command_block");
                self.warnings.extend(kept.map(|notice| Notice { field: at(&notice.field), ..notice }));
                built.stack_snbt
            }
            Err(errors) => {
                self.errors.extend(errors.into_iter().map(|e| FieldError { field: at(&e.field), ..e }));
                String::new()
            }
        }
    }

    // ---------- 村民商人 ----------

    fn villager(&mut self, villager: &Villager) -> Fields {
        let mut out = Fields::new();
        self.name(&mut out, villager.name.as_ref(), villager.name_visible, "");
        match villager.kind {
            Trader::Villager => self.job(&mut out, villager),
            Trader::WanderingTrader => {
                if villager.profession.is_some() || villager.biome.is_some() || villager.level != 1 {
                    let message = "流浪商人沒有職業、生態域和等級，已省略。";
                    self.warn("profession", "ignored", message);
                }
            }
        }
        if villager.trades.is_empty() {
            let message = "沒有任何交易，遊戲會產生原版的隨機交易。";
            self.warn("trades", "no_trades", message);
        } else {
            let grows = villager.kind == Trader::Villager && villager.level < 5;
            let all = villager.trades.iter().enumerate();
            let list: Vec<String> = all.map(|(at, trade)| self.trade(trade, &format!("trades.{at}"), grows)).collect();
            put(&mut out, "Offers", format!("{{Recipes:[{}]}}", list.join(",")));
        }
        if let Some(facing) = villager.facing {
            if facing.is_finite() && facing.abs() <= 360.0 {
                put(&mut out, "Rotation", format!("[{}f,0f]", snbt::number(rules::shorten(facing))));
            } else {
                self.error("facing", "角度要在 -360～360 之間。");
            }
        }
        flag(&mut out, "NoAI", villager.no_ai);
        flag(&mut out, "Silent", villager.silent);
        flag(&mut out, "Invulnerable", villager.invulnerable);
        self.extra(&mut out, &villager.extra, "");
        out
    }

    fn job(&mut self, out: &mut Fields, villager: &Villager) {
        let mut data = Fields::new();
        let profession = villager.profession.as_deref().map(short_id).filter(|&id| id != "none");
        if let Some(id) = profession
            && self.known(Kind::Profession, id, "profession")
        {
            put(&mut data, "profession", snbt::quote_id(id));
        }
        if villager.level == 0 || villager.level > 5 {
            self.error("level", "等級要在 1～5 之間。");
        } else if villager.level > 1 {
            put(&mut data, "level", villager.level.to_string());
        }
        if let Some(id) = villager.biome.as_deref().map(short_id)
            && self.known(Kind::Biome, id, "biome")
        {
            put(&mut data, "type", snbt::quote_id(id));
        }
        if !data.is_empty() {
            put(out, "VillagerData", compound(&data));
        }
        match profession {
            None if !villager.trades.is_empty() && !villager.no_ai => {
                let message = "沒有職業的村民碰到工作方塊會就職，交易就會被換掉。請選一個職業，或勾選「不會動」。";
                self.warn("profession", "may_take_job", message);
            }
            // 第 1 級又沒有經驗的村民，找不到工作方塊就會失業，交易跟著消失。
            Some(id) if id != "nitwit" && villager.level == 1 && !villager.extra.contains_key("Xp") => {
                put(out, "Xp", "1");
            }
            _ => {}
        }
    }

    fn trade(&mut self, trade: &Trade, path: &str, grows: bool) -> String {
        let mut out = Fields::new();
        put(&mut out, "buy", self.cost(&trade.buy, &format!("{path}.buy")));
        if let Some(second) = &trade.buy_b {
            put(&mut out, "buyB", self.cost(second, &format!("{path}.buy_b")));
        }
        put(&mut out, "sell", self.stack(&trade.sell, &format!("{path}.sell")));
        let uses = trade.max_uses.unwrap_or(UNLIMITED);
        if uses == 0 || uses > UNLIMITED {
            self.error(format!("{path}.max_uses"), format!("次數要在 1～{UNLIMITED} 之間；不填是不限次數。"));
        }
        put(&mut out, "maxUses", uses.to_string());
        if trade.xp > UNLIMITED {
            self.error(format!("{path}.xp"), format!("數字太大，最多 {UNLIMITED}。"));
        } else if trade.xp > 0 && grows {
            let message = "村民得到足夠的經驗會升級，並加上原版的隨機交易。不想要的話，經驗請填 0，或把等級設成 5。";
            self.warn(format!("{path}.xp"), "may_level_up", message);
        }
        // 遊戲的預設是 1，所以 0 也要寫。
        if trade.xp != 1 {
            put(&mut out, "xp", trade.xp.to_string());
        }
        if trade.no_reward {
            put(&mut out, "rewardExp", "0b");
        }
        if !trade.price_multiplier.is_finite() || trade.price_multiplier.abs() > 1000.0 {
            self.error(format!("{path}.price_multiplier"), "要是一般的數字，例如 0.05。");
        } else if trade.price_multiplier != 0.0 {
            put(&mut out, "priceMultiplier", format!("{}f", snbt::number(rules::shorten(trade.price_multiplier))));
        }
        compound(&out)
    }

    /// 付出的物品。遊戲只看「有哪些元件」，會忽略「移除元件」。
    fn cost(&mut self, item: &Item, path: &str) -> String {
        for id in item.extra.iter().filter(|(_, value)| value.is_none()).map(|(id, _)| id) {
            let message = format!("付出的物品不能要求「沒有某個元件」，遊戲會忽略，所以省略了「{id}」。");
            self.warn(format!("{path}.extra.{id}"), "ignored", message);
        }
        let extra = item.extra.iter().filter(|(_, value)| value.is_some());
        let item = &Item { extra: extra.map(|(id, value)| (id.clone(), value.clone())).collect(), ..item.clone() };
        let written = self.stack(item, path);
        if let Some(base) = self.target.data.item(&item.id) {
            let most = item.max_stack_size.unwrap_or(base.max_stack_size);
            if item.count > most && item.count <= MAX_STACK {
                let message = format!("這個物品一疊最多 {most} 個，遊戲會把價錢當成 {most} 個。要更多請用第二格。");
                self.warn(format!("{path}.count"), "over_stack", message);
            }
        }
        if written.contains(",components:") {
            let message = "玩家要拿設定完全相同的物品才能交易，一般的不行。";
            self.warn(path, "exact_cost", message);
        }
        written
    }

    // ---------- 生怪磚 ----------

    fn spawner(&mut self, spawner: &Spawner) -> Fields {
        let mut out = Fields::new();
        let native = Spawner::default();
        for (field, value) in [
            ("delay", spawner.delay.unwrap_or(0)),
            ("min_delay", spawner.min_delay),
            ("max_delay", spawner.max_delay),
            ("count", spawner.count),
            ("range", spawner.range),
            ("max_nearby", spawner.max_nearby),
        ] {
            if value > MAX_SHORT {
                self.error(field, format!("數字太大，最多 {MAX_SHORT}。"));
            }
        }
        if spawner.count == 0 {
            self.error("count", "每次至少生成 1 隻。");
        }
        if spawner.max_nearby == 0 {
            self.error("max_nearby", "至少是 1，否則永遠不會生成。");
        }
        if !(-1..=i32::from(i16::MAX)).contains(&spawner.player_range) {
            self.error("player_range", format!("要在 -1～{MAX_SHORT} 之間；-1 是不限距離。"));
        } else if spawner.player_range == 0 {
            self.error("player_range", "0 格永遠不會運作。至少填 1，或填 -1 不限距離。");
        }
        if spawner.min_delay > spawner.max_delay {
            let message = "最長間隔比最短間隔還短，遊戲會一律用最短間隔。";
            self.warn("max_delay", "min_over_max", message);
        }
        if let Some(delay) = spawner.delay {
            put(&mut out, "Delay", delay.to_string());
        }
        // 遊戲只要看到前一個，就會一起讀同一組的其他數字；沒有寫的會變成 0。
        if (spawner.min_delay, spawner.max_delay, spawner.count) != (native.min_delay, native.max_delay, native.count) {
            put(&mut out, "MinSpawnDelay", spawner.min_delay.to_string());
            put(&mut out, "MaxSpawnDelay", spawner.max_delay.to_string());
            put(&mut out, "SpawnCount", spawner.count.to_string());
        }
        if (spawner.max_nearby, spawner.player_range) != (native.max_nearby, native.player_range) {
            put(&mut out, "MaxNearbyEntities", spawner.max_nearby.to_string());
            put(&mut out, "RequiredPlayerRange", spawner.player_range.to_string());
        }
        if spawner.range != native.range {
            put(&mut out, "SpawnRange", spawner.range.to_string());
        }
        let rules = spawner.light.map(|light| self.light(light)).unwrap_or_default();
        if spawner.mobs.is_empty() {
            self.error("mobs", "至少要有一種生物。");
        }
        let all = spawner.mobs.iter().enumerate();
        let data: Vec<String> =
            all.map(|(at, mob)| format!("{{entity:{}{rules}}}", self.mob(mob, &format!("mobs.{at}.")))).collect();
        if let Some(first) = data.first() {
            put(&mut out, "SpawnData", first.clone());
        }
        if data.len() > 1 {
            let list = data.iter().zip(&spawner.mobs).map(|(data, mob)| format!("{{data:{data},weight:{}}}", mob.weight));
            put(&mut out, "SpawnPotentials", format!("[{}]", list.collect::<Vec<_>>().join(",")));
        }
        self.extra(&mut out, &spawner.extra, "");
        out
    }

    fn light(&mut self, light: Light) -> String {
        let mut limit = |least: u32, most: u32, field: &str| {
            if least > most || most > MAX_LIGHT {
                self.error(format!("light.{field}_min"), format!("亮度要在 0～{MAX_LIGHT} 之間，而且最低不能超過最高。"));
            }
            // 不限制的一種不必寫。
            ((least, most) != (0, MAX_LIGHT)).then(|| format!("{field}_light_limit:[{least},{most}]"))
        };
        let block = limit(light.block_min, light.block_max, "block");
        let sky = limit(light.sky_min, light.sky_max, "sky");
        format!(",custom_spawn_rules:{{{}}}", block.into_iter().chain(sky).collect::<Vec<_>>().join(","))
    }

    fn mob(&mut self, mob: &Mob, path: &str) -> String {
        let id = short_id(&mob.id);
        let mut out = vec![("id".to_owned(), snbt::quote_id(id))];
        if mob.id.trim().is_empty() {
            self.error(format!("{path}id"), "還沒選生物。");
        } else if self.known(Kind::Mob, id, &format!("{path}id"))
            && self.target.data.item(&mobs::egg_of(id)).is_some_and(|egg| egg.experimental)
        {
            let version = &self.target.data.version;
            let message = format!("「{id}」在 {version} 還是實驗內容，建立世界時要開啟實驗功能才會生成。");
            self.warn(format!("{path}id"), "experimental", message);
        }
        if mob.weight == 0 || mob.weight > MAX_SHORT {
            self.error(format!("{path}weight"), format!("機率要在 1～{MAX_SHORT} 之間。"));
        }
        self.name(&mut out, mob.name.as_ref(), mob.name_visible, path);
        self.attributes(&mut out, mob, path);
        self.equipment(&mut out, mob, path);
        let numbered = mob.effects.iter().enumerate();
        let effects: Vec<String> = numbered
            .filter_map(|(at, e)| self.effect(e, &mob.effects[..at], &format!("{path}effects.{at}")))
            .collect();
        if !effects.is_empty() {
            put(&mut out, "active_effects", format!("[{}]", effects.join(",")));
        }
        if mob.baby {
            match mobs::baby(id) {
                Some(Baby::Flag) => put(&mut out, "IsBaby", "1b"),
                Some(Baby::Age) => put(&mut out, "Age", "-24000"),
                None => self.warn(format!("{path}baby"), "unsupported", format!("「{id}」沒有幼年，已省略。")),
            }
        }
        flag(&mut out, "NoAI", mob.no_ai);
        flag(&mut out, "Silent", mob.silent);
        flag(&mut out, "Invulnerable", mob.invulnerable);
        flag(&mut out, "Glowing", mob.glowing);
        flag(&mut out, "PersistenceRequired", mob.persistent);
        self.extra(&mut out, &mob.extra, path);
        if let Some(weapon) = mobs::weapon(id)
            && out.len() > 1
            && !mob.equipment.contains_key(&EquipSlot::Mainhand)
            && !["equipment", "HandItems"].iter().any(|key| mob.extra.contains_key(*key))
        {
            let message = format!(
                "有自訂設定的生物不會拿原版的武器，「{id}」會空手。要拿武器的話，請在主手放「{weapon}」。"
            );
            self.warn(format!("{path}equipment.mainhand"), "no_weapon", message);
        }
        compound(&out)
    }

    fn attributes(&mut self, out: &mut Fields, mob: &Mob, path: &str) {
        let mut all: Vec<(String, f64)> = Vec::new();
        if let Some(health) = mob.health {
            let field = format!("{path}health");
            if !health.is_finite() || health <= 0.0 {
                self.error(&field, "血量要大於 0。");
            } else if health > MAX_HEALTH {
                self.warn(&field, "ignored", format!("遊戲的血量上限是 {MAX_HEALTH}，超過的部分沒有作用。"));
            }
            all.push(("max_health".into(), health));
        }
        for (id, &value) in &mob.attributes {
            let field = format!("{path}attributes.{id}");
            let id = short_id(id);
            let id = rules::without_prefix(id).unwrap_or(id);
            if !value.is_finite() {
                self.error(&field, "要是一般的數字。");
            }
            if !self.known_or_skipped(Kind::Attribute, id, &field) {
                continue;
            }
            if all.iter().any(|(used, _)| used == id) {
                self.error(&field, format!("屬性「{id}」重複了，請只留一個。"));
                continue;
            }
            all.push((id.into(), value));
        }
        if all.is_empty() {
            return;
        }
        // 1.21 起改成小寫的欄位名稱。
        let (list, name, base) = if self.target.syntax() >= Syntax::V1_21 {
            ("attributes", "id", "base")
        } else {
            ("Attributes", "Name", "Base")
        };
        let written: Vec<String> = all
            .iter()
            .map(|(id, value)| {
                let id = snbt::quote_id(&self.target.attribute_name(id));
                format!("{{{name}:{id},{base}:{}}}", snbt::number(*value))
            })
            .collect();
        put(out, list, format!("[{}]", written.join(",")));
        if let Some(health) = mob.health {
            put(out, "Health", format!("{}f", snbt::number(rules::shorten(health))));
        }
    }

    fn equipment(&mut self, out: &mut Fields, mob: &Mob, path: &str) {
        let items: BTreeMap<EquipSlot, String> = mob
            .equipment
            .iter()
            .map(|(&slot, item)| (slot, self.stack(item, &format!("{path}equipment.{}", slot_name(slot)))))
            .collect();
        let mut chances: BTreeMap<EquipSlot, String> = BTreeMap::new();
        for (&slot, &chance) in &mob.drop_chances {
            if !(0.0..=1.0).contains(&chance) {
                self.error(format!("{path}drop_chances.{}", slot_name(slot)), "機率要在 0～1 之間，1 是一定掉落。");
            }
            chances.insert(slot, format!("{}f", snbt::number(rules::shorten(chance))));
        }
        if self.target.modern() {
            let map = |all: &BTreeMap<EquipSlot, String>| {
                compound(&all.iter().map(|(&slot, value)| (slot_name(slot).to_owned(), value.clone())).collect::<Fields>())
            };
            if !items.is_empty() {
                put(out, "equipment", map(&items));
            }
            if !chances.is_empty() {
                put(out, "drop_chances", map(&chances));
            }
            return;
        }
        for (key, slots, all, empty) in [
            ("HandItems", HANDS.as_slice(), &items, "{}"),
            ("ArmorItems", &ARMOR, &items, "{}"),
            ("HandDropChances", &HANDS, &chances, DROP_CHANCE),
            ("ArmorDropChances", &ARMOR, &chances, DROP_CHANCE),
        ] {
            if slots.iter().any(|slot| all.contains_key(slot)) {
                let list: Vec<&str> = slots.iter().map(|slot| all.get(slot).map_or(empty, String::as_str)).collect();
                put(out, key, format!("[{}]", list.join(",")));
            }
        }
    }

    /// `before` 是排在前面的效果。
    fn effect(&mut self, effect: &Effect, before: &[Effect], path: &str) -> Option<String> {
        let id = short_id(&effect.id);
        if id.is_empty() {
            self.error(format!("{path}.id"), "還沒選效果。");
            return None;
        }
        if before.iter().any(|other| short_id(&other.id) == id) {
            self.warn(path, "ignored", "和前面的效果相同，遊戲只會用最後一個。請只留一個。");
        }
        if effect.level == 0 || effect.level > MAX_EFFECT_LEVEL {
            self.error(format!("{path}.level"), format!("等級要在 1～{MAX_EFFECT_LEVEL} 之間。"));
        }
        match effect.duration {
            Some(0) => self.error(format!("{path}.duration"), "時間要大於 0；不填是永久。"),
            Some(ticks) if ticks > UNLIMITED => {
                self.error(format!("{path}.duration"), format!("時間太長，最多 {} 秒；不填是永久。", UNLIMITED / 20));
            }
            _ => {}
        }
        if !self.known_or_skipped(Kind::Effect, id, &format!("{path}.id")) {
            return None;
        }
        let mut out = vec![("id".to_owned(), snbt::quote_id(id))];
        if effect.level > 1 {
            put(&mut out, "amplifier", (effect.level - 1).to_string());
        }
        put(&mut out, "duration", effect.duration.map_or("-1".to_owned(), |ticks| ticks.to_string()));
        if effect.hide_particles {
            put(&mut out, "show_particles", "0b");
        }
        Some(compound(&out))
    }
}

/// 1.21.4 以前兩隻手的順序。
pub(crate) const HANDS: [EquipSlot; 2] = [EquipSlot::Mainhand, EquipSlot::Offhand];
/// 1.21.4 以前盔甲的順序，由下往上。
pub(crate) const ARMOR: [EquipSlot; 4] = [EquipSlot::Feet, EquipSlot::Legs, EquipSlot::Chest, EquipSlot::Head];

pub(crate) fn slot_name(slot: EquipSlot) -> &'static str {
    match slot {
        EquipSlot::Mainhand => "mainhand",
        EquipSlot::Offhand => "offhand",
        EquipSlot::Head => "head",
        EquipSlot::Chest => "chest",
        EquipSlot::Legs => "legs",
        EquipSlot::Feet => "feet",
    }
}

#[cfg(test)]
#[path = "entity_tests.rs"]
mod tests;
