//! 用中文名稱或英文 ID 找物品。介面和 `search_items` 工具共用。
//!
//! 中文名稱從使用者的遊戲讀取，不包進程式（計畫 G11）；讀不到時只能用英文 ID。

use std::fmt;
use std::sync::Arc;

use serde::Serialize;

use crate::data::short_id;
use crate::game::{Game, GameError, Lang};
use crate::syntax::rules::{self, Target};

/// 官方繁體中文。
const LANGUAGE: &str = "zh_tw";
/// 沒有物品的名稱這麼長；避免很長的輸入逐一比對。
const MAX_QUERY: usize = 100;

/// 物品與附魔的中文名稱。
#[derive(Debug, Clone, PartialEq)]
pub struct Names {
    /// 名稱來自哪一個已安裝的版本，不一定是指令的目標版本。
    pub version: String,
    /// 這個版本的 jar 能不能讀。不能時（例如還沒下載完）圖示要用別的版本。
    pub has_pictures: bool,
    lang: Lang,
}

impl Names {
    /// 優先用目標版本的語言檔；沒有安裝時改用已安裝的其他正式版，新的在前。
    /// 都沒有時回報第一個失敗的原因。
    pub fn load(game: &Game, version: &str) -> Result<Self, GameError> {
        Ok(Self::choose(game, version)?.0)
    }

    /// 也回傳更合適、但是現在讀不到的版本；可能正在下載。
    ///
    /// 圖示和名稱用同一個版本，所以 jar 也要能讀。每個版本的 jar 都讀不到時，至少還有名稱。
    fn choose(game: &Game, version: &str) -> Result<(Self, Vec<String>), GameError> {
        let found = game.versions();
        // 描述檔也可能還沒下載完。
        let mut missed: Vec<String> =
            game.installed().into_iter().filter(|id| found.iter().all(|version| version.id != *id)).collect();
        let mut installed: Vec<String> = found.into_iter().filter(|v| v.release).map(|v| v.id).collect();
        // 排序是穩定的，其他版本仍然是新的在前。
        installed.sort_by_key(|id| id != version);
        let (mut first, mut spare) = (None, None);
        for id in installed {
            let has_pictures = game.jar(&id).is_ok();
            if has_pictures || spare.is_none() {
                match game.lang(&id, LANGUAGE) {
                    Ok(lang) if has_pictures => return Ok((Self { version: id, has_pictures, lang }, missed)),
                    Ok(lang) => spare = Some(Self { version: id.clone(), has_pictures, lang }),
                    Err(error) => first = first.or(Some(error)),
                }
            }
            missed.push(id);
        }
        match spare {
            Some(names) => Ok((names, missed)),
            None => Err(first.unwrap_or_else(|| GameError::NoVersion("任何正式版".into()))),
        }
    }

    pub fn from_lang(version: &str, lang: Lang) -> Self {
        Self { version: version.into(), has_pictures: true, lang }
    }

    /// 物品的顯示名稱。先查 `item.minecraft.<id>`，再查 `block.minecraft.<id>`。
    pub fn item(&self, id: &str) -> Option<&str> {
        self.get("item", id).or_else(|| self.get("block", id))
    }

    pub fn enchantment(&self, id: &str) -> Option<&str> {
        self.get("enchantment", id)
    }

    /// 生物的顯示名稱。
    pub fn entity(&self, id: &str) -> Option<&str> {
        self.get("entity", id)
    }

    /// 語言檔裡的一條文字，例如 `item.modifiers.mainhand`。
    pub fn text(&self, key: &str) -> Option<&str> {
        self.lang.get(key).map(String::as_str)
    }

    fn get(&self, kind: &str, id: &str) -> Option<&str> {
        self.lang.get(&format!("{kind}.minecraft.{}", short_id(id))).map(String::as_str)
    }
}

/// 讀過的譯名。語言檔有好幾 MB，不能每次都讀；但使用者可能中途裝好更合適的版本，不必重開就要用到。
#[derive(Debug, Clone)]
pub struct Kept {
    pub names: Arc<Names>,
    version: String,
    /// 讀的時候裝了哪些版本。
    installed: Vec<String>,
    /// 更合適、但是當時讀不到的版本。
    missed: Vec<String>,
}

