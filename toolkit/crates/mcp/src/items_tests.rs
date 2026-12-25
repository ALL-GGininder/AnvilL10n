use std::fs;
use std::path::Path;

use rmcp::ServiceExt;

use super::*;

const LATEST: &str = "26.4.1";

/// 自編的遊戲資料夾：一個正式版，語言檔只有幾個名稱。
fn game(root: &Path) {
    install(root, "98.2", "2030-01-01", "0123456789abcdef0123456789abcdef01234567", "鐵劍");
}

fn install(root: &Path, id: &str, date: &str, hash: &str, sword: &str) {
    let version = root.join("versions").join(id);
    let write = |path: PathBuf, text: String| {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    let info = json!({"type": "release", "releaseTime": format!("{date}T00:00:00+00:00"), "assetIndex": {"id": id}});
    write(version.join(format!("{id}.json")), info.to_string());
    write(version.join(format!("{id}.jar")), String::new());
    let index = json!({"objects": {"minecraft/lang/zh_tw.json": {"hash": hash}}});
    write(root.join(format!("assets/indexes/{id}.json")), index.to_string());
    let lang = json!({
        "item.minecraft.iron_sword": sword,
        "item.minecraft.diamond_sword": "鑽石劍",
        "enchantment.minecraft.sharpness": "鋒利",
    });
    write(root.join("assets/objects").join(&hash[..2]).join(hash), lang.to_string());
}

fn with_game() -> (tempfile::TempDir, Items) {
    let dir = tempfile::tempdir().unwrap();
    game(dir.path());
    let items = Items::with_game(dir.path().into());
    (dir, items)
}

fn without_game() -> Items {
    Items::with_game("Z:/沒有這個資料夾".into())
}

fn call(items: &Items, tool: &str, arguments: Value) -> CallToolResult {
    items.call(tool, arguments.as_object().unwrap().clone()).unwrap()
}

fn good(items: &Items, tool: &str, arguments: Value) -> Value {
    let result = call(items, tool, arguments);
    assert_eq!(result.is_error, Some(false), "{result:?}");
    let value = result.structured_content.unwrap();
    // 不支援 structuredContent 的用戶端只看得到文字，內容要相同。
    assert_eq!(serde_json::from_str::<Value>(text(&result.content)).unwrap(), value);
    value
}

/// 失敗時的文字和資料。
fn bad(items: &Items, tool: &str, arguments: Value) -> (String, Value) {
    let result = call(items, tool, arguments);
    assert_eq!(result.is_error, Some(true), "{result:?}");
    let data = result.structured_content.unwrap();
    let text = text(&result.content).to_owned();
    assert_eq!(data["message"], text);
    (text, data)
}

fn text(content: &[ContentBlock]) -> &str {
    assert_eq!(content.len(), 1);
    &content[0].as_text().unwrap().text
}

fn error_fields(data: &Value) -> Vec<&str> {
    data["errors"].as_array().unwrap().iter().map(|e| e["field"].as_str().unwrap()).collect()
}

fn codes(built: &Value) -> Vec<(&str, &str)> {
    let list = built["warnings"].as_array().unwrap();
    list.iter().map(|w| (w["field"].as_str().unwrap(), w["code"].as_str().unwrap())).collect()
}

// ── search_items ──

#[test]
fn a_game_version_installed_later_is_used_without_restarting() {
    let (dir, items) = with_game();
    let sword = |items: &Items| {
        let found = good(items, "describe_item", json!({"id": "iron_sword", "version": LATEST}));
        found["name"].as_str().unwrap().to_owned()
    };
    assert_eq!(sword(&items), "鐵劍");
    install(dir.path(), LATEST, "2026-09-01", "fedcba9876543210fedcba9876543210fedcba98", "目標版本的鐵劍");
    assert_eq!(sword(&items), "目標版本的鐵劍");
    // 遊戲資料夾不見了，讀過的還是能用。
    fs::remove_dir_all(dir.path().join("versions")).unwrap();
    assert_eq!(sword(&items), "目標版本的鐵劍");
}

#[test]
fn search_accepts_chinese_and_english() {
    let (_dir, items) = with_game();
    for query in ["鐵劍", "iron_sword", "minecraft:iron_sword", "Iron Sword"] {
        let found = good(&items, "search_items", json!({"query": query, "version": LATEST}));
        assert_eq!(found["items"][0], json!({"id": "iron_sword", "name": "鐵劍"}), "{query}");
        assert_eq!((&found["approximate"], &found["names_from"]), (&json!(false), &json!("98.2")));
    }
    let found = good(&items, "search_items", json!({"query": "劍", "version": LATEST, "limit": 1}));
    assert_eq!((found["items"].as_array().unwrap().len(), &found["total"]), (1, &json!(2)));
}

#[test]
fn chinese_search_without_a_language_file_asks_for_the_id() {
    let items = without_game();
    let (text, _) = bad(&items, "search_items", json!({"query": "鐵劍", "version": LATEST}));
    assert!(text.contains("請改用英文 ID") && text.contains("找不到 Minecraft"), "{text}");
    // 英文照常可用，並說明為什麼沒有名稱。
    let found = good(&items, "search_items", json!({"query": "iron_sword", "version": LATEST}));
    assert_eq!(found["items"][0], json!({"id": "iron_sword"}));
    let missing = found["names_missing"].as_str().unwrap();
    // 資料夾常有 Windows 帳號名稱，不能交給 Agent。
    assert!(missing.contains("找不到 Minecraft") && !missing.contains(['\\', '/', '「']), "{missing}");
}

/// 使用者中途裝好遊戲，不必重新連線。
#[test]
fn names_are_picked_up_later() {
    let dir = tempfile::tempdir().unwrap();
    let items = Items::with_game(dir.path().into());
    bad(&items, "search_items", json!({"query": "鐵劍", "version": LATEST}));
    game(dir.path());
    good(&items, "search_items", json!({"query": "鐵劍", "version": LATEST}));
}

#[test]
fn an_empty_result_is_explained() {
    let (_dir, items) = with_game();
    let none = good(&items, "search_items", json!({"query": "沒有這種東西", "version": LATEST}));
    assert_eq!((&none["total"], none["note"].as_str().unwrap().contains("沒有找到")), (&json!(0), true));
    let near = good(&items, "search_items", json!({"query": "iron_swrod", "version": LATEST}));
    assert_eq!((&near["approximate"], &near["items"][0]["id"]), (&json!(true), &json!("iron_sword")));
    assert!(near["note"].as_str().unwrap().contains("請先確認"));
    let (text, _) = bad(&items, "search_items", json!({"query": " ", "version": LATEST}));
    assert!(text.contains("沒有填要找的名稱"), "{text}");
}

// ── describe_item ──

#[test]
fn describe_uses_the_same_fields_as_the_item() {
    let (_dir, items) = with_game();
    let sword = good(&items, "describe_item", json!({"id": "minecraft:iron_sword", "version": LATEST}));
    assert_eq!(sword["name"], "鐵劍");
    assert_eq!(sword["base_stats"], json!({"attack_damage": 6.0, "attack_speed": 1.6}));
    assert_eq!((&sword["max_damage"], &sword["max_stack_size"]), (&json!(250), &json!(1)));
    let sharpness = sword["enchantments"].as_array().unwrap().iter().find(|e| e["id"] == "sharpness").unwrap();
    assert_eq!((&sharpness["name"], &sharpness["max_level"]), (&json!("鋒利"), &json!(5)));
    // 查到的數值原樣填回 build_item，等於沒有改。
    let armor = good(&items, "describe_item", json!({"id": "iron_chestplate", "version": LATEST}));
    for native in [sword, armor] {
        let mut item = json!({"id": native["id"], "max_damage": native["max_damage"]});
        for field in ["base_stats", "attributes"] {
            if !native[field].is_null() {
                item[field] = native[field].clone();
            }
        }
        let built = good(&items, "build_item", json!({"item": item, "version": LATEST}));
        let id = native["id"].as_str().unwrap();
        assert_eq!(built["argument"], format!("{id}[max_damage={}]", native["max_damage"]));
    }
}

#[test]
fn unknown_items_come_with_near_ids() {
    let (_dir, items) = with_game();
    let (text, data) = bad(&items, "describe_item", json!({"id": "iron_swrod", "version": LATEST}));
    assert!(text.contains("相近的 ID：iron_sword（鐵劍）"), "{text}");
    assert_eq!(data["near"][0]["id"], "iron_sword");
    let (text, _) = bad(&items, "describe_item", json!({"id": "鐵劍", "version": LATEST}));
    assert!(text.contains("iron_sword（鐵劍）"), "{text}");
    let (text, _) = bad(&items, "describe_item", json!({"id": "copper_sword", "version": "1.21.4"}));
    assert!(text.contains("1.21.9～26.4.1 才有") && text.contains("相近的 ID"), "{text}");
    let (text, _) = bad(&items, "describe_item", json!({"id": "zzzzzzzz", "version": LATEST}));
    assert!(text.contains("search_items"), "{text}");
    let (text, _) = bad(&without_game(), "describe_item", json!({"id": "鐵劍", "version": LATEST}));
    assert!(text.contains("要填英文 ID") && text.contains("找不到 Minecraft"), "{text}");
}

// ── build_item ──

/// 計畫 5.2 的範例與指令，逐字相同。
#[test]
fn build_gives_the_command_from_the_plan() {
    let command = r#"/give @p iron_sword[custom_name={text:"王者之劍",color:"gold",italic:false},enchantments={sharpness:5},attribute_modifiers=[{type:"attack_damage",id:"base_attack_damage",amount:6,operation:"add_value",slot:"mainhand"},{type:"attack_speed",id:"base_attack_speed",amount:-2.4,operation:"add_value",slot:"mainhand"}]]"#;
    let item = json!({
        "id": "minecraft:iron_sword",
        "custom_name": {"text": "王者之劍", "color": "gold", "italic": false},
        "enchantments": {"minecraft:sharpness": 5},
        "base_stats": {"attack_damage": 7},
    });
    let items = without_game();
    let built = good(&items, "build_item", json!({"item": item, "version": LATEST}));
    assert_eq!(built["command"], command);
    assert_eq!(built["length_utf16"], command.encode_utf16().count());
    assert_eq!(codes(&built), [("", "use_command_block")]);
    assert_eq!(built["support"], "verified");
    let stack = built["stack_snbt"].as_str().unwrap();
    assert_eq!(anvilkit_core::compare_items(command, stack, LATEST).unwrap(), [""; 0]);
    // 常見的其他填法：選填的填 null、整數寫成 5.0、整個 item 包成字串。
    let mut loose = item.clone();
    loose["enchantments"]["minecraft:sharpness"] = json!(5.0);
    loose["lore"] = Value::Null;
    loose["max_damage"] = Value::Null;
    for item in [loose.clone(), loose.to_string().into()] {
        let built = good(&items, "build_item", json!({"item": item, "version": LATEST, "selector": null}));
        assert_eq!(built["command"], command);
    }
    let built = good(&items, "build_item", json!({"item": {"id": "stone"}, "version": LATEST, "selector": "@a"}));
    assert_eq!(built["command"], "/give @a stone");
}

/// 格式不對的欄位和內容不對的欄位，一次全部列出。
#[test]
fn build_lists_every_wrong_field() {
    let items = without_game();
    let item = json!({
        "id": "iron_sword",
        "enchantment": {"sharpness": 5},
        "enchantments": {"sharpness": 300, "smite": "5"},
        "custom_name": "王者之劍",
        "lore": [{"text": "一"}, {"txt": "二"}],
        "base_stats": {"attack_damage": "7"},
        "attributes": [
            {"attribute": "max_helth", "amount": 4, "operation": "add_value"},
            {"attribute": "luck", "amount": 1, "operation": "add"},
        ],
        "max_stack_size": -1,
        "extra": {"rarityy": "epic"},
        "hidden": ["enchantmets"],
    });
    let (text, data) = bad(&items, "build_item", json!({"item": item, "version": LATEST, "count": 3}));
    let fields = error_fields(&data);
    for field in [
        "count",
        "enchantment",
        "enchantments.sharpness",
        "enchantments.smite",
        "custom_name",
        "lore.1.txt",
        "lore.1.text",
        "base_stats.attack_damage",
        "attributes.1.operation",
        "max_stack_size",
        "extra.rarityy",
        "hidden",
    ] {
        assert!(fields.contains(&field), "沒有列出 {field}：{fields:?}");
        assert!(text.contains(&format!("- {field}：")), "{text}");
    }
    assert!(text.contains(&format!("有 {} 個地方要修正", fields.len())), "{text}");
    assert!(text.contains("可以填：add_value、add_multiplied_base、add_multiplied_total"), "{text}");
    assert!(text.contains("可以用的欄位：") && text.contains("是不是「enchantments」"), "{text}");
}

#[test]
fn build_reports_wrong_ids_together() {
    let items = without_game();
    let item = json!({
        "id": "iron_swrod",
        "enchantments": {"sharpnes": 5},
        "attributes": [{"attribute": "max_helth", "amount": 4, "operation": "add_value"}],
        "extra": {"rarityy": "epic"},
    });
    let (text, data) = bad(&items, "build_item", json!({"item": item, "version": LATEST, "selector": "@"}));
    let mut fields = error_fields(&data);
    fields.sort();
    assert_eq!(fields, ["attributes.0.attribute", "enchantments.sharpnes", "extra.rarityy", "id", "selector"]);
    for near in ["iron_sword", "sharpness", "max_health", "rarity"] {
        assert!(text.contains(&format!("是不是「{near}」")), "{text}");
    }
}

/// 同一個欄位裡，格式錯誤不能藏住其他項目的錯誤。
#[test]
fn a_wrong_entry_does_not_hide_its_neighbours() {
    let items = without_game();
    let good = |attribute: &str| json!({"attribute": attribute, "amount": 1, "operation": "add_value"});
    let mut bad_id = good("max_helth");
    bad_id["id"] = "不行".into();
    let mut no_amount = good("armour");
    no_amount["amount"] = "x".into();
    for (field, value, expected) in [
        ("enchantments", json!({"sharpnes": 5, "smite": 999}), vec!["enchantments.sharpnes", "enchantments.smite"]),
        // 等級和 ID 都不對：兩個都要說。
        ("enchantments", json!({"sharpnes": 999}), vec!["enchantments.sharpnes", "enchantments.sharpnes"]),
        (
            "attributes",
            json!([bad_id, no_amount, 3, {"amount": 1, "operation": "add_value", "slot": "頭"}]),
            vec![
                "attributes.0.attribute",
                "attributes.0.id",
                "attributes.1.amount",
                "attributes.1.attribute",
                "attributes.2",
                "attributes.3.attribute",
                "attributes.3.slot",
            ],
        ),
        ("custom_name", json!({"color": "金色", "bold": "yes"}), {
            vec!["custom_name.bold", "custom_name.color", "custom_name.text"]
        }),
        (
            "lore",
            json!([{"text": "一", "color": "紅"}, {"txt": "y"}, "三", {"text": "四", "extra": [{"color": "綠"}]}]),
            vec!["lore.0.color", "lore.1.text", "lore.1.txt", "lore.2", "lore.3.extra.0.color", "lore.3.extra.0.text"],
        ),
        (
            "extra",
            json!({"rarityy": 1, "rarity": 2, "food": "{", "custom_data": "3"}),
            vec!["extra.custom_data", "extra.food", "extra.rarity", "extra.rarityy", "extra.rarityy"],
        ),
    ] {
        let mut item = json!({"id": "iron_sword"});
        item[field] = value;
        let (text, data) = bad(&items, "build_item", json!({"item": item, "version": LATEST}));
        let mut fields = error_fields(&data);
        fields.sort();
        assert_eq!(fields, expected, "{text}");
    }
}

/// 一個欄位格式不對時，不能因此多報別的欄位有錯，但要說明還有沒檢查的。
#[test]
fn a_wrong_field_does_not_blame_the_others() {
    let items = without_game();
    for (item, expected) in [
        (json!({"id": "stick", "max_damage": 10, "damage": 0, "max_stack_size": "1"}), "max_stack_size"),
        (json!({"id": "stick", "max_damage": 10, "extra": {"max_stack_size": 1}}), "extra.max_stack_size"),
        (json!({"id": "iron_swrod", "count": 500}), "id"),
    ] {
        let (text, data) = bad(&items, "build_item", json!({"item": item, "version": LATEST}));
        assert_eq!(error_fields(&data), [expected]);
        assert!(text.contains("要等上面的問題改好才能檢查"), "{text}");
    }
    let (text, _) = bad(&items, "build_item", json!({"item": {"id": "stick", "glint": 1}, "version": LATEST}));
    assert!(!text.contains("要等上面"), "{text}");
}

/// 填中文時，說明要填英文，查得到就直接給 ID。
#[test]
fn chinese_ids_come_with_the_next_step() {
    let (_dir, with_names) = with_game();
    let item = json!({
        "id": "鐵劍",
        "enchantments": {"鋒利": 5, "沒有這種": 1},
        "attributes": [{"attribute": "最大生命", "amount": 1, "operation": "add_value"}],
    });
    let (text, _) = bad(&with_names, "build_item", json!({"item": item, "version": LATEST}));
    for part in ["相近的 ID：iron_sword（鐵劍）", "要填英文 ID：sharpness。", "describe_item 查", "全部的屬性列在"]
    {
        assert!(text.contains(part), "{part}：{text}");
    }
    let (text, _) = bad(&without_game(), "build_item", json!({"item": item, "version": LATEST}));
    assert!(text.contains("這裡要填英文 ID。沒有中文名稱：") && !text.contains("sharpness"), "{text}");
    let (text, _) = bad(&with_names, "build_item", json!({"item": {"id": "zzzzzzzz"}, "version": LATEST}));
    assert!(text.contains("請先用 search_items"), "{text}");
}

/// `parse_item` 已經知道遊戲不會接受的內容，不能當成功輸出。
#[test]
fn build_never_returns_what_parse_rejects() {
    let items = without_game();
    let command = "/give @p iron_sword[attribute_modifiers={modifiers:[]}]";
    let old = good(&items, "parse_item", json!({"command": command, "version": "1.21.4"}));
    good(&items, "build_item", json!({"item": old["item"], "version": "1.21.4"}));
    let (text, data) = bad(&items, "build_item", json!({"item": old["item"], "version": LATEST}));
    assert_eq!(error_fields(&data), ["extra.attribute_modifiers"]);
    assert!(text.contains("1.21.5 起取消了「modifiers」這一層"), "{text}");
    // 位置從那一段內容開始算。
    let item = json!({"id": "iron_sword", "extra": {"minecraft:rarity": " \"legendary\"", "custom_data": "{a:1}"}});
    let (text, data) = bad(&items, "build_item", json!({"item": item, "version": LATEST}));
    assert_eq!(error_fields(&data), ["extra.minecraft:rarity"]);
    assert!(text.contains("第 1 個字元：稀有度要是"), "{text}");
    // 耐久和堆疊要一起看，單獨看會怪錯。
    let item = json!({"id": "stick", "max_stack_size": 1, "damage": 0, "extra": {"max_damage": "50"}});
    good(&items, "build_item", json!({"item": item, "version": LATEST}));
    let item = json!({"id": "stick", "extra": {"max_damage": "\"多\""}});
    let (_, data) = bad(&items, "build_item", json!({"item": item, "version": LATEST}));
    assert_eq!(error_fields(&data), ["extra.max_damage"]);
}

/// 查到的內容原樣填回去，全部的物品都要能用。
#[test]
fn every_description_can_be_filled_back() {
    let items = without_game();
    let mut hidden = 0;
    for version in ["1.20.6", "1.21.8", LATEST] {
        for data in version_data(version).unwrap().items.iter().filter(|i| i.id != "air") {
            let native = good(&items, "describe_item", json!({"id": data.id, "version": version}));
            hidden += usize::from(!native["hidden_attributes"].is_null());
            assert!(native.as_object().unwrap().values().all(|value| !value.is_null()), "{native}");
            let mut item = json!({"id": data.id});
            for field in ["base_stats", "attributes"] {
                if let Some(value) = native.get(field) {
                    item[field] = value.clone();
                }
            }
            let built = good(&items, "build_item", json!({"item": item, "version": version}));
            assert_eq!(built["argument"], data.id, "{version}");
        }
    }
    assert!(hidden > 0, "沒有測到有隱藏屬性的物品");
}

/// 異常的大量內容要很快被拒絕，不能卡住同一條連線的其他請求。
#[test]
fn huge_lists_are_refused_quickly() {
    let items = without_game();
    let many = |n: usize, start: &str| (0..n).map(|i| (format!("{start}{i}"), json!(1))).collect::<JsonObject>();
    let start = std::time::Instant::now();
    let modifier = json!({"attribute": "armor", "amount": 1, "operation": "add_value"});
    for (field, value) in [
        ("attributes", json!(vec![modifier.clone(); 20_000])),
        ("enchantments", many(20_000, "a:b").into()),
        ("extra", many(20_000, "c").into()),
        ("hidden", json!(vec!["enchantmets"; 20_000])),
    ] {
        let mut item = json!({"id": "stone"});
        item[field] = value;
        let (text, data) = bad(&items, "build_item", json!({"item": item, "version": LATEST}));
        assert_eq!(error_fields(&data), [field]);
        assert!(text.contains("有 20000 項，最多") && text.contains("還沒有檢查"), "{text}");
    }
    // 上限以內最慢的情況。
    let item = json!({"id": "stone", "attributes": vec![modifier; 625]});
    bad(&items, "build_item", json!({"item": item, "version": LATEST}));
    let took = start.elapsed();
    assert!(took.as_secs() < 10, "{took:?}");
}

#[test]
fn build_explains_missing_arguments() {
    let items = without_game();
    for (arguments, expected) in [
        (json!({}), vec!["item", "version"]),
        (json!({"item": {}, "version": LATEST}), vec!["id"]),
        (json!({"item": "iron_sword", "version": LATEST}), vec!["item"]),
        (json!({"item": {"id": "stone", "version": LATEST}, "version": LATEST}), vec!["item.version"]),
        (json!({"item": null, "version": null}), vec!["item", "version"]),
    ] {
        let (_, data) = bad(&items, "build_item", arguments.clone());
        assert_eq!(error_fields(&data), expected, "{arguments}");
    }
}

// ── parse_item ──

/// 照模擬圖抄下的錯誤指令（計畫附錄 A.6 的 P1）。
const MOCKUP: &str = r#"/give @p minecraft:iron_sword[custom_name='{"text":"王者之劍","color":"gold","bold":true}',attribute_modiifers=[{type:"generic.attack_damage",amount:7,id:"attack_damage",slot:"mainhand"}]]"#;

#[test]
fn parse_points_at_every_problem() {
    let (text, data) = bad(&without_game(), "parse_item", json!({"command": MOCKUP, "version": "26.4"}));
    let errors = data["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 4, "{text}");
    for error in errors {
        // 位置和那一段文字要對得起來。
        let at = error["position"].as_u64().unwrap() as usize;
        let rest = String::from_utf16(&MOCKUP.encode_utf16().skip(at).collect::<Vec<_>>()).unwrap();
        assert!(!rest.is_empty() && rest.starts_with(error["at"].as_str().unwrap()), "{error}");
    }
    assert!(errors[1]["at"].as_str().unwrap().starts_with("attribute_modiifers"));
    let line = format!("- 第 {} 個字元「attribute_modiifers", errors[1]["position"].as_u64().unwrap() + 1);
    assert!(text.contains(&line), "{text}");
    let (text, _) = bad(&without_game(), "parse_item", json!({"command": "/give @p stone[", "version": "26.4"}));
    assert!(text.contains("（結尾）"), "{text}");
}

/// 讀得懂但不能照樣執行的指令，匯入時就要提醒。
#[test]
fn parse_warns_about_what_build_refuses() {
    let items = without_game();
    let command = json!({"command": "/give @p iron_sword 6400", "version": LATEST});
    let parsed = good(&items, "parse_item", command);
    assert_eq!(codes(&parsed), [("count", "not_buildable")]);
    assert!(parsed["warnings"][0]["message"].as_str().unwrap().contains("一次最多給 100 疊"));
    let (_, data) = bad(&items, "build_item", json!({"item": parsed["item"], "version": LATEST}));
    assert_eq!(error_fields(&data), ["count"]);
    let parsed = good(&items, "parse_item", json!({"command": "/give @p iron_sword 100", "version": LATEST}));
    assert_eq!(codes(&parsed), []);
}

#[test]
fn unsupported_versions_list_the_supported_ones() {
    let items = without_game();
    for (tool, mut arguments) in [
        ("search_items", json!({"query": "stone"})),
        ("describe_item", json!({"id": "stone"})),
        ("build_item", json!({"item": {"id": "stone"}})),
        ("parse_item", json!({"command": "/give @p stone"})),
    ] {
        arguments["version"] = "1.20.4".into();
        let (text, data) = bad(&items, tool, arguments.clone());
        assert_eq!(error_fields(&data), ["version"]);
        for info in &VERSIONS {
            assert!(text.contains(info.version), "{tool}：{text}");
        }
        // 一定要指定，不替使用者猜。
        arguments.as_object_mut().unwrap().remove("version");
        let (text, _) = bad(&items, tool, arguments);
        assert!(text.contains("version：沒有填，這是必填的欄位"), "{tool}：{text}");
    }
}

/// 換目標版本：`extra` 一定有提醒，新版本沒有的元件會說明已省略。
#[test]
fn extra_is_flagged_when_the_version_changes() {
    let items = without_game();
    let command = r#"/give @a apple[rarity="epic",hide_additional_tooltip={},food={nutrition:1,saturation:2.0f}] 2"#;
    let mut parsed = good(&items, "parse_item", json!({"command": command, "version": "1.21.4"}));
    assert_eq!(parsed["selector"], "@a");
    assert_eq!(parsed["item"]["count"], 2);
    assert_eq!(parsed["item"]["extra"]["food"], "{nutrition:1,saturation:2.0f}");
    let build = |version: &str, parsed: &Value| {
        let arguments = json!({"item": parsed["item"], "version": version, "selector": parsed["selector"]});
        good(&items, "build_item", arguments)
    };
    // 同一個版本來回相同，看不懂的元件原樣保留。
    let same = build("1.21.4", &parsed);
    let again = same["command"].as_str().unwrap();
    assert_eq!(anvilkit_core::compare_items(command, again, "1.21.4").unwrap(), [""; 0]);
    assert!(again.contains("food={nutrition:1,saturation:2.0f}"), "{again}");
    let newer = build(LATEST, &parsed);
    let codes = codes(&newer);
    assert!(codes.contains(&("extra.food", "extra_not_checked")), "{codes:?}");
    assert!(codes.contains(&("extra.hide_additional_tooltip", "unsupported")), "{codes:?}");
    assert!(!newer["command"].as_str().unwrap().contains("hide_additional_tooltip"));
    // 沒有 extra 就不必提醒。
    parsed["item"].as_object_mut().unwrap().remove("extra");
    assert!(build(LATEST, &parsed)["warnings"].as_array().unwrap().is_empty());
}

// ── 工具清單 ──

/// Agent 只看得到 schema：每個欄位都要有說明，不必猜。
#[test]
fn every_field_is_described() {
    fn walk(schema: &Value, path: &str, missing: &mut Vec<String>) {
        for (name, field) in schema["properties"].as_object().into_iter().flatten() {
            if field["description"].as_str().is_none_or(str::is_empty) {
                missing.push(format!("{path}.{name}"));
            }
        }
        for (name, inner) in schema["$defs"].as_object().into_iter().flatten() {
            walk(inner, name, missing);
        }
    }
    let mut missing = Vec::new();
    for tool in TOOLS.iter() {
        assert_eq!(tool.input_schema["type"], "object");
        assert!(tool.description.as_ref().is_some_and(|text| text.chars().count() > 40), "{}", tool.name);
        assert!(tool.annotations.as_ref().is_some_and(|a| a.read_only_hint == Some(true)));
        walk(&Value::Object((*tool.input_schema).clone()), &tool.name, &mut missing);
    }
    assert!(missing.is_empty(), "沒有說明：{missing:?}");
    // 補充說明的路徑都要對得上，改了型別時才會發現。
    let all: Vec<Value> = TOOLS.iter().map(|tool| Value::Object((*tool.input_schema).clone())).collect();
    for at in
        DETAILS.iter().map(|(at, _)| at).chain(RANGES.iter().map(|(at, ..)| at)).chain(SIZES.iter().map(|(at, ..)| at))
    {
        assert!(all.iter().any(|schema| schema.pointer(&format!("/$defs/{at}")).is_some()), "{at}");
    }
}

/// 數值欄位的名稱照計畫 5.2。
#[test]
fn numeric_fields_are_named_like_the_plan() {
    let schema = Value::Object((*TOOLS[2].input_schema).clone());
    let names = |at: &str| schema.pointer(at).unwrap().as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(names("/$defs/BaseStats/properties"), ["attack_damage", "attack_speed"]);
    let item = names("/$defs/Item/properties");
    for field in ["attributes", "base_stats", "damage", "enchantments", "extra", "max_damage"] {
        assert!(item.contains(&field.to_owned()), "{field}");
    }
}

#[tokio::test]
async fn an_agent_can_list_and_call_the_tools() {
    let (server_end, client_end) = tokio::io::duplex(1 << 16);
    let server = tokio::spawn(async move { without_game().serve(server_end).await.unwrap().waiting().await });
    let client = ().serve(client_end).await.unwrap();
    let names: Vec<_> = client.list_all_tools().await.unwrap().into_iter().map(|t| t.name).collect();
    assert_eq!(names, ["search_items", "describe_item", "build_item", "parse_item", "build_villager", "build_spawner"]);
    let mut request = CallToolRequestParams::new("build_item");
    request.arguments = json!({"item": {"id": "stone"}, "version": LATEST}).as_object().cloned();
    let built = client.call_tool(request).await.unwrap().structured_content.unwrap();
    assert_eq!(built["command"], "/give @p stone");
    assert!(client.call_tool(CallToolRequestParams::new("nope")).await.is_err());
    // 沒有參數時也要說明缺什麼，不是協定錯誤。
    let reply = client.call_tool(CallToolRequestParams::new("search_items")).await.unwrap();
    assert_eq!(reply.is_error, Some(true));
    client.cancel().await.unwrap();
    server.await.unwrap().unwrap();
}

// ── build_villager、build_spawner ──

#[test]
fn villagers_and_spawners_become_commands() {
    let items = without_game();
    let trade = json!({"buy": {"id": "emerald", "count": 5}, "sell": {"id": "diamond_sword", "enchantments": {"sharpness": 5}}});
    let input = json!({"villager": {"profession": "librarian", "trades": [trade]}, "version": LATEST, "position": "1 2 3"});
    let built = good(&items, "build_villager", input);
    let command = built["command"].as_str().unwrap();
    assert!(command.starts_with("/summon villager 1 2 3 {") && command.contains("sharpness:5"), "{command}");
    assert!(built["give"].as_str().unwrap().starts_with("/give @p villager_spawn_egg["), "{built}");
    assert_eq!((&built["version"], &built["support"]), (&json!(LATEST), &json!("verified")));

    let mob = json!({"id": "skeleton", "health": 40, "equipment": {"head": {"id": "iron_helmet"}}, "drop_chances": {"head": 0}});
    // 有些 Agent 會把設定包成字串，數字寫成小數。
    let spawner = json!({"mobs": [mob], "min_delay": 40.0}).to_string();
    let built = good(&items, "build_spawner", json!({"spawner": spawner, "version": "1.21.1", "selector": "@s"}));
    assert!(built["command"].as_str().unwrap().contains("MinSpawnDelay:40,"), "{built}");
    assert!(built["give"].as_str().unwrap().starts_with("/give @s spawner["), "{built}");
    assert!(codes(&built).contains(&("mobs.0.equipment.mainhand", "no_weapon")), "{built}");
}

#[test]
fn every_entity_mistake_is_listed_at_once() {
    let items = without_game();
    let villager = json!({
        "profession": "libarian", "level": 9, "jobs": 1,
        "trades": [{"buy": {"id": "emerld"}, "sell": {"id": "stone", "count": "多"}}, {"buy": {"id": "emerald"}}],
    });
    let (text, data) = bad(&items, "build_villager", json!({"villager": villager, "version": LATEST, "position": "a"}));
    let fields = error_fields(&data);
    for field in ["profession", "level", "jobs", "trades.0.buy.id", "trades.0.sell.count", "trades.1.sell", "position"] {
        assert_eq!(fields.iter().filter(|f| **f == field).count(), 1, "{field}\n{text}");
    }
    assert!(text.contains("是不是「librarian」") && text.contains("是不是「emerald」"), "{text}");

    let mob = json!({"id": "zombi", "equipment": {"hand": {"id": "bow"}}, "drop_chances": {"head": 2}, "effects": [{"id": "speed", "level": 0}]});
    let (text, data) = bad(&items, "build_spawner", json!({"spawner": {"mobs": [mob]}, "version": LATEST}));
    let mut fields = error_fields(&data);
    fields.sort();
    assert_eq!(fields, ["mobs.0.drop_chances.head", "mobs.0.effects.0.level", "mobs.0.equipment.hand", "mobs.0.id"], "{text}");
    let (_, data) = bad(&items, "build_spawner", json!({"spawner": {}, "version": "1.8"}));
    assert_eq!(error_fields(&data), ["version"]);
    let (text, _) = bad(&items, "build_spawner", json!({"version": LATEST}));
    assert!(text.contains("spawner：沒有填"), "{text}");
}

/// Agent 只看得到 schema，能用的 ID 和範圍都要寫在裡面。
#[test]
fn entity_schemas_list_what_can_be_filled() {
    let schema = |name: &str| Value::Object((*TOOLS.iter().find(|t| t.name == name).unwrap().input_schema).clone());
    let spawner = schema("build_spawner");
    let field = |path: &str| spawner.pointer(&format!("/$defs/{path}")).unwrap_or_else(|| panic!("{path}")).clone();
    assert!(field("Mob/properties/id/description").as_str().unwrap().contains("zombie_villager、"));
    assert!(field("Effect/properties/id/description").as_str().unwrap().contains("speed、"));
    let slots: Vec<_> = field("Mob/properties/equipment/properties").as_object().unwrap().keys().cloned().collect();
    assert_eq!(slots, ["chest", "feet", "head", "legs", "mainhand", "offhand"]);
    assert_eq!(field("Mob/properties/drop_chances/properties/head/maximum"), json!(1));
    assert_eq!(field("Spawner/properties/count/minimum"), json!(1));
    let villager = schema("build_villager");
    let profession = villager.pointer("/$defs/Villager/properties/profession/description").unwrap();
    assert!(profession.as_str().unwrap().contains("weaponsmith"));
    assert_eq!(villager.pointer("/$defs/Villager/properties/level/maximum"), Some(&json!(5)));
    // 物品的說明和 build_item 相同。
    assert_eq!(villager.pointer("/$defs/Item"), schema("build_item").pointer("/$defs/Item"));
}
