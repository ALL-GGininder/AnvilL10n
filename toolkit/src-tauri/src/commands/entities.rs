//! 村民商人與生怪磚的 command（T4）。

use anvilkit_core::entity::{Spawner, Villager};
use anvilkit_core::mobs::{self, EntityCatalog, MobTraits};
use anvilkit_core::search::Hit;
use anvilkit_core::{EntityBuilt, EntityOptions, FieldError, ParseError, ParsedEntity};
use serde::Serialize;
use tauri::State;

use super::items::{ShownHit, Translations, appearance, unsupported};
use crate::mcasset::Assets;

/// 有錯誤時 `built` 是 `None`。
#[derive(Serialize)]
pub struct EntityPreview {
    built: Option<EntityBuilt>,
    errors: Vec<FieldError>,
}

impl From<Result<EntityBuilt, Vec<FieldError>>> for EntityPreview {
    fn from(result: Result<EntityBuilt, Vec<FieldError>>) -> Self {
        match result {
            Ok(built) => Self { built: Some(built), errors: vec![] },
            Err(errors) => Self { built: None, errors },
        }
    }
}

#[tauri::command(async)]
pub fn preview_villager(value: Villager, version: String, options: EntityOptions) -> EntityPreview {
    anvilkit_core::build_villager(&value, &version, &options).into()
}

#[tauri::command(async)]
pub fn preview_spawner(value: Spawner, version: String, options: EntityOptions) -> EntityPreview {
    anvilkit_core::build_spawner(&value, &version, &options).into()
}

#[tauri::command(async)]
pub fn parse_villager(command: String, version: String) -> Result<ParsedEntity<Villager>, ParseError> {
    anvilkit_core::parse_villager(&command, &version)
}

#[tauri::command(async)]
pub fn parse_spawner(command: String, version: String) -> Result<ParsedEntity<Spawner>, ParseError> {
    anvilkit_core::parse_spawner(&command, &version)
}

/// 職業、生態域與效果的清單。沒有語言檔時只有 ID。
#[tauri::command(async)]
pub fn entity_catalog(version: String, translations: State<'_, Translations>) -> Result<EntityCatalog, String> {
    let names = translations.load(&version);
    mobs::entity_catalog(&version, names.as_deref().ok()).ok_or_else(|| unsupported(&version))
}

#[derive(Serialize)]
pub struct MobReply {
    total: usize,
    approximate: bool,
    items: Vec<ShownHit>,
}

/// 沒有填 `query` 時列出全部。圖示是生怪蛋。
#[tauri::command(async)]
pub fn search_mobs(
    query: String,
    version: String,
    limit: usize,
    translations: State<'_, Translations>,
    assets: State<'_, Assets>,
) -> Result<MobReply, String> {
    let names = translations.load(&version);
    let names = names.as_deref().ok();
    let found = mobs::search_mobs(&query, &version, names, limit).map_err(|e| e.to_string())?;
    let items = found.mobs.into_iter().map(|Hit { id, name }| ShownHit {
        look: appearance(&assets, names, &mobs::egg_of(&id)),
        id,
        name,
    });
    Ok(MobReply { total: found.total, approximate: found.approximate, items: items.collect() })
}

#[derive(Serialize)]
pub struct MobDescription {
    #[serde(flatten)]
    shown: ShownHit,
    #[serde(flatten)]
    traits: MobTraits,
}

/// 一種生物的名稱、圖示和特性。沒有生怪蛋的也能查，圖示是空的。
#[tauri::command(async)]
pub fn describe_mob(
    id: String,
    version: String,
    translations: State<'_, Translations>,
    assets: State<'_, Assets>,
) -> MobDescription {
    let names = translations.load(&version);
    let names = names.as_deref().ok();
    let name = names.and_then(|names| names.entity(&id)).map(str::to_owned);
    let look = appearance(&assets, names, &mobs::egg_of(&id));
    MobDescription { traits: mobs::traits(&id), shown: ShownHit { id, name, look } }
}