impl Kept {
    pub fn load(game: &Game, version: &str) -> Result<Self, GameError> {
        // 先記下裝了哪些：讀到一半又裝了別的，下一次會再讀。
        let installed = game.installed();
        let (names, missed) = Names::choose(game, version)?;
        Ok(Self { names: Arc::new(names), version: version.into(), installed, missed })
    }

    /// 還能不能用。已經是目標版本而且都讀得到，就不會有更合適的。
    pub fn is_current(&self, game: &Game) -> bool {
        // 啟動器一個一個檔案下載，所以更合適的版本裝了卻還讀不到時，每次都再試一次。
        let is_ready = |id: &String| game.jar(id).is_ok() && game.lang(id, LANGUAGE).is_ok();
        (self.names.version == self.version && self.names.has_pictures)
            || (game.installed() == self.installed && !self.missed.iter().any(is_ready))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hit {
    pub id: String,
    /// 沒有語言檔，或語言檔裡沒有這個物品時是 `None`。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Found {
    /// 全部有幾個符合；`items` 只有前面的 `limit` 個。
    pub total: usize,
    /// `true` 代表沒有真正符合的，`items` 只是相近的猜測。
    pub approximate: bool,
    /// 符合程度高的在前。
    pub items: Vec<Hit>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchError {
    /// 版本不支援，或查詢是空的、太長。內容是給人看的說明。
    Invalid(String),
    /// 沒有語言檔，不能用中文找。讀不到的原因在 `Names::load` 的錯誤裡。
    NoNames,
}

impl fmt::Display for SearchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(message) => f.write_str(message),
            Self::NoNames => {
                f.write_str("沒有遊戲的語言檔，不能用中文找。請改用英文 ID，例如 iron_sword 或 sword。")
            }
        }
    }
}

impl std::error::Error for SearchError {}

/// 用中文名稱或英文 ID 找目標版本的物品，部分相符也可以。
///
/// 沒有真正符合的時候，改列相近的（漏字、拼錯、只有一個字詞相同），並把 `approximate` 設成 `true`。
pub fn search_items(query: &str, version: &str, names: Option<&Names>, limit: usize) -> Result<Found, SearchError> {
    let Some(target) = Target::new(version) else {
        return Err(SearchError::Invalid(crate::item::compile::unsupported(version)));
    };
    let all = || {
        let ids = target.data.items.iter().map(|item| item.id.as_str()).filter(|id| *id != "air");
        ids.map(|id| (id, names.and_then(|names| names.item(id))))
    };
    let (total, approximate, mut items) = Query::new(query)?.find(all, names.is_some())?;
    items.truncate(limit);
    Ok(Found { total, approximate, items })
}

/// 找物品和找生物共用。
pub(crate) struct Query {
    /// 小寫，用來比對名稱。
    text: String,
    /// 用來比對 ID：空白和 `-` 換成 `_`。
    id: String,
    words: Vec<String>,
}

impl Query {
    pub fn new(query: &str) -> Result<Self, SearchError> {
        let text = query.trim().to_lowercase();
        let text = short_id(&text).trim();
        if text.is_empty() {
            return Err(SearchError::Invalid("沒有填要找的名稱。請填中文名稱或英文 ID，例如 iron_sword。".into()));
        }
        if text.chars().nth(MAX_QUERY).is_some() {
            return Err(SearchError::Invalid(format!("要找的名稱太長了，最多 {MAX_QUERY} 個字。請只填名稱。")));
        }
        let split = |c: char| c.is_whitespace() || c == '_' || c == '-';
        let words: Vec<String> = text.split(split).filter(|w| !w.is_empty()).map(str::to_owned).collect();
        Ok(Self { text: text.into(), id: words.join("_"), words })
    }

