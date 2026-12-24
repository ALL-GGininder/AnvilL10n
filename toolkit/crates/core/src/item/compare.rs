//! 比對兩個物品是不是同一個（計畫 6.0「讀回相符」）：不看鍵的順序，小數容許 0.000001 的誤差，
//! 而且沒有多出或少掉任何元件。用來核對伺服器讀回的內容，以及指令匯入再輸出的結果。

use serde_json::{Map, Value as Json};

use crate::data::Syntax;
use crate::item::{Item, ParseError, Text, parse_item};
use crate::syntax::rules;
use crate::syntax::snbt::{self, Node, Value};

/// 比對兩段寫法，兩邊都可以是指令、物品參數或實體寫法。回傳不同的地方，相同時是空的。
pub fn compare_items(expected: &str, actual: &str, version: &str) -> Result<Vec<String>, ParseError> {
    let modern = crate::data::version_info(version).is_some_and(|info| info.syntax >= Syntax::V1_21_5);
    let (expected, actual) = (parse_item(expected, version)?.item, parse_item(actual, version)?.item);
    let mut found = Vec::new();
    differ(&plain(&expected, modern), &plain(&actual, modern), "", &mut found);
    Ok(found)
}

/// 確認 `expected` 的每一項在 `actual` 裡都有，而且相同。`actual` 可以有更多內容，因為遊戲會補上執行中的資料。
/// 用來核對伺服器讀回的實體和方塊。
pub fn compare_nbt(expected: &str, actual: &str, version: &str) -> Result<Vec<String>, ParseError> {
    let modern = crate::data::version_info(version).is_some_and(|info| info.syntax >= Syntax::V1_21_5);
    let read = |src: &str| {
        snbt::parse(src, modern).map_err(|error| ParseError {
            position: Some(src[..error.at].encode_utf16().count()),
            message: error.message,
            more: vec![],
        })
    };
    let (a, b) = (read(expected)?, read(actual)?);
    let mut found = Vec::new();
    Contains { expected, actual, version }.check(&a, &b, "", &mut found);
    Ok(found)
}

/// 亮度範圍的兩端。
pub(crate) fn light_range(node: &Node) -> Option<(i64, i64)> {
    if node.entries().is_some() {
        return Some((node.get("min_inclusive")?.int()?, node.get("max_inclusive")?.int()?));
    }
    match node.elements() {
        Some(ends) => match ends.as_slice() {
            [least, most] => Some((least.int()?, most.int()?)),
            _ => None,
        },
        None => node.int().map(|only| (only, only)),
    }
}

struct Contains<'a> {
    expected: &'a str,
    actual: &'a str,
    version: &'a str,
}

impl Contains<'_> {
    fn check(&self, a: &Node, b: &Node, path: &str, found: &mut Vec<String>) {
        if plain_node(a) == plain_node(b) {
            return;
        }
        // 亮度的範圍有三種寫法：7、[0,7]、{min_inclusive:0,max_inclusive:7}。
        if path.ends_with("_light_limit") && light_range(a).is_some() && light_range(a) == light_range(b) {
            return;
        }
        let is_item = |node: &Node| node.get("id").is_some() && node.get("count").is_some();
        if is_item(a) && is_item(b) {
            let (a, b) = (&self.expected[a.start..a.end], &self.actual[b.start..b.end]);
            return match compare_items(a, b, self.version) {
                Ok(all) => found.extend(all.into_iter().map(|line| format!("{path}.{line}"))),
                Err(error) => found.push(format!("{path} 讀不懂：{}", error.message)),
            };
        }
        if let (Some(all), Some(_)) = (a.entries(), b.entries()) {
            for (key, value) in all {
                let path = if path.is_empty() { key.text.clone() } else { format!("{path}.{}", key.text) };
                match b.get(&key.text) {
                    Some(other) => self.check(value, other, &path, found),
                    None => found.push(format!("{path} 不見了，應該是 {}", plain_node(value))),
                }
            }
            return;
        }
        if let (Some(a), Some(b)) = (a.elements(), b.elements()) {
            for (at, value) in a.iter().enumerate() {
                let path = format!("{path}.{at}");
                let differences = |other: &Node| {
                    let mut found = Vec::new();
                    self.check(value, other, &path, &mut found);
                    found
                };
                // 屬性和效果沒有順序；其他清單，遊戲可能多寫幾個。
                let unordered = |name: &str| path.rsplit('.').nth(1).is_some_and(|parent| parent == name);
                let any_order =
                    a.len() != b.len() || ["attributes", "Attributes", "active_effects"].into_iter().any(unordered);
                if any_order && b.iter().any(|other| differences(other).is_empty()) {
                    continue;
                }
                match b.get(at) {
                    Some(other) => found.extend(differences(other)),
                    None => found.push(format!("{path} 不見了，應該是 {}", plain_node(value))),
                }
            }
            return;
        }
        // 效果的等級記錄成有正負號的一個位元組：200 會變成 -56。
        let byte = |node: &Node| node.int().map(|number| number as u8);
        if path.ends_with("amplifier") && byte(a).is_some() && byte(a) == byte(b) {
            return;
        }
        differ(&plain_node(a), &plain_node(b), path, found);
    }
}

