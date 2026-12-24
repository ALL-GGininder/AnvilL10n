use super::*;
use crate::data::VERSIONS;
use crate::item::parse_item;

/// 自編的語言檔：鍵和遊戲相同，文字都不是官方譯名。
fn names() -> Names {
    let lang = [
        ("item.minecraft.iron_sword", "測試鐵劍"),
        ("item.minecraft.potion", "測試藥水"),
        ("item.minecraft.potion.effect.empty", "空的測試藥水"),
        ("item.minecraft.potion.effect.swiftness", "跑快快藥水"),
        ("item.minecraft.music_disc_cat", "測試唱片"),
        ("jukebox_song.minecraft.cat", "作者 - 喵"),
        ("block.minecraft.stone", "測試石頭"),
        ("enchantment.minecraft.sharpness", "很利"),
        ("enchantment.minecraft.mending", "會修"),
        ("enchantment.minecraft.vanishing_curse", "壞詛咒"),
        ("enchantment.level.1", "一"),
        ("enchantment.level.5", "五"),
        ("effect.none", "啥都沒有"),
        ("item.unbreakable", "不會壞"),
        ("item.modifiers.mainhand", "主手："),
        ("item.modifiers.head", "頭："),
        ("item.modifiers.chest", "胸："),
        ("attribute.name.attack_damage", "傷害"),
        ("attribute.name.attack_speed", "速度"),
        ("attribute.name.max_health", "血"),
        ("attribute.name.armor", "護甲"),
        ("attribute.modifier.equals.0", "%s %s"),
        ("attribute.modifier.plus.0", "+%s %s"),
        ("attribute.modifier.plus.1", "+%s%% %s"),
        ("attribute.modifier.take.2", "-%2$s %1$s%%"),
    ];
    Names::from_lang("26.4.1", lang.map(|(key, text)| (key.to_owned(), text.to_owned())).into())
}

fn tip(json: &str) -> Tooltip {
    tooltip(&serde_json::from_str(json).unwrap(), "26.4.1", Some(&names())).unwrap()
}

/// 每行寫成「顏色|文字」，樣式不同的段落用 `+` 接起來。
fn show(tip: &Tooltip) -> Vec<String> {
    let part = |s: &Span| {
        let styles = [(s.bold, "b"), (s.italic, "i"), (s.underlined, "u"), (s.strikethrough, "s"), (s.obfuscated, "o")];
        let styles: String = styles.iter().filter(|(on, _)| *on).map(|(_, name)| *name).collect();
        format!("{}{}|{}", s.color, if styles.is_empty() { styles } else { format!(":{styles}") }, s.text)
    };
    tip.lines.iter().map(|line| line.iter().map(part).collect::<Vec<_>>().join(" + ")).collect()
}

#[test]
fn a_sword_reads_like_the_game() {
    let tip = tip(r#"{"id":"minecraft:iron_sword","custom_name":{"text":"王者之劍","color":"gold","italic":false},
        "lore":[{"text":"第一行"},{"text":"第二行","color":"red","italic":false}],
        "enchantments":{"mending":1,"minecraft:sharpness":5,"vanishing_curse":1},
        "base_stats":{"attack_damage":7},"unbreakable":true}"#);
    let expected = [
        "gold|王者之劍",
        "red|壞詛咒",
        "gray|很利 五",
        "gray|會修",
        "dark_purple:i|第一行",
        "red|第二行",
        "",
        "gray|主手：",
        "dark_green| 7 傷害",
        "dark_green| 1.6 速度",
        "blue|不會壞",
    ];
    assert_eq!(show(&tip), expected);
    assert!(tip.glint && tip.missing.is_none());
}

