//! 測試用：自編的遊戲資料夾，每個版本只有一個物品的名稱和一張圖。

use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use zip::write::SimpleFileOptions;

pub const TEXTURE: &str = "assets/minecraft/textures/item/apple.png";

/// 裝一個正式版；圖的內容就是版本名稱。`date` 決定新舊。
pub fn install(root: &Path, id: &str, date: &str, apple: &str) {
    let folder = root.join("versions").join(id);
    fs::create_dir_all(&folder).unwrap();
    let info = serde_json::json!({"type": "release", "releaseTime": format!("{date}T00:00:00+00:00"), "assetIndex": {"id": id}});
    fs::write(folder.join(format!("{id}.json")), info.to_string()).unwrap();
    let mut jar = zip::ZipWriter::new(File::create(folder.join(format!("{id}.jar"))).unwrap());
    jar.start_file(TEXTURE, SimpleFileOptions::default()).unwrap();
    jar.write_all(id.as_bytes()).unwrap();
    jar.finish().unwrap();
    add_language(root, id, apple);
}

/// 語言檔：啟動器放好 jar 之後才會下載。
pub fn add_language(root: &Path, id: &str, apple: &str) {
    let hash: String = id.bytes().map(|byte| format!("{byte:02x}")).collect::<String>() + &"0".repeat(40);
    let hash = &hash[..40];
    let objects = root.join("assets/objects").join(&hash[..2]);
    fs::create_dir_all(&objects).unwrap();
    fs::create_dir_all(root.join("assets/indexes")).unwrap();
    fs::write(objects.join(hash), serde_json::json!({"item.minecraft.apple": apple}).to_string()).unwrap();
    let index = serde_json::json!({"objects": {"minecraft/lang/zh_tw.json": {"hash": hash}}});
    fs::write(root.join(format!("assets/indexes/{id}.json")), index.to_string()).unwrap();
}
