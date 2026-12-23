//! 依工具的 JSON Schema 檢查參數，一次列出全部問題。
//!
//! serde 只回報第一個錯誤，而且是英文；Agent 要靠這裡的說明一次改好（計畫 5.4）。
//! 只支援 schemars 會產生的寫法，不是完整的 JSON Schema。

use anvilkit_core::FieldError;
use rmcp::model::JsonObject;
use serde_json::Value;

/// 檢查 `value`，並整理兩種常見的寫法：選填欄位填 `null` 等於沒填，`5.0` 可以當整數。
///
/// 有問題的地方拿掉或換成空的值，其他內容和清單的順序不變。所以檢查後一定讀得進型別，
/// 呼叫的一方可以繼續檢查其餘的內容。
pub fn check(schema: &JsonObject, value: &mut Value) -> Vec<FieldError> {
    let mut checker = Checker { root: schema, errors: vec![] };
    checker.value(&Value::Object(schema.clone()), value, "");
    checker.errors
}

struct Checker<'a> {
    root: &'a JsonObject,
    errors: Vec<FieldError>,
}

impl Checker<'_> {
    fn error(&mut self, field: &str, message: String) {
        self.errors.push(FieldError { field: field.into(), message });
    }

    /// 展開 `$ref`，並從 `anyOf`（選填的欄位）取出不是 `null` 的那一個。
    fn resolve(&self, schema: &Value) -> Value {
        if let Some(name) = schema["$ref"].as_str().and_then(|path| path.strip_prefix("#/$defs/")) {
            return self.resolve(&self.root["$defs"][name]);
        }
        match schema["anyOf"].as_array().and_then(|list| list.iter().find(|s| s["type"] != "null")) {
            Some(inner) => self.resolve(inner),
            None => schema.clone(),
        }
    }

    /// 回傳這個值能不能用。清單和物件只要型別正確就能用，裡面的問題已經各自處理。
    fn value(&mut self, schema: &Value, value: &mut Value, path: &str) -> bool {
        let schema = self.resolve(schema);
        let choices = choices(&schema);
        if !choices.is_empty() {
            let known = choices.contains(value);
            if !known {
                let list: Vec<_> = choices.iter().map(shown).collect();
                self.error(path, format!("不能填{}。可以填：{}。", kind(value), list.join("、")));
            }
            return known;
        }
        let types = types(&schema);
        if types.contains(&"integer")
            && let Some(whole) = value.as_f64().filter(|v| v.fract() == 0.0 && v.abs() < 1e15 && value.is_f64())
        {
            *value = (whole as i64).into();
        }
        if !types.iter().any(|name| fits(name, &schema, value)) {
            let mut wanted: Vec<_> = types.iter().filter_map(|name| wanted(name, &schema)).collect();
            if let Some(fields) = fields(&schema) {
                wanted.push(format!("欄位有 {fields}"));
            }
            self.error(path, format!("要是{}，不是{}。", wanted.join("，"), kind(value)));
            return false;
        }
        let (length, limit) = match value {
            Value::Object(map) => (map.len(), &schema["maxProperties"]),
            Value::Array(list) => (list.len(), &schema["maxItems"]),
            _ => return true,
        };
        if let Some(limit) = limit.as_u64().filter(|&limit| length as u64 > limit) {
            self.error(path, format!("有 {length} 項，最多 {limit} 項。這個欄位的內容還沒有檢查。"));
            return false;
        }
        match value {
            Value::Object(map) => self.object(&schema, map, path),
            Value::Array(list) => {
                for (at, element) in list.iter_mut().enumerate() {
                    if !self.value(&schema["items"], element, &join(path, &at.to_string())) {
                        *element = self.blank(&schema["items"]);
                    }
                }
            }
            _ => {}
        }
        true
    }

    /// 代替錯誤內容的值，只求讀得進型別。
    fn blank(&self, schema: &Value) -> Value {
        let schema = self.resolve(schema);
        if let Some(first) = choices(&schema).into_iter().next() {
            return first;
        }
        let types = types(&schema);
        match types.first() {
            _ if types.contains(&"null") => Value::Null,
            Some(&"string") => "".into(),
            Some(&"boolean") => false.into(),
            Some(&"number") => 0.into(),
            Some(&"integer") => least(&schema).max(0).into(),
            Some(&"array") => Value::Array(vec![]),
            Some(&"object") => {
                required(&schema).map(|field| (field.to_owned(), self.blank(&schema["properties"][field]))).collect()
            }
            _ => Value::Null,
        }
    }

    fn object(&mut self, schema: &Value, map: &mut JsonObject, path: &str) {
        let required: Vec<&str> = required(schema).collect();
        let known = schema["properties"].as_object();
        if let Some(known) = known {
            map.retain(|key, value| !value.is_null() || !known.contains_key(key) || required.contains(&key.as_str()));
        }
        let missing: Vec<&str> = required.iter().copied().filter(|field| !map.contains_key(*field)).collect();
        for field in &missing {
            self.error(&join(path, field), "沒有填，這是必填的欄位。".into());
        }
        map.retain(|key, value| {
            let path = join(path, key);
            match (known.and_then(|known| known.get(key)), &schema["additionalProperties"]) {
                (Some(field), _) => {
                    let good = self.value(field, value, &path);
                    if !good && required.contains(&key.as_str()) {
                        *value = self.blank(field);
                        return true;
                    }
                    good
                }
                // 鍵是使用者填的 ID，值不對時也要留著，才能檢查 ID。
                (None, extra @ Value::Object(_)) => {
                    if !self.value(extra, value, &path) {
                        *value = self.blank(extra);
                    }
                    true
                }
                (None, _) => {
                    self.error(&path, format!("沒有這個欄位。可以用的欄位：{}。", fields(schema).unwrap_or_default()));
                    false
                }
            }
        });
        for field in missing {
            map.insert(field.into(), self.blank(&schema["properties"][field]));
        }
    }
}

