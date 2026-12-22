//! 內附資料和 `misode/mcmeta` 比對。只用來核對，資料本身不從那裡來（計畫 5.5）。

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anvilkit_core::data::{ItemData, NativeAttribute, Syntax, VersionData, short_id};
use serde_json::{Value, json};

use super::Fallible;
use crate::{Outcome, Report, ensure};

/// `folder` 裡是 `<版本>-item_components.json` 和 `<版本>-registries.json`；沒有的版本跳過。
/// `ench.json` 是最新版的附魔定義。
pub fn run(versions: &[VersionData], folder: &Path, report: &mut Report) {
    let mut missing = Vec::new();
    for version in versions {
        let components = folder.join(format!("{}-item_components.json", version.version));
        if components.is_file() {
            let registries = folder.join(format!("{}-registries.json", version.version));
            report.check(&format!("比對 {}", version.version), || compare(version, &components, &registries));
        } else {
            missing.push(version.version.as_str());
        }
    }
    if !missing.is_empty() {
        println!("      mcmeta 沒有這些版本可以比：{}", missing.join("、"));
    }
    let latest = versions.last().expect("至少有一個版本");
    let enchantments = folder.join("ench.json");
    if enchantments.is_file() {
        report.check(&format!("比對 {} 的附魔上限", latest.version), || compare_levels(latest, &enchantments));
    }
}

fn compare(version: &VersionData, components: &Path, registries: &Path) -> Outcome {
    let theirs: BTreeMap<String, Value> = read(components)?;
    ensure!(theirs.len() == version.items.len(), "物品數：{}，mcmeta 是 {}", version.items.len(), theirs.len());
    let mut attributes = 0;
    let mut filled = 0;
    for (id, value) in &theirs {
        let item = version.item(id).ok_or(format!("少了物品 {id}"))?;
        let expected = by_id(value);
        let get = |name: &str| expected.get(name).cloned().unwrap_or(Value::Null);
        ensure!(get("max_stack_size") == json!(item.max_stack_size), "{id} 的堆疊數不同");
        ensure!(get("max_damage") == json!(item.max_damage), "{id} 的耐久不同");
        ensure!(get("rarity") == json!(item.rarity), "{id} 的稀有度不同");
        let list = match get("attribute_modifiers") {
            Value::Null => json!([]),
            Value::Object(mut outer) => outer["modifiers"].take(),
            list => list,
        };
        // 1.21.1 以前的盔甲屬性不在官方報告裡，mcmeta 也沒有，是另外補的（`convert::fill_armor`）。
        let armor =
            |a: &NativeAttribute| ["armor", "armor_toughness", "knockback_resistance"].contains(&a.attribute.as_str());
        if version.syntax < Syntax::V1_21_2 && list == json!([]) && item.attributes.iter().all(armor) {
            filled += item.attributes.len();
            continue;
        }
        same_attributes(item, &list).map_err(|e| format!("{id} 的原生屬性不同：{e}"))?;
        attributes += item.attributes.len();
    }

    let registries: BTreeMap<String, Vec<String>> = read(registries)?;
    let own_attributes: Vec<_> =
        version.attributes.iter().map(|a| a.legacy_id.clone().unwrap_or_else(|| a.id.clone())).collect();
    same_ids("屬性", &own_attributes, &registries["attribute"])?;
    same_ids("元件", &version.components, &registries["data_component_type"])?;
    let enchantments: Vec<_> = version.enchantments.iter().map(|e| e.id.clone()).collect();
    same_ids("附魔", &enchantments, &registries["enchantment"])?;
    Ok(format!(
        "{} 個物品（堆疊、耐久、稀有度、{attributes} 條原生屬性）、{} 種附魔、{} 種屬性、{} 種元件都相同{}",
        theirs.len(),
        enchantments.len(),
        own_attributes.len(),
        version.components.len(),
        if filled > 0 { format!("；另有 {filled} 條盔甲屬性是 mcmeta 沒有的") } else { String::new() }
    ))
}

/// 1.20.5 是 `[{type, value}]`，之後是物件。鍵去掉 `minecraft:`。
fn by_id(components: &Value) -> BTreeMap<String, Value> {
    match components {
        Value::Array(list) => {
            list.iter().map(|c| (short_id(c["type"].as_str().unwrap_or_default()).into(), c["value"].clone())).collect()
        }
        other => {
            other.as_object().into_iter().flatten().map(|(id, value)| (short_id(id).into(), value.clone())).collect()
        }
    }
}

fn same_attributes(item: &ItemData, theirs: &Value) -> Fallible<()> {
    let theirs = theirs.as_array().ok_or("mcmeta 的格式沒看過")?;
    ensure!(theirs.len() == item.attributes.len(), "條數 {} 和 {}", item.attributes.len(), theirs.len());
    for (own, other) in item.attributes.iter().zip(theirs) {
        let same = |key: &str, value: Option<&str>| other[key].as_str().map(short_id) == value;
        let name = short_id(other["type"].as_str().unwrap_or_default());
        ensure!(name.rsplit('.').next() == Some(&own.attribute), "{name}");
        ensure!(other["amount"].as_f64().is_some_and(|n| (n - own.amount).abs() < 1e-6), "{name} 的數值");
        ensure!(other["operation"] == json!(own.operation) && other["slot"] == json!(own.slot), "{name} 的運算或部位");
        ensure!(same("id", own.id.as_deref()), "{name} 的 id");
        ensure!(same("name", own.legacy.as_ref().map(|l| l.name.as_str())), "{name} 的 name");
        ensure!(other.get("uuid").cloned() == own.legacy.as_ref().map(|l| json!(l.uuid)), "{name} 的 uuid");
        ensure!((other["display"]["type"] == "hidden") == own.hidden, "{name} 的 display");
    }
    Ok(())
}

fn same_ids(kind: &str, own: &[String], theirs: &[String]) -> Fallible<()> {
    let extra: Vec<_> = own.iter().filter(|id| !theirs.contains(id)).collect();
    let missing: Vec<_> = theirs.iter().filter(|id| !own.contains(id)).collect();
    ensure!(extra.is_empty() && missing.is_empty(), "{kind}多了 {extra:?}，少了 {missing:?}");
    Ok(())
}

fn compare_levels(version: &VersionData, path: &Path) -> Outcome {
    let theirs: BTreeMap<String, Value> = read(path)?;
    ensure!(theirs.len() == version.enchantments.len(), "附魔數不同");
    for (id, value) in &theirs {
        let own = version.enchantment(id).ok_or(format!("少了附魔 {id}"))?;
        ensure!(value["max_level"] == json!(own.max_level), "{id} 的上限不同");
    }
    Ok(format!("{} 種都相同", theirs.len()))
}

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Fallible<T> {
    Ok(serde_json::from_slice(&fs::read(path)?).map_err(|e| format!("{}：{e}", path.display()))?)
}
