//! 物品平常放在物品欄裡的樣子：用哪幾張貼圖、是不是平面的。
//!
//! 照遊戲的 `items/<id>.json`（1.21.4 起）和 `models/` 解讀，條件一律取沒有在使用時的那一個。
//! 平面的物品可以擠出厚度做成 3D；方塊挑一面當成圖示；箱子、旗幟等由程式畫的沒有貼圖可用。

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;

use crate::data::short_id;

/// 模型的 `parent` 與貼圖互相指向自己時，不能一直找下去。
const MAX_DEPTH: usize = 16;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Look {
    /// 由下往上疊。空的代表沒有貼圖可用。
    pub layers: Vec<Layer>,
    /// 平面的物品：全部的層疊成一張圖。
    pub flat: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Layer {
    /// jar 裡的完整路徑。
    pub texture: String,
    /// 要乘上的顏色 `0xRRGGBB`，例如藥水。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tint: Option<u32>,
}

/// `read` 讀 jar 裡的檔案。讀不到或看不懂時沒有貼圖，不是錯誤：介面會改用替代圖示。
pub fn look(id: &str, mut read: impl FnMut(&str) -> Option<Vec<u8>>) -> Look {
    let id = short_id(id);
    let mut json = |path: String| serde_json::from_slice::<Value>(&read(&path)?).ok();
    let parts = match json(format!("assets/minecraft/items/{id}.json")) {
        Some(definition) => {
            let mut parts = Vec::new();
            resting(&definition["model"], &mut parts, 0);
            parts
        }
        None => vec![Part { model: format!("item/{id}"), tints: old_tints(id) }],
    };
    let models: Vec<(Look, bool)> = parts.iter().map(|part| part.look(&mut json)).collect();
    let flat = !models.is_empty() && models.iter().all(|(_, flat)| *flat);
    let layers = if flat {
        models.into_iter().flat_map(|(look, _)| look.layers).collect()
    } else {
        // 床、花盆這種由幾個立體模型組成的，用第一個。
        models.into_iter().map(|(look, _)| look.layers).next().unwrap_or_default()
    };
    Look { flat: flat && !layers.is_empty(), layers }
}

struct Part {
    model: String,
    tints: Vec<Option<u32>>,
}

/// 依照「放在物品欄、沒有在使用、沒有額外元件」走到底，收集用到的模型。
fn resting(model: &Value, parts: &mut Vec<Part>, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    let list = |field: &str| model[field].as_array().map(Vec::as_slice).unwrap_or_default();
    let mut enter = |next: &Value| resting(next, parts, depth + 1);
    match short_id(model["type"].as_str().unwrap_or_default()) {
        "model" => {
            let tints = list("tints").iter().map(tint).collect();
            parts.extend(model["model"].as_str().map(|name| Part { model: name.into(), tints }));
        }
        "composite" => list("models").iter().for_each(enter),
        "condition" => enter(&model["on_false"]),
        "select" => {
            let gui = |case: &&Value| match &case["when"] {
                Value::Array(when) => when.iter().any(|w| w == "gui"),
                when => when == "gui",
            };
            let by_place = short_id(model["property"].as_str().unwrap_or_default()) == "display_context";
            let case = list("cases").iter().find(gui).filter(|_| by_place);
            enter(case.map_or(&model["fallback"], |case| &case["model"]));
        }
        "range_dispatch" => {
            // 時鐘、指南針、弓：數值是 0 時的模型。
            let threshold = |entry: &Value| entry["threshold"].as_f64().unwrap_or(f64::MAX);
            let entry = list("entries").iter().filter(|entry| threshold(entry) <= 0.0);
            let entry = entry.max_by(|a, b| threshold(a).total_cmp(&threshold(b)));
            enter(entry.map_or(&model["fallback"], |entry| &entry["model"]));
        }
        _ => {}
    }
}

/// 固定的顏色，或沒有另外指定時的預設顏色。
fn tint(source: &Value) -> Option<u32> {
    if short_id(source["type"].as_str()?) == "grass" {
        // 遊戲用溫度與濕度查色表；這是物品欄裡草地的顏色。
        return Some(0x7C_BD_6B);
    }
    let color = source.get("value").or_else(|| source.get("default"))?;
    // 顏色是 32 位元整數，最高的 8 位元是不透明度。
    Some((color.as_i64()? & 0xFF_FF_FF) as u32)
}

/// 1.21.3 以前沒有 `items/`，顏色寫在程式裡。
fn old_tints(id: &str) -> Vec<Option<u32>> {
    match id {
        "potion" | "splash_potion" | "lingering_potion" | "tipped_arrow" => vec![Some(0x38_5D_C6)],
        _ if id.starts_with("leather_") => vec![Some(0xA0_65_40)],
        _ => vec![],
    }
}

impl Part {
    /// 第二個值是「平面」：最上層的模型是 `builtin/generated`。
    fn look(&self, json: &mut impl FnMut(String) -> Option<Value>) -> (Look, bool) {
        let (mut textures, mut flat) = (BTreeMap::<String, String>::new(), false);
        let mut next = Some(self.model.clone());
        for _ in 0..MAX_DEPTH {
            let Some(name) = next.take() else { break };
            let name = short_id(&name);
            if let Some(builtin) = name.strip_prefix("builtin/") {
                flat = builtin == "generated";
                break;
            }
            let Some(model) = asset("models", name, "json").and_then(&mut *json) else { break };
            for (key, value) in model["textures"].as_object().into_iter().flatten() {
                // 26.1 起，值可以是 `{sprite:"…",force_translucent:true}`。
                if let Some(value) = value.as_str().or_else(|| value["sprite"].as_str()) {
                    textures.entry(key.clone()).or_insert_with(|| value.into());
                }
            }
            next = model["parent"].as_str().map(str::to_owned);
        }
        let find = |key: &str| {
            let mut value = textures.get(key)?;
            for _ in 0..MAX_DEPTH {
                let Some(other) = value.strip_prefix('#') else { return asset("textures", value, "png") };
                value = textures.get(other)?;
            }
            None
        };
        let layers = if flat {
            (0..).map_while(|at| Some((at, find(&format!("layer{at}"))?))).collect()
        } else {
            let side = ["all", "front", "north", "side", "texture", "particle"].iter().find_map(|key| find(key));
            Vec::from_iter(side.map(|texture| (0, texture)))
        };
        let tint = |at: usize| self.tints.get(at).copied().flatten();
        let layers = layers.into_iter().map(|(at, texture)| Layer { texture, tint: tint(at) }).collect();
        (Look { layers, flat }, flat)
    }
}

/// `item/apple` → `assets/minecraft/textures/item/apple.png`。
fn asset(kind: &str, name: &str, extension: &str) -> Option<String> {
    let (space, path) = short_id(name).split_once(':').unwrap_or(("minecraft", short_id(name)));
    (!path.contains("..")).then(|| format!("assets/{space}/{kind}/{path}.{extension}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 自製的遊戲檔案。
    fn files(list: &'static [(&'static str, &'static str)]) -> impl FnMut(&str) -> Option<Vec<u8>> {
        move |path| {
            let name = path.strip_prefix("assets/minecraft/").unwrap();
            list.iter().find(|(known, _)| *known == name).map(|(_, body)| body.as_bytes().to_vec())
        }
    }

    fn textures(look: &Look) -> Vec<&str> {
        let name = |layer: &Layer| layer.texture.strip_prefix("assets/minecraft/textures/").unwrap().len();
        look.layers.iter().map(|layer| &layer.texture[layer.texture.len() - name(layer)..]).collect()
    }

    const GENERATED: (&str, &str) = ("models/item/generated.json", r#"{"parent":"builtin/generated"}"#);

    #[test]
    fn flat_items_stack_their_layers_with_tints() {
        let look = look(
            "minecraft:brew",
            files(&[
                (
                    "items/brew.json",
                    r#"{"model":{"type":"minecraft:model","model":"minecraft:item/brew","tints":[{"type":"minecraft:potion","default":-13083194}]}}"#,
                ),
                (
                    "models/item/brew.json",
                    r#"{"parent":"minecraft:item/generated","textures":{"layer0":"item/liquid","layer1":{"sprite":"minecraft:item/bottle"}}}"#,
                ),
                GENERATED,
            ]),
        );
        assert!(look.flat);
        assert_eq!(textures(&look), ["item/liquid.png", "item/bottle.png"]);
        assert_eq!(look.layers[0].tint, Some(0x385DC6));
        assert_eq!(look.layers[1].tint, None);
    }

    #[test]
    fn blocks_use_one_side_and_follow_references() {
        let look = look(
            "crate",
            files(&[
                ("items/crate.json", r#"{"model":{"type":"model","model":"block/crate"}}"#),
                (
                    "models/block/crate.json",
                    r##"{"parent":"block/cube","textures":{"bottom":"block/base","side":"block/planks","north":"#side","particle":"#north"}}"##,
                ),
                ("models/block/cube.json", r#"{"elements":[]}"#),
            ]),
        );
        assert!(!look.flat);
        assert_eq!(textures(&look), ["block/planks.png"]);
    }

    #[test]
    fn conditions_take_the_item_at_rest_in_the_inventory() {
        const PLAIN: &str = r#"{"parent":"item/generated","textures":{"layer0":"item/right"}}"#;
        const WRONG: &str = r#"{"parent":"item/generated","textures":{"layer0":"item/wrong"}}"#;
        let cases = [
            r#"{"type":"condition","property":"using_item","on_true":W,"on_false":R}"#,
            r#"{"type":"select","property":"display_context","cases":[{"when":["ground","gui"],"model":R}],"fallback":W}"#,
            r#"{"type":"select","property":"minecraft:display_context","cases":[{"when":"gui","model":R}],"fallback":W}"#,
            r#"{"type":"select","property":"trim_material","cases":[{"when":"quartz","model":W}],"fallback":R}"#,
            r#"{"type":"range_dispatch","property":"time","entries":[{"threshold":0.0,"model":R},{"threshold":0.5,"model":W}]}"#,
            r#"{"type":"range_dispatch","property":"use_duration","entries":[{"threshold":0.65,"model":W}],"fallback":R}"#,
            r#"{"type":"composite","models":[R]}"#,
        ];
        for case in cases {
            let model = |name: &str| format!(r#"{{"type":"minecraft:model","model":"item/{name}"}}"#);
            let body = format!(
                r#"{{"model":{}}}"#,
                case.replace(":R", &format!(":{}", model("right")))
                    .replace("[R", &format!("[{}", model("right")))
                    .replace(":W", &format!(":{}", model("wrong")))
            );
            let look = look("thing", |path| match path.strip_prefix("assets/minecraft/")? {
                "items/thing.json" => Some(body.clone().into_bytes()),
                "models/item/right.json" => Some(PLAIN.into()),
                "models/item/wrong.json" => Some(WRONG.into()),
                "models/item/generated.json" => Some(GENERATED.1.into()),
                _ => None,
            });
            assert!(look.flat, "{case}");
            assert_eq!(textures(&look), ["item/right.png"], "{case}");
        }
    }

    #[test]
    fn versions_without_item_definitions_read_the_model_directly() {
        let look = look(
            "potion",
            files(&[
                ("models/item/potion.json", r#"{"parent":"item/generated","textures":{"layer0":"item/liquid"}}"#),
                GENERATED,
            ]),
        );
        assert!(look.flat);
        assert_eq!(look.layers[0].tint, Some(0x385DC6));
    }

    #[test]
    fn nothing_usable_is_an_empty_look_not_a_crash() {
        assert_eq!(look("ghost", |_| None), Look::default());
        // 由程式畫的物品、壞掉的檔案、指向自己的模型與貼圖。
        for (definition, model) in [
            (r#"{"model":{"type":"minecraft:special","base":"item/chest","model":{"type":"minecraft:chest"}}}"#, "{}"),
            ("not json", "{}"),
            (
                r#"{"model":{"type":"model","model":"item/loop"}}"#,
                r##"{"parent":"item/loop","textures":{"all":"#all"}}"##,
            ),
            (r#"{"model":{"type":"model","model":"../../secret"}}"#, "{}"),
        ] {
            let look = look("thing", |path| {
                Some(if path.contains("/items/") { definition } else { model }.as_bytes().to_vec())
            });
            assert_eq!(look, Look::default(), "{definition}");
        }
    }
}
