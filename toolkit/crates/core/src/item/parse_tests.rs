use super::*;
use crate::data::VERSIONS;
use crate::item::{BuildOptions, build_item, parse_item};

fn parsed(command: &str, version: &str) -> Parsed {
    parse_item(command, version).unwrap_or_else(|e| panic!("{version} {command}：{e:#?}"))
}

fn failed(command: &str, version: &str) -> ParseError {
    parse_item(command, version).expect_err(command)
}

fn codes(parsed: &Parsed) -> Vec<(&str, &str)> {
    parsed.warnings.iter().map(|w| (w.field.as_str(), w.code.as_str())).collect()
}

/// 指令 → 中介 → 指令。
fn again(command: &str, version: &str) -> String {
    let parsed = parsed(command, version);
    let opts = BuildOptions { selector: parsed.selector.unwrap_or("@p".into()) };
    build_item(&parsed.item, version, &opts).unwrap_or_else(|e| panic!("{version} {command}：{e:#?}")).command
}

/// 把 UTF-16 位置換成那裡開始的文字。
fn at(command: &str, position: usize) -> String {
    String::from_utf16(&command.encode_utf16().skip(position).collect::<Vec<_>>()).unwrap()
}

/// 模擬圖裡的指令（計畫附錄 A.6 的 P1），照圖抄下。
const MOCKUP: &str = r#"/give @p minecraft:iron_sword[custom_name='{"text":"王者之劍","color":"gold","bold":true}',lore=['{"text":"傳說武器","color":"dark_purple","italic":true}'],enchantments={levels:{"minecraft:sharpness":5}},attribute_modiifers=[{type:"generic.attack_damage",amount:7,id:"attack_damage",slot:"mainhand"},{type:"generic.attack_speed",amount:1.6,id:"attack_speed",slot:"mainhand"}]]"#;

