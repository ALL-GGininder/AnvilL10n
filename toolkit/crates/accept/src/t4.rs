//! T4 的伺服器驗收：`cargo run -p accept -- T4 --server …`（docs/plans/P3-T4-村民商人與生怪磚.md）。
//!
//! 在 8 個代表版本的真正伺服器上：
//!
//! 1. 清單：每種生物都召喚得出來、每種效果都認得；有登錄表時，兩邊的內容要完全相同。
//! 2. 村民商人：用召喚指令和生怪蛋產生，讀回相符；過一段時間仍然在職、交易不變。
//! 3. 生怪磚：用放置指令和給予的寫法，讀回相符；裡面的每種生物召喚出來也相符。
//! 4. 遊戲不會報錯、結果卻不同的情形，確實像提醒說的那樣。
//!
//! 生怪磚實際生成需要玩家在附近，伺服器自動測試做不到，留給〔人〕驗收。

use std::collections::BTreeSet;
use std::path::Path;
use std::thread::sleep;
use std::time::Duration;

use anvilkit_core::data::{short_id, version_data};
use anvilkit_core::mobs::{egg_of, entity_catalog, spawnable};
use anvilkit_core::{EntityOptions, Mob, Spawner, Villager, build_spawner, build_villager, compare_nbt};

use crate::data::Fallible;
use crate::t1::{Console, load_chunk, on_servers, one};
use crate::{Outcome, Report, ensure};

const VILLAGERS: &str = include_str!("t4/villagers.json");
const SPAWNERS: &str = include_str!("t4/spawners.json");
/// 生怪磚放在這裡。
const CAGE: &str = "4 101 4";
const DISPENSER: &str = "12 101 12";
/// 遊戲加速到每秒 200 tick，等 3 秒就是 30 秒。
const FAST: &str = "tick rate 200";
const WAIT: Duration = Duration::from_secs(3);

pub fn run(args: &[String], report: &mut Report) {
    if !args.iter().any(|a| a == "--server") {
        report.check("伺服器驗收", || {
            Err("沒有執行。這一項會啟動 Minecraft 伺服器，要加上 --server。不需要伺服器的項目是 `cargo test -p anvilkit-core`。".into())
        });
        return;
    }
    let servers = args.iter().position(|a| a == "--servers").and_then(|at| args.get(at + 1)).cloned();
    on_servers(args, report, |server, version, report| {
        let registries = Path::new(&servers.clone().unwrap_or_default()).join(version).join("registries.json");
        report.check(&format!("{version} 準備場地"), || prepare(server));
        report.check(&format!("{version} 的生物與效果"), || lists(server, version, &registries));
        report.check(&format!("{version} 的村民商人"), || villagers(server, version));
        report.check(&format!("{version} 的生怪蛋"), || eggs(server, version));
        report.check(&format!("{version} 的生怪磚"), || spawners(server, version));
        report.check(&format!("{version} 過 30 秒後的村民"), || later(server, version));
    });
}

/// 四面有牆的平台，村民才不會走掉。
fn prepare(console: &mut dyn Console) -> Outcome {
    load_chunk(console)?;
    for command in [
        "fill 1 100 1 14 103 14 minecraft:barrier hollow",
        "fill 1 103 1 14 103 14 minecraft:air",
        "difficulty easy",
        "time set 6000",
        // 停住時間，讀回的內容才不會一直變。
        "tick freeze",
    ] {
        console.ask(command)?;
    }
    let answer = console.ask(&format!("execute if block 1 100 1 minecraft:barrier if loaded {CAGE}"))?.concat();
    ensure!(answer.contains("passed"), "平台沒有放好：{answer}");
    Ok("時間已停住".into())
}

// ---------- 清單 ----------