#[test]
fn names_follow_rarity_enchantments_and_style_inheritance() {
    assert_eq!(show(&tip(r#"{"id":"stone"}"#)), ["white|測試石頭"]);
    assert_eq!(show(&tip(r#"{"id":"iron_sword"}"#))[0], "white|測試鐵劍");
    assert_eq!(show(&tip(r#"{"id":"iron_sword","enchantments":{"mending":1}}"#))[0], "aqua|測試鐵劍");
    assert_eq!(show(&tip(r#"{"id":"stone","extra":{"rarity":"\"epic\""}}"#))[0], "light_purple|測試石頭");
    let nested = tip(
        r#"{"id":"stone","custom_name":{"text":"甲","bold":true,"extra":[{"text":"乙","color":"red"},{"text":"丙","bold":false}]}}"#,
    );
    assert_eq!(show(&nested), ["white:bi|甲 + red:bi|乙 + white:i|丙"]);
}

#[test]
fn enchanted_books_keep_their_colour_and_glow() {
    let tip = tip(r#"{"id":"enchanted_book","enchantments":{"sharpness":5}}"#);
    let color = tip.lines[0][0].color.clone();
    let plain = tooltip(&Item { id: "enchanted_book".into(), ..Item::default() }, "26.4.1", None).unwrap();
    assert_eq!(color, plain.lines[0][0].color, "書裡的附魔不會改變名稱的顏色");
    assert_eq!(show(&tip)[1], "gray|很利 五");
    assert!(tip.glint && plain.glint);
    assert!(
        !super::tooltip(
            &serde_json::from_str(r#"{"id":"iron_sword","enchantments":{"mending":1},"glint":false}"#).unwrap(),
            "26.4.1",
            None
        )
        .unwrap()
        .glint
    );
}

#[test]
fn potions_and_discs_have_their_own_lines() {
    assert_eq!(show(&tip(r#"{"id":"potion"}"#)), ["white|空的測試藥水", "gray|啥都沒有"]);
    for contents in [r#"{potion:\"minecraft:long_swiftness\"}"#, r#"\"swiftness\""#] {
        let tip = tip(&format!(r#"{{"id":"potion","extra":{{"potion_contents":"{contents}"}}}}"#));
        assert_eq!(show(&tip), ["white|跑快快藥水"], "{contents}");
        assert!(tip.missing.unwrap().contains("potion_contents"), "看不懂的內容要說明");
    }
    assert_eq!(show(&tip(r#"{"id":"music_disc_cat"}"#))[1..], ["gray|作者 - 喵"]);
    for id in ["firework_rocket", "decorated_pot", "spawner", "trial_spawner"] {
        assert!(tip(&format!(r#"{{"id":"{id}"}}"#)).missing.is_some(), "{id}");
    }
}

/// 例子和遊戲 26.4.1 的說明框對照過（`docs/acceptance/P3/E2E.md`）。
#[test]
fn enchantments_add_their_own_attribute_lines() {
    let tip = |json: &str, version: &str| show(&tooltip(&serde_json::from_str(json).unwrap(), version, None).unwrap());
    let last = |json: &str| tip(json, "26.4.1").pop().unwrap();
    assert_eq!(last(r#"{"id":"diamond_pickaxe","enchantments":{"efficiency":5}}"#), "blue|+26 mining_efficiency");
    let sword = r#"{"id":"iron_sword","enchantments":{"sharpness":5,"sweeping_edge":3}}"#;
    assert_eq!(last(sword), "blue|+0.75 sweeping_damage_ratio");
    let boots = tip(r#"{"id":"diamond_boots","enchantments":{"depth_strider":3}}"#, "26.4.1");
    assert_eq!(
        boots[2..],
        ["", "gray|穿在腳上時：", "blue|+3 防禦", "blue|+2 盔甲強度", "blue|+1 water_movement_efficiency"]
    );
    // 火焰保護算在整套盔甲，自己一段；減少的燃燒時間對玩家有利。
    let chest = tip(r#"{"id":"diamond_chestplate","enchantments":{"fire_protection":4}}"#, "26.4.1");
    assert_eq!(chest[chest.len() - 3..], ["", "gray|穿戴時：", "blue|-60% burning_time"]);

    // 隱藏附魔時仍然顯示，隱藏屬性時才不顯示。
    let hidden = |part: &str| {
        let json = format!(r#"{{"id":"stone","enchantments":{{"efficiency":1}},"hidden":["{part}"]}}"#);
        tip(&json, "26.4.1")
    };
    assert_eq!(hidden("enchantments")[1..], ["", "gray|拿在主手時：", "blue|+2 mining_efficiency"]);
    assert_eq!(hidden("attribute_modifiers")[1..], ["gray|efficiency I"]);
    // 移除物品的屬性後，附魔的還在。
    let removed = r#"{"id":"iron_sword","enchantments":{"sweeping_edge":3},"extra":{"attribute_modifiers":null}}"#;
    assert_eq!(tip(removed, "26.4.1")[2..], ["", "gray|拿在主手時：", "blue|+0.75 sweeping_damage_ratio"]);

    // 附魔書裡的附魔還沒生效；1.20.6 以前沒有這種屬性。
    assert_eq!(tip(r#"{"id":"enchanted_book","enchantments":{"efficiency":5}}"#, "26.4.1").len(), 2);
    assert_eq!(tip(sword, "1.20.6").len(), tip(sword, "1.21").len() - 1);
}

#[test]
fn attributes_are_grouped_by_slot_with_signs_and_colours() {
    let tip = tip(r#"{"id":"stone","attributes":[
        {"attribute":"max_health","amount":4,"operation":"add_value","slot":"head"},
        {"attribute":"armor","amount":0.125,"operation":"add_multiplied_base","slot":"chest"},
        {"attribute":"max_health","amount":-0.5,"operation":"add_multiplied_total","slot":"head"},
        {"attribute":"armor","amount":0,"operation":"add_value","slot":"mainhand"}]}"#);
    let expected = [
        "white|測試石頭",
        "",
        "gray|主手：",
        "",
        "gray|胸：",
        "blue|+12.5% 護甲",
        "",
        "gray|頭：",
        "blue|+4 血",
        "red|-血 50%",
    ];
    assert_eq!(show(&tip), expected);
}

#[test]
fn armour_keeps_its_native_lines() {
    let tip = tooltip(&Item { id: "diamond_chestplate".into(), ..Item::default() }, "26.4.1", None).unwrap();
    assert_eq!(show(&tip)[1..], ["", "gray|穿在身上時：", "blue|+8 防禦", "blue|+2 盔甲強度"]);
    // 遊戲把抗擊退乘上 10 倍顯示。
    let tip = tooltip(&Item { id: "netherite_chestplate".into(), ..Item::default() }, "26.4.1", None).unwrap();
    assert!(show(&tip).contains(&"blue|+1 抗擊退".to_owned()));
}

#[test]
fn hidden_parts_disappear() {
    let all = r#""enchantments":{"sharpness":5},"lore":[{"text":"字"}],"unbreakable":true"#;
    let tip_of = |more: &str| show(&tip(&format!(r#"{{"id":"iron_sword",{all}{more}}}"#)));
    assert!(tip_of(r#","hide_tooltip":true"#).is_empty());
    let left = tip_of(r#","hidden":["minecraft:enchantments","lore","attribute_modifiers","unbreakable"]"#);
    assert_eq!(left, ["aqua|測試鐵劍"]);
    let book = show(&tip(r#"{"id":"enchanted_book","enchantments":{"sharpness":5},"hidden":["enchantments"]}"#));
    assert_eq!(book.len(), 1);
    assert_eq!(tip(r#"{"id":"iron_sword","extra":{"attribute_modifiers":null}}"#).lines.len(), 1);
}

/// 指令省略的附魔，說明框、名稱的顏色和光澤也都不算。
#[test]
fn omitted_enchantments_leave_no_trace() {
    let item = |more: &str| -> Item {
        serde_json::from_str(&format!(r#"{{"id":"iron_sword","enchantments":{{"lunge":5{more}}}}}"#)).unwrap()
    };
    let old = tooltip(&item(""), "1.20.5", None).unwrap();
    assert_eq!(old, tooltip(&Item { id: "iron_sword".into(), ..Item::default() }, "1.20.5", None).unwrap());
    assert!(!old.glint && show(&old)[0].starts_with("white|"));

    let built = crate::build_item(&item(""), "1.20.5", &Default::default()).unwrap();
    assert!(!built.command.contains("lunge") && built.warnings.iter().any(|w| w.code == "unsupported"));

    // 其他版本有，或同時有別的附魔時照常。
    assert_eq!(show(&tooltip(&item(""), "26.4.1", None).unwrap())[..2], ["aqua|iron_sword", "gray|lunge V"]);
    let both = tooltip(&item(r#","sharpness":1"#), "1.20.5", None).unwrap();
    assert_eq!(show(&both)[..2], ["aqua|iron_sword", "gray|sharpness I"]);
    assert!(both.glint);
    // 資料包的附魔會寫進指令，也要顯示。
    let pack = tooltip(&item(r#","demo:frost":2"#), "26.4.1", None).unwrap();
    assert!(show(&pack).contains(&"gray|demo:frost II".to_owned()));
}

#[test]
fn components_in_extra_count_too() {
    let tip = |id: &str, extra: &str, version: &str| {
        let item: Item = serde_json::from_str(&format!(r#"{{"id":"{id}","extra":{{{extra}}}}}"#)).unwrap();
        tooltip(&item, version, None).unwrap()
    };
    let shows = |tip: &Tooltip| show(tip).contains(&"blue|無法破壞".to_owned());
    assert!(shows(&tip("stone", r#""unbreakable":"{}""#, "26.4.1")));
    assert!(shows(&tip("stone", r#""minecraft:unbreakable":"{show_in_tooltip:true}""#, "1.21.4")));
    assert!(!shows(&tip("stone", r#""unbreakable":"{show_in_tooltip:false}""#, "1.21.4")));
    assert!(!shows(&tip("stone", r#""unbreakable":null"#, "26.4.1")));

    assert!(tip("stone", r#""hide_tooltip":"{}""#, "1.21.4").lines.is_empty());
    // 1.21.5 起沒有這個元件，指令會省略。
    assert!(!tip("stone", r#""hide_tooltip":"{}""#, "26.4.1").lines.is_empty());

    let glint = |id, value: &str, version| tip(id, &format!(r#""enchantment_glint_override":{value}"#), version).glint;
    assert!(glint("stone", r#""true""#, "26.4.1") && glint("stone", r#""1b""#, "1.20.5"));
    assert!(!glint("nether_star", r#""false""#, "26.4.1") && !glint("nether_star", "null", "26.4.1"));
    // 1.21 以前的指令不能移除元件。
    assert!(glint("nether_star", "null", "1.20.5"));
}

#[test]
fn levels_beyond_ten_show_the_key_like_the_game() {
    let tip = |level: u32, names: Option<&Names>| {
        let item =
            Item { id: "iron_sword".into(), enchantments: [("sharpness".into(), level)].into(), ..Item::default() };
        show(&tooltip(&item, "26.4.1", names).unwrap())[1].clone()
    };
    assert_eq!(tip(11, Some(&names())), "gray|很利 enchantment.level.11");
    assert_eq!(tip(5, None), "gray|sharpness V");
    assert_eq!(tip(255, None), "gray|sharpness enchantment.level.255");
}

/// 說明框顯示的數字，和指令解析回來的相同。
#[test]
fn numbers_match_the_command() {
    let item: Item =
        serde_json::from_str(r#"{"id":"iron_axe","base_stats":{"attack_damage":12.5,"attack_speed":0.5}}"#).unwrap();
    for info in VERSIONS {
        let shown = tooltip(&item, info.version, None).unwrap();
        let built = crate::build_item(&item, info.version, &Default::default()).unwrap();
        let back = parse_item(&built.command, info.version).unwrap().item;
        assert_eq!(tooltip(&back, info.version, None).unwrap(), shown, "{}", info.version);
        assert_eq!(
            show(&shown)[2..],
            ["gray|拿在主手時：", "dark_green| 12.5 攻擊傷害", "dark_green| 0.5 攻擊速度"],
            "{}",
            info.version
        );
    }
}

#[test]
fn templates_accept_every_form() {
    assert_eq!(fill("+%s%% %s", &["1", "甲"]), "+1% 甲");
    assert_eq!(fill("%2$s：%1$s", &["1", "甲"]), "甲：1");
    assert_eq!(fill("100% 中文 %", &["1"]), "100% 中文 %");
    assert_eq!(fill("%s%s", &["1"]), "1");
    assert_eq!([0.5, 7.0, 100.0, 1.6, 0.333].map(short_number), ["0.5", "7", "100", "1.6", "0.33"]);
    assert_eq!(short_number(1e24), "1000000000000000000000000");
}

#[test]
fn the_catalog_lists_curses_last() {
    let catalog = catalog("26.4.1", Some(&names())).unwrap();
    let curses = catalog.enchantments.iter().position(|e| e.curse).unwrap();
    assert!(catalog.enchantments[curses..].iter().all(|e| e.curse));
    let sharpness = catalog.enchantments.iter().find(|e| e.id == "sharpness").unwrap();
    assert_eq!((sharpness.name.as_str(), sharpness.max_level), ("很利", 5));
    assert!(sharpness.exclusive.contains(&"smite".to_owned()));
    assert!(catalog.attributes.iter().any(|a| a.id == "max_health" && a.name == "血"));
    let id = "name_tag_distance";
    assert!(catalog.attributes.iter().any(|a| a.id == id && a.name == id), "沒有譯名時顯示 ID，不是翻譯鍵的名稱");
    let lang = [("attribute.name.nameplate_distance".to_owned(), "名牌多遠".to_owned())].into();
    assert_eq!(Words(Some(&Names::from_lang("26.4.1", lang))).attribute(id), "名牌多遠");
    assert!(super::catalog("1.12.2", None).is_none());
}

/// 指令會省略的隱藏，預覽也不能藏；兩邊不同時，使用者會以為有效。
#[test]
fn hiding_follows_the_command() {
    let shown = |json: &str, version: &str| {
        let item: Item = serde_json::from_str(json).unwrap();
        let tip = tooltip(&item, version, None).unwrap();
        tip.lines.iter().flatten().map(|span| span.text.clone()).collect::<Vec<_>>().join("|")
    };
    let lore = r#"{"id":"stone","lore":[{"text":"甲"}],"hidden":["lore"]}"#;
    assert!(!shown(lore, "26.4.1").contains('甲'));
    assert!(shown(lore, "1.21.4").contains('甲'));

    // 效率帶來的屬性：物品自己沒有屬性時，也要寫進指令才藏得起來。
    let shears: Item =
        serde_json::from_str(r#"{"id":"shears","enchantments":{"efficiency":5},"hidden":["attribute_modifiers"]}"#).unwrap();
    let built = |version| crate::build_item(&shears, version, &Default::default()).unwrap().argument;
    assert!(built("1.21.4").contains("attribute_modifiers={modifiers:[],show_in_tooltip:false}"), "{}", built("1.21.4"));
    assert!(built("26.4.1").contains("hidden_components"), "{}", built("26.4.1"));
}
