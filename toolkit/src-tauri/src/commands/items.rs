//! 物品產生器的 command（T2）。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use anvilkit_core::data::{VERSIONS, VersionInfo};
use anvilkit_core::describe::{Description, NotFound};
use anvilkit_core::game::Game;
use anvilkit_core::look::{Look, look};
use anvilkit_core::search::{Hit, Kept, Names};
use anvilkit_core::tooltip::{Catalog, CatalogAttribute, CatalogEnchantment, Tooltip, catalog, tooltip};
use anvilkit_component::Home;
use anvilkit_core::{BuildOptions, Built, FieldError, Item, ParseError, Parsed};
use serde::Serialize;
use tauri::State;

use crate::mcasset::Assets;
use crate::theme;

/// 上一次讀到的譯名。語言檔有好幾 MB，連續編輯同一個版本時不必重讀。
#[derive(Default)]
pub struct Translations(Mutex<Option<Known>>);

struct Known {
    game: PathBuf,
    version: String,
    kept: Kept,
}

impl Translations {
    /// 失敗時是給人看的原因。只記成功的，所以使用者中途裝好遊戲或換資料夾，下一次就會用到。
    pub fn load(&self, version: &str) -> Result<Arc<Names>, String> {
        self.load_from(&theme::game().map_err(|e| e.to_string())?, version)
    }

    fn load_from(&self, game: &Game, version: &str) -> Result<Arc<Names>, String> {
        // 前一次讀取當掉時，內容可以直接丟掉重讀。
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) =
            known.as_ref().filter(|k| k.version == version && k.game == game.root() && k.kept.is_current(game))
        {
            return Ok(known.kept.names.clone());
        }
        let kept = Kept::load(game, version).map_err(|e| e.to_string())?;
        let names = kept.names.clone();
        *known = Some(Known { game: game.root().into(), version: version.into(), kept });
        Ok(names)
    }
}

/// 物品的貼圖。和譯名用同一個遊戲版本，沒有譯名時用最新的。
pub fn appearance(assets: &Assets, names: Option<&Names>, id: &str) -> Look {
    let version = names.filter(|names| names.has_pictures).map_or("latest", |names| &names.version);
    look(id, |path| assets.read(&format!("{version}/{path}")).ok())
}

/// 支援的版本，舊的在前。
#[tauri::command]
pub fn versions() -> &'static [VersionInfo] {
    &VERSIONS
}

#[tauri::command(async)]
pub fn build_item(item: Item, version: String, options: Option<BuildOptions>) -> Result<Built, Vec<FieldError>> {
    anvilkit_core::build_item(&item, &version, &options.unwrap_or_default())
}

#[tauri::command(async)]
pub fn parse_item(command: String, version: String) -> Result<Parsed, ParseError> {
    anvilkit_core::parse_item(&command, &version)
}

