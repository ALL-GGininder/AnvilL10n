//! 文字元件：1.21.5 起直接寫成 SNBT，更早的版本是包在字串裡的 JSON。

use crate::item::Text;
use crate::syntax::snbt::{self, Key, Node, Value};

const COLORS: [&str; 16] = [
    "black",
    "dark_blue",
    "dark_green",
    "dark_aqua",
    "dark_red",
    "dark_purple",
    "gold",
    "gray",
    "dark_gray",
    "blue",
    "green",
    "aqua",
    "red",
    "light_purple",
    "yellow",
    "white",
];

/// 文字最多幾層。更深的內容照原文保留：介面和 MCP 都用 JSON 傳遞，讀取時最多 128 層。
const MAX_NESTING: usize = 32;

pub(crate) const BAD_COLOR: &str = "顏色要是 16 種顏色名稱之一（例如 gold），或 #RRGGBB。";

pub(crate) fn valid_color(color: &str) -> bool {
    COLORS.contains(&color)
        || color.strip_prefix('#').is_some_and(|hex| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// 匯入時的顏色。遊戲接受少於 6 位的十六進位，前面補零：`#FFF` 是 `#000FFF`，不是白色。
fn full_color(color: &str) -> Option<String> {
    if valid_color(color) {
        return Some(color.into());
    }
    let value = i32::from_str_radix(color.strip_prefix('#')?, 16).ok()?;
    (0..=0xFF_FFFF).contains(&value).then(|| format!("#{value:06X}"))
}

/// 指令裡的寫法。沒有樣式的文字直接寫成字串。
pub(crate) fn write(text: &Text, modern: bool) -> String {
    if modern {
        return body(text, &|s| snbt::quote(s, true).unwrap_or_default(), &str::to_owned);
    }
    let body = body(text, &json_string, &json_string);
    // `json_string` 已經把打不出來的字元全部跳脫，所以一定寫得出來。
    snbt::quote(&body, false).unwrap_or_default()
}

/// JSON 字串。標準寫法只跳脫 U+0020 以下的字元，這裡連 U+007F～U+009F 和「§」也改成 `\uXXXX`。
fn json_string(text: &str) -> String {
    let mut out = String::new();
    for c in serde_json::Value::from(text).to_string().chars() {
        if c.is_control() || snbt::untypable(c) {
            out.push_str(&format!("\\u{:04x}", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    out
}

fn body(text: &Text, string: &dyn Fn(&str) -> String, key: &dyn Fn(&str) -> String) -> String {
    let mut fields = vec![format!("{}:{}", key("text"), string(&text.text))];
    if let Some(color) = &text.color {
        fields.push(format!("{}:{}", key("color"), string(color)));
    }
    for (name, value) in styles(text) {
        if let Some(value) = value {
            fields.push(format!("{}:{value}", key(name)));
        }
    }
    if !text.extra.is_empty() {
        let extra: Vec<_> = text.extra.iter().map(|t| body(t, string, key)).collect();
        fields.push(format!("{}:[{}]", key("extra"), extra.join(",")));
    }
    if fields.len() == 1 { string(&text.text) } else { format!("{{{}}}", fields.join(",")) }
}

fn styles(text: &Text) -> [(&'static str, Option<bool>); 5] {
    [
        ("bold", text.bold),
        ("italic", text.italic),
        ("underlined", text.underlined),
        ("strikethrough", text.strikethrough),
        ("obfuscated", text.obfuscated),
    ]
}

/// 找出顏色不正確的地方，回傳欄位路徑。
pub(crate) fn bad_colors(text: &Text, path: &str, found: &mut Vec<String>) {
    if text.color.as_deref().is_some_and(|color| !valid_color(color)) {
        found.push(format!("{path}.color"));
    }
    for (at, extra) in text.extra.iter().enumerate() {
        bad_colors(extra, &format!("{path}.extra.{at}"), found);
    }
}

/// 讀取結果。
pub(crate) enum Read {
    Text(Text),
    /// 遊戲看得懂，但工具沒有對應的欄位，例如翻譯鍵和點擊事件。
    Other,
    /// 遊戲會拒絕。位置是原文的位元組位置。
    Bad(usize, String),
}

pub(crate) fn read(node: &Node, modern: bool) -> Read {
    if modern {
        return Decoder { json: false }.decode(node, 1);
    }
    let Some(raw) = node.str() else {
        let message = "1.21.5 起才能直接寫文字元件；這個版本要寫成 JSON 字串，例如 '{\"text\":\"名稱\"}'。";
        return Read::Bad(node.start, message.into());
    };
    let parsed = match serde_json::from_str::<serde_json::Value>(raw) {
        Ok(json) => from_json(&json, node.start),
        // 遊戲讀 JSON 時很寬鬆，鍵和文字可以不加引號或用單引號，和 SNBT 的寫法相近。
        Err(error) => match snbt::parse_loose_json(raw) {
            Ok(mut parsed) => {
                move_to(&mut parsed, node.start);
                parsed
            }
            // 整段就是一個沒加引號的詞，遊戲也接受。
            Err(_)
                if !raw.is_empty() && !raw.contains(|c: char| c.is_whitespace() || "{}[]:,;=#/\\\"'".contains(c)) =>
            {
                Node { value: Value::Str(raw.into()), start: node.start, end: node.start }
            }
            Err(_) => return Read::Bad(node.start, format!("這段文字不是正確的 JSON：{error}。")),
        },
    };
    Decoder { json: true }.decode(&parsed, 1)
}

/// 新版寫成一整串 JSON 時，遊戲會把 JSON 原文當成名稱顯示。
pub(crate) fn looks_like_json(node: &Node) -> bool {
    node.str().is_some_and(|text| {
        text.trim_start().starts_with(['{', '[', '"']) && serde_json::from_str::<serde_json::Value>(text).is_ok()
    })
}

fn from_json(json: &serde_json::Value, at: usize) -> Node {
    use serde_json::Value as Json;
    let value = match json {
        // 文字元件裡沒有 null；給一個不會被當成文字的值。
        Json::Null => Value::Array('B', vec![]),
        Json::Bool(v) => Value::Bool(*v),
        Json::Number(v) => Value::Double(v.as_f64().unwrap_or(0.0)),
        Json::String(v) => Value::Str(v.clone()),
        Json::Array(list) => Value::List(list.iter().map(|v| from_json(v, at)).collect()),
        Json::Object(map) => {
            Value::Compound(map.iter().map(|(k, v)| (Key { text: k.clone(), start: at }, from_json(v, at))).collect())
        }
    };
    Node { value, start: at, end: at }
}

fn move_to(node: &mut Node, at: usize) {
    (node.start, node.end) = (at, at);
    match &mut node.value {
        Value::List(list) => list.iter_mut().for_each(|n| move_to(n, at)),
        Value::Compound(entries) => entries.iter_mut().for_each(|(k, n)| {
            k.start = at;
            move_to(n, at);
        }),
        _ => {}
    }
}

/// 沒有內容、只有樣式或互動的欄位。單獨使用時，遊戲會說這不是文字元件。
const NOT_CONTENT: [&str; 8] =
    ["click_event", "clickEvent", "hover_event", "hoverEvent", "insertion", "font", "shadow_color", "separator"];
/// `text` 以外的內容種類。
const OTHER_TYPES: [&str; 6] = ["translatable", "keybind", "score", "selector", "nbt", "object"];

struct Decoder {
    /// 內容來自 JSON：真假只能寫 `true`、`false`，不能用數字。
    json: bool,
}

impl Decoder {
    fn decode(&self, node: &Node, depth: usize) -> Read {
        if depth > MAX_NESTING {
            return Read::Other;
        }
        match &node.value {
            Value::Str(plain) => Read::Text(Text { text: plain.clone(), ..Text::default() }),
            // 清單等於把後面的元件接在第一個後面。
            Value::List(list) => match self.parts(node, list, depth) {
                Ok(Some(mut parts)) => {
                    let rest = parts.split_off(1);
                    let mut text = parts.remove(0);
                    text.extra.extend(rest);
                    Read::Text(text)
                }
                Ok(None) => Read::Other,
                Err((at, message)) => Read::Bad(at, message),
            },
            Value::Compound(entries) => match self.compound(node, entries, depth) {
                Ok(Some(text)) => Read::Text(text),
                Ok(None) => Read::Other,
                Err((at, message)) => Read::Bad(at, message),
            },
            _ => Read::Bad(node.start, "這裡應該是文字；數字和 true、false 要加引號。".into()),
        }
    }

    /// 至少一個的文字元件。`None`：裡面有工具沒有欄位的內容。
    fn parts(&self, node: &Node, list: &[Node], depth: usize) -> Result<Option<Vec<Text>>, (usize, String)> {
        if list.is_empty() {
            return Err((node.start, "文字元件的清單不能是空的。".into()));
        }
        let mut parts = Some(Vec::new());
        for part in list {
            match self.decode(part, depth + 1) {
                Read::Text(part) => {
                    if let Some(parts) = &mut parts {
                        parts.push(part);
                    }
                }
                Read::Other => parts = None,
                Read::Bad(at, message) => return Err((at, message)),
            }
        }
        Ok(parts)
    }

    fn compound(&self, node: &Node, entries: &[(Key, Node)], depth: usize) -> Result<Option<Text>, (usize, String)> {
        let mut text = Text::default();
        // `fits`：全部內容都有欄位可以放。`content`：有某種內容，不只有樣式。
        let (mut fits, mut content, mut plain) = (true, false, false);
        let mut declared = false;
        for (key, value) in entries {
            let string = |name: &str| value.str().ok_or_else(|| (value.start, format!("「{name}」要是文字。")));
            let style = match key.text.as_str() {
                "text" => {
                    text.text = string("text")?.into();
                    (content, plain) = (true, true);
                    continue;
                }
                "type" => {
                    match string("type")? {
                        "text" => declared = true,
                        kind if OTHER_TYPES.contains(&kind) => fits = false,
                        kind => return Err((value.start, format!("沒有「{kind}」這種文字元件。"))),
                    }
                    continue;
                }
                "color" => {
                    let color = string("color")?;
                    let known = full_color(color);
                    text.color = Some(known.ok_or((value.start, format!("沒有「{color}」這個顏色。{BAD_COLOR}")))?);
                    continue;
                }
                "extra" => {
                    let list = value.list().ok_or((value.start, "extra 要用清單 […]。".to_owned()))?;
                    match self.parts(value, list, depth)? {
                        Some(parts) => text.extra.extend(parts),
                        None => fits = false,
                    }
                    continue;
                }
                "bold" => &mut text.bold,
                "italic" => &mut text.italic,
                "underlined" => &mut text.underlined,
                "strikethrough" => &mut text.strikethrough,
                "obfuscated" => &mut text.obfuscated,
                other => {
                    fits = false;
                    content |= !NOT_CONTENT.contains(&other);
                    continue;
                }
            };
            *style = match (&value.value, value.bool()) {
                (Value::Bool(value), _) => Some(*value),
                (_, Some(value)) if !self.json => Some(value),
                _ => return Err((value.start, format!("「{}」要填 true 或 false。", key.text))),
            };
        }
        if !content || declared && !plain {
            return Err((node.start, "這段文字少了內容，至少要有 text。".into()));
        }
        Ok((fits && plain).then_some(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 每一個控制字元和「§」都要寫得出來，而且讀回來相同。
    #[test]
    fn every_special_character_survives() {
        let special = (0..=0xA7u8).map(char::from).chain(['中', '😀', '\u{2028}', '\u{FFFF}']);
        for c in special {
            let text = Text { text: format!("a{c}b"), ..Text::default() };
            for modern in [false, true] {
                let written = write(&text, modern);
                assert!(!written.chars().any(|c| snbt::untypable(c) || c.is_control()), "{c:?}：{written}");
                let node = snbt::parse(&written, modern).unwrap_or_else(|e| panic!("{c:?} {written}：{e:?}"));
                assert!(matches!(read(&node, modern), Read::Text(back) if back == text), "{c:?}：{written}");
            }
        }
    }

    #[test]
    fn short_colors_are_padded_like_the_game() {
        for (written, full) in [("gold", "gold"), ("#FFF", "#000FFF"), ("#12345", "#012345"), ("#12AbEf", "#12AbEf")] {
            assert_eq!(full_color(written).as_deref(), Some(full));
        }
        for bad in ["#", "#1234567", "#-1", "#ffffffff", "GOLD", "reset", "FFAA00", "#xyz", "#中"] {
            assert_eq!(full_color(bad), None, "{bad}");
        }
    }
}
