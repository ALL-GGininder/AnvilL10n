//! 村民商人與生怪磚：輸出、匯入，以及會讓結果和預期不同的地方。

use super::*;
use crate::data::VERSIONS;
use crate::entity::{build_spawner, build_villager, parse_spawner, parse_villager};

fn item(id: &str, count: u32) -> Item {
    Item { id: id.into(), count, ..Item::default() }
}

fn text(text: &str) -> Text {
    Text { text: text.into(), ..Text::default() }
}

fn trade(buy: Item, sell: Item) -> Trade {
    Trade { buy, sell, ..Trade::default() }
}

fn shop() -> Villager {
    Villager {
        profession: Some("librarian".into()),
        trades: vec![trade(item("emerald", 5), item("diamond", 1))],
        ..Villager::default()
    }
}

fn mob(id: &str) -> Mob {
    Mob { id: id.into(), weight: 1, ..Mob::default() }
}

fn cage(mobs: Vec<Mob>) -> Spawner {
    Spawner { mobs, ..Spawner::default() }
}

fn villager_of(villager: &Villager, version: &str) -> EntityBuilt {
    build_villager(villager, version, &EntityOptions::default()).unwrap_or_else(|e| panic!("{version}：{e:?}"))
}

fn spawner_of(spawner: &Spawner, version: &str) -> EntityBuilt {
    build_spawner(spawner, version, &EntityOptions::default()).unwrap_or_else(|e| panic!("{version}：{e:?}"))
}

fn codes(built: &EntityBuilt) -> Vec<(&str, &str)> {
    built.warnings.iter().map(|n| (n.field.as_str(), n.code.as_str())).collect()
}

fn villager_errors(villager: &Villager) -> Vec<String> {
    let errors = build_villager(villager, "26.4.1", &EntityOptions::default()).unwrap_err();
    errors.into_iter().map(|e| e.field).collect()
}

fn spawner_errors(spawner: &Spawner) -> Vec<String> {
    let errors = build_spawner(spawner, "26.4.1", &EntityOptions::default()).unwrap_err();
    errors.into_iter().map(|e| e.field).collect()
}

/// 每個欄位都有填的村民。
fn full_villager() -> Villager {
    let mut book = item("enchanted_book", 1);
    book.enchantments.insert("mending".into(), 1);
    let mut paper = item("paper", 3);
    paper.custom_name = Some(Text { italic: Some(false), color: Some("gold".into()), ..text("會員\"卡\"") });
    Villager {
        name: Some(Text { color: Some("#FFAA00".into()), bold: Some(true), ..text("老王的店") }),
        name_visible: true,
        profession: Some("cleric".into()),
        biome: Some("swamp".into()),
        level: 5,
        trades: vec![
            Trade { buy_b: Some(item("book", 1)), max_uses: Some(12), xp: 5, ..trade(item("emerald", 64), book) },
            Trade { no_reward: true, price_multiplier: 0.05, ..trade(paper, item("golden_apple", 2)) },
        ],
        facing: Some(-90.0),
        no_ai: true,
        silent: true,
        invulnerable: true,
        extra: [("Tags".to_owned(), "[\"shop\"]".to_owned())].into(),
        ..Villager::default()
    }
}