/// 畫面要的附魔、屬性清單，以及譯名與圖示來自哪個遊戲版本。
#[derive(Serialize)]
pub struct CatalogReply {
    enchantments: Vec<CatalogEnchantment>,
    attributes: Vec<CatalogAttribute>,
    source: Source,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Source {
    /// `pictures` 是圖示能不能也用這個版本；它的 jar 可能壞了，或還沒下載完。
    Game {
        version: String,
        pictures: bool,
    },
    /// 不能用中文搜尋的原因和下一步。`game` 是有沒有找到遊戲。
    Missing {
        reason: String,
        game: bool,
    },
}

pub fn unsupported(version: &str) -> String {
    format!("不支援版本「{version}」。請在箭頭選單的「指令版本」選擇清單裡的版本。")
}

#[tauri::command(async)]
pub fn item_catalog(version: String, translations: State<'_, Translations>) -> Result<CatalogReply, String> {
    let names = translations.load(&version);
    let Catalog { enchantments, attributes } =
        catalog(&version, names.as_deref().ok()).ok_or_else(|| unsupported(&version))?;
    let source = match names {
        Ok(names) => Source::Game { version: names.version.clone(), pictures: names.has_pictures },
        Err(reason) => Source::Missing { reason, game: theme::game().is_ok() },
    };
    Ok(CatalogReply { enchantments, attributes, source })
}

#[derive(Serialize)]
pub struct SearchReply {
    total: usize,
    approximate: bool,
    items: Vec<ShownHit>,
}

#[derive(Serialize)]
pub struct ShownHit {
    pub id: String,
    pub name: Option<String>,
    pub look: Look,
}

#[tauri::command(async)]
pub fn search_items(
    query: String,
    version: String,
    limit: usize,
    translations: State<'_, Translations>,
    assets: State<'_, Assets>,
) -> Result<SearchReply, String> {
    let names = translations.load(&version);
    let names = names.as_deref().ok();
    let found = anvilkit_core::search_items(&query, &version, names, limit).map_err(|e| e.to_string())?;
    let items =
        found.items.into_iter().map(|Hit { id, name }| ShownHit { look: appearance(&assets, names, &id), id, name });
    Ok(SearchReply { total: found.total, approximate: found.approximate, items: items.collect() })
}

#[derive(Serialize)]
pub struct DescriptionReply {
    description: Description,
    look: Look,
}

#[tauri::command(async)]
pub fn describe_item(
    id: String,
    version: String,
    translations: State<'_, Translations>,
    assets: State<'_, Assets>,
) -> Result<DescriptionReply, NotFound> {
    let names = translations.load(&version);
    let names = names.as_deref().ok();
    let description = anvilkit_core::describe_item(&id, &version, names)?;
    Ok(DescriptionReply { look: appearance(&assets, names, &description.id), description })
}

/// 這個物品最好的一組附魔：ID 與等級。互斥時照設定裡的順序選。
#[tauri::command(async)]
pub fn best_enchantments(
    id: String,
    version: String,
    home: State<'_, Home>,
) -> Result<BTreeMap<String, u32>, NotFound> {
    let order = home.settings().enchant_order.unwrap_or_default();
    anvilkit_core::best_enchantments(&id, &version, &order)
}

#[derive(Serialize)]
pub struct GroupsReply {
    /// 照使用者的順序排好。
    groups: Vec<GroupReply>,
    /// 預設的先後，介面用來恢復預設。
    default: Vec<&'static str>,
}

#[derive(Serialize)]
pub struct GroupReply {
    label: &'static str,
    enchantments: Vec<NamedEnchantment>,
}

#[derive(Serialize)]
pub struct NamedEnchantment {
    id: &'static str,
    /// 沒有譯名時是 ID。
    name: String,
}

/// 互斥的附魔，供設定先後的彈窗使用。固定用最新的支援版本，才有全部的組。
#[tauri::command(async)]
pub fn enchant_groups(home: State<'_, Home>, translations: State<'_, Translations>) -> GroupsReply {
    let version = VERSIONS[VERSIONS.len() - 1].version;
    let names = translations.load(version).ok();
    let order = home.settings().enchant_order.unwrap_or_default();
    let of = |order: &[String]| anvilkit_core::enchant_groups(version, order).unwrap_or_default();
    let named = |id| NamedEnchantment {
        name: names.as_ref().and_then(|names| names.enchantment(id)).unwrap_or(id).to_owned(),
        id,
    };
    GroupsReply {
        default: of(&[]).into_iter().flat_map(|group| group.ids).collect(),
        groups: of(&order)
            .into_iter()
            .map(|group| GroupReply { label: group.label, enchantments: group.ids.into_iter().map(named).collect() })
            .collect(),
    }
}

/// 指令和說明框由同一次呼叫算出，畫面上的兩邊才不會是不同時候的內容。
#[derive(Serialize)]
pub struct Preview {
    /// 有錯誤時是 `None`。
    built: Option<Built>,
    errors: Vec<FieldError>,
    tooltip: Tooltip,
}

#[tauri::command(async)]
pub fn preview_item(
    item: Item,
    version: String,
    options: Option<BuildOptions>,
    translations: State<'_, Translations>,
) -> Result<Preview, String> {
    let names = translations.load(&version);
    let tooltip = tooltip(&item, &version, names.as_deref().ok()).ok_or_else(|| unsupported(&version))?;
    let (built, errors) = match anvilkit_core::build_item(&item, &version, &options.unwrap_or_default()) {
        Ok(built) => (Some(built), vec![]),
        Err(errors) => (None, errors),
    };
    Ok(Preview { built, errors, tooltip })
}

#[cfg(test)]
mod tests {
    use crate::fake_game::{add_language, install};

    use super::*;

    /// 物品名稱與它來自哪個版本。
    fn apple(translations: &Translations, game: &Game, version: &str) -> (String, String) {
        let names = translations.load_from(game, version).unwrap();
        (names.item("apple").unwrap().to_owned(), names.version.clone())
    }