fn lists(console: &mut dyn Console, version: &str, registries: &Path) -> Outcome {
    let data = version_data(version).ok_or("沒有這個版本的資料")?;
    let catalog = entity_catalog(version, None).ok_or("沒有這個版本的清單")?;
    let mut problems = Vec::new();
    let (mut summoned, mut refused) = (0, 0);
    for id in spawnable(version) {
        // 沒有內容的物品實體會立刻消失。
        let nbt = if id == "item" { "{Item:{id:\"stone\",count:1},Tags:[\"list\"]}" } else { "{Tags:[\"list\"]}" };
        let answer = console.ask(&format!("summon minecraft:{id} 8 140 8 {nbt}"))?.join("\n");
        let experimental = data.item(&egg_of(id)).is_some_and(|egg| egg.experimental);
        match (answer.contains("Summoned new"), experimental) {
            (true, _) => summoned += 1,
            (false, true) => refused += 1,
            (false, false) => problems.push(format!("{id}：{answer}")),
        }
    }
    console.ask("kill @e[tag=list]")?;
    console.ask("summon minecraft:pig 8 101 8 {Tags:[\"effects\"],NoAI:1b}")?;
    for effect in &catalog.effects {
        let answer = console.ask(&format!("effect give @e[tag=effects,limit=1] minecraft:{} 5", effect.id))?.join("\n");
        if !answer.contains("Applied ") && !answer.contains("Unable to apply") {
            problems.push(format!("{}：{answer}", effect.id));
        }
    }
    console.ask("kill @e[tag=effects]")?;

    let mut compared = "沒有登錄表，只核對了一個方向";
    if registries.is_file() {
        compared = "和登錄表完全相同";
        let all: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(registries)?)?;
        let official = |registry: &str| -> BTreeSet<String> {
            let entries = all[format!("minecraft:{registry}")]["entries"].as_object();
            entries.into_iter().flat_map(|all| all.keys()).map(|id| short_id(id).to_owned()).collect()
        };
        for (registry, ours) in [
            ("mob_effect", &catalog.effects),
            ("villager_profession", &catalog.professions),
            ("villager_type", &catalog.biomes),
        ] {
            let ours: BTreeSet<String> = ours.iter().map(|named| named.id.to_owned()).collect();
            let differences: Vec<String> = ours.symmetric_difference(&official(registry)).cloned().collect();
            if !differences.is_empty() {
                problems.push(format!("{registry} 不同：{}", differences.join("、")));
            }
        }
        let entities = official("entity_type");
        problems.extend(spawnable(version).into_iter().filter(|id| !entities.contains(*id)).map(|id| format!("沒有 {id}")));
    }
    ensure!(problems.is_empty(), "{} 個不符：\n      {}", problems.len(), problems.join("\n      "));
    let refused = if refused > 0 { format!("（{refused} 種實驗內容照預期被拒絕）") } else { String::new() };
    Ok(format!("{summoned} 種生物{refused}、{} 種效果；{compared}", catalog.effects.len()))
}

// ---------- 讀回 ----------

/// 讀一個實體的 NBT。`tag` 是它的標籤。
fn entity(console: &mut dyn Console, tag: &str) -> Fallible<String> {
    let read = console.ask(&format!("data get entity @e[tag={tag},limit=1]"))?.join("\n");
    let found = read.split_once(" has the following entity data: ").map(|(_, nbt)| nbt.to_owned());
    found.ok_or(format!("找不到 {tag}：{read}").into())
}

/// `data get` 印出的內容沒有 `id`。
fn without_id(nbt: &str) -> String {
    match nbt.strip_prefix("{id:\"").and_then(|rest| rest.split_once('"')) {
        Some((_, rest)) => format!("{{{}", rest.trim_start_matches(',')),
        None => nbt.into(),
    }
}

fn same(expected: &str, actual: &str, version: &str) -> Fallible<()> {
    let differences = compare_nbt(expected, actual, version).map_err(|e| format!("讀不懂 {actual}：{}", e.message))?;
    ensure!(differences.is_empty(), "{}", differences.join("；"));
    Ok(())
}

fn at(position: &str) -> EntityOptions {
    EntityOptions { position: position.into(), ..EntityOptions::default() }
}

/// 標準答案的村民，各有自己的標籤。
fn cases(prefix: &str) -> Fallible<Vec<(String, Villager)>> {
    let all: Vec<Villager> = serde_json::from_str(VILLAGERS)?;
    let tagged = all.into_iter().enumerate().map(|(number, mut villager)| {
        let tag = format!("{prefix}{number}");
        villager.extra.insert("Tags".into(), format!("[\"{tag}\"]"));
        (tag, villager)
    });
    Ok(tagged.collect())
}

fn collect(problems: Vec<String>, detail: String) -> Outcome {
    ensure!(problems.is_empty(), "{} 個不符：\n      {}", problems.len(), problems.join("\n      "));
    Ok(detail)
}