/// 去掉寫法上的差別。
fn plain(item: &Item, modern: bool) -> Json {
    let mut item = item.clone();
    item.hidden.sort();
    item.custom_name.iter_mut().chain(&mut item.lore).for_each(plain_colors);
    // 遊戲用單精度記錄這些數字。
    item.custom_model_data.iter_mut().flat_map(|data| &mut data.floats).for_each(|v| *v = f64::from(*v as f32));
    let extra = std::mem::take(&mut item.extra);
    let mut json = serde_json::to_value(&item).unwrap_or_default();
    let extra = extra.into_iter().map(|(id, raw)| {
        let value = raw.map_or(Json::Null, |raw| match snbt::parse(&raw, modern) {
            Ok(node) => plain_node(&node),
            Err(_) => raw.into(),
        });
        (id, value)
    });
    json["extra"] = Json::Object(extra.collect());
    json
}

/// 遊戲一律把 `#ffaa00` 寫成大寫。
fn plain_colors(text: &mut Text) {
    if let Some(color) = text.color.as_mut().filter(|color| color.starts_with('#')) {
        color.make_ascii_uppercase();
    }
    text.extra.iter_mut().for_each(plain_colors);
}

fn plain_node(node: &Node) -> Json {
    if let Some(number) = node.number() {
        return number.into();
    }
    match &node.value {
        Value::Array(_, numbers) => numbers.iter().map(|&n| n as f64).collect::<Vec<_>>().into(),
        Value::List(list) => list.iter().map(plain_node).collect(),
        Value::Compound(entries) => {
            let short = |key: &str| crate::data::short_id(key).to_owned();
            plain_text(entries.iter().map(|(key, value)| (short(&key.text), plain_node(value))).collect())
        }
        _ => {
            let text = node.str().unwrap_or_default();
            // 1.21.4 以前的文字元件是字串裡的 JSON，鍵的順序可能不同。
            match serde_json::from_str::<Json>(text) {
                Ok(json @ (Json::Object(_) | Json::Array(_) | Json::String(_))) => plain_json(json),
                _ => crate::data::short_id(text).into(),
            }
        }
    }
}

fn plain_json(json: Json) -> Json {
    match json {
        Json::Bool(value) => f64::from(u8::from(value)).into(),
        Json::Number(value) => value.as_f64().into(),
        Json::String(text) => crate::data::short_id(&text).into(),
        Json::Array(list) => list.into_iter().map(plain_json).collect(),
        Json::Object(map) => plain_text(map.into_iter().map(|(key, value)| (key, plain_json(value))).collect()),
        Json::Null => Json::Null,
    }
}

/// `{text:"x"}` 和 `"x"` 是同一段文字。
fn plain_text(mut map: Map<String, Json>) -> Json {
    match map.get("text") {
        Some(Json::String(_)) if map.len() == 1 => map.remove("text").unwrap_or_default(),
        _ => map.into(),
    }
}