/// 每個欄位都有填的生怪磚。
fn full_spawner() -> Spawner {
    let mut sword = item("iron_sword", 1);
    sword.enchantments.insert("sharpness".into(), 3);
    let knight = Mob {
        weight: 3,
        name: Some(Text { color: Some("red".into()), ..text("守衛") }),
        name_visible: true,
        health: Some(40.0),
        attributes: [("movement_speed".to_owned(), 0.35), ("attack_damage".to_owned(), 6.0)].into(),
        equipment: [(EquipSlot::Mainhand, sword), (EquipSlot::Head, item("diamond_helmet", 1))].into(),
        drop_chances: [(EquipSlot::Mainhand, 0.0), (EquipSlot::Feet, 1.0)].into(),
        effects: vec![
            Effect { id: "speed".into(), level: 2, duration: None, hide_particles: true },
            Effect { id: "fire_resistance".into(), level: 1, duration: Some(600), hide_particles: false },
            Effect { id: "resistance".into(), level: 200, duration: None, hide_particles: false },
        ],
        baby: true,
        no_ai: true,
        silent: true,
        invulnerable: true,
        glowing: true,
        persistent: true,
        extra: [("Tags".to_owned(), "[\"guard\"]".to_owned())].into(),
        ..mob("zombie")
    };
    Spawner {
        mobs: vec![knight, Mob { baby: true, ..mob("cow") }, mob("creeper")],
        delay: Some(0),
        min_delay: 40,
        max_delay: 100,
        count: 2,
        range: 8,
        max_nearby: 20,
        player_range: -1,
        light: Some(Light { block_min: 0, block_max: 7, sky_min: 0, sky_max: 15 }),
        extra: BTreeMap::new(),
    }
}

#[test]
fn a_simple_shop_is_one_short_command() {
    let built = villager_of(&shop(), "26.4.1");
    assert_eq!(
        built.command,
        "/summon villager ~ ~1 ~ {VillagerData:{profession:\"librarian\"},Xp:1,Offers:{Recipes:[\
         {buy:{id:\"emerald\",count:5},sell:{id:\"diamond\",count:1},maxUses:2147483647,xp:0}]}}"
    );
    assert_eq!(built.length_utf16, built.command.len());
    assert!(built.nbt.starts_with("{id:\"villager\",VillagerData:"), "{}", built.nbt);
    assert_eq!(built.give, format!("/give @p villager_spawn_egg[entity_data={}]", built.nbt));
    assert!(built.warnings.is_empty(), "{:?}", built.warnings);
}

#[test]
fn a_simple_spawner_is_one_short_command() {
    let built = spawner_of(&cage(vec![mob("minecraft:zombie")]), "1.20.6");
    assert_eq!(built.command, "/setblock ~ ~1 ~ spawner{SpawnData:{entity:{id:\"zombie\"}}}");
    assert_eq!(
        built.give,
        "/give @p spawner[block_entity_data={id:\"mob_spawner\",SpawnData:{entity:{id:\"zombie\"}}}]"
    );
    assert_eq!(codes(&built), [("give", "op_only")]);
}

