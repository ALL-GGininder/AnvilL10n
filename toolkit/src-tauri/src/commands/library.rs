//! 物品、村民商人、生怪磚的存檔（P4-U1）。

use anvilkit_component::Home;
use anvilkit_component::library::{Draft, Kind, Library, LibraryError, Listed, Saved, recycle};
use anvilkit_core::Item;
use anvilkit_core::entity::{Spawner, Villager};
use serde::de::DeserializeOwned;
use serde_json::Value;
use tauri::State;

type Reply<T> = Result<T, LibraryError>;

/// 內容能不能當成這一種讀進來；存檔裡放的仍是原來的 JSON。
fn check(kind: Kind, value: &Value) -> Result<(), String> {
    fn fits<T: DeserializeOwned>(value: &Value) -> Result<(), serde_json::Error> {
        T::deserialize(value).map(drop)
    }
    let fitted = match kind {
        Kind::Item => fits::<Item>(value),
        Kind::Villager => fits::<Villager>(value),
        Kind::Spawner => fits::<Spawner>(value),
    };
    fitted.map_err(|e| format!("內容不是{}的格式（{e}）。", kind.title()))?;
    // 每一欄都可以省略，但沒有生物的生怪磚，畫面不知道要顯示什麼。
    if kind == Kind::Spawner && value["mobs"].as_array().is_none_or(Vec::is_empty) {
        return Err("內容不是生怪磚的格式（沒有生物）。".into());
    }
    Ok(())
}

fn open(home: &Home) -> Library {
    Library::new(home, check)
}

#[tauri::command(async)]
pub fn library_list(kind: Kind, home: State<'_, Home>) -> Reply<Vec<Listed>> {
    open(&home).list(kind)
}

#[tauri::command(async)]
pub fn library_load(kind: Kind, file: String, home: State<'_, Home>) -> Reply<Saved> {
    open(&home).load(kind, &file)
}

/// 回傳檔名。已經有同名的存檔時，`replace` 才會取代。
#[tauri::command(async)]
pub fn library_save(kind: Kind, draft: Draft, replace: bool, home: State<'_, Home>) -> Reply<String> {
    open(&home).save(kind, draft, replace)
}

#[tauri::command(async)]
pub fn library_rename(kind: Kind, file: String, name: String, replace: bool, home: State<'_, Home>) -> Reply<String> {
    open(&home).rename(kind, &file, &name, replace)
}

#[tauri::command(async)]
pub fn library_delete(kind: Kind, file: String, home: State<'_, Home>) -> Reply<()> {
    open(&home).delete(kind, &file, recycle)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// 介面的測試用同一份檔案，兩邊的欄位才不會對不起來。
    #[test]
    fn replies_match_the_interface() {
        let shared: Value = serde_json::from_str(include_str!("../../../ui/tests/library.json")).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let library = open(&Home::at(dir.path()));
        let draft: Draft = serde_json::from_value(shared["draft"].clone()).unwrap();
        let file = library.save(Kind::Item, draft, false).unwrap();
        let mut saved = serde_json::to_value(library.load(Kind::Item, &file).unwrap()).unwrap();
        saved["saved_at"] = shared["saved"]["saved_at"].clone();
        assert_eq!(saved, shared["saved"]);
        std::fs::write(dir.path().join("library/items/壞掉.json"), "{").unwrap();
        let mut listed = serde_json::to_value(library.list(Kind::Item).unwrap()).unwrap();
        for (row, wanted) in listed.as_array_mut().unwrap().iter_mut().zip(shared["listed"].as_array().unwrap()) {
            assert!(row["path"].as_str().unwrap().ends_with(".json"));
            for key in ["path", "saved_at", "problem"] {
                assert_eq!(row[key].is_null(), wanted[key].is_null(), "{key}");
                row[key] = wanted[key].clone();
            }
        }
        assert_eq!(listed, shared["listed"]);
        let taken = LibraryError::Exists { name: "守夜人之劍".into() };
        assert_eq!(serde_json::to_value(taken).unwrap(), shared["exists"]);
        let failed = LibraryError::Failed { message: "原因".into() };
        assert_eq!(serde_json::to_value(failed).unwrap(), shared["failed"]);
    }

    #[test]
    fn each_kind_only_takes_its_own_content() {
        for (kind, good, bad) in [
            (Kind::Item, json!({"id": "stone"}), json!({"trades": []})),
            (Kind::Villager, json!({"trades": []}), json!({"mobs": []})),
            (Kind::Spawner, json!({"mobs": [{"id": "zombie"}], "light": {}}), json!({"id": "stone"})),
        ] {
            check(kind, &good).unwrap();
            assert!(check(kind, &bad).unwrap_err().contains(kind.title()));
        }
        for empty in [json!({}), json!({"count": 2}), json!({"mobs": []})] {
            assert!(check(Kind::Spawner, &empty).unwrap_err().contains("沒有生物"), "{empty}");
        }
    }
}
