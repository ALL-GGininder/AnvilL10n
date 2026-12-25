//! 物品產生器的 MCP：計畫 5.4 的四個工具，和 T4 的 `build_villager`、`build_spawner`。
//!
//! 只包裝 `anvilkit-core` 的函式，不寫指令語法。預期中的錯誤用 `isError`，說明原因和下一步（介面規格第 3 節）。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use anvilkit_core::data::{Support, VERSIONS, short_id, version_data, version_info};
use anvilkit_core::game::{Game, GameError};
use anvilkit_core::search::{Hit, Kept, Names, SearchError};
use anvilkit_core::mobs::{entity_catalog, search_mobs};
use anvilkit_core::{
    BuildOptions, EntityBuilt, EntityOptions, FieldError, Item, Notice, ParseError, Spawner, Villager, build_item,
    build_spawner, build_villager, describe_item, parse_item, parse_spawner, parse_villager, search_items,
};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation, JsonObject, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool, ToolAnnotations,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ErrorData, ServerHandler};
use schemars::JsonSchema;
use schemars::generate::SchemaSettings;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::arguments;

const DEFAULT_LIMIT: u32 = 20;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Search {
    /// 物品的官方繁體中文名稱或英文 ID，只填一部分也可以，例如「劍」、`iron_sword`、`sword`。
    query: String,
    /// 指令要在哪個 Minecraft Java 版本使用。
    #[schemars(extend("enum" = versions()))]
    version: String,
    /// 最多列幾個，預設 20。
    #[schemars(range(min = 1, max = 100))]
    limit: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Describe {
    /// 物品 ID，例如 `iron_sword`；可以帶 `minecraft:`。只知道中文名稱時先用 search_items。
    id: String,
    /// 指令要在哪個 Minecraft Java 版本使用。
    #[schemars(extend("enum" = versions()))]
    version: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Build {
    /// 物品的設定。只填要改的欄位，沒填的都照原版。
    item: Item,
    /// 指令要在哪個 Minecraft Java 版本使用。
    #[schemars(extend("enum" = versions()))]
    version: String,
    /// 給誰：`@p`（最近的玩家，預設）、`@s`（執行指令的人）、`@a`（所有人）或玩家名稱。只能是玩家，不能用會選到其他實體的 `@e`。
    selector: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Parse {
    /// 完整的 `/give` 指令、單獨的物品參數 `物品[元件=值]`，或 `data get` 讀到的 `{id:…,count:…,components:{…}}`。
    command: String,
    /// 這條指令原本是給哪個 Minecraft Java 版本用的。各版本的寫法不同，不確定時要問使用者。
    #[schemars(extend("enum" = versions()))]
    version: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BuildVillager {
    /// 村民商人的設定。只填要改的欄位。
    villager: Villager,
    /// 指令要在哪個 Minecraft Java 版本使用。
    #[schemars(extend("enum" = versions()))]
    version: String,
    /// 召喚在哪裡，例如 `~ ~1 ~` 或 `100 64 -20`。預設 `~ ~1 ~`，從指令方塊執行時剛好在它上面。
    position: Option<String>,
    /// 生怪蛋給誰，預設 `@p`。
    selector: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BuildSpawner {
    /// 生怪磚的設定。只填要改的欄位。
    spawner: Spawner,
    /// 指令要在哪個 Minecraft Java 版本使用。
    #[schemars(extend("enum" = versions()))]
    version: String,
    /// 放在哪裡，要用整數，例如 `~ ~1 ~` 或 `100 64 -20`。預設 `~ ~1 ~`，從指令方塊執行時剛好在它上面。
    position: Option<String>,
    /// 生怪磚物品給誰，預設 `@p`。
    selector: Option<String>,
}

fn versions() -> Vec<&'static str> {
    VERSIONS.iter().map(|info| info.version).collect()
}

fn latest_version() -> &'static str {
    VERSIONS[VERSIONS.len() - 1].version
}

static TOOLS: LazyLock<Vec<Tool>> = LazyLock::new(|| {
    vec![
        tool::<Search>(
            "search_items",
            "找物品",
            "用中文名稱或英文 ID 找物品，最符合的在前。回傳 items:[{id, name}] 和 total（全部幾個）。\
             approximate 是 true 時，沒有真正符合的，列出的只是相近的，要先確認。\
             電腦上沒有遊戲的語言檔時不能用中文，請改用英文 ID。\
             只找物品；附魔的 ID 用 describe_item 查，屬性的 ID 列在 build_item 的說明裡。",
        ),
        tool::<Describe>(
            "describe_item",
            "查物品的原版數值",
            "查一個物品的原版數值：堆疊上限、耐久上限、攻擊傷害與攻擊速度（base_stats，說明框顯示的最終值）、\
             其他屬性（attributes；hidden_attributes 是其中說明框不顯示的）。\
             這些欄位的寫法都和 build_item 的 item 相同，可以改了數字直接填回去。\
             enchantments 不同：這裡是適用附魔的清單，有原版上限（max_level）和互斥的附魔（exclusive）；\
             填進 item 時要寫成 {附魔 ID: 等級}。",
        ),
        tool::<Build>(
            "build_item",
            "產生指令",
            "把物品的設定變成 /give 指令。語法、版本差異和數值換算都由工具處理，所以填 item 就好，不要自己寫或修改指令。\
             回傳 command（完整指令，原樣交給使用者）、argument（只有物品參數）、stack_snbt（放進箱子或實體的寫法）、\
             length_utf16（長度；超過 256 不能貼在聊天欄，要用指令方塊）、warnings（要告訴使用者的事；extra_not_checked 是那一段沒有完整核對，不保證遊戲會接受）、\
             support（verified 是用真正的伺服器核對過，inferred 是推定）。\
             設定有錯時不輸出指令，並一次列出每個要修正的欄位。",
        ),
        tool::<Parse>(
            "parse_item",
            "讀懂現有的指令",
            "把現有的指令變成 build_item 用的 item，方便修改或換到別的版本：先用原本的版本讀，再用目標版本呼叫 build_item。\
             沒有對應欄位的內容會原樣放在 item.extra，換版本時不保證有效。回傳 item、selector、\
             warnings（code 是 not_buildable 的，要先改好那個欄位才能用 build_item 輸出）。\
             指令有錯時，列出每個問題的位置。",
        ),
        tool::<BuildVillager>(
            "build_villager",
            "產生村民商人",
            "把村民或流浪商人的設定變成指令。交易的物品和 build_item 的 item 寫法相同，可以有名稱、附魔等設定；\
             物品 ID 用 search_items 找。語法和版本差異都由工具處理，不要自己寫或修改指令。\
             回傳 command（/summon，原樣交給使用者）、give（給予生怪蛋的 /give）、nbt（只有 NBT）、\
             length_utf16（command 的長度；超過 256 不能貼在聊天欄，要用指令方塊）、\
             warnings（要告訴使用者的事，例如交易可能被換掉）、support（和 build_item 相同）。\
             設定有錯時不輸出指令，並一次列出每個要修正的欄位。",
        ),
        tool::<BuildSpawner>(
            "build_spawner",
            "產生生怪磚",
            "把生怪磚的設定變成指令：會生成哪些生物、間隔、範圍、亮度，以及生物的名稱、血量、裝備和效果。\
             裝備和 build_item 的 item 寫法相同。時間的單位是 tick，20 是 1 秒。\
             回傳 command（/setblock，原樣交給使用者）、give（給予生怪磚的 /give；要由創造模式的管理員放置才有效）、\
             nbt（只有 NBT）、length_utf16、warnings（要告訴使用者的事，例如骷髏會空手）、support（和 build_item 相同）。\
             設定有錯時不輸出指令，並一次列出每個要修正的欄位。",
        ),
    ]
});

fn tool<T: JsonSchema>(name: &'static str, title: &str, about: &'static str) -> Tool {
    let hints = ToolAnnotations::with_title(title).read_only(true).open_world(false);
    Tool::new(name, about, Arc::new(schema::<T>())).with_title(title).with_annotations(hints)
}

/// 型別裡沒有寫、Agent 卻要知道的說明，接在原本的說明後面。
const DETAILS: [(&str, &str); 15] = [
    ("Item/properties/enchantments", "等級最多 255；超過原版上限也可以，只會提醒。"),
    (
        "Item/properties/extra",
        "例如 `{\"rarity\": \"epic\", \"food\": \"{nutrition:4,saturation:2.4}\"}`。有對應欄位的設定不要寫在這裡。",
    ),
    ("Item/properties/max_damage", "原本就能堆疊的物品，要同時把 max_stack_size 設成 1、damage 設成 0。"),
    ("BaseStats/properties/attack_damage", "說明框顯示的攻擊傷害，例如要「7 攻擊傷害」就填 7，不必扣掉玩家的基礎值。"),
    ("BaseStats/properties/attack_speed", "說明框顯示的攻擊速度，例如 1.6。"),
    ("AttributeModifier/properties/amount", "加成的數值，可以是負的。百分比要寫成小數：10% 填 0.1。"),
    ("AttributeModifier/properties/operation", "怎麼加：固定數值用 add_value，百分比用 add_multiplied_base。"),
    (
        "AttributeModifier/properties/slot",
        "拿在或穿在哪裡才有效：mainhand 是慣用手、offhand 是非慣用手，head、chest、legs、feet 是盔甲的部位，\
         hand 是任一隻手，armor 是任何一個盔甲部位，body 是動物的盔甲，saddle 是鞍。any 是任何部位，也是沒填時的意思。",
    ),
    (
        "AttributeModifier/properties/id",
        "只在同一個物品裡不重複。幾件裝備要同時穿戴、效果要疊加時，請自己填不同的 ID。",
    ),
    ("Text/properties/text", "要顯示的文字，不要放「§」色碼。"),
    (
        "Text/properties/color",
        "顏色名稱：black、dark_blue、dark_green、dark_aqua、dark_red、dark_purple、gold、gray、dark_gray、blue、green、aqua、red、light_purple、yellow、white。",
    ),
    ("Text/properties/bold", "粗體。"),
    ("Text/properties/italic", "斜體。自訂名稱和敘述不填時，遊戲會用斜體。"),
    ("Text/properties/underlined", "底線。"),
    ("Text/properties/strikethrough", "刪除線。"),
];

/// 遊戲接受的範圍。
const RANGES: [(&str, u32, u32); 16] = [
    // `/give` 最多 100 疊，一疊最多 99 個。
    ("Item/properties/count", 1, 9_900),
    ("Item/properties/enchantments/additionalProperties", 1, 255),
    ("Item/properties/max_damage", 1, i32::MAX as u32),
    ("Item/properties/damage", 0, i32::MAX as u32),
    ("Item/properties/max_stack_size", 1, 99),
    ("Villager/properties/level", 1, 5),
    ("Trade/properties/max_uses", 1, i32::MAX as u32),
    ("Spawner/properties/delay", 0, i16::MAX as u32),
    ("Spawner/properties/min_delay", 0, i16::MAX as u32),
    ("Spawner/properties/max_delay", 0, i16::MAX as u32),
    ("Spawner/properties/count", 1, i16::MAX as u32),
    ("Spawner/properties/range", 0, i16::MAX as u32),
    ("Spawner/properties/max_nearby", 1, i16::MAX as u32),
    ("Mob/properties/weight", 1, i16::MAX as u32),
    ("Effect/properties/level", 1, 256),
    ("Effect/properties/duration", 1, i32::MAX as u32),
];

/// 清單和物件最多幾項。有些檢查要兩兩比對，不限制的話，一個異常的請求會讓其他請求一直等。
const SIZES: [(&str, &str, u32); 7] = [
    // 一條屬性最短也要 52 個字元，超過 625 條一定放不進 32,500 個字元的指令方塊。
    ("Item/properties/attributes", "maxItems", 625),
    // 遠多於原版的附魔和元件種類。
    ("Item/properties/enchantments", "maxProperties", 250),
    ("Item/properties/extra", "maxProperties", 250),
    ("Item/properties/hidden", "maxItems", 250),
    // 一筆交易或一種生物最短也要 40 幾個字元，再多就放不進指令方塊。
    ("Villager/properties/trades", "maxItems", 600),
    ("Spawner/properties/mobs", "maxItems", 600),
    ("Mob/properties/effects", "maxItems", 600),
];

/// 參數的 JSON Schema。型別裡寫不出來的說明、範圍與可用的 ID 在這裡補上。
fn schema<T: JsonSchema>() -> JsonObject {
    let mut schema = Value::from(SchemaSettings::draft2020_12().into_generator().into_root_schema_for::<T>());
    let mut describe = |at: &str, more: &str| {
        // 沒有物品的工具就沒有這些欄位。
        let Some(field) = schema.pointer_mut(&format!("/$defs/{at}")) else { return };
        let text = field["description"].as_str().map_or_else(|| more.into(), |text| format!("{text}\n{more}"));
        field["description"] = text.into();
    };
    for (at, more) in DETAILS {
        describe(at, more);
    }
    describe("Text/properties/obfuscated", "不停變換的亂碼字。");
    for (field, more) in [
        ("floats", "數字清單。"),
        ("flags", "true 或 false 的清單。"),
        ("strings", "文字清單。"),
        ("colors", "顏色清單，每個是 RGB 的整數，例如 16711680 是紅色。"),
    ] {
        describe(&format!("CustomModelData/properties/{field}"), more);
    }
    let latest = latest_version();
    if let Some(data) = version_data(latest) {
        let enchantments: Vec<&str> = data.enchantments.iter().map(|e| e.id.as_str()).collect();
        let attributes: Vec<&str> = data.attributes.iter().map(|a| a.id.as_str()).collect();
        for (at, ids) in
            [("Item/properties/enchantments", enchantments), ("AttributeModifier/properties/attribute", attributes)]
        {
            describe(at, &format!("{latest} 的 ID：{}。", ids.join("、")));
        }
    }
    if let Some(catalog) = entity_catalog(latest, None) {
        let ids = |list: &[anvilkit_core::mobs::Named]| list.iter().map(|n| n.id).collect::<Vec<_>>().join("、");
        let mobs = search_mobs("", latest, None, usize::MAX).map(|found| found.mobs).unwrap_or_default();
        let mobs: Vec<&str> = mobs.iter().map(|hit| hit.id.as_str()).collect();
        for (at, ids) in [
            ("Mob/properties/id", mobs.join("、")),
            ("Effect/properties/id", ids(&catalog.effects)),
        ] {
            describe(at, &format!("{latest} 的 ID：{ids}。"));
        }
        // 村民的設定只用在一個地方，schema 直接寫在參數裡，或是放在 `$defs`。
        describe("Villager/properties/profession", &format!("全部的 ID：{}。", ids(&catalog.professions)));
    }
    // 只有這六個位置，每個位置都要說明。
    for (field, value) in [
        ("equipment", json!({"$ref": "#/$defs/Item"})),
        ("drop_chances", json!({"type": "number", "minimum": 0, "maximum": 1})),
    ] {
        let Some(field) = schema.pointer_mut(&format!("/$defs/Mob/properties/{field}")) else { continue };
        let slots = [
            ("mainhand", "主手"),
            ("offhand", "副手"),
            ("head", "頭"),
            ("chest", "身體"),
            ("legs", "腿"),
            ("feet", "腳"),
        ];
        let slot = |(name, label): (&str, &str)| {
            let mut value = value.clone();
            value["description"] = label.into();
            (name.to_owned(), value)
        };
        field["properties"] = slots.into_iter().map(slot).collect();
        field["additionalProperties"] = false.into();
    }
    for (at, min, max) in RANGES {
        if let Some(number) = schema.pointer_mut(&format!("/$defs/{at}")) {
            number["minimum"] = min.into();
            number["maximum"] = max.into();
        }
    }
    for (at, keyword, most) in SIZES {
        if let Some(field) = schema.pointer_mut(&format!("/$defs/{at}")) {
            field[keyword] = most.into();
        }
    }
    // Agent 用不到；有些用戶端也不接受最上層的這兩項。
    let mut schema = schema.as_object().cloned().unwrap_or_default();
    schema.retain(|key, _| key != "$schema" && key != "title");
    schema
}

/// 預期中的錯誤。文字給人看，`data` 給程式用，兩邊的內容相同。
struct Failure {
    message: String,
    data: Value,
}

impl Failure {
    fn new(message: impl Into<String>, data: Value) -> Self {
        Self { message: message.into(), data }
    }

    /// 每個有問題的欄位各一行。`note` 接在最後。
    fn fields(tool: &str, errors: Vec<FieldError>, note: &str) -> Self {
        let line = |e: &FieldError| {
            let field = if e.field.is_empty() { "整條指令" } else { &e.field };
            format!("\n- {field}：{}", e.message)
        };
        let lines: String = errors.iter().map(line).collect();
        Self::new(
            format!("有 {} 個地方要修正，改好再呼叫一次 {tool}：{lines}{note}", errors.len()),
            json!({"errors": errors}),
        )
    }
}

type Reply = Result<Value, Failure>;

/// `anvilkit.exe mcp items` 的伺服器。
#[derive(Default)]
pub struct Items {
    /// 遊戲資料夾；`None` 時自動尋找。
    game: Option<PathBuf>,
    /// 目標版本 → 中文名稱。只記成功的，所以使用者中途裝好遊戲也能用。
    names: Mutex<HashMap<String, Kept>>,
}

impl Items {
    pub fn with_game(folder: PathBuf) -> Self {
        Self { game: Some(folder), ..Self::default() }
    }

    fn names(&self, version: &str) -> Result<Arc<Names>, GameError> {
        let game = match &self.game {
            Some(folder) => Game::open(folder),
            None => Game::locate(None),
        };
        let mut known = self.names.lock().unwrap_or_else(PoisonError::into_inner);
        // 後來裝了更合適的版本就重讀；遊戲資料夾不見了，讀過的還是能用。
        if let Some(kept) = known.get(version).filter(|kept| game.as_ref().map_or(true, |game| kept.is_current(game))) {
            return Ok(kept.names.clone());
        }
        let kept = Kept::load(&game?, version)?;
        let names = kept.names.clone();
        known.insert(version.into(), kept);
        Ok(names)
    }

    /// 沒有這個工具時是 `None`。
    fn call(&self, name: &str, arguments: JsonObject) -> Option<CallToolResult> {
        let reply = match name {
            "search_items" => read(name, arguments).and_then(|input| self.search(input)),
            "describe_item" => read(name, arguments).and_then(|input| self.describe(input)),
            "build_item" => self.build(arguments),
            "parse_item" => read(name, arguments).and_then(parse),
            "build_villager" => entity::<BuildVillager>("build_villager", "villager", arguments),
            "build_spawner" => entity::<BuildSpawner>("build_spawner", "spawner", arguments),
            _ => return None,
        };
        Some(match reply {
            Ok(value) => CallToolResult::structured(value),
            Err(Failure { message, mut data }) => {
                data["message"] = message.clone().into();
                let mut result = CallToolResult::error(vec![ContentBlock::text(message)]);
                result.structured_content = Some(data);
                result
            }
        })
    }

    fn search(&self, input: Search) -> Reply {
        let names = self.names(&input.version);
        let limit = input.limit.unwrap_or(DEFAULT_LIMIT) as usize;
        let found = search_items(&input.query, &input.version, names.as_deref().ok(), limit).map_err(|error| {
            let reason = match (&error, &names) {
                (SearchError::NoNames, Err(reason)) => format!("原因：{}", reason.without_path()),
                _ => String::new(),
            };
            Failure::new(format!("{error}{reason}"), json!({}))
        })?;
        let mut reply = json!({"version": input.version});
        let note = if found.total == 0 {
            format!(
                "{} 沒有找到「{}」。請改用官方的繁體中文名稱、英文 ID，或比較短的字再找一次；也可能是這個版本還沒有這個物品。",
                input.version, input.query
            )
        } else if found.approximate {
            "沒有真正符合的，以下只是相近的物品，請先確認是不是要找的。".into()
        } else {
            String::new()
        };
        merge(&mut reply, &found);
        about_names(&mut reply, &names, note);
        Ok(reply)
    }

    fn build(&self, arguments: JsonObject) -> Reply {
        const TOOL: &str = "build_item";
        let mut arguments = Value::Object(arguments);
        // 有些 Agent 會把整個 item 包成 JSON 字串。
        if let Some(item) = arguments["item"].as_str().and_then(|text| serde_json::from_str::<JsonObject>(text).ok()) {
            arguments["item"] = item.into();
        }
        let mut errors = check(TOOL, &mut arguments);
        // 物品和版本都讀得懂時，其他內容照樣檢查，問題才能一次列出。
        let readable = !errors.iter().any(|e| ["item", "version"].contains(&e.field.as_str()));
        let mut wrong = Vec::new();
        for error in &mut errors {
            // 和編譯器的寫法一致：欄位路徑從 item 裡面開始。填錯位置的 version、selector 除外。
            if let Some(inside) = error.field.strip_prefix("item.").filter(|f| !["version", "selector"].contains(f)) {
                error.field = inside.into();
                wrong.push(error.field.clone());
            }
        }
        if !readable {
            return Err(Failure::fields(TOOL, errors, ""));
        }
        let Build { item, version, selector } = typed(TOOL, arguments)?;
        let options = selector.map_or_else(BuildOptions::default, |selector| BuildOptions { selector });

        let built = build_item(&item, &version, &options);
        let mut more = built.as_ref().err().cloned().unwrap_or_default();
        more.extend(behind_wrong_attributes(&item, &version, &options, &more));
        more.extend(extra_errors(&item, &version));
        // 已經說過的欄位，裡面是代替的值，不必再說一次。附魔和 extra 的鍵是 ID，值不對時 ID 仍然要檢查。
        more.retain(|e| {
            let inside = |w: &String| {
                e.field.strip_prefix(w.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
            };
            e.field.starts_with("enchantments.") || e.field.starts_with("extra.") || !wrong.iter().any(inside)
        });
        // 耐久、堆疊和數量互相影響。其中一個填錯時，其他的檢查都不準。
        let count = more.len();
        let limit_wrong = wrong.iter().any(|field| field == "extra" || is_linked(field));
        if limit_wrong {
            more.retain(|e| !is_linked(&e.field));
        }
        let unknown_item = more.iter().chain(&errors).any(|e| e.field == "id");
        let limits_set =
            item.count != 1 || [item.max_damage, item.damage, item.max_stack_size].iter().any(Option::is_some);
        let note = if more.len() < count || ((limit_wrong || unknown_item) && limits_set) {
            "\n耐久、堆疊上限和數量會互相影響，要等上面的問題改好才能檢查。"
        } else {
            ""
        };
        for error in &mut more {
            let next = self.next_for(&error.field, &error.message, &item, &version);
            error.message += &next;
        }
        errors.extend(more);

        let built = match built {
            Ok(built) if errors.is_empty() => built,
            _ => return Err(Failure::fields(TOOL, errors, note)),
        };
        // 同一條指令交給 parse_item 也要通過，否則就是已知遊戲不會接受。
        if let Err(error) = parse_item(&built.command, &version) {
            let field = if item.extra.is_empty() { "" } else { "extra" };
            let error = FieldError { field: field.into(), message: format!("遊戲不會接受：{}", error.message) };
            return Err(Failure::fields(TOOL, vec![error], ""));
        }
        let support = version_info(&version).map_or(Support::Inferred, |info| info.support);
        let mut reply = json!({"version": version, "support": support});
        merge(&mut reply, &built);
        Ok(reply)
    }

    /// ID 不對時的下一步。編譯器已經猜出正確的 ID 時不必再說。
    fn next_for(&self, field: &str, message: &str, item: &Item, version: &str) -> String {
        if message.contains("是不是「") {
            return String::new();
        }
        if field == "id" {
            let names = self.names(version);
            return match describe_item(&item.id, version, names.as_deref().ok()) {
                Err(missing) => next_step(&item.id, &missing.near, &names),
                Ok(_) => String::new(),
            };
        }
        if let Some(id) = field.strip_prefix("enchantments.").filter(|id| !id.is_ascii()) {
            let names = self.names(version).ok();
            let known = version_data(version).into_iter().flat_map(|data| &data.enchantments);
            let same = known.map(|e| &e.id).find(|e| names.as_ref().and_then(|n| n.enchantment(e)) == Some(id.trim()));
            return match same {
                Some(same) => format!("要填英文 ID：{same}。"),
                None => "要填英文 ID；適用的附魔可以用 describe_item 查。".into(),
            };
        }
        let attribute = field
            .strip_prefix("attributes.")
            .and_then(|rest| rest.strip_suffix(".attribute"))
            .and_then(|at| item.attributes.get(at.parse::<usize>().ok()?));
        match attribute {
            Some(entry) if !entry.attribute.is_ascii() => "要填英文 ID；全部的屬性列在這個欄位的說明裡。".into(),
            _ => String::new(),
        }
    }

    fn describe(&self, input: Describe) -> Reply {
        let names = self.names(&input.version);
        match describe_item(&input.id, &input.version, names.as_deref().ok()) {
            Ok(found) => {
                let mut reply = json!({});
                merge(&mut reply, &found);
                // `hidden` 不是 `item` 的欄位，留著就不能直接填回去。
                let mut hidden = Vec::new();
                for native in reply.get_mut("attributes").and_then(Value::as_array_mut).into_iter().flatten() {
                    if native.as_object_mut().is_some_and(|native| native.remove("hidden").is_some()) {
                        hidden.push(native["attribute"].clone());
                    }
                }
                if !hidden.is_empty() {
                    reply["hidden_attributes"] = hidden.into();
                }
                about_names(&mut reply, &names, String::new());
                Ok(reply)
            }
            Err(missing) => {
                let next = next_step(&input.id, &missing.near, &names);
                Err(Failure::new(format!("{}{next}", missing.message), json!({"near": missing.near})))
            }
        }
    }
}

/// 沒有這個物品 ID 時的下一步。
fn next_step(id: &str, near: &[Hit], names: &Result<Arc<Names>, GameError>) -> String {
    let near: Vec<_> = near
        .iter()
        .map(|hit| match &hit.name {
            Some(name) => format!("{}（{name}）", hit.id),
            None => hit.id.clone(),
        })
        .collect();
    match (near.is_empty(), names) {
        (false, _) => format!("相近的 ID：{}。", near.join("、")),
        // 填中文又沒有語言檔：search_items 也幫不上忙。
        (true, Err(reason)) if !id.is_ascii() => {
            format!("這裡要填英文 ID。沒有中文名稱：{}", reason.without_path())
        }
        (true, _) => "請先用 search_items 找出正確的 ID。".into(),
    }
}

/// 中文名稱來自哪一版，或為什麼沒有；`note` 是其他要說明的事。
fn about_names(reply: &mut Value, names: &Result<Arc<Names>, GameError>, note: String) {
    match names {
        Ok(names) => reply["names_from"] = names.version.clone().into(),
        Err(reason) => reply["names_missing"] = format!("沒有中文名稱：{}", reason.without_path()).into(),
    }
    if !note.is_empty() {
        reply["note"] = note.into();
    }
}

fn merge(reply: &mut Value, more: &impl serde::Serialize) {
    if let (Value::Object(reply), Ok(Value::Object(more))) = (reply, serde_json::to_value(more)) {
        reply.extend(more);
    }
}

fn check(tool: &str, arguments: &mut Value) -> Vec<FieldError> {
    let schema = TOOLS.iter().find(|t| t.name == tool).map(|t| t.input_schema.clone()).unwrap_or_default();
    arguments::check(&schema, arguments)
}

fn read<T: DeserializeOwned>(tool: &str, arguments: JsonObject) -> Result<T, Failure> {
    let mut arguments = Value::Object(arguments);
    let errors = check(tool, &mut arguments);
    if errors.is_empty() { typed(tool, arguments) } else { Err(Failure::fields(tool, errors, "")) }
}

/// 已經檢查過，正常不會失敗；檢查有遺漏時仍要說明，不能當掉。
fn typed<T: DeserializeOwned>(tool: &str, arguments: Value) -> Result<T, Failure> {
    let unread =
        |e: serde_json::Error| FieldError { field: String::new(), message: format!("參數讀不懂：{e}。") };
    serde_json::from_value(arguments).map_err(|e| Failure::fields(tool, vec![unread(e)], ""))
}

/// `build_villager` 和 `build_spawner` 的參數。
trait EntityInput: DeserializeOwned {
    /// 產生指令，並把指令讀回來確認。
    fn build(&self, options: &EntityOptions) -> (Result<EntityBuilt, Vec<FieldError>>, Option<ParseError>);
    fn version(&self) -> &str;
    fn places(&mut self) -> (Option<String>, Option<String>);
}

impl EntityInput for BuildVillager {
    fn build(&self, options: &EntityOptions) -> (Result<EntityBuilt, Vec<FieldError>>, Option<ParseError>) {
        let built = build_villager(&self.villager, &self.version, options);
        let unread = built.as_ref().ok().and_then(|built| parse_villager(&built.command, &self.version).err());
        (built, unread)
    }

    fn version(&self) -> &str {
        &self.version
    }

    fn places(&mut self) -> (Option<String>, Option<String>) {
        (self.position.take(), self.selector.take())
    }
}

impl EntityInput for BuildSpawner {
    fn build(&self, options: &EntityOptions) -> (Result<EntityBuilt, Vec<FieldError>>, Option<ParseError>) {
        let built = build_spawner(&self.spawner, &self.version, options);
        let unread = built.as_ref().ok().and_then(|built| parse_spawner(&built.command, &self.version).err());
        (built, unread)
    }

    fn version(&self) -> &str {
        &self.version
    }

    fn places(&mut self) -> (Option<String>, Option<String>) {
        (self.position.take(), self.selector.take())
    }
}

/// `key` 是設定所在的參數。錯誤的欄位路徑從它裡面開始，和編譯器的寫法一致。
fn entity<T: EntityInput>(tool: &str, key: &str, arguments: JsonObject) -> Reply {
    let mut arguments = Value::Object(arguments);
    // 有些 Agent 會把整個設定包成 JSON 字串。
    if let Some(inner) = arguments[key].as_str().and_then(|text| serde_json::from_str::<JsonObject>(text).ok()) {
        arguments[key] = inner.into();
    }
    let mut errors = check(tool, &mut arguments);
    if errors.iter().any(|e| [key, "version"].contains(&e.field.as_str())) {
        return Err(Failure::fields(tool, errors, ""));
    }
    let start = format!("{key}.");
    let mut wrong = Vec::new();
    for error in &mut errors {
        if let Some(inside) = error.field.strip_prefix(&start) {
            error.field = inside.to_owned();
        }
        wrong.push(error.field.clone());
    }
    let mut input: T = typed(tool, arguments)?;
    let native = EntityOptions::default();
    let (position, selector) = input.places();
    let options = EntityOptions {
        position: position.unwrap_or(native.position),
        selector: selector.unwrap_or(native.selector),
    };
    let (built, unread) = input.build(&options);
    // 已經說過的欄位，裡面是代替的值，不必再說一次。
    let said = |field: &str| {
        wrong.iter().any(|w| field.strip_prefix(w.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('.')))
    };
    errors.extend(built.as_ref().err().into_iter().flatten().filter(|e| !said(&e.field)).cloned());
    if let Some(error) = unread {
        errors.push(FieldError { field: String::new(), message: format!("遊戲不會接受：{}", error.message) });
    }
    let built = match built {
        Ok(built) if errors.is_empty() => built,
        _ => return Err(Failure::fields(tool, errors, "")),
    };
    let support = version_info(input.version()).map_or(Support::Inferred, |info| info.support);
    let mut reply = json!({"version": input.version(), "support": support});
    merge(&mut reply, &built);
    Ok(reply)
}

/// 會互相影響的欄位，也可能寫在 `extra`。
fn is_linked(field: &str) -> bool {
    let component = short_id(field.strip_prefix("extra.").unwrap_or(field));
    ["count", "max_damage", "damage", "max_stack_size", "unbreakable"].contains(&component)
}

/// 屬性的 ID 不對時，編譯器會跳過那一條的其他檢查。換成正確的 ID 再看一次。
fn behind_wrong_attributes(
    item: &Item,
    version: &str,
    options: &BuildOptions,
    known: &[FieldError],
) -> Vec<FieldError> {
    let mut item = item.clone();
    let mut changed = false;
    for (at, entry) in item.attributes.iter_mut().enumerate() {
        if known.iter().any(|e| e.field == format!("attributes.{at}.attribute")) {
            entry.attribute = "luck".into();
            changed = true;
        }
    }
    if !changed {
        return vec![];
    }
    let errors = build_item(&item, version, options).err().unwrap_or_default();
    errors.into_iter().filter(|e| e.field.starts_with("attributes.") && !known.contains(e)).collect()
}

/// `extra` 的每一段單獨交給 `parse_item`，找出已知遊戲不會接受的內容。
fn extra_errors(item: &Item, version: &str) -> Vec<FieldError> {
    let mut errors = Vec::new();
    for (id, value) in item.extra.iter().filter(|(_, value)| value.is_some()) {
        // 原本就能放這個元件的物品，才不會怪到別的地方：能堆疊的不能有耐久。
        let host = if short_id(id) == "max_damage" { "iron_sword" } else { "stone" };
        let extra = [(id.clone(), value.clone())].into();
        let alone = Item { id: host.into(), count: 1, extra, ..Item::default() };
        // 寫不出來的由編譯器說明；這個版本沒有的元件會省略，也不必檢查。
        let Ok(built) = build_item(&alone, version, &BuildOptions::default()) else { continue };
        let Err(error) = parse_item(&built.argument, version) else { continue };
        let start = format!("{host}[{}=", short_id(id)).encode_utf16().count();
        let first = (error.position, error.message);
        for (position, message) in
            std::iter::once(first).chain(error.more.into_iter().map(|e| (Some(e.position), e.message)))
        {
            let place = position.and_then(|at| at.checked_sub(start));
            let place = place.map(|at| format!("第 {} 個字元：", at + 1)).unwrap_or_default();
            errors.push(FieldError { field: format!("extra.{id}"), message: format!("{place}{message}") });
        }
    }
    errors
}

fn parse(input: Parse) -> Reply {
    let mut parsed = parse_item(&input.command, &input.version).map_err(|error| {
        let first = (error.position, error.message);
        let all: Vec<_> =
            std::iter::once(first).chain(error.more.into_iter().map(|e| (Some(e.position), e.message))).collect();
        let mut lines = String::new();
        let mut issues = Vec::new();
        for (position, message) in all {
            let start = position.map(|at| excerpt(&input.command, at)).unwrap_or_default();
            lines += &match position {
                Some(at) if start.is_empty() => format!("\n- 第 {} 個字元（結尾）：{message}", at + 1),
                Some(at) => format!("\n- 第 {} 個字元「{start}」：{message}", at + 1),
                None => format!("\n- {message}"),
            };
            issues.push(json!({"position": position, "at": start, "message": message}));
        }
        let message = format!("用 {} 讀這條指令，有 {} 個問題要先改好：{lines}", input.version, issues.len());
        Failure::new(message, json!({"errors": issues}))
    })?;
    // 遊戲讀得懂，但不能照樣執行的內容，例如一次給超過 100 疊。
    for FieldError { field, message } in
        build_item(&parsed.item, &input.version, &BuildOptions::default()).err().unwrap_or_default()
    {
        parsed.warnings.push(Notice { field, code: "not_buildable".into(), message });
    }
    let mut reply = json!({"version": input.version});
    merge(&mut reply, &parsed);
    Ok(reply)
}

/// 從某個位置（UTF-16）開始的一小段。Agent 數不準字元，要靠這一段找位置。
fn excerpt(command: &str, position: usize) -> String {
    let mut at = 0;
    let rest = command.chars().skip_while(|c| {
        at += c.len_utf16();
        at <= position
    });
    rest.take(24).collect()
}

impl ServerHandler for Items {
    fn get_info(&self) -> ServerConfig {
        let latest = latest_version();
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("anvilkit-items", env!("CARGO_PKG_VERSION")))
            .with_instructions(format!(
                "產生 Minecraft Java 版的物品、村民商人和生怪磚指令。只要填設定，不必也不要自己寫指令語法。\
                 步驟：search_items 找 ID → 要參考原版數值時用 describe_item → build_item 產生指令。\
                 改現有的指令時，先用 parse_item 讀成 item。\
                 自訂交易用 build_villager，生怪磚用 build_spawner，裡面的物品和 build_item 的 item 寫法相同。\
                 使用者沒有說版本時先問；不能問時用 {latest}，並告訴使用者。\
                 把回傳的 command 原樣交給使用者，有 warnings 時一起說明。"
            ))
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(TOOLS.clone()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        match self.call(&request.name, request.arguments.unwrap_or_default()) {
            Some(result) => Ok(result.into()),
            None => Err(ErrorData::invalid_params(format!("沒有「{}」這個工具。", request.name), None)),
        }
    }
}

#[cfg(test)]
#[path = "items_tests.rs"]
mod tests;
