//! `--kind mods`：模組、勾選與資源包。模組與文字全部自編，和選到的檔案無關。

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::world::{Entry, World};

pub const VERSIONS: [&str; 4] = ["26.4.1", "1.21.1", "1.20.1", "1.17"];
const NOT_CHOSEN: &str = "沒有勾選這個模組";
/// 常用詞，和用到它們的模組。
const TERMS: [(&str, &str); 2] = [("Lamp", "lamp"), ("Gear", "gear")];
const MODS: [(&str, &str, &[&str]); 3] = [
    ("lamp", "Lampworks", &["Copper Lamp", "Silver Lamp", "Uses %s oil per minute"]),
    ("gear", "Gearbox", &["Copper Gear", "Turn the crank to start"]),
    ("moss", "Mossy Paths", &["Mossy Path"]),
];
/// 重新讀取之後才出現的模組。
const LATER: (&str, &str, &[&str]) = ("tide", "Tide Pools", &["Tide Pool", "Mind the waves"]);

#[derive(Clone, Serialize, Deserialize)]
pub struct Mod {
    id: String,
    name: String,
    chosen: bool,
}

fn space(entry: &Entry) -> &str {
    entry.place.split('.').nth(1).unwrap_or_default()
}

impl World {
    pub fn with_mods(name: &str) -> Self {
        let mut world = Self::new(name, "mods", 1, None);
        world.entries.clear();
        for found in MODS {
            world.add_mod(found);
        }
        world
    }

    fn add_mod(&mut self, (id, name, texts): (&str, &str, &[&str])) {
        self.mods.push(Mod { id: id.into(), name: name.into(), chosen: false });
        for (i, text) in texts.iter().enumerate() {
            let mut entry = Entry::new(format!("{id}{i}"), "text", &format!("item.{id}.t{i}"), (*text).into());
            entry.hide();
            self.entries.push(entry);
        }
    }

    /// 這個模組還要翻幾筆。沒有勾選的也算。
    fn missing(&self, id: &str) -> usize {
        let mine = self.entries.iter().filter(|e| !e.is_name() && space(e) == id);
        mine.filter(|e| e.status == "pending" || e.is_hidden()).count()
    }

    pub fn list_mods(&self, query: &str) -> Vec<Value> {
        let translated = |id: &str| {
            self.entries.iter().filter(|e| !e.is_name() && space(e) == id && e.status == "translated").count()
        };
        let found = self.mods.iter().filter(|m| m.name.contains(query) || m.id.contains(query));
        found
            .map(|m| {
                let keys = self.entries.iter().filter(|e| !e.is_name() && space(e) == m.id).count();
                json!({
                    "id": m.id, "name": m.name, "version": "1.0", "jar": format!("{}.jar", m.id), "inside": [], "sha256": "",
                    "keys": keys, "own": 0, "community": 0, "same": 0, "missing": keys, "chosen": m.chosen,
                    "translated": translated(&m.id),
                })
            })
            .collect()
    }

    /// 換成勾選這些。`top` 是缺最多的幾個。
    pub fn choose(&mut self, args: &Value) -> Result<Value, String> {
        let mut ranked: Vec<_> = self.mods.iter().map(|m| (self.missing(&m.id), m.id.clone())).collect();
        ranked.sort_by_key(|(missing, _)| std::cmp::Reverse(*missing));
        let wanted: Vec<String> = if args["all"] == json!(true) {
            ranked.into_iter().map(|(_, id)| id).collect()
        } else if let Some(top) = args["top"].as_u64() {
            ranked.into_iter().take(top as usize).map(|(_, id)| id).collect()
        } else {
            args["ids"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()
        };
        if let Some(unknown) = wanted.iter().find(|id| !self.mods.iter().any(|m| m.id == **id)) {
            return Err(format!("沒有這個模組：{unknown}；清單可能已經更新，請重新整理"));
        }
        let missing: usize = wanted.iter().map(|id| self.missing(id)).sum();
        let answer = json!({"chosen": wanted, "missing": missing, "new_terms": 0, "batches": missing.div_ceil(2)});
        if args["preview"] == json!(true) {
            return Ok(answer);
        }
        for m in &mut self.mods {
            m.chosen = wanted.contains(&m.id);
        }
        for entry in self.entries.iter_mut().filter(|e| !e.is_name()) {
            let is_wanted = wanted.iter().any(|id| id == space(entry));
            if is_wanted && entry.is_hidden() {
                entry.reopen();
            } else if !is_wanted && entry.status == "pending" {
                entry.hide();
            }
        }
        // 決定過的常用詞留著，其他照勾選的重算。
        self.entries.retain(|e| !e.is_name() || e.confirmed || e.translation.is_some());
        for (term, id) in TERMS.into_iter().rev() {
            if wanted.iter().any(|w| w == id) && !self.entries.iter().any(|e| e.is_name() && e.source == term) {
                self.entries.insert(0, Entry::new(format!("term-{id}"), "name", "出現 2 次", term.into()));
            }
        }
        self.revision += 1;
        Ok(answer)
    }

    pub fn skip_terms(&mut self) -> Value {
        let before = self.entries.len();
        self.entries.retain(|e| !e.is_name() || e.confirmed);
        self.revision += 1;
        json!({"skipped": before - self.entries.len(), "stage": self.stage()})
    }

    pub fn reload(&mut self) -> Value {
        let is_new = !self.mods.iter().any(|m| m.id == LATER.0);
        if is_new {
            self.snapshot("重新讀取模組前");
            self.add_mod(LATER);
        }
        self.revision += 1;
        let added = if is_new { LATER.2.len() } else { 0 };
        json!({"added": added, "changed": 0, "removed": 0, "restored": 0, "provided": 0, "dropped": 0, "new_terms": 0, "warnings": []})
    }

    /// 資源包裡的檔案，每個模組一個。還沒翻的不放進去。
    pub fn packed(&self) -> Vec<(String, Vec<u8>)> {
        let texts = |id: &str| {
            let mine = self.entries.iter().filter(|e| !e.is_name() && space(e) == id && e.status == "translated");
            let found: serde_json::Map<_, _> =
                mine.map(|e| (e.place.clone(), json!(e.translation.as_deref().unwrap_or_default()))).collect();
            found
        };
        let mods = self.mods.iter().map(|m| (format!("assets/{}/lang/zh_tw.json", m.id), texts(&m.id)));
        mods.filter(|(_, texts)| !texts.is_empty()).map(|(name, texts)| (name, Value::from(texts).to_string().into_bytes())).collect()
    }

    pub fn left(&self) -> usize {
        self.entries.iter().filter(|e| !e.is_name() && ["pending", "person", "failed"].contains(&e.status.as_str())).count()
    }
}

impl Entry {
    fn hide(&mut self) {
        self.status = "skip".into();
        self.reason = Some(NOT_CHOSEN.into());
    }

    /// 沒有勾選的模組：不列出，也不算進總數。
    pub fn is_hidden(&self) -> bool {
        self.reason.as_deref() == Some(NOT_CHOSEN)
    }
}