#[test]
fn names_follow_the_version() {
    let named = Villager { name: Some(Text { color: Some("red".into()), ..text("A") }), ..shop() };
    assert!(villager_of(&named, "1.21.4").command.contains(r#"CustomName:'{"text":"A","color":"red"}'"#));
    assert!(villager_of(&named, "1.21.5").command.contains(r#"CustomName:{text:"A",color:"red"}"#));
}

#[test]
fn equipment_and_attributes_follow_the_version() {
    let guard = Mob {
        health: Some(40.0),
        equipment: [(EquipSlot::Mainhand, item("bow", 1)), (EquipSlot::Head, item("iron_helmet", 1))].into(),
        drop_chances: [(EquipSlot::Offhand, 0.0)].into(),
        ..mob("skeleton")
    };
    let entity = |version: &str| spawner_of(&cage(vec![guard.clone()]), version).nbt;
    let hands = "HandItems:[{id:\"bow\",count:1},{}],ArmorItems:[{},{},{},{id:\"iron_helmet\",count:1}],\
                 HandDropChances:[0.085f,0f]";
    let old = entity("1.20.6");
    assert!(old.contains("Attributes:[{Name:\"generic.max_health\",Base:40}],Health:40f"), "{old}");
    assert!(old.contains(hands), "{old}");
    assert!(entity("1.21.1").contains("attributes:[{id:\"generic.max_health\",base:40}]"));
    let middle = entity("1.21.4");
    assert!(middle.contains("attributes:[{id:\"max_health\",base:40}]") && middle.contains(hands), "{middle}");
    let new = entity("1.21.5");
    assert!(new.contains("equipment:{mainhand:{id:\"bow\",count:1},head:{id:\"iron_helmet\",count:1}}"), "{new}");
    assert!(new.contains("drop_chances:{offhand:0f}"), "{new}");
}

#[test]
fn everything_reads_back_in_every_version() {
    for info in VERSIONS {
        let version = info.version;
        for villager in [shop(), full_villager(), Villager { kind: Trader::WanderingTrader, profession: None, ..shop() }] {
            let built = villager_of(&villager, version);
            for command in [&built.command, &built.give, &built.nbt] {
                let parsed = parse_villager(command, version).unwrap_or_else(|e| panic!("{version}：{e:?}\n{command}"));
                assert_eq!(parsed.value, villager, "{version}\n{command}");
            }
            assert_eq!(parse_villager(&built.command, version).unwrap().position.as_deref(), Some("~ ~1 ~"));
            assert_eq!(parse_villager(&built.give, version).unwrap().selector.as_deref(), Some("@p"));
        }
        for spawner in [cage(vec![mob("pig")]), full_spawner()] {
            let built = spawner_of(&spawner, version);
            for command in [&built.command, &built.give, &built.nbt] {
                let parsed = parse_spawner(command, version).unwrap_or_else(|e| panic!("{version}：{e:?}\n{command}"));
                assert_eq!(parsed.value, spawner, "{version}\n{command}");
            }
        }
    }
}

#[test]
fn json_form_round_trips() {
    for villager in [shop(), full_villager()] {
        let json = serde_json::to_string(&villager).unwrap();
        assert_eq!(serde_json::from_str::<Villager>(&json).unwrap(), villager, "{json}");
    }
    for spawner in [cage(vec![mob("pig")]), full_spawner()] {
        let json = serde_json::to_string(&spawner).unwrap();
        assert_eq!(serde_json::from_str::<Spawner>(&json).unwrap(), spawner, "{json}");
    }
    assert_eq!(serde_json::to_string(&cage(vec![mob("pig")])).unwrap(), r#"{"mobs":[{"id":"pig"}]}"#);
    let error = serde_json::from_str::<Villager>(r#"{"trade":[]}"#).unwrap_err();
    assert!(error.to_string().contains("trade"));
}

// ---------- 遊戲不會報錯、結果卻不對的地方 ----------

#[test]
fn a_cost_cannot_remove_components() {
    let mut cost = item("diamond_sword", 1);
    cost.extra.insert("attribute_modifiers".into(), None);
    let villager = Villager { trades: vec![trade(cost.clone(), item("emerald", 1))], ..shop() };
    let built = villager_of(&villager, "26.4.1");
    assert_eq!(codes(&built), [("trades.0.buy.extra.attribute_modifiers", "ignored")]);
    assert!(built.command.contains("{buy:{id:\"diamond_sword\",count:1},"), "{}", built.command);
    let sells = Villager { trades: vec![trade(item("emerald", 1), cost)], ..shop() };
    assert!(villager_of(&sells, "26.4.1").command.contains("\"!attribute_modifiers\":{}"));
}

#[test]
fn a_new_villager_keeps_its_job() {
    let has_xp = |villager: &Villager| villager_of(villager, "26.4.1").command.contains(",Xp:1,");
    assert!(has_xp(&shop()));
    assert!(!has_xp(&Villager { level: 2, ..shop() }));
    assert!(!has_xp(&Villager { profession: Some("nitwit".into()), ..shop() }));
    assert!(!has_xp(&Villager { profession: Some("none".into()), ..shop() }));
    let own = Villager { extra: [("Xp".to_owned(), "9".to_owned())].into(), ..shop() };
    assert!(!has_xp(&own) && villager_of(&own, "26.4.1").command.contains("Xp:9"));
}

#[test]
fn surprising_villagers_are_pointed_out() {
    let jobless = Villager { profession: None, ..shop() };
    assert_eq!(codes(&villager_of(&jobless, "26.4.1")), [("profession", "may_take_job")]);
    assert_eq!(codes(&villager_of(&Villager { no_ai: true, ..jobless }, "26.4.1")), []);
    assert_eq!(codes(&villager_of(&Villager { trades: vec![], ..shop() }, "26.4.1")), [("trades", "no_trades")]);
    let grows = |level, kind| {
        let xp = Trade { xp: 2, ..trade(item("emerald", 1), item("bread", 1)) };
        let villager = Villager { level, kind, profession: shop().profession, trades: vec![xp], ..Villager::default() };
        villager_of(&villager, "26.4.1").warnings.iter().any(|n| n.code == "may_level_up")
    };
    assert!(grows(1, Trader::Villager) && !grows(5, Trader::Villager) && !grows(1, Trader::WanderingTrader));
    let wandering = Villager { kind: Trader::WanderingTrader, ..shop() };
    let built = villager_of(&wandering, "26.4.1");
    assert_eq!(codes(&built), [("profession", "ignored")]);
    assert!(!built.command.contains("VillagerData") && !built.command.contains("Xp"), "{}", built.command);
}

#[test]
fn surprising_costs_are_pointed_out() {
    let mut named = item("paper", 1);
    named.custom_name = Some(text("票"));
    let villager = Villager {
        trades: vec![trade(item("ender_pearl", 20), item("apple", 1)), trade(named, item("apple", 1))],
        ..shop()
    };
    let built = villager_of(&villager, "26.4.1");
    assert_eq!(codes(&built)[..2], [("trades.0.buy.count", "over_stack"), ("trades.1.buy", "exact_cost")]);
}

#[test]
fn customised_mobs_lose_their_weapon() {
    let warns = |mob: Mob| spawner_of(&cage(vec![mob]), "26.4.1").warnings.iter().any(|n| n.code == "no_weapon");
    assert!(!warns(mob("skeleton")), "只有 ID 時遊戲會給弓");
    assert!(warns(Mob { health: Some(30.0), ..mob("skeleton") }));
    assert!(!warns(Mob { health: Some(30.0), ..mob("zombie") }));
    let armed = Mob { equipment: [(EquipSlot::Mainhand, item("bow", 1))].into(), ..mob("skeleton") };
    assert!(!warns(armed));
}

#[test]
fn numbers_that_the_game_reads_together_are_written_together() {
    let slow = spawner_of(&Spawner { max_delay: 900, ..cage(vec![mob("pig")]) }, "26.4.1").command;
    assert!(slow.contains("MinSpawnDelay:200,MaxSpawnDelay:900,SpawnCount:4,"), "{slow}");
    let far = spawner_of(&Spawner { player_range: 32, ..cage(vec![mob("pig")]) }, "26.4.1").command;
    assert!(far.contains("MaxNearbyEntities:6,RequiredPlayerRange:32,"), "{far}");
    let odd = spawner_of(&Spawner { max_delay: 100, ..cage(vec![mob("pig")]) }, "26.4.1");
    assert!(codes(&odd).contains(&("max_delay", "min_over_max")));
}

#[test]
fn light_is_written_only_where_it_is_limited() {
    let written = |light| {
        let built = spawner_of(&Spawner { light: Some(light), ..cage(vec![mob("pig")]) }, "26.4.1").command;
        built.split_once(",custom_spawn_rules:").unwrap().1.to_owned()
    };
    assert_eq!(written(Light::default()), "{}}}");
    assert_eq!(written(Light { block_max: 7, ..Light::default() }), "{block_light_limit:[0,7]}}}");
    assert_eq!(written(Light { sky_min: 5, sky_max: 5, ..Light::default() }), "{sky_light_limit:[5,5]}}}");
}

#[test]
fn several_mobs_have_weights() {
    let built = spawner_of(&cage(vec![Mob { weight: 3, ..mob("pig") }, mob("cow")]), "26.4.1").command;
    assert!(
        built.ends_with(
            "{SpawnData:{entity:{id:\"pig\"}},SpawnPotentials:[{data:{entity:{id:\"pig\"}},weight:3},\
             {data:{entity:{id:\"cow\"}},weight:1}]}"
        ),
        "{built}"
    );
}

// ---------- 錯誤 ----------

#[test]
fn every_mistake_is_listed_at_once() {
    let mut bad = item("diamond_sward", 1);
    bad.count = 0;
    let villager = Villager {
        name: Some(Text { color: Some("rad".into()), ..text("x") }),
        profession: Some("libarian".into()),
        biome: Some("dessert".into()),
        level: 6,
        trades: vec![Trade { max_uses: Some(0), ..trade(bad, item("", 1)) }, trade(item("dirt", 100), item("dirt", 1))],
        facing: Some(f64::NAN),
        extra: [("Tags".to_owned(), "[".to_owned())].into(),
        ..Villager::default()
    };
    let expected = [
        "name.color",
        "profession",
        "level",
        "biome",
        "trades.0.buy.id",
        "trades.0.buy.count",
        "trades.0.sell.id",
        "trades.0.max_uses",
        "trades.1.buy.count",
        "facing",
        "extra.Tags",
    ];
    assert_eq!(villager_errors(&villager), expected);
}

#[test]
fn spawner_mistakes_are_listed_at_once() {
    assert_eq!(spawner_errors(&Spawner::default()), ["mobs"]);
    let wrong = Mob {
        id: "zombi".into(),
        weight: 0,
        health: Some(0.0),
        attributes: [("generic.speeed".to_owned(), 1.0)].into(),
        equipment: [(EquipSlot::Head, item("iron_helmat", 1))].into(),
        drop_chances: [(EquipSlot::Head, 1.5)].into(),
        effects: vec![Effect { id: "sped".into(), level: 300, duration: Some(0), hide_particles: false }],
        ..mob("")
    };
    let spawner = Spawner {
        count: 0,
        max_nearby: 0,
        player_range: 0,
        light: Some(Light { block_min: 9, block_max: 3, ..Light::default() }),
        ..cage(vec![wrong])
    };
    let expected = [
        "count",
        "max_nearby",
        "player_range",
        "light.block_min",
        "mobs.0.id",
        "mobs.0.weight",
        "mobs.0.health",
        "mobs.0.attributes.generic.speeed",
        "mobs.0.equipment.head.id",
        "mobs.0.drop_chances.head",
        "mobs.0.effects.0.level",
        "mobs.0.effects.0.duration",
        "mobs.0.effects.0.id",
    ];
    assert_eq!(spawner_errors(&spawner), expected);
}

#[test]
fn mobs_and_effects_must_exist_in_the_version() {
    let errors = |mob: Mob, version| build_spawner(&cage(vec![mob]), version, &EntityOptions::default()).unwrap_err();
    let message = &errors(mob("creaking"), "1.21.1")[0].message;
    assert!(message.contains("1.21.1 沒有「creaking」這個生物") && message.contains("才有"), "{message}");
    assert!(errors(mob("skeletn"), "26.4.1")[0].message.contains("是不是「skeleton」"));
    let cold = Mob {
        effects: vec![Effect { id: "freezing".into(), level: 1, ..Effect::default() }],
        ..mob("zombie")
    };
    let built = spawner_of(&cage(vec![cold]), "26.3");
    assert!(codes(&built).contains(&("mobs.0.effects.0.id", "unsupported")));
    assert!(!built.command.contains("active_effects"));
    // 沒有生怪蛋的也可以生成。
    spawner_of(&cage(vec![mob("tnt"), mob("experience_orb")]), "1.20.5");
}

#[test]
fn settings_the_game_ignores_are_pointed_out() {
    let speed = |id: &str, level| Effect { id: id.into(), level, ..Effect::default() };
    let twice = Mob {
        health: Some(99999.0),
        effects: vec![speed("speed", 1), speed("poison", 1), speed("minecraft:speed", 3)],
        ..mob("cow")
    };
    let built = spawner_of(&cage(vec![twice]), "26.4.1");
    let ignored: Vec<_> = codes(&built).into_iter().filter(|(_, code)| *code == "ignored").collect();
    assert_eq!(ignored, [("mobs.0.health", "ignored"), ("mobs.0.effects.2", "ignored")]);
}

#[test]
fn positions_are_checked() {
    for good in ["~ ~1 ~", "~ ~ ~", "^ ^ ^2", "100 64 -20", " 1  2   3 ", "~0.5 ~ ~-.5"] {
        assert_eq!(check_position(good, true), Ok(()), "{good}");
    }
    for bad in ["", "1 2", "1 2 3 4", "~ ^ ~", "a b c", "~x ~ ~", "1e5 0 0", "NaN 0 0"] {
        assert!(check_position(bad, false).is_err(), "{bad}");
    }
    assert!(check_position("0.5 64 0.5", true).is_err());
    assert!(check_position("0.5 64 0.5", false).is_ok());
    let opts = EntityOptions { position: "1 2".into(), selector: "@q".into() };
    let errors = build_villager(&shop(), "26.4.1", &opts).unwrap_err();
    assert_eq!(errors.iter().map(|e| e.field.as_str()).collect::<Vec<_>>(), ["position", "selector"]);
}

#[test]
fn too_long_commands_are_refused() {
    let long = Villager { trades: vec![shop().trades[0].clone(); 400], ..shop() };
    assert_eq!(villager_errors(&long), [""]);
    let middle = Villager { trades: vec![shop().trades[0].clone(); 5], ..shop() };
    assert_eq!(codes(&villager_of(&middle, "26.4.1")), [("", "use_command_block")]);
}

// ---------- 匯入 ----------

#[test]
fn copied_game_data_is_cleaned_up() {
    let copied = "{Pos:[1.5d,64.0d,2.5d],Motion:[0.0d,0.0d,0.0d],UUID:[I;1,2,3,4],Brain:{memories:{}},Air:300s,\
                  VillagerData:{type:\"minecraft:plains\",profession:\"minecraft:farmer\",level:1},Xp:1,NoAI:0b,\
                  Offers:{Recipes:[{buy:{id:\"minecraft:emerald\",count:1},sell:{id:\"minecraft:bread\",count:6},\
                  uses:3,maxUses:16,xp:1,rewardExp:1b,priceMultiplier:0.05f,specialPrice:0,demand:0}]},Tags:[\"a\"]}";
    let parsed = parse_villager(copied, "26.4.1").unwrap();
    let expected = Villager {
        profession: Some("farmer".into()),
        biome: Some("plains".into()),
        trades: vec![Trade {
            max_uses: Some(16),
            xp: 1,
            price_multiplier: 0.05,
            ..trade(item("emerald", 1), item("bread", 6))
        }],
        extra: [("Tags".to_owned(), "[\"a\"]".to_owned())].into(),
        ..Villager::default()
    };
    // 物品的匯入保留原本的 `minecraft:` 與否，所以比對指令。
    assert_eq!(villager_of(&parsed.value, "26.4.1").command, villager_of(&expected, "26.4.1").command);
    assert_eq!(parsed.warnings.iter().map(|n| n.code.as_str()).collect::<Vec<_>>(), ["runtime"]);
    assert!(parsed.warnings[0].message.ends_with("：Pos、Motion、UUID、Brain、Air、uses。"), "{:?}", parsed.warnings);
}

#[test]
fn data_written_on_purpose_is_kept() {
    // 沒有 UUID 的不是從遊戲複製的，內容都是自己寫的。
    let extra = [("Fire", "200s"), ("Air", "300s"), ("Motion", "[0.0d,1.0d,0.0d]"), ("AbsorptionAmount", "4f")];
    let extra: std::collections::BTreeMap<String, String> = extra.map(|(key, value)| (key.to_owned(), value.to_owned())).into();
    let villager = Villager { extra: extra.clone(), ..shop() };
    let parsed = parse_villager(&villager_of(&villager, "26.4.1").command, "26.4.1").unwrap();
    assert_eq!((&parsed.value.extra, parsed.warnings.len()), (&extra, 0));
    let spawner = cage(vec![Mob { extra: extra.clone(), ..mob("zombie") }]);
    let parsed = parse_spawner(&spawner_of(&spawner, "26.4.1").command, "26.4.1").unwrap();
    assert_eq!((&parsed.value.mobs[0].extra, parsed.warnings.len()), (&extra, 0));
}

#[test]
fn numbers_the_game_keeps_in_single_precision_come_back_the_same() {
    for health in [100.1, 200.3, 223.8, 1023.7] {
        for version in ["1.20.5", "1.21.4", "26.4.1"] {
            let spawner = cage(vec![Mob { health: Some(health), ..mob("zombie") }]);
            let parsed = parse_spawner(&spawner_of(&spawner, version).command, version).unwrap().value;
            assert_eq!(parsed.mobs, spawner.mobs, "{version}");
        }
    }
    let turned = Villager { facing: Some(359.9), ..shop() };
    assert_eq!(parse_villager(&villager_of(&turned, "26.4.1").command, "26.4.1").unwrap().value.facing, Some(359.9));
}

#[test]
fn import_mistakes_point_at_the_command() {
    let at = |command: &str, word: &str| {
        let error = parse_villager(command, "26.4.1").unwrap_err();
        let expected = command[..command.find(word).unwrap()].encode_utf16().count();
        assert_eq!(error.position, Some(expected), "{command}：{error:?}");
        error.message
    };
    at("/summon 村 ~ ~ ~", "村");
    at("/summon zombie ~ ~ ~", "zombie");
    at("/summon villager ~ ~", "~ ~");
    at("/kill @e", "/kill");
    at("/summon villager ~ ~ ~ {CustomName:\"老王\",VillagerData:{profession:\"farmar\"}}", "\"farmar\"");
    let command = "/summon villager ~ ~ ~ {CustomName:\"老王\",Offers:{Recipes:[{buy:{id:\"emerald\"},sell:{id:\"brad\"}}]}}";
    assert!(at(command, "\"brad\"").contains("bread"));
    at("/give @p villager_spawn_egg[entity_data={id:\"villager\",VillagerData:{level:\"x\"}}]", "\"x\"");
    at("/give @p stone", "stone");
    assert!(parse_spawner("/setblock ~ ~ ~ chest", "26.4.1").is_err());
    assert!(parse_spawner("/setblock ~ ~ ~ spawner{SpawnData:{entity:{id:\"pig\"}}} replace", "26.4.1").is_ok());
    assert!(parse_villager("", "26.4.1").is_err());
    assert_eq!(parse_villager("{}", "1.8").unwrap_err().position, None);
}

#[test]
fn unknown_content_is_kept_or_reported() {
    let named = "{CustomName:{translate:\"a.b\"},Offers:{Recipes:[]},Rotation:[10f,20f]}";
    let parsed = parse_villager(named, "26.4.1").unwrap().value;
    assert_eq!(parsed.extra.keys().collect::<Vec<_>>(), ["CustomName", "Offers", "Rotation"]);
    let mob = "{SpawnData:{entity:{id:\"zombie\",Health:30f,attributes:[{id:\"max_health\",base:40,\
               modifiers:[{id:\"a\",amount:1,operation:\"add_value\"}]}]},custom_spawn_rules:{block_light_limit:3}}}";
    let parsed = parse_spawner(mob, "26.4.1").unwrap().value;
    assert_eq!(parsed.mobs[0].extra.keys().collect::<Vec<_>>(), ["Health", "attributes"]);
    assert_eq!(parsed.light, Some(Light { block_min: 3, block_max: 3, ..Light::default() }));
    let two = "{SpawnPotentials:[{weight:1,data:{entity:{id:\"pig\"},custom_spawn_rules:{}}},{weight:2,data:{entity:{id:\"cow\"}}}]}";
    let parsed = parse_spawner(two, "26.4.1").unwrap();
    assert_eq!((parsed.value.mobs.len(), parsed.warnings[0].field.as_str()), (2, "light"));
}

/// 匯入後少了什麼都要說，不能悄悄不見。
#[test]
fn dropped_content_is_always_reported() {
    let trades = "Offers:{Recipes:[{buy:{id:\"emerald\",count:1},sell:{id:\"bread\",count:1}}]}";
    let egg = format!("/give @p villager_spawn_egg[custom_name=\"老王\",entity_data={{id:\"villager\",{trades}}}] 5");
    let parsed = parse_villager(&egg, "26.4.1").unwrap();
    assert!(parsed.warnings.iter().any(|n| n.message.contains("數量、名稱")), "{:?}", parsed.warnings);

    // 更高的等級和 5 相同；不改的話，輸出時會說等級不對，畫面上又選不到。
    let high = format!("{{VillagerData:{{profession:\"farmer\",level:99}},{trades}}}");
    let parsed = parse_villager(&high, "26.4.1").unwrap();
    assert_eq!((parsed.value.level, parsed.warnings[0].field.as_str()), (5, "level"));
    villager_of(&parsed.value, "26.4.1");

    // 平常是 0 的資料，只有刻意設定過的才留。
    let set = "{SpawnData:{entity:{id:\"zombie\",CanPickUpLoot:1b,CanBreakDoors:1b,LeftHanded:0b,AbsorptionAmount:0f}}}";
    let parsed = parse_spawner(set, "26.4.1").unwrap().value;
    assert_eq!(parsed.mobs[0].extra.keys().collect::<Vec<_>>(), ["CanBreakDoors", "CanPickUpLoot"]);

    let list = "SpawnPotentials:[{weight:1,data:{entity:{id:\"zombie\"}}},{weight:3,data:{entity:{id:\"husk\"}}}]";
    for (first, reported) in [("creeper", true), ("zombie", false), ("husk", false)] {
        let command = format!("{{SpawnData:{{entity:{{id:\"{first}\"}}}},{list}}}");
        let warnings = parse_spawner(&command, "26.4.1").unwrap().warnings;
        assert_eq!(warnings.iter().any(|n| n.message.contains(first)), reported, "{first}：{warnings:?}");
    }
}

#[test]
fn a_very_long_effect_says_so() {
    let long = Effect { id: "speed".into(), level: 1, duration: Some(3_000_000_000), hide_particles: false };
    let mob = Mob { effects: vec![long], ..mob("zombie") };
    let errors = build_spawner(&cage(vec![mob]), "26.4.1", &EntityOptions::default()).unwrap_err();
    assert!(errors[0].message.contains("時間太長，最多 107374182 秒"), "{}", errors[0].message);
}

#[test]
fn read_back_comparison_ignores_only_additions() {
    let expected = &villager_of(&full_villager(), "26.4.1").nbt;
    let same = expected.replacen("{id:\"villager\"", "{Pos:[1d,2d,3d],id:\"minecraft:villager\"", 1);
    assert_eq!(crate::compare_nbt(expected, &same, "26.4.1").unwrap(), [""; 0]);
    let fewer = expected.replacen("Silent:1b,", "", 1).replacen("maxUses:12", "maxUses:13", 1);
    let found = crate::compare_nbt(expected, &fewer, "26.4.1").unwrap();
    assert_eq!(found.len(), 2, "{found:?}");
    // 遊戲可能換了屬性的順序，亮度也有幾種寫法。
    let spawner = &spawner_of(&full_spawner(), "26.4.1").nbt;
    let swapped = spawner.replace(
        "{id:\"attack_damage\",base:6},{id:\"movement_speed\",base:0.35}",
        "{id:\"movement_speed\",base:0.35},{id:\"attack_damage\",base:6}",
    );
    assert_ne!(spawner, &swapped);
    let range = swapped.replace("block_light_limit:[0,7]", "block_light_limit:{max_inclusive:7,min_inclusive:0}");
    assert_ne!(range, swapped);
    assert_eq!(crate::compare_nbt(spawner, &range, "26.4.1").unwrap(), [""; 0]);
    let darker = swapped.replace("block_light_limit:[0,7]", "block_light_limit:[0,6]");
    assert!(!crate::compare_nbt(spawner, &darker, "26.4.1").unwrap().is_empty());
    let other = expected.replacen("mending:1", "mending:2", 1);
    assert_eq!(crate::compare_nbt(expected, &other, "26.4.1").unwrap().len(), 1);
}
