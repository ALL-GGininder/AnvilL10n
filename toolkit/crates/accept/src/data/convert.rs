//! 官方資料產生器的輸出 → `VersionData`。遇到沒看過的格式就停下來，不略過。

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use anvilkit_core::data::{
    AttributeData, EnchantmentAttribute, EnchantmentData, ItemData, LegacyModifier, LevelAmount, LinearAmount,
    NativeAttribute, Operation, PackFormat, Rarity, Slot, Syntax, VersionData, VersionInfo, short_id,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use super::Fallible;
use crate::ensure;

/// 玩家的基礎值不在官方報告裡。這兩個數字由遊戲的說明框確認過（計畫 5.2）。
const PLAYER_BASE: [(&str, f64); 2] = [("attack_damage", 1.0), ("attack_speed", 4.0)];

pub fn version(info: &VersionInfo, generated: &Path) -> Fallible<VersionData> {
    let about: Value = read(&generated.join("version.json"))?;
    ensure!(about["id"] == info.version, "version.json 寫的是 {}", about["id"]);

    let registries: Value = read(&generated.join("reports/registries.json"))?;
    let items = items(&generated.join("reports"))?;
    let registered = registry(&registries, "item")?;
    ensure!(items.iter().map(|i| &i.id).eq(&registered), "物品報告和登錄表的物品不同");

    let folder = generated.join("data/minecraft/enchantment");
    let enchantments = if folder.is_dir() { enchantments(&folder, &Tags::new(generated))? } else { Vec::new() };

    let mut attributes: Vec<AttributeData> =
        registry(&registries, "attribute")?.into_iter().map(|id| attribute(&id)).collect();
    attributes.sort_by(|a, b| a.id.cmp(&b.id));
    ensure!(attributes.windows(2).all(|pair| pair[0].id != pair[1].id), "去掉前綴後有重複的屬性");

    Ok(VersionData {
        version: info.version.into(),
        data_pack: data_pack(&about["pack_version"])?,
        syntax: info.syntax,
        items,
        enchantments,
        enchantments_from: None,
        attributes,
        components: registry(&registries, "data_component_type")?,
    })
}

/// 1.20.5、1.20.6 沒有附魔資料檔，沿用 1.21（計畫 5.5）。先確認附魔清單相同，
/// 也用它們自己的標籤核對適用物品與說明框順序。
///
/// 重錘當時還在實驗資料包裡，一般的標籤沒有它。沒開實驗就拿不到重錘，所以照 1.21 的寫法保留。
pub fn borrow_enchantments(versions: &mut [VersionData], servers: &Path) -> Fallible<()> {
    const SOURCE: &str = "1.21";
    const EXPERIMENTAL: &str = "mace";
    let source = versions.iter().find(|v| v.version == SOURCE).ok_or("缺少 1.21")?.enchantments.clone();
    let definitions = servers.join(SOURCE).join("generated/data/minecraft/enchantment");
    for version in versions.iter_mut().filter(|v| v.enchantments.is_empty()) {
        let generated = servers.join(&version.version).join("generated");
        let registries: Value = read(&generated.join("reports/registries.json"))?;
        let own = registry(&registries, "enchantment")?;
        ensure!(source.iter().map(|e| &e.id).eq(&own), "{} 的附魔清單和 {SOURCE} 不同", version.version);

        let tags = Tags::new(&generated);
        for enchantment in &source {
            if let Some(missing) = enchantment.supported_items.iter().find(|id| version.item(id).is_none()) {
                return Err(format!("{} 沒有 {} 適用的 {missing}", version.version, enchantment.id).into());
            }
            let expected: Vec<_> = enchantment.supported_items.iter().filter(|id| *id != EXPERIMENTAL).collect();
            if expected.is_empty() {
                continue; // 只能附在重錘上，自己的標籤裡沒有。
            }
            let definition: Definition = read(&definitions.join(format!("{}.json", enchantment.id)))?;
            let actual = tags.expand("item", &definition.supported_items)?;
            ensure!(actual.iter().eq(expected), "{} 的 {} 適用物品和標籤不同", version.version, enchantment.id);
        }
        let order = tags.ordered("enchantment", "tooltip_order")?;
        let mut expected: Vec<_> = source.iter().filter(|e| order.contains(&e.id)).collect();
        expected.sort_by_key(|e| e.tooltip_order);
        ensure!(expected.iter().map(|e| &e.id).eq(&order), "{} 的附魔顯示順序和 {SOURCE} 不同", version.version);

        version.enchantments = source.clone();
        // 當時效率、水下速掘等效果寫在程式碼裡，不是屬性，說明框不會顯示。
        version.enchantments.iter_mut().for_each(|e| e.attributes.clear());
        old_exclusions(&mut version.enchantments)?;
        version.enchantments_from = Some(SOURCE.into());
    }
    Ok(())
}

/// 1.20.5、1.20.6 的互斥規則寫在程式碼裡，和 1.21 不同的有 9 種；42 種的上限都相同。
///
/// 從 1.20.5、1.20.6 的 jar 初始化登錄表後，兩兩呼叫遊戲的相容判斷得到
///（`docs/acceptance/P3/T1.md`）。`accept -- T1 --server` 會再用 `/enchant` 核對一次。
fn old_exclusions(enchantments: &mut [EnchantmentData]) -> Fallible<()> {
    const OLD: [(&str, &str); 9] = [
        ("bane_of_arthropods", "impaling sharpness smite"),
        ("breach", ""),
        ("density", ""),
        ("impaling", "bane_of_arthropods sharpness smite"),
        ("looting", "silk_touch"),
        ("luck_of_the_sea", "silk_touch"),
        ("sharpness", "bane_of_arthropods impaling smite"),
        ("silk_touch", "fortune looting luck_of_the_sea"),
        ("smite", "bane_of_arthropods impaling sharpness"),
    ];
    for (id, exclusive) in OLD {
        let found = enchantments.iter_mut().find(|e| e.id == id).ok_or(format!("沒有 {id} 這種附魔"))?;
        found.exclusive = exclusive.split_whitespace().map(str::to_owned).collect();
    }
    Ok(())
}

/// 標出要開實驗功能才能用的物品。登錄表裡有它們，但一般世界的指令會說沒有這個物品。
///
/// 官方報告沒有這項資料。清單來自 1.20.6 和 1.21.3 的 jar：初始化登錄表後，讀每個物品需要的功能旗標。
pub fn mark_experimental(versions: &mut [VersionData]) -> Fallible<()> {
    for (names, list, count) in
        [(["1.20.5", "1.20.6"], EXPERIMENT_1_21, 72), (["1.21.2", "1.21.3"], EXPERIMENT_WINTER_DROP, 24)]
    {
        for version in versions.iter_mut().filter(|v| names.contains(&v.version.as_str())) {
            let mut marked = 0;
            for id in list.split_whitespace() {
                let item = version.items.iter_mut().find(|i| i.id == id);
                item.ok_or(format!("{} 沒有 {id}", version.version))?.experimental = true;
                marked += 1;
            }
            ensure!(marked == count, "實驗物品應該是 {count} 個，不是 {marked} 個");
        }
    }
    Ok(())
}

const EXPERIMENT_1_21: &str = "\
    bogged_spawn_egg bolt_armor_trim_smithing_template breeze_rod breeze_spawn_egg chiseled_copper \
    chiseled_tuff chiseled_tuff_bricks copper_bulb copper_door copper_grate copper_trapdoor crafter \
    exposed_chiseled_copper exposed_copper_bulb exposed_copper_door exposed_copper_grate \
    exposed_copper_trapdoor flow_armor_trim_smithing_template flow_banner_pattern flow_pottery_sherd \
    guster_banner_pattern guster_pottery_sherd heavy_core mace ominous_bottle ominous_trial_key \
    oxidized_chiseled_copper oxidized_copper_bulb oxidized_copper_door oxidized_copper_grate \
    oxidized_copper_trapdoor polished_tuff polished_tuff_slab polished_tuff_stairs polished_tuff_wall \
    scrape_pottery_sherd trial_key trial_spawner tuff_brick_slab tuff_brick_stairs tuff_brick_wall \
    tuff_bricks tuff_slab tuff_stairs tuff_wall vault waxed_chiseled_copper waxed_copper_bulb \
    waxed_copper_door waxed_copper_grate waxed_copper_trapdoor waxed_exposed_chiseled_copper \
    waxed_exposed_copper_bulb waxed_exposed_copper_door waxed_exposed_copper_grate \
    waxed_exposed_copper_trapdoor waxed_oxidized_chiseled_copper waxed_oxidized_copper_bulb \
    waxed_oxidized_copper_door waxed_oxidized_copper_grate waxed_oxidized_copper_trapdoor \
    waxed_weathered_chiseled_copper waxed_weathered_copper_bulb waxed_weathered_copper_door \
    waxed_weathered_copper_grate waxed_weathered_copper_trapdoor weathered_chiseled_copper \
    weathered_copper_bulb weathered_copper_door weathered_copper_grate weathered_copper_trapdoor wind_charge \
";

const EXPERIMENT_WINTER_DROP: &str = "\
    creaking_heart creaking_spawn_egg pale_hanging_moss pale_moss_block pale_moss_carpet pale_oak_boat \
    pale_oak_button pale_oak_chest_boat pale_oak_door pale_oak_fence pale_oak_fence_gate \
    pale_oak_hanging_sign pale_oak_leaves pale_oak_log pale_oak_planks pale_oak_pressure_plate \
    pale_oak_sapling pale_oak_sign pale_oak_slab pale_oak_stairs pale_oak_trapdoor pale_oak_wood \
    stripped_pale_oak_log stripped_pale_oak_wood \
";

/// 1.21.1 以前，盔甲（含馬鎧、狼鎧）的原生屬性寫在程式碼裡，官方報告和 mcmeta 都沒有。
/// 物品一旦有自己的屬性清單，遊戲就不再套用它們，所以編譯器必須知道才能補回。
///
/// 數值從 1.21.2 的報告補上。用 1.20.6、1.21.1 的 jar 初始化登錄表後逐條核對過，
/// 30 個物品、64 條都相同（`docs/acceptance/P3/T1-資料.md`）。
pub fn fill_armor(versions: &mut [VersionData]) -> Fallible<()> {
    let source = versions.iter().find(|v| v.version == "1.21.2").ok_or("缺少 1.21.2")?.items.clone();
    for version in versions.iter_mut().filter(|v| v.syntax < Syntax::V1_21_2) {
        let mut filled = 0;
        for item in version.items.iter_mut().filter(|i| i.attributes.is_empty()) {
            let Ok(at) = source.binary_search_by(|other| other.id.cmp(&item.id)) else { continue };
            item.attributes = source[at].attributes.clone();
            if version.syntax == Syntax::V1_20_5 {
                for native in &mut item.attributes {
                    native.legacy = Some(legacy_armor(native).ok_or(format!("{} 不是盔甲的屬性", item.id))?);
                    native.id = None;
                }
            }
            filled += usize::from(!item.attributes.is_empty());
        }
        ensure!(filled == 30, "{} 補了 {filled} 個盔甲，應該是 30 個", version.version);
    }
    Ok(())
}

/// 1.20.5、1.20.6 的盔甲修飾符：UUID 依部位，名稱依屬性。
fn legacy_armor(native: &NativeAttribute) -> Option<LegacyModifier> {
    let uuid: u128 = match native.id.as_deref()? {
        "armor.boots" => 0x845DB27C_C624_495F_8C9F_6020A9A58B6B,
        "armor.leggings" => 0xD8499B04_0E66_4726_AB29_64469D734E0D,
        "armor.chestplate" => 0x9F3D476D_C118_4544_8365_64846904B48E,
        "armor.helmet" => 0x2AD3F246_FEE1_4E67_B886_69FD380BB150,
        "armor.body" => 0xC1C72771_8B8E_BA4A_ACE0_81A93C8928B2,
        _ => return None,
    };
    let name = match native.attribute.as_str() {
        "armor" => "Armor modifier",
        "armor_toughness" => "Armor toughness",
        "knockback_resistance" => "Armor knockback resistance",
        _ => return None,
    };
    Some(LegacyModifier { uuid: [96, 64, 32, 0].map(|shift| (uuid >> shift) as u32 as i32), name: name.into() })
}

/// 1.21.9 以前是一個整數，之後分成主版號和次版號。
fn data_pack(value: &Value) -> Fallible<PackFormat> {
    let number = |key: &str| value[key].as_u64().and_then(|n| u32::try_from(n).ok());
    let (major, minor) = match number("data") {
        Some(major) => (Some(major), Some(0)),
        None => (number("data_major"), number("data_minor")),
    };
    Ok(PackFormat { major: major.ok_or("看不懂資料包格式")?, minor: minor.ok_or("看不懂資料包格式")? })
}

/// 登錄表裡的 ID，已排序、不含 `minecraft:`。
fn registry(registries: &Value, name: &str) -> Fallible<Vec<String>> {
    let entries = registries[format!("minecraft:{name}")]["entries"].as_object().ok_or(format!("登錄表沒有 {name}"))?;
    let mut ids: Vec<String> = entries.keys().map(|id| short_id(id).to_owned()).collect();
    ids.sort();
    Ok(ids)
}

fn attribute(full: &str) -> AttributeData {
    // 舊名稱的前綴有 generic.、player.、zombie. 三種。
    let id = full.split_once('.').map_or(full, |(_, id)| id);
    AttributeData {
        id: id.into(),
        legacy_id: (id != full).then(|| full.into()),
        player_base: PLAYER_BASE.iter().find(|(name, _)| *name == id).map(|(_, base)| *base),
    }
}

/// 26.1 起一個物品一個檔案，以前是一個 `items.json`。
fn items(reports: &Path) -> Fallible<Vec<ItemData>> {
    #[derive(Deserialize)]
    struct Entry {
        components: Value,
    }
    let single = reports.join("items.json");
    let mut items = Vec::new();
    if single.is_file() {
        for (id, entry) in read::<std::collections::BTreeMap<String, Entry>>(&single)? {
            items.push(item(short_id(&id), entry.components)?);
        }
    } else {
        for (id, path) in json_files(&reports.join("minecraft/components/item"))? {
            items.push(item(&id, read::<Entry>(&path)?.components)?);
        }
    }
    items.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(items)
}

fn item(id: &str, components: Value) -> Fallible<ItemData> {
    // 1.20.5、1.20.6 是 [{type, value}]，之後是物件。
    let components: Map<String, Value> = match components {
        Value::Object(map) => map,
        Value::Array(list) => list
            .into_iter()
            .map(|mut c| Some((c["type"].as_str()?.to_owned(), c["value"].take())))
            .collect::<Option<_>>()
            .ok_or(format!("{id}：看不懂元件清單"))?,
        _ => return Err(format!("{id}：看不懂元件清單").into()),
    };
    let get = |name: &str| components.get(&format!("minecraft:{name}"));
    let number = |name: &str| -> Fallible<Option<u32>> {
        get(name)
            .map(|v| serde_json::from_value(v.clone()).map_err(|e| format!("{id} 的 {name}：{e}").into()))
            .transpose()
    };
    let rarity: Rarity = serde_json::from_value(get("rarity").ok_or(format!("{id} 沒有 rarity"))?.clone())?;
    // 1.21.5 起取消 `modifiers` 外層。
    let modifiers = match get("attribute_modifiers") {
        None => Vec::new(),
        Some(Value::Object(outer)) => {
            ensure!(outer.keys().eq(["modifiers"]), "{id} 的屬性有沒看過的欄位：{outer:?}");
            serde_json::from_value(outer["modifiers"].clone()).map_err(|e| format!("{id} 的屬性：{e}"))?
        }
        Some(list) => serde_json::from_value(list.clone()).map_err(|e| format!("{id} 的屬性：{e}"))?,
    };
    Ok(ItemData {
        id: id.into(),
        max_stack_size: number("max_stack_size")?.ok_or(format!("{id} 沒有 max_stack_size"))?,
        max_damage: number("max_damage")?,
        experimental: false,
        rarity,
        attributes: modifiers.into_iter().map(|m| native(id, m)).collect::<Fallible<_>>()?,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Modifier {
    #[serde(rename = "type")]
    attribute: String,
    amount: f64,
    operation: Operation,
    slot: Slot,
    id: Option<String>,
    uuid: Option<[i32; 4]>,
    name: Option<String>,
    display: Option<Display>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Display {
    #[serde(rename = "type")]
    kind: String,
}

fn native(item: &str, modifier: Modifier) -> Fallible<NativeAttribute> {
    let legacy = match (modifier.uuid, modifier.name) {
        (Some(uuid), Some(name)) => Some(LegacyModifier { uuid, name }),
        (None, None) => None,
        _ => return Err(format!("{item} 的屬性只有 uuid 或 name").into()),
    };
    ensure!(modifier.id.is_some() != legacy.is_some(), "{item} 的屬性應該只有 id，或只有 uuid 和 name");
    let hidden = match modifier.display.as_ref().map(|d| short_id(&d.kind)) {
        None | Some("default") => false,
        Some("hidden") => true,
        Some(other) => return Err(format!("{item} 的屬性有沒看過的 display：{other}").into()),
    };
    Ok(NativeAttribute {
        attribute: attribute(short_id(&modifier.attribute)).id,
        amount: shorten(modifier.amount),
        operation: modifier.operation,
        slot: modifier.slot,
        id: modifier.id.map(|id| short_id(&id).to_owned()),
        hidden,
        legacy,
    })
}

/// 遊戲把單精度的 −2.4 存成 −2.4000000953674316。只有完全等於某個單精度數時才還原成短寫。
fn shorten(amount: f64) -> f64 {
    let single = amount as f32;
    if f64::from(single) == amount { single.to_string().parse().unwrap_or(amount) } else { amount }
}

/// 附魔定義裡用得到的欄位；其他內容不收。
#[derive(Deserialize)]
struct Definition {
    max_level: u32,
    supported_items: Value,
    exclusive_set: Option<Value>,
    slots: Vec<Slot>,
    #[serde(default)]
    effects: Effects,
}

/// 只有屬性會顯示在說明框。
#[derive(Default, Deserialize)]
struct Effects {
    #[serde(default, rename = "minecraft:attributes")]
    attributes: Vec<AttributeEffect>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AttributeEffect {
    attribute: String,
    amount: Amount,
    operation: Operation,
    #[serde(rename = "id")]
    _id: String,
}

#[derive(Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
enum Amount {
    #[serde(rename = "minecraft:linear")]
    Linear { base: f32, per_level_above_first: f32 },
    #[serde(rename = "minecraft:levels_squared")]
    LevelsSquared { added: f32 },
    #[serde(rename = "minecraft:fraction")]
    Fraction { numerator: Box<Amount>, denominator: Box<Amount> },
}

impl Amount {
    fn linear(&self) -> Fallible<LinearAmount> {
        match *self {
            Self::Linear { base, per_level_above_first } => Ok(LinearAmount { base, per_level: per_level_above_first }),
            _ => Err("分數裡有沒看過的數值".into()),
        }
    }

    fn convert(&self) -> Fallible<LevelAmount> {
        Ok(match self {
            Self::Linear { .. } => LevelAmount::Linear(self.linear()?),
            Self::LevelsSquared { added } => LevelAmount::LevelsSquared(*added),
            Self::Fraction { numerator, denominator } => {
                LevelAmount::Fraction { numerator: numerator.linear()?, denominator: denominator.linear()? }
            }
        })
    }
}

/// 遊戲在附魔的每一個部位都會列出屬性。
fn enchantment_attributes(definition: &Definition) -> Fallible<Vec<EnchantmentAttribute>> {
    let mut found = Vec::new();
    for effect in &definition.effects.attributes {
        for &slot in &definition.slots {
            found.push(EnchantmentAttribute {
                attribute: attribute(short_id(&effect.attribute)).id,
                amount: effect.amount.convert()?,
                operation: effect.operation,
                slot,
            });
        }
    }
    Ok(found)
}

fn enchantments(folder: &Path, tags: &Tags) -> Fallible<Vec<EnchantmentData>> {
    let curses = tags.ordered("enchantment", "curse")?;
    let order = tags.ordered("enchantment", "tooltip_order")?;
    let mut found = Vec::new();
    for (id, path) in json_files(folder)? {
        let definition: Definition = read(&path)?;
        let exclusive = match &definition.exclusive_set {
            Some(set) => tags.expand("enchantment", set)?.into_iter().filter(|other| *other != id).collect(),
            None => Vec::new(),
        };
        found.push(EnchantmentData {
            max_level: definition.max_level,
            supported_items: tags.expand("item", &definition.supported_items)?.into_iter().collect(),
            exclusive,
            curse: curses.contains(&id),
            tooltip_order: order.iter().position(|e| *e == id).map(|at| at as u32),
            attributes: enchantment_attributes(&definition)?,
            id,
        });
    }
    // 遊戲判斷時兩邊都會查，只要有一邊寫了就互斥，所以補成雙向。
    let pairs: Vec<(String, String)> =
        found.iter().flat_map(|e| e.exclusive.iter().map(|other| (other.clone(), e.id.clone()))).collect();
    for enchantment in &mut found {
        let added = pairs.iter().filter(|(id, _)| *id == enchantment.id).map(|(_, other)| other.clone());
        let all: BTreeSet<String> = enchantment.exclusive.drain(..).chain(added).collect();
        enchantment.exclusive = all.into_iter().collect();
    }
    found.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(found)
}

/// 資料包的標籤。
struct Tags<'a> {
    generated: &'a Path,
}

impl<'a> Tags<'a> {
    fn new(generated: &'a Path) -> Self {
        Self { generated }
    }

    /// 展開一個 ID、一個 `#標籤`，或它們的清單。
    fn expand(&self, kind: &str, value: &Value) -> Fallible<BTreeSet<String>> {
        Ok(self.list(kind, value)?.into_iter().collect())
    }

    /// 標籤的內容，保留原本的順序。
    fn ordered(&self, kind: &str, name: &str) -> Fallible<Vec<String>> {
        self.list(kind, &Value::String(format!("#{name}")))
    }

    fn list(&self, kind: &str, value: &Value) -> Fallible<Vec<String>> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Tag {
            values: Value,
        }
        match value {
            Value::Array(list) => {
                let mut all = Vec::new();
                for entry in list {
                    all.extend(self.list(kind, entry)?);
                }
                Ok(all)
            }
            Value::String(id) => match id.strip_prefix('#') {
                None => Ok(vec![short_id(id).to_owned()]),
                Some(tag) => {
                    let tags = self.generated.join("data/minecraft/tags");
                    // 1.20.6 以前的資料夾名稱是複數。
                    let folder =
                        [kind.to_owned(), format!("{kind}s")].into_iter().map(|k| tags.join(k)).find(|p| p.is_dir());
                    let folder = folder.ok_or(format!("沒有 {kind} 的標籤"))?;
                    self.list(kind, &read::<Tag>(&folder.join(format!("{}.json", short_id(tag))))?.values)
                }
            },
            other => Err(format!("看不懂標籤的內容：{other}").into()),
        }
    }
}

/// 資料夾裡的 `.json`：檔名（不含副檔名）與路徑。
fn json_files(folder: &Path) -> Fallible<Vec<(String, std::path::PathBuf)>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(folder).map_err(|e| format!("{}：{e}", folder.display()))? {
        let path = entry?.path();
        let id = path.file_stem().and_then(|s| s.to_str()).ok_or("檔名不是 UTF-8")?.to_owned();
        ensure!(path.extension().is_some_and(|e| e == "json"), "沒看過的檔案：{}", path.display());
        files.push((id, path));
    }
    Ok(files)
}

fn read<T: DeserializeOwned>(path: &Path) -> Fallible<T> {
    let bytes = fs::read(path).map_err(|e| format!("{}：{e}", path.display()))?;
    Ok(serde_json::from_slice(&bytes).map_err(|e| format!("{}：{e}", path.display()))?)
}