    /// 回傳總數、是不是相近的猜測，以及全部結果。`all` 是可以找的 ID 和名稱，依 ID 排序。
    pub fn find<'a, I>(&self, all: impl Fn() -> I, named: bool) -> Result<(usize, bool, Vec<Hit>), SearchError>
    where
        I: Iterator<Item = (&'a str, Option<&'a str>)>,
    {
        if !named && !self.text.is_ascii() {
            return Err(SearchError::NoNames);
        }
        let mut found = self.run(all(), Self::exact);
        let approximate = found.is_empty();
        if approximate {
            found = self.run(all(), Self::near);
        }
        Ok((found.len(), approximate && !found.is_empty(), found))
    }

    /// 依符合程度、長度、ID 排序。
    fn run<'a>(
        &self,
        all: impl Iterator<Item = (&'a str, Option<&'a str>)>,
        rank: fn(&Self, &str, Option<&str>) -> Option<usize>,
    ) -> Vec<Hit> {
        let mut found: Vec<_> = all
            .filter_map(|(id, name)| {
                let rank = rank(self, id, name.map(str::to_lowercase).as_deref())?;
                let length = name.unwrap_or(id).chars().count();
                Some(((rank, length), Hit { id: id.into(), name: name.map(str::to_owned) }))
            })
            .collect();
        // 資料已經依 ID 排好，排序是穩定的。
        found.sort_by_key(|(key, _)| *key);
        found.into_iter().map(|(_, hit)| hit).collect()
    }

    /// 完全相同 → 開頭相同 → 結尾或某個字詞的開頭相同 → 包含 → 每個字詞都有。
    fn exact(&self, id: &str, name: Option<&str>) -> Option<usize> {
        let in_id = (!self.id.is_empty()).then(|| place(id, &self.id, id.contains(&format!("_{}", self.id)))).flatten();
        let in_name = name.and_then(|name| place(name, &self.text, name.ends_with(&self.text)));
        let every_word = || {
            let has = |word: &String| id.contains(word) || name.is_some_and(|name| name.contains(word));
            (!self.words.is_empty() && self.words.iter().all(has)).then_some(4)
        };
        in_id.into_iter().chain(in_name).min().or_else(every_word)
    }

    /// 名稱漏字或多字 → 打錯幾個字 → 至少一個字詞相同。
    fn near(&self, id: &str, name: Option<&str>) -> Option<usize> {
        let in_id = rules::near(&self.id, id).map(|distance| distance + 1);
        let in_name = name.and_then(|name| self.near_name(name));
        let same = |word: &&String| id.split('_').any(|part| part == *word);
        // 最後一個字詞通常是物品的種類（steel_sword 的 sword），比前面的重要。
        let last = || self.words.last().filter(same).map(|_| 10);
        let any = || self.words.iter().find(same).map(|_| 11);
        in_id.into_iter().chain(in_name).min().or_else(last).or_else(any)
    }

    /// 中文通常不分字詞，所以逐字比對。
    fn near_name(&self, name: &str) -> Option<usize> {
        // 只有一個字時，差一個字就是完全不同的東西。
        let letters: Vec<char> = self.text.chars().collect();
        if letters.len() < 2 || name.chars().count() < 2 {
            return None;
        }
        if skips_letters(name, &self.text) || skips_letters(&self.text, name) {
            return Some(0);
        }
        // 結尾兩個字相同，多半是同一種東西的不同叫法。
        let tail = || name.ends_with(&letters[letters.len() - 2..].iter().collect::<String>()).then_some(10);
        rules::near(&self.text, name).map(|distance| distance + 1).or_else(tail)
    }
}

fn place(text: &str, query: &str, at_word: bool) -> Option<usize> {
    if text == query {
        Some(0)
    } else if text.starts_with(query) {
        Some(1)
    } else if at_word {
        Some(2)
    } else {
        text.contains(query).then_some(3)
    }
}