fn villagers(console: &mut dyn Console, version: &str) -> Outcome {
    let mut problems = Vec::new();
    let cases = cases("shop")?;
    for (tag, villager) in &cases {
        let built = build_villager(villager, version, &at("6 101 6")).map_err(|e| format!("{tag}：{e:?}"))?;
        let answer = console.ask(&built.command[1..])?.join("\n");
        let checked = entity(console, tag).and_then(|read| same(&without_id(&built.nbt), &read, version));
        if let Err(error) = checked {
            problems.push(format!("{tag}：{error}（伺服器回覆：{answer}）"));
        }
    }
    collect(problems, format!("{} 個都相符", cases.len()))
}

/// 給予指令裡的物品：放進箱子讀回，再由發射器真的使用。
fn eggs(console: &mut dyn Console, version: &str) -> Outcome {
    let mut problems = Vec::new();
    let cases = cases("egg")?;
    console.ask("tick unfreeze")?;
    for (tag, villager) in &cases {
        let built = build_villager(villager, version, &at("~ ~ ~")).map_err(|e| format!("{tag}：{e:?}"))?;
        let argument = built.give.strip_prefix("/give @p ").ok_or("給予指令的開頭不對")?;
        let (id, nbt) = (egg_of(villager.kind.id()), &built.nbt);
        let stack = format!("{{id:\"{id}\",count:1,components:{{entity_data:{nbt}}}}}");
        let put = format!("item replace block {} container.0 with {argument}", crate::t1::CHEST);
        let mut run = || {
            one(console, version, &put, &stack)?;
            console.ask(&format!("setblock {DISPENSER} minecraft:dispenser[facing=up]"))?;
            console.ask(&format!("item replace block {DISPENSER} container.0 with {argument}"))?;
            console.ask("setblock 13 101 12 minecraft:redstone_block")?;
            sleep(Duration::from_millis(700));
            console.ask("tick freeze")?;
            let read = entity(console, tag)?;
            same(&without_id(nbt), &read, version)
        };
        if let Err(error) = run() {
            problems.push(format!("{tag}：{error}"));
        }
        for command in ["setblock 13 101 12 minecraft:air", "tick unfreeze"] {
            console.ask(command)?;
        }
        console.ask(&format!("setblock {DISPENSER} minecraft:air"))?;
    }
    console.ask("tick freeze")?;
    collect(problems, format!("{} 個都能放進箱子，也能由發射器召喚", cases.len()))
}

fn spawners(console: &mut dyn Console, version: &str) -> Outcome {
    let all: Vec<Spawner> = serde_json::from_str(SPAWNERS)?;
    let mut problems = Vec::new();
    let mut mobs = 0;
    for (number, spawner) in all.iter().enumerate() {
        let built = build_spawner(spawner, version, &at(CAGE)).map_err(|e| format!("第 {number} 個：{e:?}"))?;
        console.ask(&format!("setblock {CAGE} minecraft:air"))?;
        let answer = console.ask(&built.command[1..])?.join("\n");
        let read = console.ask(&format!("data get block {CAGE}"))?.join("\n");
        let checked = match read.split_once(" has the following block data: ") {
            Some((_, nbt)) => same(&built.nbt, nbt, version),
            None => Err(format!("沒有方塊資料，伺服器回覆：{answer}").into()),
        };
        problems.extend(checked.err().map(|error| format!("第 {number} 個（放置）：{error}")));

        let argument = built.give.strip_prefix("/give @p ").ok_or("給予指令的開頭不對")?;
        let stack = format!("{{id:\"spawner\",count:1,components:{{block_entity_data:{}}}}}", built.nbt);
        let put = format!("item replace block {} container.0 with {argument}", crate::t1::CHEST);
        let checked = one(console, version, &put, &stack);
        problems.extend(checked.err().map(|error| format!("第 {number} 個（給予）：{error}")));

        for mob in &spawner.mobs {
            mobs += 1;
            let checked = summon(console, version, mob, &format!("mob{mobs}"));
            problems.extend(checked.err().map(|error| format!("第 {number} 個的 {}：{error}", mob.id)));
        }
    }
    collect(problems, format!("{} 個的放置與給予都相符，{mobs} 隻生物召喚後也相符", all.len()))
}