#[test]
fn the_mockup_command_is_rejected_with_every_problem() {
    let error = failed(MOCKUP, "26.4");
    let mut all = vec![(error.position.unwrap(), error.message)];
    all.extend(error.more.into_iter().map(|i| (i.position, i.message)));
    let expected = [
        (r#"'{"text":"王者之劍""#, "JSON"),
        (r#"'{"text":"傳說武器""#, "JSON"),
        ("levels:", "取消了「levels」"),
        ("attribute_modiifers", "是不是「attribute_modifiers」"),
        (r#"{type:"generic.attack_damage""#, "operation"),
        (r#""generic.attack_damage""#, "「attack_damage」"),
        (r#"{type:"generic.attack_speed""#, "operation"),
        (r#""generic.attack_speed""#, "「attack_speed」"),
    ];
    assert_eq!(all.len(), expected.len(), "{all:#?}");
    for ((position, message), (start, part)) in all.iter().zip(expected) {
        assert!(at(MOCKUP, *position).starts_with(start), "{message} 指到 {}", at(MOCKUP, *position));
        assert!(message.contains(part), "{message}");
    }
    // 不管哪一版都不能放行。
    for info in &VERSIONS {
        failed(MOCKUP, info.version);
    }
}

#[test]
fn the_plan_example_round_trips() {
    let command = r#"/give @p iron_sword[custom_name={text:"王者之劍",color:"gold",italic:false},enchantments={sharpness:5},attribute_modifiers=[{type:"attack_damage",id:"base_attack_damage",amount:6,operation:"add_value",slot:"mainhand"},{type:"attack_speed",id:"base_attack_speed",amount:-2.4,operation:"add_value",slot:"mainhand"}]]"#;
    let result = parsed(command, "26.4.1");
    assert_eq!(result.item.base_stats.attack_damage, Some(7.0));
    // 攻速沒有改，所以不列出來。
    assert_eq!(result.item.base_stats.attack_speed, None);
    assert_eq!(result.item.enchantments["sharpness"], 5);
    assert_eq!(result.selector.as_deref(), Some("@p"));
    assert!(result.item.attributes.is_empty() && result.item.extra.is_empty() && result.warnings.is_empty());
    assert_eq!(again(command, "26.4.1"), command);
}

/// 每一段寫法的完整指令，來回都逐字相同。
#[test]
fn commands_round_trip_in_every_segment() {
    let old_text = r##"custom_name='{"text":"it\'s \\"x\\" \\\\","color":"#ffaa00","extra":["尾",{"text":"😀","bold":true}]}',lore=['"一"','{"text":"二\\n","italic":false}']"##;
    let new_text = r##"custom_name={text:'it\'s "x" \\',color:"#ffaa00",extra:["尾",{text:"😀",bold:true}]},lore=["一",{text:"二\n",italic:false}]"##;
    let cases = [
        (
            "1.20.6",
            format!(
                r#"/give @a[name="x y"] iron_sword[{old_text},enchantments={{levels:{{sharpness:5}},show_in_tooltip:false}},attribute_modifiers={{modifiers:[{{type:"generic.attack_damage",uuid:[I;-885041709,1683771192,-1533567981,-1556236849],name:"Weapon modifier",amount:9,operation:"add_value",slot:"mainhand"}},{{type:"generic.attack_speed",uuid:[I;-98353636,1098926181,-1340359474,-1752847197],name:"Weapon modifier",amount:-2.4,operation:"add_value",slot:"mainhand"}},{{type:"generic.max_health",uuid:[I;1,2,3,4],name:"my name",amount:4,operation:"add_value"}}]}},max_damage=500,damage=3,unbreakable={{show_in_tooltip:false}},max_stack_size=1,custom_model_data=7,enchantment_glint_override=true,hide_tooltip={{}},food={{nutrition:1,saturation:2.0f}}]"#
            ),
        ),
        (
            "1.21.1",
            format!(
                r#"/give Steve iron_sword[{old_text},attribute_modifiers={{modifiers:[{{type:"generic.attack_damage",id:"base_attack_damage",amount:5,operation:"add_value",slot:"mainhand"}},{{type:"generic.attack_speed",id:"base_attack_speed",amount:-1,operation:"add_value",slot:"mainhand"}},{{type:"player.block_break_speed",id:"my:speed",amount:0.5,operation:"add_multiplied_total",slot:"hand"}}]}},custom_model_data=7,!tool]"#
            ),
        ),
        (
            "1.21.3",
            r#"/give @p enchanted_book[stored_enchantments={levels:{mending:1,sharpness:5}},item_model="minecraft:apple"] 3"#.into(),
        ),
        (
            "1.21.4",
            format!(
                r#"/give @s stick[{old_text},attribute_modifiers={{modifiers:[{{type:"attack_damage",id:"base_attack_damage",amount:9,operation:"add_value",slot:"mainhand"}}]}},custom_model_data={{floats:[1.0,2.5],flags:[true],strings:["a"],colors:[255]}}]"#
            ),
        ),
        (
            "26.4.1",
            format!(
                r#"/give @s diamond_helmet[{new_text},attribute_modifiers=[{{type:"armor",id:"armor.helmet",amount:3,operation:"add_value",slot:"head"}},{{type:"armor_toughness",id:"armor.helmet",amount:9,operation:"add_value",slot:"head"}}],tooltip_display={{hide_tooltip:true,hidden_components:["attribute_modifiers","dyed_color"]}},potion_contents={{potion:"minecraft:swiftness"}}]"#
            ),
        ),
    ];
    for (version, command) in &cases {
        assert_eq!(&again(command, version), command, "{version}");
        // 實體寫法讀回來也是同一個物品。
        let first = parsed(command, version);
        let built = build_item(&first.item, version, &BuildOptions::default()).unwrap();
        assert_eq!(parsed(&built.stack_snbt, version).item, first.item, "{version}");
        // 物品參數不含數量。
        let alone = Item { count: 1, ..first.item.clone() };
        assert_eq!(parsed(&built.argument, version).item, alone, "{version}");
    }
    let old = parsed(&cases[0].1, "1.20.6");
    assert_eq!(old.item.attributes[0].id.as_deref(), Some("00000001-0000-0002-0000-000300000004"));
    assert_eq!(old.item.attributes[0].name.as_deref(), Some("my name"));
    assert_eq!(old.item.hidden, ["enchantments", "unbreakable"]);
    assert_eq!(old.item.extra["food"].as_deref(), Some("{nutrition:1,saturation:2.0f}"));
    let new = parsed(&cases[4].1, "26.4.1");
    // 只有韌性不同。
    assert_eq!((new.item.attributes.len(), new.item.attributes[0].amount), (1, 9.0));
}

#[test]
fn generated_ids_survive_1_20_6() {
    let item: Item = serde_json::from_str(
        r#"{"id":"stick","attributes":[{"attribute":"luck","amount":1,"operation":"add_value"},{"attribute":"luck","amount":2,"operation":"add_value","id":"mine"}]}"#,
    )
    .unwrap();
    let command = build_item(&item, "1.20.6", &BuildOptions::default()).unwrap().command;
    let back = parsed(&command, "1.20.6").item;
    let ids: Vec<_> = back.attributes.iter().map(|a| (a.id.as_deref().unwrap(), a.name.as_deref())).collect();
    assert_eq!(ids, [("stick.1", None), ("mine", None)]);
    // 換到新版時，ID 仍然有效。
    assert!(build_item(&back, "26.4.1", &BuildOptions::default()).is_ok());
}

#[test]
fn loose_spellings_are_understood() {
    let item = parsed(
        r#"  minecraft:give @p   minecraft:iron_sword[ minecraft:enchantments = { "minecraft:sharpness" : 5b } , minecraft:custom_name = ["甲",{text:'乙',type:"text",bold:1b}], ]  "#,
        "26.4.1",
    )
    .item;
    assert_eq!(item.enchantments["sharpness"], 5);
    let name = item.custom_name.unwrap();
    assert_eq!((name.text.as_str(), name.extra[0].text.as_str(), name.extra[0].bold), ("甲", "乙", Some(true)));
    // 1.21.4 以前可以省略外殼，JSON 也可以不加引號。
    let old = parsed(
        r#"iron_sword[enchantments={sharpness:5},custom_name='{text:"甲"}',lore=['乙'],attribute_modifiers=[{type:"generic.attack_damage",id:"minecraft:base_attack_damage",amount:5.0d,operation:"add_value",slot:"mainhand"},{type:"minecraft:generic.attack_speed",id:"base_attack_speed",amount:-2.4000000953674316d,operation:"add_value",slot:"mainhand"}]]"#,
        "1.21.1",
    )
    .item;
    assert_eq!((old.enchantments["sharpness"], old.custom_name.unwrap().text.as_str()), (5, "甲"));
    assert_eq!(old.lore[0].text, "乙");
    assert!(old.base_stats.is_empty() && old.attributes.is_empty());
}

#[test]
fn unknown_content_is_kept_verbatim() {
    let command = r#"/give @p potion[custom_name={translate:"block.minecraft.stone",fallback:"x"},potion_contents={potion:"minecraft:swiftness",  custom_color:1},custom_data={a:[1b,2b],"b c":'"'}]"#;
    let result = parsed(command, "26.4.1");
    let extra = &result.item.extra;
    assert_eq!(extra["custom_name"].as_deref(), Some(r#"{translate:"block.minecraft.stone",fallback:"x"}"#));
    assert_eq!(extra["potion_contents"].as_deref(), Some(r#"{potion:"minecraft:swiftness",  custom_color:1}"#));
    assert_eq!(extra["custom_data"].as_deref(), Some(r#"{a:[1b,2b],"b c":'"'}"#));
    assert_eq!(result.item.custom_name, None);
    let kept = ["extra.custom_name", "extra.potion_contents", "extra.custom_data"].map(|f| (f, "kept_raw"));
    assert_eq!(codes(&result), kept);

    // 部分認得、部分不認得時，整個元件原樣保留。
    for (raw, version) in [
        (r#"custom_name={text:"x",click_event:{action:"open_url",url:"https://example.com"}}"#, "26.4.1"),
        (r#"lore=["a",{translate:"b"}]"#, "26.4.1"),
        (r#"tooltip_display={hidden_components:["lore"],split_lines:false}"#, "26.4.1"),
        (
            r#"attribute_modifiers=[{type:"luck",id:"a",amount:1,operation:"add_value",display:{type:"override",value:"x"}}]"#,
            "26.4.1",
        ),
        (r#"custom_model_data={colors:[[1.0,0.5,0.0]]}"#, "26.4.1"),
        (r#"custom_name='{"translate":"block.minecraft.stone"}'"#, "1.21.4"),
        (r#"stored_enchantments={levels:{mending:1}}"#, "1.21.4"),
    ] {
        let (id, value) = raw.split_once('=').unwrap();
        let result = parsed(&format!("stone[{raw}]"), version);
        assert_eq!(result.item.extra.len(), 1, "{raw}");
        assert_eq!(result.item.extra[id].as_deref(), Some(value), "{raw}");
        assert_eq!(again(&format!("/give @p stone[{raw}]"), version), format!("/give @p stone[{raw}]"));
    }
}

#[test]
fn removed_native_attributes_are_kept_raw() {
    for list in ["[]", r#"[{type:"attack_damage",id:"mine",amount:6,operation:"add_value",slot:"mainhand"}]"#] {
        let command = format!("/give @p iron_sword[attribute_modifiers={list}]");
        let result = parsed(&command, "26.4.1");
        assert_eq!(result.item.extra["attribute_modifiers"].as_deref(), Some(list));
        assert!(codes(&result).contains(&("extra.attribute_modifiers", "native_removed")));
        assert_eq!(again(&command, "26.4.1"), command);
    }
    // 1.21.1 的盔甲：物品元件裡沒有防禦值，但自訂屬性一樣會蓋掉它。
    let boots = r#"/give @p iron_boots[attribute_modifiers={modifiers:[{type:"generic.luck",id:"a",amount:1,operation:"add_value"}]}]"#;
    assert!(parsed(boots, "1.21.1").item.extra.contains_key("attribute_modifiers"));
    assert_eq!(again(boots, "1.21.1"), boots);
}

#[test]
fn extra_is_flagged_when_the_target_version_changes() {
    let item = parsed(r#"bread[food={nutrition:1,saturation:2},consumable={}]"#, "1.21.4").item;
    let newer = build_item(&item, "26.4.1", &BuildOptions::default()).unwrap();
    assert!(newer.warnings.iter().any(|w| w.field == "extra.food" && w.code == "extra_not_checked"));
    let older = build_item(&item, "1.21.1", &BuildOptions::default()).unwrap();
    assert_eq!(older.argument, "bread[food={nutrition:1,saturation:2}]");
    assert!(older.warnings.iter().any(|w| w.field == "extra.consumable" && w.code == "unsupported"));
}

#[test]
fn errors_point_at_the_problem() {
    let cases = [
        ("26.4.1", "/give @p 😀", "😀", "物品 ID"),
        ("26.4.1", "/give @p iron_swrod", "iron_swrod", "iron_sword"),
        ("1.21.4", "/give @p copper_sword", "copper_sword", "1.21.9～26.4.1 才有"),
        ("26.4.1", "/setblock ~ ~ ~ stone", "/setblock", "/give"),
        ("26.4.1", "/give @a[name=\"x] stone", "@a[", "沒有結尾"),
        ("26.4.1", "stone{display:{}}", "{display", "1.20.4"),
        ("26.4.1", "stone[custom_name=\"劍😀\",lore=[\"a\"", "", "]"),
        ("26.4.1", "stone[custom_name=\"劍😀\",lore=5]", "5]", "清單"),
        ("26.4.1", "stone[lore=[],lore=[]]", "lore=[]]", "重複"),
        ("26.4.1", "stone[max_stack_size=100]", "100", "1～99"),
        ("26.4.1", "stone[max_damage=0]", "0]", "max_damage"),
        ("26.4.1", "stone[max_damage=5]", "max_damage", "不能堆疊"),
        ("26.4.1", "iron_sword[max_stack_size=64]", "max_stack_size", "不能堆疊"),
        ("26.4.1", "iron_sword[enchantments={sharpness:256}]", "256", "1～255"),
        ("26.4.1", "iron_sword[enchantments={sharpnes:5}]", "sharpnes", "sharpness"),
        ("26.4.1", "stone[custom_name={text:\"a\",color:\"golden\"}]", "\"golden\"", "顏色"),
        ("26.4.1", "stone[custom_model_data=5]", "5]", "floats"),
        ("1.21.3", "stone[custom_model_data={floats:[5]}]", "{floats", "整數"),
        ("1.21.4", "stone[custom_name={text:\"a\"}]", "{text", "1.21.5"),
        ("1.21.4", "stone[custom_name='{\"text\":']", "'{", "JSON"),
        ("1.20.6", "stone[!lore]", "!lore", "1.21"),
        (
            "1.21.1",
            "stone[attribute_modifiers=[{type:\"luck\",id:\"a\",amount:1,operation:\"add_value\"}]]",
            "\"luck\"",
            "generic.luck",
        ),
        (
            "26.4.1",
            "stone[attribute_modifiers=[{type:\"luck\",id:\"a\",amount:1,operation:\"add\"}]]",
            "\"add\"",
            "add_value",
        ),
        (
            "26.4.1",
            "stone[attribute_modifiers=[{type:\"luck\",id:\"a\",amount:1,operation:\"add_value\",slot:\"foot\"}]]",
            "\"foot\"",
            "部位",
        ),
        (
            "1.20.6",
            "stone[attribute_modifiers=[{type:\"generic.luck\",id:\"a\",amount:1,operation:\"add_value\"}]]",
            "{type",
            "uuid",
        ),
        ("26.4.1", "stone[hide_tooltip={}]", "hide_tooltip", "1.20.5～1.21.4 才有"),
        ("26.4.1", "stone 0", "0", "至少是 1"),
        ("26.4.1", "stone 5 6", "6", "多餘"),
        ("26.4.1", "stone[lore=[\"a\"]] x", "x", "數量"),
        ("26.4.1", "{count:1}", "{count", "少了 id"),
        ("26.4.1", "{id:\"stone\",count:100}", "100", "1～99"),
        ("26.4.1", "{id:\"stone\",tag:{}}", "tag", "1.20.4"),
    ];
    for (version, command, start, part) in cases {
        let error = failed(command, version);
        let found = at(command, error.position.unwrap());
        assert!(found.starts_with(start) && (!start.is_empty() || found.is_empty()), "{command} 指到「{found}」");
        assert!(error.message.contains(part), "{command}：{}", error.message);
    }
    let error = failed("stone", "1.19");
    assert_eq!(error.position, None);
    assert!(error.message.contains("1.20.5") && error.message.contains("26.4.1"));
}

/// 新版把 JSON 加引號是合法的，只是名稱會變成一整串 JSON，所以要提醒。
#[test]
fn quoted_json_in_new_versions_is_flagged() {
    let command = r#"stone[custom_name='{"text":"甲"}']"#;
    let result = parsed(command, "26.4.1");
    assert_eq!(codes(&result), [("custom_name", "json_text")]);
    assert_eq!(result.item.custom_name.unwrap().text, r#"{"text":"甲"}"#);
    assert!(parsed("stone[custom_name=\"{甲}\"]", "26.4.1").warnings.is_empty());
    assert!(parsed(command, "1.21.4").warnings.is_empty());
}

/// `data get` 印出的完整寫法也讀得懂，T1 用伺服器驗證時要靠它。
#[test]
fn stack_form_from_the_game_is_understood() {
    let result = parsed(
        r#"{count: 1, Slot: 0b, components: {"minecraft:enchantments": {"minecraft:sharpness": 5}, "minecraft:damage": 3, "!minecraft:tool": {}}, id: "minecraft:iron_sword"}"#,
        "26.4.1",
    );
    assert_eq!((result.item.enchantments["sharpness"], result.item.damage), (5, Some(3)));
    assert_eq!(result.item.extra["tool"], None);
    assert_eq!(codes(&result), [("", "ignored")]);
}

#[test]
fn reordered_attributes_are_noted() {
    let result = parsed(
        r#"iron_sword[attribute_modifiers=[{type:"attack_speed",id:"base_attack_speed",amount:-2,operation:"add_value",slot:"mainhand"},{type:"attack_damage",id:"base_attack_damage",amount:5,operation:"add_value",slot:"mainhand"}]]"#,
        "26.4.1",
    );
    assert_eq!(codes(&result), [("attributes", "reordered")]);
    assert_eq!(result.item.base_stats.attack_speed, Some(2.0));
}

/// 隨便剪斷或弄亂的輸入都不能讓程式當掉。
#[test]
fn damaged_input_never_panics() {
    let mut state = 1u32;
    let mut random = |limit: usize| {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        (state >> 8) as usize % limit
    };
    let chars: Vec<char> = MOCKUP.chars().collect();
    let noise: Vec<char> = "[]{}'\",:;!=\\劍😀 0-.@/".chars().collect();
    for version in ["1.20.6", "1.21.4", "26.4.1"] {
        for end in 0..chars.len() {
            let _ = parse_item(&chars[..end].iter().collect::<String>(), version);
        }
        for _ in 0..1000 {
            let mut damaged = chars.clone();
            for _ in 0..1 + random(4) {
                let at = random(damaged.len());
                damaged[at] = noise[random(noise.len())];
            }
            let _ = parse_item(&damaged.iter().collect::<String>(), version);
        }
    }
}

/// 遊戲會拒絕、以前卻放行的寫法。每一條都用該版本的物品解析器試過（`docs/acceptance/P3/T1.md`）。
#[test]
fn whatever_the_game_rejects_is_an_error() {
    let text = "stone[custom_name=";
    let old = "stone[custom_name='";
    let cases = [
        ("1.21.4", format!(r#"{old}{{"text":"a","bold":1}}']"#)),
        ("1.21.4", format!(r#"{old}{{"text":"a","bold":"true"}}']"#)),
        ("1.21.4", format!(r#"{old}{{"text":"a","extra":[]}}']"#)),
        ("1.21.4", format!(r#"{old}{{"text":5}}']"#)),
        ("1.21.4", format!(r#"{old}{{text:"a",}}']"#)),
        ("1.21.4", format!(r#"{old}["a",]']"#)),
        ("1.21.4", format!("{old}null']")),
        ("1.21.4", format!("{old}5']")),
        ("1.21.4", format!("{old}true']")),
        ("1.21.4", "stone[hide_tooltip=1]".into()),
        ("1.21.4", r#"stone[unbreakable={show_in_tooltip:"x"}]"#.into()),
        ("1.21.4", "stone[custom_data={a:[I;1b]}]".into()),
        ("1.21.4", "stone[custom_data={a:[L;1]}]".into()),
        ("1.20.6", r#"stone[custom_data="{a:1}"]"#.into()),
        ("1.21.3", "stone[enchantments={sharpness:0}]".into()),
        ("26.4.1", "stone[enchantments={sharpness:0}]".into()),
        ("26.4.1", format!(r#"{text}{{text:"a",extra:[]}}]"#)),
        ("26.4.1", format!(r#"{text}{{text:"a",extra:"b"}}]"#)),
        ("26.4.1", format!(r#"{text}{{text:"a",bold:"true"}}]"#)),
        ("26.4.1", format!(r#"{text}{{text:5}}]"#)),
        ("26.4.1", format!(r#"{text}{{type:"bogus",text:"a"}}]"#)),
        ("26.4.1", format!(r#"{text}{{type:"text",translate:"a"}}]"#)),
        ("26.4.1", format!("{text}{{bold:true}}]")),
        ("26.4.1", format!("{text}{{}}]")),
        ("26.4.1", format!("{text}5]")),
        ("26.4.1", r#"stone[lore=["a",5]]"#.into()),
        ("26.4.1", "stone[custom_model_data={floats:1}]".into()),
        ("26.4.1", r#"stone[custom_model_data={floats:[1,"a"]}]"#.into()),
        ("26.4.1", r#"stone[tooltip_display={hidden_components:"lore"}]"#.into()),
        ("26.4.1", r#"stone[rarity="legendary"]"#.into()),
        (
            "26.4.1",
            r#"stone[attribute_modifiers=[{type:"luck",id:"a",amount:1,operation:"add_value",display:{type:"foo"}}]]"#
                .into(),
        ),
        ("26.4.1", "stone[custom_data={a:4294967295u}]".into()),
        ("26.4.1", "stone[custom_data={a:1_.5}]".into()),
        ("26.4.1", "stone[custom_data={a:[B;1b,true]}]".into()),
        ("26.4.1", "iron_sword[damage=250]".into()),
        ("26.4.1", "iron_sword[max_damage=5,damage=5]".into()),
    ];
    for (version, command) in cases {
        failed(&command, version);
    }
    for info in &VERSIONS {
        failed("stone[ ]", info.version);
        failed(r#"stone[enchantments={sharpness:1,"minecraft:sharpness":2}]"#, info.version);
    }
}

/// 遊戲接受、以前卻說是錯誤的寫法。
#[test]
fn whatever_the_game_accepts_can_be_imported() {
    // 少於 6 位的顏色是前面補零。
    for (version, command) in [
        ("26.4.1", r##"stone[custom_name={text:"a",color:"#FFF"}]"##),
        ("1.21.4", r##"stone[custom_name='{"text":"a","color":"#FFF"}']"##),
    ] {
        assert_eq!(parsed(command, version).item.custom_name.unwrap().color.as_deref(), Some("#000FFF"));
    }
    // 0 級的附魔沒有欄位可以放，原樣保留。
    for version in ["1.20.6", "1.21.1"] {
        let item = parsed("stone[enchantments={sharpness:0}]", version).item;
        assert_eq!(item.extra["enchantments"].as_deref(), Some("{sharpness:0}"));
    }
    for array in ["[B;1,2]", "[ I;1]", "[I ; 1b]", "[L;9999999999,0xFF]", r#"uuid("1-2-3-4-5")"#] {
        let command = format!("stone[custom_data={{a:{array}}}]");
        assert!(parsed(&command, "26.4.1").item.extra.contains_key("custom_data"), "{array}");
    }
    assert_eq!(parsed(":stone", "26.4.1").item.id, "stone");
    assert_eq!(parsed("stone[]", "26.4.1").item.id, "stone");
    // 舊版接受損耗等於上限；實體寫法在新版也接受。
    assert_eq!(parsed("iron_sword[damage=250]", "26.3").item.damage, Some(250));
    assert_eq!(parsed(r#"{id:"iron_sword",components:{damage:250}}"#, "26.4.1").item.damage, Some(250));
    assert_eq!(parsed("iron_sword[damage=250,unbreakable={}]", "26.4.1").item.damage, Some(250));
}

#[test]
fn experimental_items_are_noted_on_import() {
    assert_eq!(codes(&parsed("/give @p mace", "1.20.6")), [("id", "experimental")]);
    assert!(parsed("/give @p mace", "1.21").warnings.is_empty());
}

#[test]
fn huge_input_is_refused_quickly() {
    let start = std::time::Instant::now();
    let error = failed(&"a".repeat(MAX_INPUT + 1), "26.4.1");
    assert!(error.position.is_none() && error.message.contains("太長"));
    let error = failed(&"a".repeat(MAX_INPUT), "26.4.1");
    assert!(error.message.chars().count() < 100, "{}", error.message);
    failed(
        &format!("stone[enchantments={{{}}}]", (0..10_000).map(|i| format!("z{i}:1,")).collect::<String>()),
        "26.4.1",
    );
    // 修正前，光是第二項就要十幾秒。
    assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
}

/// 匯入成功的物品，轉成 JSON 再讀回也要成功；堆疊只有 1 MB 時不能當掉。
#[test]
fn deeply_nested_text_is_safe() {
    let run = || {
        for (version, quote) in [("26.4.1", ""), ("1.21.4", "'")] {
            for depth in [31, 32, 60, 127, 200, 1000] {
                let (open, close) = (r#"{text:"a",extra:["#.repeat(depth), "]}".repeat(depth));
                let command = format!("stone[custom_name={quote}{open}\"b\"{close}{quote}]");
                let Ok(result) = parse_item(&command, version) else {
                    assert!(depth > 60, "{version} {depth}");
                    continue;
                };
                assert_eq!(result.item.custom_name.is_some(), depth < 32, "{version} {depth}");
                let json = serde_json::to_string(&result.item).unwrap();
                let back: Item = serde_json::from_str(&json).unwrap();
                assert!(build_item(&back, version, &BuildOptions::default()).is_ok(), "{version} {depth}");
            }
        }
    };
    std::thread::Builder::new().stack_size(1 << 20).spawn(run).unwrap().join().unwrap();
}

/// 對象有錯時，物品的問題也要一起列出。
#[test]
fn a_bad_target_is_reported_with_the_rest() {
    let error = parse_item("/give @a[limit=0] iron_swrod", "26.4.1").unwrap_err();
    assert_eq!((error.position, error.more.len()), (Some(15), 1), "{error:?}");
    assert!(error.message.contains("limit"), "{error:?}");
    assert!(parse_item("/give @e stone", "26.4.1").unwrap_err().message.contains("type=player"));
    let parsed = parse_item(r#"/give @a[name="a b"] stone 2"#, "26.4.1").unwrap();
    assert_eq!((parsed.selector.as_deref(), parsed.item.count), (Some(r#"@a[name="a b"]"#), 2));
}

/// 例子都用遊戲 26.4.1 的解析器確認過會接受。
#[test]
fn capital_booleans_and_float_integers_are_read() {
    let read = |argument: &str| parse_item(argument, "26.4.1").unwrap().item;
    assert_eq!(read("stick[enchantment_glint_override=TRUE]").glint, Some(true));
    assert_eq!(read(r#"stick[custom_name={text:"a",bold:False}]"#).custom_name.unwrap().bold, Some(false));
    let limit = i32::MAX as u32;
    assert_eq!(read("iron_sword[max_damage=2147483647f]").max_damage, Some(limit));
    assert_eq!(read("iron_sword[max_damage=1e12d]").max_damage, Some(limit));
    assert!(parse_item("iron_sword[max_damage=2147483648]", "26.4.1").is_err());
}

#[test]
fn other_commands_are_not_called_wrong() {
    let error = parse_item("/execute as @a run give @s stone", "26.4.1").unwrap_err();
    assert!(error.message.contains("從 give 開始貼") && !error.message.contains("遊戲"), "{}", error.message);
}