fn types(schema: &Value) -> Vec<&str> {
    match &schema["type"] {
        Value::Array(list) => list.iter().filter_map(Value::as_str).collect(),
        one => one.as_str().into_iter().collect(),
    }
}

fn required(schema: &Value) -> impl Iterator<Item = &str> {
    schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str)
}

fn join(path: &str, key: &str) -> String {
    if path.is_empty() { key.into() } else { format!("{path}.{key}") }
}

fn fields(schema: &Value) -> Option<String> {
    Some(schema["properties"].as_object()?.keys().cloned().collect::<Vec<_>>().join("、"))
}

/// 只能填固定幾個值時，全部的選項。
fn choices(schema: &Value) -> Vec<Value> {
    let of = |schema: &Value| -> Vec<Value> {
        match (&schema["enum"], &schema["const"]) {
            (Value::Array(list), _) => list.clone(),
            (_, Value::Null) => vec![],
            (_, one) => vec![one.clone()],
        }
    };
    schema["oneOf"].as_array().map_or_else(|| of(schema), |list| list.iter().flat_map(of).collect())
}

fn fits(kind: &str, schema: &Value, value: &Value) -> bool {
    match kind {
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "number" => value.is_number(),
        "integer" => value.as_i64().is_some_and(|number| (least(schema)..=most(schema)).contains(&number)),
        "array" => value.is_array(),
        "object" => value.is_object(),
        _ => value.is_null(),
    }
}

fn least(schema: &Value) -> i64 {
    schema["minimum"].as_i64().unwrap_or(i32::MIN.into())
}

fn most(schema: &Value) -> i64 {
    let limit = if schema["format"] == "uint32" { u32::MAX.into() } else { i32::MAX.into() };
    schema["maximum"].as_i64().unwrap_or(limit)
}

fn wanted(kind: &str, schema: &Value) -> Option<String> {
    Some(match kind {
        "string" => "文字".into(),
        "boolean" => " true 或 false".into(),
        "number" => "數字".into(),
        "integer" => format!(" {}～{} 的整數", least(schema), most(schema)),
        "array" => "清單 […]".into(),
        "object" => "物件 {…}".into(),
        _ => return None,
    })
}

/// 收到的內容，太長時只留開頭。
fn shown(value: &Value) -> String {
    const LIMIT: usize = 40;
    let text = value.as_str().map_or_else(|| value.to_string(), str::to_owned);
    match text.char_indices().nth(LIMIT) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text,
    }
}

fn kind(value: &Value) -> String {
    let name = match value {
        Value::Null => return " null".into(),
        Value::Bool(_) => return format!(" {value}"),
        Value::Number(_) => "數字",
        Value::String(_) => "文字",
        Value::Array(_) => "清單",
        Value::Object(_) => "物件",
    };
    format!("{name}「{}」", shown(value))
}