/// `query` 的字照順序都出現在 `text` 裡，中間可以跳過別的字。
fn skips_letters(text: &str, query: &str) -> bool {
    let mut letters = text.chars();
    query.chars().all(|c| letters.any(|letter| letter == c))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LATEST: &str = "26.4.1";

    /// 自編的小語言檔。
    fn names() -> Names {
        let list = [
            ("item.minecraft.iron_sword", "鐵劍"),
            ("item.minecraft.iron_ingot", "鐵錠"),
            ("item.minecraft.diamond_sword", "鑽石劍"),
            ("item.minecraft.stick", "棍子"),
            ("block.minecraft.iron_block", "測試用鐵塊"),
            ("block.minecraft.iron_door", "鐵門"),
            ("item.minecraft.name_tag", "Tag 名牌"),
            ("enchantment.minecraft.sharpness", "鋒利"),
        ];
        Names::from_lang("98.2", list.map(|(key, text)| (key.into(), text.into())).into())
    }

    fn ids(query: &str, names: Option<&Names>) -> Vec<String> {
        search_items(query, LATEST, names, 5).unwrap().items.into_iter().map(|hit| hit.id).collect()
    }

    #[test]
    fn chinese_name_and_english_id_find_the_same_item() {
        let names = names();
        for query in ["鐵劍", " 鐵劍 ", "iron_sword", "minecraft:iron_sword", "Iron Sword", "iron-sword", "sword iron"]
        {
            let found = search_items(query, LATEST, Some(&names), 5).unwrap();
            assert_eq!(found.items[0], Hit { id: "iron_sword".into(), name: Some("鐵劍".into()) }, "{query}");
            assert!(!found.approximate, "{query}");
        }
    }

    #[test]
    fn better_matches_come_first() {
        let names = names();
        // 開頭相同的在前，再來才是中間有這個字的；同樣程度時短的在前。
        assert_eq!(ids("鐵", Some(&names)), ["iron_door", "iron_ingot", "iron_sword", "iron_block"]);
        assert_eq!(ids("劍", Some(&names)), ["iron_sword", "diamond_sword"]);
        assert_eq!(ids("apple", None), ["apple", "golden_apple", "enchanted_golden_apple"]);
        let swords = ids("sword", None);
        assert!(swords.iter().all(|id| id.ends_with("_sword")) && swords[0] == "iron_sword", "{swords:?}");
        // 「tag」不分大小寫，也找得到名稱裡的英文。
        assert_eq!(ids("tag", Some(&names)), ["name_tag"]);
    }

    #[test]
    fn total_counts_more_than_the_limit() {
        let found = search_items("sword", LATEST, None, 2).unwrap();
        let all = search_items("sword", LATEST, None, usize::MAX).unwrap().items.len();
        assert_eq!((found.items.len(), found.total), (2, all));
        assert!(all > 5, "{all}");
        assert!(search_items("sword", LATEST, None, 0).unwrap().items.is_empty());
    }

    #[test]
    fn near_matches_are_marked() {
        let names = names();
        for (query, id) in [
            // 漏字、多字、錯字、另一種叫法。
            ("鑽劍", "diamond_sword"),
            ("鐵的劍", "iron_sword"),
            ("竿子", "stick"),
            ("合金鐵塊", "iron_block"),
            ("iron_swrod", "iron_sword"),
            ("steel_door", "iron_door"),
        ] {
            let found = search_items(query, LATEST, Some(&names), 50).unwrap();
            assert!(found.approximate && found.items.iter().any(|hit| hit.id == id), "{query}：{found:?}");
        }
        // 漏字比錯字像。
        assert_eq!(ids("鑽劍", Some(&names)), ["diamond_sword", "iron_sword"]);
        assert_eq!(ids("iron_swrod", Some(&names))[0], "iron_sword");
        // 一個字不猜。
        assert_eq!(search_items("斧", LATEST, Some(&names), 5).unwrap(), Found::default());
        assert_eq!(search_items("沒有這種東西", LATEST, Some(&names), 5).unwrap(), Found::default());
    }

    #[test]
    fn chinese_needs_a_language_file() {
        let error = search_items("鐵劍", LATEST, None, 5).unwrap_err();
        assert_eq!(error, SearchError::NoNames);
        assert!(error.to_string().contains("請改用英文 ID"));
        // 英文照常可用，只是沒有名稱。
        assert_eq!(search_items("iron_sword", LATEST, None, 5).unwrap().items[0].name, None);
    }

    #[test]
    fn only_items_of_the_target_version_are_found() {
        assert!(ids("copper_sword", None).contains(&"copper_sword".into()));
        let old = search_items("copper_sword", "1.21.4", None, 50).unwrap();
        assert!(old.items.iter().all(|hit| hit.id != "copper_sword"), "{old:?}");
        assert!(ids("air", None).iter().all(|id| id != "air"));
    }

    #[test]
    fn bad_input_is_explained() {
        for (query, version, part) in
            [("", LATEST, "沒有填"), ("minecraft:", LATEST, "沒有填"), ("stone", "1.20.4", "1.20.5、1.20.6")]
        {
            let error = search_items(query, version, None, 5).unwrap_err().to_string();
            assert!(error.contains(part), "{error}");
        }
        assert!(search_items(&"a ".repeat(500_000), LATEST, None, 5).unwrap_err().to_string().contains("太長"));
        // 只有符號時不能當成每個物品都符合。
        assert_eq!(search_items("_ -", LATEST, Some(&names()), 5).unwrap(), Found::default());
    }

    mod game_files {
        use std::fs;
        use std::path::Path;

        use super::*;

        const HASHES: [&str; 2] =
            ["0123456789abcdef0123456789abcdef01234567", "1123456789abcdef0123456789abcdef01234567"];

        fn install(root: &Path, id: &str, hash: Option<&str>) {
            let dir = root.join("versions").join(id);
            fs::create_dir_all(&dir).unwrap();
            let time = format!("20{id}-01T00:00:00+00:00");
            let info = serde_json::json!({"type": "release", "releaseTime": time, "assetIndex": {"id": id}});
            fs::write(dir.join(format!("{id}.json")), info.to_string()).unwrap();
            // 語言檔不在 jar 裡，空的 zip 就夠。
            let jar = zip::ZipWriter::new(fs::File::create(dir.join(format!("{id}.jar"))).unwrap());
            jar.finish().unwrap();
            let indexes = root.join("assets/indexes");
            fs::create_dir_all(&indexes).unwrap();
            let objects = hash.map(|hash| ("minecraft/lang/zh_tw.json", serde_json::json!({"hash": hash})));
            let index =
                serde_json::json!({"objects": objects.into_iter().collect::<std::collections::BTreeMap<_, _>>()});
            fs::write(indexes.join(format!("{id}.json")), index.to_string()).unwrap();
            if let Some(hash) = hash {
                let folder = root.join("assets/objects").join(&hash[..2]);
                fs::create_dir_all(&folder).unwrap();
                fs::write(folder.join(hash), format!(r#"{{"item.minecraft.stick":"{id} 的棍子"}}"#)).unwrap();
            }
        }

        #[test]
        fn names_prefer_the_target_version() {
            let dir = tempfile::tempdir().unwrap();
            install(dir.path(), "26.1", Some(HASHES[0]));
            install(dir.path(), "26.2", Some(HASHES[1]));
            install(dir.path(), "26.3", None);
            let game = Game::open(dir.path()).unwrap();
            let load = |version: &str| Names::load(&game, version).unwrap();
            assert_eq!(load("26.1").item("stick"), Some("26.1 的棍子"));
            // 沒安裝，或那一版沒有語言檔：用其他版本裡最新的。
            assert_eq!(load("1.21.4").version, "26.2");
            assert_eq!(load("26.3").version, "26.2");
        }

        #[test]
        fn missing_names_give_the_reason() {
            let dir = tempfile::tempdir().unwrap();
            fs::create_dir_all(dir.path().join("versions")).unwrap();
            let game = Game::open(dir.path()).unwrap();
            assert!(Names::load(&game, LATEST).unwrap_err().to_string().contains("沒有安裝"));
            install(dir.path(), "26.3", None);
            assert!(Names::load(&game, LATEST).unwrap_err().to_string().contains("zh_tw"));
        }
    }
}