fn differ(expected: &Json, actual: &Json, path: &str, found: &mut Vec<String>) {
    match (expected, actual) {
        (Json::Object(a), Json::Object(b)) => {
            let keys: std::collections::BTreeSet<&String> = a.keys().chain(b.keys()).collect();
            for key in keys {
                let path = if path.is_empty() { key.clone() } else { format!("{path}.{key}") };
                match (a.get(key), b.get(key)) {
                    (Some(a), Some(b)) => differ(a, b, &path, found),
                    (Some(a), None) => found.push(format!("{path} 不見了，應該是 {a}")),
                    (_, b) => found.push(format!("多了 {path}：{}", b.unwrap_or(&Json::Null))),
                }
            }
        }
        (Json::Array(a), Json::Array(b)) if a.len() == b.len() => {
            for (at, (a, b)) in a.iter().zip(b).enumerate() {
                differ(a, b, &format!("{path}.{at}"), found);
            }
        }
        (Json::Number(a), Json::Number(b))
            if a.as_f64().zip(b.as_f64()).is_some_and(|(a, b)| a == b || rules::close(a, b)) => {}
        (a, b) if a == b => {}
        (a, b) => found.push(format!("{path} 應該是 {a}，實際是 {b}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compare(expected: &str, actual: &str, version: &str) -> Vec<String> {
        compare_items(expected, actual, version).unwrap()
    }

    /// 遊戲讀回時會補上命名空間、改變順序、用單精度小數。
    #[test]
    fn spelling_does_not_matter() {
        let modern = r##"iron_sword[custom_name={text:"甲",color:"#FFF"},enchantments={sharpness:5},attribute_modifiers=[{type:"attack_damage",id:"base_attack_damage",amount:6,operation:"add_value",slot:"mainhand"},{type:"attack_speed",id:"base_attack_speed",amount:-2.4,operation:"add_value",slot:"mainhand"}],food={nutrition:1,saturation:0.1},use_effects={x:[{text:"a"}]}]"##;
        let game = r##"{Slot: 0b, components: {"minecraft:use_effects": {x: ["a"]}, "minecraft:food": {saturation: 0.1f, nutrition: 1}, "minecraft:attribute_modifiers": [{amount: 6.0d, id: "minecraft:base_attack_damage", operation: "add_value", slot: "mainhand", type: "minecraft:attack_damage"}, {amount: -2.4000000953674316d, id: "minecraft:base_attack_speed", operation: "add_value", slot: "mainhand", type: "minecraft:attack_speed"}], "minecraft:enchantments": {"minecraft:sharpness": 5}, "minecraft:custom_name": {color: "#000FFF", text: "甲"}}, count: 1, id: "minecraft:iron_sword"}"##;
        assert_eq!(compare(modern, game, "26.4.1"), [""; 0]);
        let old = r#"stone[custom_name='{"translate":"block.minecraft.dirt","bold":true}',lore=['"a"']]"#;
        let game = r#"{count: 1, components: {"minecraft:lore": ['"a"'], "minecraft:custom_name": '{"bold":true,"translate":"block.minecraft.dirt"}'}, id: "minecraft:stone"}"#;
        assert_eq!(compare(old, game, "1.21.4"), [""; 0]);
        // 1.21.4 讀回的樣子（用遊戲的物品解析器試出來的）。
        let model = r##"stick[custom_model_data={floats:[1.0e38,0.5],flags:[true,false],colors:[16711680,255]},custom_name='{"text":"a","color":"#12AbEf"}']"##;
        let game = r##"{components:{"minecraft:custom_model_data":{colors:[I;16711680,255],flags:[B;1B,0B],floats:[1.0E38f,0.5f]},"minecraft:custom_name":'{"color":"#12ABEF","text":"a"}'},count:1,id:"minecraft:stick"}"##;
        assert_eq!(compare(model, game, "1.21.4"), [""; 0]);
    }

    #[test]
    fn every_real_difference_is_found() {
        let sword = "iron_sword[enchantments={sharpness:5},damage=3,custom_data={a:1}]";
        for (actual, part) in [
            ("iron_sword[enchantments={sharpness:5},custom_data={a:1}]", "damage 不見了"),
            ("iron_sword[enchantments={sharpness:4},damage=3,custom_data={a:1}]", "enchantments.sharpness"),
            ("iron_sword[enchantments={sharpness:5},damage=3,custom_data={a:1},unbreakable={}]", "多了 unbreakable"),
            ("iron_sword[enchantments={sharpness:5},damage=3,custom_data={a:1.1}]", "extra.custom_data.a"),
            ("iron_sword[enchantments={sharpness:5},damage=3,custom_data={a:1},rarity=epic]", "多了 extra.rarity"),
            ("golden_sword[enchantments={sharpness:5},damage=3,custom_data={a:1}]", "id 應該是"),
            ("iron_sword[enchantments={sharpness:5},damage=3,custom_data={a:1}] 2", "多了 count"),
        ] {
            let found = compare(sword, actual, "26.4.1");
            assert!(found.len() == 1 && found[0].contains(part), "{actual}：{found:?}");
        }
        assert!(compare_items(sword, "iron_sword[", "26.4.1").is_err());
    }
}
