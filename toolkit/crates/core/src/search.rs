//! 用中文名稱或英文 ID 找物品。由 T1 實作，介面和 `search_items` 工具共用。

use serde::Serialize;

use crate::data::VersionData;
use crate::game::Lang;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hit {
    pub id: String,
    /// 沒有語言檔時是 `None`。
    pub name: Option<String>,
}

/// 物品的顯示名稱。先查 `item.minecraft.<id>`，再查 `block.minecraft.<id>`。
pub fn item_name<'a>(lang: &'a Lang, id: &str) -> Option<&'a str> {
    let id = crate::data::short_id(id);
    ["item", "block"].iter().find_map(|kind| lang.get(&format!("{kind}.minecraft.{id}"))).map(String::as_str)
}

/// 符合程度高的在前。`lang` 是 `None` 時只比對 ID；呼叫的一方要說明中文搜尋為什麼不能用（計畫 G11）。
///
/// 目前只做包含比對；排序與模糊搜尋由 T1 補上。
pub fn search_items(data: &VersionData, lang: Option<&Lang>, query: &str, limit: usize) -> Vec<Hit> {
    let query = query.trim().to_lowercase();
    let id_query = crate::data::short_id(&query).replace(' ', "_");
    data.items
        .iter()
        .filter_map(|item| {
            let name = lang.and_then(|lang| item_name(lang, &item.id));
            let hit = item.id.contains(&id_query) || name.is_some_and(|n| n.to_lowercase().contains(&query));
            hit.then(|| Hit { id: item.id.clone(), name: name.map(str::to_owned) })
        })
        .take(limit)
        .collect()
}