/// 生怪磚裡的生物，用召喚指令產生後讀回。
fn summon(console: &mut dyn Console, version: &str, mob: &Mob, tag: &str) -> Fallible<()> {
    let mut mob = mob.clone();
    mob.extra.insert("Tags".into(), format!("[\"{tag}\"]"));
    let spawner = Spawner { mobs: vec![mob.clone()], ..Spawner::default() };
    let built = build_spawner(&spawner, version, &EntityOptions::default()).map_err(|e| format!("{e:?}"))?;
    let nbt = built.nbt.strip_prefix("{id:\"mob_spawner\",SpawnData:{entity:").and_then(|rest| rest.strip_suffix("}}"));
    let nbt = without_id(nbt.ok_or("生怪磚的寫法和預期不同")?);
    let answer = console.ask(&format!("summon minecraft:{} 9 101 9 {nbt}", short_id(&mob.id)))?.join("\n");
    let read = entity(console, tag).map_err(|error| format!("{error}（伺服器回覆：{answer}）"))?;
    same(&nbt, &read, version)
}

// ---------- 時間經過以後 ----------

/// 遊戲不會報錯的情形，只能看結果。
fn later(console: &mut dyn Console, version: &str) -> Outcome {
    const REMOVES: &str = "count:1,components:{\"!lore\":{},max_stack_size:5}";
    const TRADE: &str = "buy:{id:\"emerald\",count:1},sell:{id:\"bread\",count:1},maxUses:9,xp:0";
    let job = "VillagerData:{profession:\"librarian\"}";
    for (tag, nbt) in [
        // 沒有補上 Xp 的第 1 級村民。
        ("idle", format!("{job},Offers:{{Recipes:[{{{TRADE}}}]}}")),
        // 付出的物品「移除元件」。
        ("removes", format!("{job},Xp:1,Offers:{{Recipes:[{{{}}}]}}", TRADE.replacen("count:1", REMOVES, 1))),
        ("random", format!("{job},Xp:1")),
    ] {
        console.ask(&format!("summon minecraft:villager 10 101 10 {{Tags:[\"{tag}\"],{nbt}}}"))?;
    }
    // 前面測試的殭屍和 TNT 會傷害村民。
    console.ask("kill @e[type=!villager,type=!wandering_trader]")?;
    let mut read = |tag: &str| entity(console, tag);
    let (removes, random) = (read("removes")?, read("random")?);
    ensure!(
        removes.contains("maxUses: 9") && !removes.contains("!lore") && !removes.contains("!minecraft:lore"),
        "付出的物品要求移除元件時，遊戲沒有單純忽略那一項：{removes}"
    );
    // 26.x 等到玩家打開交易視窗才產生，所以只確認沒有變成「不能交易」。
    ensure!(!random.contains("Recipes: []"), "沒有填交易時，變成不能交易：{random}");

    // 同一種效果寫兩次，只有最後一個有用。
    let effects = "active_effects:[{id:\"speed\",amplifier:1,duration:-1},{id:\"speed\",amplifier:4,duration:-1}]";
    console.ask(&format!("summon minecraft:pig 8 101 8 {{Tags:[\"twice\"],NoAI:1b,{effects}}}"))?;
    let twice = entity(console, "twice")?;
    ensure!(
        twice.matches("minecraft:speed").count() == 1 && twice.contains("amplifier: 4b"),
        "同一種效果寫兩次時，遊戲沒有只用最後一個：{twice}"
    );
    console.ask("kill @e[tag=twice]")?;

    for command in ["tick unfreeze", FAST] {
        console.ask(command)?;
    }
    sleep(WAIT);
    for command in ["tick rate 20", "tick freeze"] {
        console.ask(command)?;
    }
    let idle = entity(console, "idle")?;
    ensure!(idle.contains("minecraft:none"), "沒有補上 Xp 的村民沒有失業：{idle}");

    let mut problems = Vec::new();
    let cases = cases("shop")?;
    for (tag, villager) in &cases {
        // 位置、面向會變，只看職業和交易。
        let kept = Villager {
            kind: villager.kind,
            profession: villager.profession.clone(),
            biome: villager.biome.clone(),
            level: villager.level,
            trades: villager.trades.clone(),
            ..Villager::default()
        };
        let built = build_villager(&kept, version, &EntityOptions::default()).map_err(|e| format!("{tag}：{e:?}"))?;
        let checked = entity(console, tag).and_then(|read| same(&without_id(&built.nbt), &read, version));
        problems.extend(checked.err().map(|error| format!("{tag}：{error}")));
    }
    collect(problems, format!("{} 個都還在職、交易不變；沒有補 Xp 的會失業，付出的物品會忽略「移除元件」", cases.len()))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::data::KEEP;

    /// 只會記住召喚和放置的內容。
    struct Fake {
        entities: HashMap<String, String>,
        block: String,
        chest: String,
        change: fn(String) -> String,
        version: &'static str,
    }

    impl Fake {
        fn new(version: &'static str, change: fn(String) -> String) -> Self {
            Self { entities: HashMap::new(), block: String::new(), chest: String::new(), change, version }
        }
    }

    impl Console for Fake {
        fn ask(&mut self, command: &str) -> Fallible<Vec<String>> {
            let answer = if let Some(nbt) = command.strip_prefix("summon").and_then(|rest| rest.find('{').map(|at| &rest[at..])) {
                let tag = nbt.split_once("Tags:[\"").and_then(|(_, rest)| rest.split_once('"')).unwrap().0;
                self.entities.insert(tag.into(), (self.change)(nbt.into()));
                "Summoned new thing".into()
            } else if let Some(rest) = command.strip_prefix("data get entity @e[tag=") {
                match self.entities.get(rest.split_once(',').unwrap().0) {
                    Some(nbt) => format!("X has the following entity data: {nbt}"),
                    None => "No entity was found".into(),
                }
            } else if command.starts_with("setblock") && command.contains("spawner{") {
                self.block = (self.change)(command[command.find('{').unwrap()..].into());
                "Changed the block".into()
            } else if command.starts_with("data get block 0 100 0") {
                format!("0, 100, 0 has the following block data: {}", self.chest)
            } else if command.starts_with("data get block") {
                format!("4, 101, 4 has the following block data: {{id:\"minecraft:mob_spawner\",{}", &self.block[1..])
            } else if let Some((_, item)) = command.split_once("container.0 with ") {
                let item = anvilkit_core::parse_item(item, self.version).map_err(|e| e.message)?.item;
                self.chest = anvilkit_core::build_item(&item, self.version, &Default::default()).unwrap().stack_snbt;
                "Replaced a slot".into()
            } else {
                "Applied effect".into()
            };
            Ok(vec![answer])
        }
    }

    #[test]
    fn read_back_passes_only_when_everything_matches() {
        for version in KEEP {
            let mut fake = Fake::new(version, |nbt| nbt);
            villagers(&mut fake, version).unwrap();
            spawners(&mut fake, version).unwrap();
        }
        let mut lossy = Fake::new("26.4.1", |nbt| nbt.replace("maxUses:12", "maxUses:4").replace("Glowing:1b,", ""));
        let error = villagers(&mut lossy, "26.4.1").unwrap_err().to_string();
        assert!(error.starts_with("1 個不符") && error.contains("maxUses"), "{error}");
        let error = spawners(&mut lossy, "26.4.1").unwrap_err().to_string();
        assert!(error.starts_with("2 個不符") && error.contains("Glowing"), "{error}");
    }

    #[test]
    fn unknown_mobs_are_reported() {
        struct Refuses;
        impl Console for Refuses {
            fn ask(&mut self, command: &str) -> Fallible<Vec<String>> {
                let ok = !command.contains(":creaking ") && !command.contains(":speed ");
                Ok(vec![match command.split(' ').next() {
                    Some("summon") if ok => "Summoned new X".into(),
                    Some("effect") if ok => "Applied effect X".into(),
                    _ => "Can't find element".into(),
                }])
            }
        }
        let error = lists(&mut Refuses, "26.4.1", Path::new("")).unwrap_err().to_string();
        assert!(error.starts_with("2 個不符") && error.contains("creaking") && error.contains("speed"), "{error}");
        // 1.21.3 的嘎枝是實驗內容，本來就會被拒絕。
        assert!(lists(&mut Refuses, "1.21.3", Path::new("")).unwrap_err().to_string().starts_with("1 個不符"));
    }
}
