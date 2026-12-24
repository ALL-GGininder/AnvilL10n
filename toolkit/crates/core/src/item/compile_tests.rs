use super::*;
use crate::item::{AttributeModifier, CustomModelData, Text, build_item, parse_item};

/// 每一段寫法各挑一個代表版本。
const SEGMENTS: [&str; 5] = ["1.20.6", "1.21.1", "1.21.3", "1.21.4", "26.4.1"];

fn item(json: &str) -> Item {
    serde_json::from_str(json).unwrap_or_else(|e| panic!("{json}：{e}"))
}

fn build(item: &Item, version: &str) -> Built {
    build_item(item, version, &BuildOptions::default()).unwrap_or_else(|e| panic!("{version}：{e:#?}"))
}

fn errors(item: &Item, version: &str) -> Vec<FieldError> {
    build_item(item, version, &BuildOptions::default()).expect_err("應該要有錯誤")
}

fn error_fields(item: &Item, version: &str) -> Vec<String> {
    errors(item, version).into_iter().map(|e| e.field).collect()
}

fn codes(built: &Built) -> Vec<(&str, &str)> {
    built.warnings.iter().map(|w| (w.field.as_str(), w.code.as_str())).collect()
}

/// 名稱剛好讓整條指令變成 `length` 個 UTF-16 單位。
fn named(unit: &str, length: usize) -> Item {
    let empty = build(&item(r#"{"id":"stone","custom_name":{"text":""}}"#), "26.4.1").length_utf16;
    let (room, size) = (length - empty, unit.encode_utf16().count());
    let text = unit.repeat(room / size) + &"a".repeat(room % size);
    Item { id: "stone".into(), count: 1, custom_name: Some(Text { text, ..Text::default() }), ..Item::default() }
}

#[test]
fn unsupported_version_lists_the_supported_ones() {
    let errors = compile(&Item::default(), "1.12.2", &BuildOptions::default()).unwrap_err();
    assert_eq!(errors[0].field, "version");
    assert!(errors[0].message.contains("1.20.5") && errors[0].message.contains("26.4.1"));
}

/// 計畫 5.2：使用者在 26.4.1 執行成功的指令，要逐字相同。
#[test]
fn plan_example_is_identical() {
    let example = item(
        r#"{
        "id": "minecraft:iron_sword",
        "custom_name": { "text": "王者之劍", "color": "gold", "italic": false },
        "enchantments": { "minecraft:sharpness": 5 },
        "base_stats": { "attack_damage": 7 }
    }"#,
    );
    let expected = r#"/give @p iron_sword[custom_name={text:"王者之劍",color:"gold",italic:false},enchantments={sharpness:5},attribute_modifiers=[{type:"attack_damage",id:"base_attack_damage",amount:6,operation:"add_value",slot:"mainhand"},{type:"attack_speed",id:"base_attack_speed",amount:-2.4,operation:"add_value",slot:"mainhand"}]]"#;
    for version in ["26.4", "26.4.1"] {
        let built = build(&example, version);
        assert_eq!(built.command, expected);
        assert_eq!(built.length_utf16, expected.encode_utf16().count());
        assert_eq!(codes(&built), [("", "use_command_block")]);
    }
}

#[test]
fn changing_only_the_damage_keeps_every_other_native_attribute() {
    let sword = item(r#"{"id":"iron_sword","base_stats":{"attack_damage":7}}"#);
    let expected = [
        r#"attribute_modifiers={modifiers:[{type:"generic.attack_damage",uuid:[I;-885041709,1683771192,-1533567981,-1556236849],name:"Weapon modifier",amount:6,operation:"add_value",slot:"mainhand"},{type:"generic.attack_speed",uuid:[I;-98353636,1098926181,-1340359474,-1752847197],name:"Weapon modifier",amount:-2.4,operation:"add_value",slot:"mainhand"}]}"#,
        r#"attribute_modifiers={modifiers:[{type:"generic.attack_damage",id:"base_attack_damage",amount:6,operation:"add_value",slot:"mainhand"},{type:"generic.attack_speed",id:"base_attack_speed",amount:-2.4,operation:"add_value",slot:"mainhand"}]}"#,
        r#"attribute_modifiers={modifiers:[{type:"attack_damage",id:"base_attack_damage",amount:6,operation:"add_value",slot:"mainhand"},{type:"attack_speed",id:"base_attack_speed",amount:-2.4,operation:"add_value",slot:"mainhand"}]}"#,
        r#"attribute_modifiers={modifiers:[{type:"attack_damage",id:"base_attack_damage",amount:6,operation:"add_value",slot:"mainhand"},{type:"attack_speed",id:"base_attack_speed",amount:-2.4,operation:"add_value",slot:"mainhand"}]}"#,
        r#"attribute_modifiers=[{type:"attack_damage",id:"base_attack_damage",amount:6,operation:"add_value",slot:"mainhand"},{type:"attack_speed",id:"base_attack_speed",amount:-2.4,operation:"add_value",slot:"mainhand"}]"#,
    ];
    for (version, expected) in SEGMENTS.iter().zip(expected) {
        assert_eq!(build(&sword, version).argument, format!("iron_sword[{expected}]"), "{version}");
    }
    // 三叉戟在 1.20.6 的名稱是「Tool modifier」，要照原版。
    let trident = build(&item(r#"{"id":"trident","base_stats":{"attack_damage":12}}"#), "1.20.6");
    assert_eq!(trident.argument.matches("Tool modifier").count(), 2);
}

/// 每個有原生屬性的物品、每個版本：加一條屬性後，原本的每一條都還在，而且數值不變。
#[test]
fn natives_survive_on_every_item_and_version() {
    for info in &data::VERSIONS {
        let target = Target::new(info.version).unwrap();
        let mut tested = 0;
        for native in &target.data.items {
            let natives = target.natives(native);
            if natives.is_empty() {
                continue;
            }
            tested += 1;
            let mut with_luck = Item { id: native.id.clone(), count: 1, ..Item::default() };
            with_luck.attributes.push(AttributeModifier {
                attribute: "luck".into(),
                amount: 1.0,
                operation: Operation::AddValue,
                slot: Slot::Any,
                id: None,
                name: None,
            });
            let built = build(&with_luck, info.version);
            assert_eq!(
                built.argument.matches("type:\"").count() - built.argument.matches("{type:\"hidden\"}").count(),
                natives.len() + 1
            );
            // 讀回時，原生屬性都和原本相同，所以只剩新加的那一條。
            let parsed = parse_item(&built.command, info.version).unwrap();
            assert_eq!(parsed.item.attributes.len(), 1, "{} {}", info.version, native.id);
            assert!(parsed.item.base_stats.is_empty() && parsed.item.extra.is_empty());
        }
        // 包含 1.21.1 以前的盔甲。
        assert!(tested > 50, "{} 只測到 {tested} 個物品", info.version);
    }
}

#[test]
fn armor_before_1_21_2_keeps_its_defense() {
    let chestplate = item(
        r#"{"id":"diamond_chestplate","attributes":[{"attribute":"max_health","amount":4,"operation":"add_value","slot":"chest","id":"hp"}]}"#,
    );
    let old = build(&chestplate, "1.20.6").argument;
    assert!(old.contains(r#"{type:"generic.armor",uuid:[I;-1623373971,-1055374012,-2090507132,1761916046],name:"Armor modifier",amount:8,operation:"add_value",slot:"chest"}"#), "{old}");
    assert!(old.contains(r#"{type:"generic.armor_toughness",uuid:[I;-1623373971,-1055374012,-2090507132,1761916046],name:"Armor toughness",amount:2,operation:"add_value",slot:"chest"}"#));
    let newer = build(&chestplate, "1.21.1").argument;
    assert!(
        newer.contains(r#"{type:"generic.armor",id:"armor.chestplate",amount:8,operation:"add_value",slot:"chest"}"#)
    );
}

#[test]
fn hidden_native_attributes_stay_hidden() {
    let head = item(
        r#"{"id":"carved_pumpkin","attributes":[{"attribute":"luck","amount":1,"operation":"add_value","id":"l"}]}"#,
    );
    let shown = r#"id:"waypoint_transmit_range_hide",amount:-1,operation:"add_multiplied_total",slot:"head",display:{type:"hidden"}}"#;
    assert!(build(&head, "26.4.1").argument.contains(shown));
    assert!(!build(&head, "1.21.5").argument.contains("waypoint"));
}

#[test]
fn final_values_convert_to_modifiers() {
    let amounts = |json: &str| {
        let built = build(&item(json), "26.4.1").argument;
        built.split("amount:").skip(1).map(|s| s.split(',').next().unwrap().to_owned()).collect::<Vec<_>>()
    };
    assert_eq!(amounts(r#"{"id":"iron_sword","base_stats":{"attack_speed":1.7}}"#), ["5", "-2.3"]);
    assert_eq!(amounts(r#"{"id":"iron_sword","base_stats":{"attack_damage":0.5,"attack_speed":4}}"#), ["-0.5", "0"]);
    // 沒有原生屬性的物品也能填。
    assert_eq!(amounts(r#"{"id":"stick","base_stats":{"attack_damage":10}}"#), ["9"]);
    // 填的就是原生值時，不需要這個元件。
    let same = item(r#"{"id":"iron_sword","base_stats":{"attack_damage":6,"attack_speed":1.6}}"#);
    for version in SEGMENTS {
        assert_eq!(build(&same, version).argument, "iron_sword");
    }
}

#[test]
fn same_id_replaces_the_native_attribute() {
    let sword = item(
        r#"{"id":"iron_sword","attributes":[
            {"attribute":"minecraft:generic.attack_speed","amount":-1,"operation":"add_value","slot":"mainhand","id":"minecraft:base_attack_speed"},
            {"attribute":"max_health","amount":0.5,"operation":"add_multiplied_base","slot":"offhand"},
            {"attribute":"max_health","amount":2,"operation":"add_value"}]}"#,
    );
    assert_eq!(
        build(&sword, "26.4.1").argument,
        r#"iron_sword[attribute_modifiers=[{type:"attack_damage",id:"base_attack_damage",amount:5,operation:"add_value",slot:"mainhand"},{type:"attack_speed",id:"base_attack_speed",amount:-1,operation:"add_value",slot:"mainhand"},{type:"max_health",id:"iron_sword.1",amount:0.5,operation:"add_multiplied_base",slot:"offhand"},{type:"max_health",id:"iron_sword.2",amount:2,operation:"add_value"}]]"#
    );
}

#[test]
fn attribute_mistakes_are_reported() {
    let with = |entry: &str, stats: &str| {
        item(&format!(r#"{{"id":"iron_sword","base_stats":{{{stats}}},"attributes":[{entry}]}}"#))
    };
    let typo = with(r#"{"attribute":"max_helth","amount":1,"operation":"add_value"}"#, "");
    let found = errors(&typo, "26.4.1");
    assert_eq!(found[0].field, "attributes.0.attribute");
    assert!(found[0].message.contains("max_health"), "{}", found[0].message);

    let both = with(
        r#"{"attribute":"attack_damage","amount":1,"operation":"add_value","id":"base_attack_damage"}"#,
        r#""attack_damage":7"#,
    );
    assert_eq!(error_fields(&both, "26.4.1"), ["attributes.0.id"]);
    let bad_id = with(r#"{"attribute":"luck","amount":1,"operation":"add_value","id":"Bad Id"}"#, "");
    assert_eq!(error_fields(&bad_id, "26.4.1"), ["attributes.0.id"]);

    // 其他版本才有的，只提醒並省略。
    let newer = with(r#"{"attribute":"tempt_range","amount":1,"operation":"add_value","id":"t"}"#, "");
    let built = build(&newer, "1.21.1");
    assert_eq!(built.argument, "iron_sword");
    assert_eq!(codes(&built), [("attributes.0.attribute", "unsupported")]);
    assert!(built.warnings[0].message.contains("1.21.2"));
    let saddle = with(r#"{"attribute":"luck","amount":1,"operation":"add_value","slot":"saddle"}"#, "");
    assert_eq!(codes(&build(&saddle, "1.21.4")), [("attributes.0.slot", "unsupported")]);
    assert!(build(&saddle, "1.21.5").warnings.iter().all(|w| w.code != "unsupported"));

    let twice = with(
        r#"{"attribute":"luck","amount":1,"operation":"add_value","id":"a"},{"attribute":"luck","amount":2,"operation":"add_value","id":"a"}"#,
        "",
    );
    let built = build(&twice, "26.4.1");
    assert!(codes(&built).contains(&("attributes.1.id", "duplicate_id")));
    assert_eq!(built.argument.matches("\"luck\"").count(), 2);
}

#[test]
fn text_is_written_for_each_segment() {
    let named = item(
        r##"{"id":"stone","custom_name":{"text":"a\"b\\c'd\n","color":"#FFAA00","bold":true,"extra":[{"text":"尾"},{"text":"巴","italic":false}]},"lore":[{"text":"第一行"},{"text":"二","color":"gray"}]}"##,
    );
    assert_eq!(
        build(&named, "26.4.1").argument,
        r##"stone[custom_name={text:"a\"b\\c'd\n",color:"#FFAA00",bold:true,extra:["尾",{text:"巴",italic:false}]},lore=["第一行",{text:"二",color:"gray"}]]"##
    );
    for version in &SEGMENTS[..4] {
        assert_eq!(
            build(&named, version).argument,
            r##"stone[custom_name='{"text":"a\\"b\\\\c\'d\\n","color":"#FFAA00","bold":true,"extra":["尾",{"text":"巴","italic":false}]}',lore=['"第一行"','{"text":"二","color":"gray"}']]"##
        );
    }
    let bad = item(
        r#"{"id":"stone","custom_name":{"text":"x","extra":[{"text":"y","color":"golden"}]},"lore":[{"text":"z","color":"FFAA00"}]}"#,
    );
    assert_eq!(error_fields(&bad, "26.4.1"), ["custom_name.extra.0.color", "lore.0.color"]);
}

#[test]
fn enchanted_books_store_their_enchantments() {
    let book = item(r#"{"id":"enchanted_book","enchantments":{"mending":1},"hidden":["enchantments"]}"#);
    assert_eq!(
        build(&book, "26.4.1").argument,
        r#"enchanted_book[stored_enchantments={mending:1},tooltip_display={hidden_components:["stored_enchantments"]}]"#
    );
    assert_eq!(
        build(&book, "1.21.4").argument,
        "enchanted_book[stored_enchantments={levels:{mending:1},show_in_tooltip:false}]"
    );
}

#[test]
fn native_limits_only_warn() {
    let sword = item(r#"{"id":"iron_sword","enchantments":{"sharpness":255,"smite":5,"protection":1}}"#);
    for version in SEGMENTS {
        let built = build(&sword, version);
        assert!(built.argument.contains("sharpness:255"));
        let expected = [
            ("enchantments.protection", "not_applicable"),
            ("enchantments.sharpness", "over_native_max"),
            ("enchantments.smite", "exclusive"),
        ];
        assert_eq!(codes(&built), expected, "{version}");
    }
}

#[test]
fn enchantment_level_limits() {
    let level = |level: u32| item(&format!(r#"{{"id":"iron_sword","enchantments":{{"sharpness":{level}}}}}"#));
    for version in SEGMENTS {
        assert!(build(&level(1), version).warnings.is_empty());
        assert!(build(&level(255), version).argument.contains("sharpness:255"));
        for bad in [0, 256] {
            assert_eq!(error_fields(&level(bad), version), ["enchantments.sharpness"]);
        }
    }
    let twice = item(r#"{"id":"iron_sword","enchantments":{"sharpness":1,"minecraft:sharpness":2}}"#);
    assert_eq!(error_fields(&twice, "26.4.1").len(), 1);
    let custom = item(r#"{"id":"iron_sword","enchantments":{"mypack:frost":2}}"#);
    let built = build(&custom, "26.4.1");
    assert_eq!(built.argument, r#"iron_sword[enchantments={"mypack:frost":2}]"#);
    assert_eq!(codes(&built), [("enchantments.mypack:frost", "unknown_namespace")]);
    assert_eq!(error_fields(&custom, "1.20.6"), ["enchantments.mypack:frost"]);
}

#[test]
fn stack_size_limits() {
    let size = |size: u32| item(&format!(r#"{{"id":"stone","max_stack_size":{size}}}"#));
    for version in SEGMENTS {
        assert_eq!(build(&size(1), version).argument, "stone[max_stack_size=1]");
        assert_eq!(build(&size(99), version).argument, "stone[max_stack_size=99]");
        assert_eq!(error_fields(&size(0), version), ["max_stack_size"]);
        assert_eq!(error_fields(&size(100), version), ["max_stack_size"]);
    }
}

#[test]
fn durability_and_stacking_exclude_each_other() {
    for version in SEGMENTS {
        assert_eq!(error_fields(&item(r#"{"id":"stone","max_damage":10}"#), version), ["max_damage"]);
        assert_eq!(error_fields(&item(r#"{"id":"iron_sword","max_stack_size":2}"#), version), ["max_stack_size"]);
        let fixed = item(r#"{"id":"stone","max_damage":10,"damage":0,"max_stack_size":1}"#);
        let built = build(&fixed, version);
        assert_eq!(built.argument, "stone[max_damage=10,damage=0,max_stack_size=1]");
        assert!(built.warnings.is_empty());
    }
    let removed = item(r#"{"id":"iron_sword","max_stack_size":64,"extra":{"max_damage":null}}"#);
    assert_eq!(build(&removed, "1.21").argument, "iron_sword[max_stack_size=64,!max_damage]");
    // 1.20.6 的指令不能移除元件，所以仍然有耐久。
    assert_eq!(error_fields(&removed, "1.20.6"), ["max_stack_size"]);
}

#[test]
fn durability_limits_and_hints() {
    let with = |fields: &str| item(&format!(r#"{{"id":"iron_sword",{fields}}}"#));
    assert_eq!(error_fields(&with(r#""max_damage":0"#), "26.4.1"), ["max_damage"]);
    assert_eq!(error_fields(&with(r#""max_damage":2147483648"#), "26.4.1"), ["max_damage"]);
    assert_eq!(error_fields(&with(r#""damage":2147483648"#), "26.4.1"), ["damage"]);
    let built = build(&with(r#""max_damage":2147483647,"damage":250,"unbreakable":true"#), "26.4.1");
    assert_eq!(built.argument, "iron_sword[max_damage=2147483647,damage=250,unbreakable={}]");
    assert_eq!(codes(&build(&item(r#"{"id":"stone","damage":1}"#), "26.4.1")), [("damage", "no_durability")]);
    let hint = build(&item(r#"{"id":"stone","max_damage":10,"max_stack_size":1}"#), "26.4.1");
    assert_eq!(codes(&hint), [("max_damage", "needs_damage")]);
}

/// 26.4 起，遊戲會拒絕損耗大於或等於耐久上限的指令；更早的版本接受（用 26.1、26.4.1 的物品解析器試過）。
#[test]
fn damage_must_stay_below_the_limit_since_26_4() {
    let with = |fields: &str| item(&format!(r#"{{"id":"iron_sword",{fields}}}"#));
    for info in &data::VERSIONS {
        let version = info.version;
        assert!(build(&with(r#""damage":249"#), version).warnings.is_empty(), "{version}");
        for damage in [250, 99999] {
            let bad = with(&format!(r#""damage":{damage}"#));
            if version.starts_with("26.4") {
                assert_eq!(error_fields(&bad, version), ["damage"], "{version}");
            } else {
                assert_eq!(codes(&build(&bad, version)), [("damage", "over_max_damage")], "{version}");
            }
        }
        // 無法破壞的物品不檢查；自訂的上限要一起算。
        assert!(build(&with(r#""damage":250,"unbreakable":true"#), version).warnings.is_empty(), "{version}");
        assert!(build(&with(r#""damage":250,"max_damage":251"#), version).warnings.is_empty(), "{version}");
    }
    // 沒有耐久的物品，以及寫在 extra 的情況。
    assert_eq!(codes(&build(&item(r#"{"id":"stone","damage":5}"#), "26.4.1")), [("damage", "no_durability")]);
    let stone = item(r#"{"id":"stone","max_damage":1,"damage":5,"max_stack_size":1}"#);
    assert_eq!(error_fields(&stone, "26.4"), ["damage"]);
    assert_eq!(error_fields(&with(r#""extra":{"damage":"250"}"#), "26.4.1"), ["extra.damage"]);
    assert_eq!(error_fields(&with(r#""damage":250,"extra":{"max_damage":"250"}"#), "26.4.1"), ["damage"]);
    assert!(build_item(&with(r#""damage":250,"extra":{"unbreakable":"{}"}"#), "26.4.1", &Default::default()).is_ok());
    assert!(build_item(&with(r#""damage":250,"extra":{"max_damage":null}"#), "26.4.1", &Default::default()).is_ok());
}

#[test]
fn experimental_items_are_flagged() {
    let mace = item(r#"{"id":"mace","enchantments":{"density":5}}"#);
    assert_eq!(codes(&build(&mace, "1.20.6")), [("id", "experimental")]);
    assert!(build(&mace, "1.21").warnings.is_empty());
    let log = item(r#"{"id":"pale_oak_log"}"#);
    assert_eq!(codes(&build(&log, "1.21.3")), [("id", "experimental")]);
    assert!(build(&log, "1.21.4").warnings.is_empty());
}

/// 換行等控制字元和「§」打不進聊天欄，能跳脫的都要跳脫。
#[test]
fn untypable_characters_are_escaped() {
    let stone =
        item("{\"id\":\"stone\",\"custom_name\":{\"text\":\"§6a\\u007f\\u0085\"},\"lore\":[{\"text\":\"\\u009f\"}]}");
    for version in &SEGMENTS[..4] {
        let built = build(&stone, version);
        assert_eq!(built.argument, r#"stone[custom_name='"\\u00a76a\\u007f\\u0085"',lore=['"\\u009f"']]"#, "{version}");
        assert!(built.warnings.is_empty());
    }
    let built = build(&stone, "26.4.1");
    assert_eq!(built.argument, r#"stone[custom_name="\xa76a\x7f\x85",lore=["\x9f"]]"#);
    assert!(built.warnings.is_empty());

    // 跳脫不了的地方要提醒。
    let raw = item(r#"{"id":"stone","extra":{"custom_data":"{a:\"§x\"}"}}"#);
    assert!(codes(&build(&raw, "26.4.1")).contains(&("extra.custom_data", "untypable")));
    let model = item(r#"{"id":"stone","custom_model_data":{"strings":["§a"]}}"#);
    assert_eq!(codes(&build(&model, "1.21.4")), [("custom_model_data.strings", "untypable")]);
    assert!(build(&model, "1.21.5").warnings.is_empty());
    let opts = BuildOptions { selector: "@a[name=\"§a\"]".into() };
    let built = build_item(&item(r#"{"id":"stone"}"#), "26.4.1", &opts).unwrap();
    assert_eq!(codes(&built), [("selector", "untypable")]);
}

#[test]
fn old_exclusions_are_used_before_1_21() {
    let mace = item(r#"{"id":"mace","enchantments":{"density":1,"breach":1}}"#);
    assert!(!codes(&build(&mace, "1.20.6")).iter().any(|(_, code)| *code == "exclusive"));
    assert!(codes(&build(&mace, "1.21")).contains(&("enchantments.density", "exclusive")));
    let sword = item(r#"{"id":"iron_sword","enchantments":{"looting":1,"silk_touch":1}}"#);
    assert!(codes(&build(&sword, "1.20.6")).contains(&("enchantments.silk_touch", "exclusive")));
    assert!(!codes(&build(&sword, "1.21")).iter().any(|(_, code)| *code == "exclusive"));
}

#[test]
fn count_limits() {
    let count = |id: &str, count: u32| item(&format!(r#"{{"id":"{id}","count":{count}}}"#));
    assert_eq!(error_fields(&count("stone", 0), "26.4.1"), ["count"]);
    assert_eq!(build(&count("stone", 1), "26.4.1").command, "/give @p stone");
    let most = build(&count("stone", 99), "26.4.1");
    assert_eq!((most.command.as_str(), most.stack_snbt.as_str()), ("/give @p stone 99", r#"{id:"stone",count:99}"#));
    let more = build(&count("stone", 6400), "26.4.1");
    assert_eq!((more.command.as_str(), more.stack_snbt.as_str()), ("/give @p stone 6400", ""));
    assert_eq!(codes(&more), [("count", "no_stack_form")]);
    assert_eq!(error_fields(&count("stone", 6401), "26.4.1"), ["count"]);
    assert_eq!(error_fields(&count("iron_sword", 101), "26.4.1"), ["count"]);
}

#[test]
fn lore_line_limit() {
    let lines = |n: usize| Item { lore: vec![Text::default(); n], ..item(r#"{"id":"stone"}"#) };
    for version in SEGMENTS {
        build(&lines(256), version);
        assert_eq!(error_fields(&lines(257), version), ["lore"]);
    }
}

#[test]
fn length_counts_utf16_units() {
    for unit in ["a", "劍", "😀"] {
        let at_limit = build(&named(unit, 256), "26.4.1");
        assert_eq!((at_limit.length_utf16, at_limit.warnings.len()), (256, 0), "{unit}");
        let over = build(&named(unit, 257), "26.4.1");
        assert_eq!((over.length_utf16, codes(&over)), (257, vec![("", "use_command_block")]), "{unit}");

        assert_eq!(build(&named(unit, 32_500), "26.4.1").length_utf16, 32_500);
        let errors = errors(&named(unit, 32_501), "26.4.1");
        assert_eq!((errors.len(), errors[0].field.as_str()), (1, ""), "{unit}");
        assert!(errors[0].message.contains("32501"));
    }
    // emoji 是兩個單位，中文是一個。
    assert_eq!(named("😀", 256).custom_name.unwrap().text.chars().filter(|c| *c == '😀').count(), 113);
}

#[test]
fn custom_model_data_changes_in_1_21_4() {
    let mut stick = item(r#"{"id":"stick"}"#);
    stick.custom_model_data = Some(CustomModelData { floats: vec![7.0], ..Default::default() });
    assert_eq!(build(&stick, "1.21.3").argument, "stick[custom_model_data=7]");
    assert_eq!(build(&stick, "1.21.4").argument, "stick[custom_model_data={floats:[7]}]");

    stick.custom_model_data = Some(CustomModelData {
        floats: vec![1.0, 2.5],
        flags: vec![true, false],
        strings: vec!["a\"b".into()],
        colors: vec![16711680, -1],
    });
    for version in ["1.21.4", "26.4.1"] {
        assert_eq!(
            build(&stick, version).argument,
            r#"stick[custom_model_data={floats:[1.0,2.5],flags:[true,false],strings:['a"b'],colors:[16711680,-1]}]"#
        );
    }
    let old = build(&stick, "1.21.3");
    assert_eq!(old.argument, "stick[custom_model_data=1]");
    assert_eq!(codes(&old), [("custom_model_data", "unsupported")]);

    stick.custom_model_data.as_mut().unwrap().strings = vec!["a\nb".into()];
    assert_eq!(error_fields(&stick, "1.21.4"), ["custom_model_data.strings"]);
    assert!(build(&stick, "1.21.5").argument.contains(r#"strings:["a\nb"]"#));
    stick.custom_model_data.as_mut().unwrap().floats = vec![f64::NAN];
    assert_eq!(error_fields(&stick, "26.4.1"), ["custom_model_data.floats"]);
}

#[test]
fn tooltip_hiding_changes_in_1_21_5() {
    let sword = item(
        r#"{"id":"iron_sword","enchantments":{"sharpness":1},"unbreakable":true,"glint":false,"hide_tooltip":true,"hidden":["minecraft:enchantments","unbreakable","attribute_modifiers"]}"#,
    );
    assert_eq!(
        build(&sword, "26.4.1").argument,
        r#"iron_sword[enchantments={sharpness:1},unbreakable={},enchantment_glint_override=false,tooltip_display={hide_tooltip:true,hidden_components:["enchantments","unbreakable","attribute_modifiers"]}]"#
    );
    // 舊版要把原生屬性一起寫出來，才能隱藏。
    assert_eq!(
        build(&sword, "1.21.4").argument,
        r#"iron_sword[enchantments={levels:{sharpness:1},show_in_tooltip:false},attribute_modifiers={modifiers:[{type:"attack_damage",id:"base_attack_damage",amount:5,operation:"add_value",slot:"mainhand"},{type:"attack_speed",id:"base_attack_speed",amount:-2.4,operation:"add_value",slot:"mainhand"}],show_in_tooltip:false},unbreakable={show_in_tooltip:false},enchantment_glint_override=false,hide_tooltip={}]"#
    );
    let potion = item(r#"{"id":"potion","hidden":["potion_contents"]}"#);
    assert_eq!(codes(&build(&potion, "1.21.4")), [("hidden", "unsupported")]);
    assert!(build(&potion, "1.21.5").warnings.is_empty());
    assert_eq!(error_fields(&item(r#"{"id":"stone","hidden":["enchantmants"]}"#), "26.4.1"), ["hidden"]);
}

#[test]
fn extra_is_kept_verbatim_with_a_notice() {
    let apple = item(
        r#"{"id":"apple","extra":{"minecraft:food":"{nutrition:1, saturation:2.5}","rarity":"epic","consumable":null}}"#,
    );
    let built = build(&apple, "26.4.1");
    assert_eq!(built.argument, "apple[food={nutrition:1, saturation:2.5},rarity=epic,!consumable]");
    assert_eq!(
        built.stack_snbt,
        r#"{id:"apple",count:1,components:{food:{nutrition:1, saturation:2.5},rarity:epic,"!consumable":{}}}"#
    );
    // 每個版本都提醒：中介格式不知道 extra 原本屬於哪一版。
    assert_eq!(codes(&built), [("extra.minecraft:food", "extra_not_checked"), ("extra.rarity", "extra_not_checked")]);

    // 換成沒有 consumable 的版本。
    let older = build(&apple, "1.21.1");
    assert_eq!(older.argument, "apple[food={nutrition:1, saturation:2.5},rarity=epic]");
    assert!(codes(&older).contains(&("extra.consumable", "unsupported")));
}

#[test]
fn extra_cannot_break_the_command() {
    let extra = |id: &str, raw: &str| Item {
        extra: [(id.to_owned(), Some(raw.to_owned()))].into(),
        ..item(r#"{"id":"apple","unbreakable":true}"#)
    };
    for raw in ["1],stone", "", "{a:1", "{a:1}}", "1 2"] {
        assert_eq!(error_fields(&extra("food", raw), "26.4.1"), ["extra.food"], "{raw}");
    }
    assert_eq!(error_fields(&extra("unbreakable", "{}"), "26.4.1"), ["extra.unbreakable"]);
    let typo = errors(&extra("attribute_modiifers", "[]"), "26.4.1");
    assert!(typo[0].message.contains("attribute_modifiers"));
    // 換版本後語法不通時要擋下來。
    assert!(build_item(&extra("custom_data", "{a:[1,\"x\"]}"), "26.4.1", &BuildOptions::default()).is_ok());
    assert_eq!(error_fields(&extra("custom_data", "{a:[1,\"x\"]}"), "1.21.4"), ["extra.custom_data"]);
    assert_eq!(error_fields(&extra("creative_slot_lock", "{}"), "26.4.1"), ["extra.creative_slot_lock"]);
}

#[test]
fn every_error_is_listed_at_once() {
    let bad = item(r#"{"id":"iron_swrod","count":0,"enchantments":{"sharpnes":5},"max_stack_size":100}"#);
    let found = errors(&bad, "26.4.1");
    let fields: Vec<_> = found.iter().map(|e| e.field.as_str()).collect();
    assert_eq!(fields, ["id", "enchantments.sharpnes", "max_stack_size", "count"]);
    assert!(found[0].message.contains("iron_sword") && found[1].message.contains("sharpness"));
    // 其他版本才有的物品要說明版本，不能省略。
    let mace = errors(&item(r#"{"id":"copper_sword"}"#), "1.21.4");
    assert!(mace[0].message.contains("1.21.9～26.4.1 才有"), "{}", mace[0].message);
    let air = errors(&item(r#"{"id":"air"}"#), "26.4.1");
    assert_eq!(air[0].field, "id");
    assert!(air[0].message.contains("空氣") && !air[0].message.contains("是不是"), "{}", air[0].message);
}

#[test]
fn selector_is_checked() {
    let stone = item(r#"{"id":"stone"}"#);
    let with = |selector: &str| build_item(&stone, "26.4.1", &BuildOptions { selector: selector.into() });
    for good in ["@s", "@a[name=\"a b\",nbt={x:[1]}]", "Steve_1"] {
        assert_eq!(with(good).unwrap().command, format!("/give {good} stone"));
    }
    for bad in ["", "@", "@a[", "@p stone", "王", "@e", "@n", "@x", "@a[foo=1]", "@a[limit=0]", "aaaaaaaaaaaaaaaaa"] {
        assert_eq!(with(bad).unwrap_err()[0].field, "selector", "{bad}");
    }
}