    #[test]
    fn a_game_version_installed_later_is_used_without_restarting() {
        let dir = tempfile::tempdir().unwrap();
        install(dir.path(), "1.20.1", "2023-06-12", "蘋果（1.20.1）");
        let game = Game::open(dir.path()).unwrap();
        let translations = Translations::default();
        let named = |version| apple(&translations, &game, version);
        assert_eq!(named("1.21.8"), ("蘋果（1.20.1）".into(), "1.20.1".into()));

        // 不是目標版本，但比較新。
        install(dir.path(), "1.21.4", "2024-12-03", "蘋果（1.21.4）");
        assert_eq!(named("1.21.8"), ("蘋果（1.21.4）".into(), "1.21.4".into()));

        // 目標版本比已經裝的舊也要換過去。
        install(dir.path(), "26.1", "2026-03-24", "蘋果（26.1）");
        assert_eq!(named("1.21.8").1, "26.1");
        install(dir.path(), "1.21.8", "2025-07-17", "蘋果（1.21.8）");
        assert_eq!(named("1.21.8"), ("蘋果（1.21.8）".into(), "1.21.8".into()));

        // 已經是目標版本，再裝別的也不必重讀。
        let before = translations.load_from(&game, "1.21.8").unwrap();
        install(dir.path(), "26.2", "2026-06-16", "蘋果（26.2）");
        assert!(Arc::ptr_eq(&before, &translations.load_from(&game, "1.21.8").unwrap()));
    }

    #[test]
    fn a_version_whose_jar_cannot_be_read_waits_until_it_can() {
        let dir = tempfile::tempdir().unwrap();
        install(dir.path(), "1.20.1", "2023-06-12", "舊的");
        install(dir.path(), "1.21.4", "2024-12-03", "中間的");
        install(dir.path(), "1.21.8", "2025-07-17", "新的");
        let game = Game::open(dir.path()).unwrap();
        let translations = Translations::default();
        let path = |id: &str| dir.path().join(format!("versions/{id}/{id}.jar"));
        let jars = ["1.20.1", "1.21.4", "1.21.8"].map(|id| (path(id), std::fs::read(path(id)).unwrap()));
        // 寫到一半、0 位元組：圖示和名稱都先用讀得到的版本。
        std::fs::write(&jars[2].0, &jars[2].1[..jars[2].1.len() / 2]).unwrap();
        std::fs::write(&jars[1].0, b"").unwrap();
        assert_eq!(apple(&translations, &game, "1.21.8").1, "1.20.1");
        // 不是目標版本，但是比較新的先好了，也要換過去。
        std::fs::write(&jars[1].0, &jars[1].1).unwrap();
        assert_eq!(apple(&translations, &game, "1.21.8").1, "1.21.4");
        std::fs::write(&jars[2].0, &jars[2].1).unwrap();
        assert_eq!(apple(&translations, &game, "1.21.8"), ("新的".into(), "1.21.8".into()));

        // 每個 jar 都不能讀時，至少還有名稱；好了之後圖示也換回來。
        let translations = Translations::default();
        for (path, _) in &jars {
            std::fs::write(path, b"").unwrap();
        }
        let names = translations.load_from(&game, "1.21.8").unwrap();
        assert_eq!((names.version.as_str(), names.has_pictures), ("1.21.8", false));
        std::fs::write(&jars[2].0, &jars[2].1).unwrap();
        assert!(translations.load_from(&game, "1.21.8").unwrap().has_pictures);
    }

    #[test]
    fn a_newer_version_that_is_not_the_target_is_used_once_it_is_complete() {
        let dir = tempfile::tempdir().unwrap();
        install(dir.path(), "1.20.1", "2023-06-12", "舊的");
        install(dir.path(), "1.21.4", "2024-12-03", "中間的");
        std::fs::remove_file(dir.path().join("assets/indexes/1.21.4.json")).unwrap();
        let info = dir.path().join("versions/1.21.4/1.21.4.json");
        let descriptor = std::fs::read(&info).unwrap();
        std::fs::remove_file(&info).unwrap();
        let game = Game::open(dir.path()).unwrap();
        let translations = Translations::default();
        assert_eq!(apple(&translations, &game, "1.21.8").1, "1.20.1");
        std::fs::write(&info, descriptor).unwrap();
        assert_eq!(apple(&translations, &game, "1.21.8").1, "1.20.1");
        add_language(dir.path(), "1.21.4", "中間的");
        assert_eq!(apple(&translations, &game, "1.21.8").1, "1.21.4");
    }

    #[test]
    fn a_version_still_downloading_is_used_once_its_language_file_arrives() {
        let dir = tempfile::tempdir().unwrap();
        install(dir.path(), "1.20.1", "2023-06-12", "舊的");
        install(dir.path(), "1.21.8", "2025-07-17", "新的");
        let index = dir.path().join("assets/indexes/1.21.8.json");
        std::fs::remove_file(&index).unwrap();
        let game = Game::open(dir.path()).unwrap();
        let translations = Translations::default();
        assert_eq!(apple(&translations, &game, "1.21.8").1, "1.20.1");
        let before = translations.load_from(&game, "1.21.8").unwrap();
        assert!(Arc::ptr_eq(&before, &translations.load_from(&game, "1.21.8").unwrap()), "沒有改變時不必重讀");
        add_language(dir.path(), "1.21.8", "新的");
        assert_eq!(apple(&translations, &game, "1.21.8"), ("新的".into(), "1.21.8".into()));
    }
}
