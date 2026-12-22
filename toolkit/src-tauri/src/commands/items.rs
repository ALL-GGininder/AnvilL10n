//! 物品產生器的 command（T2）。

use anvilkit_core::data::{VERSIONS, VersionInfo};
use anvilkit_core::{BuildOptions, Built, FieldError, Item, ParseError, Parsed};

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
