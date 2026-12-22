//! 開發與測試用：把主程式會交給介面的檔案寫到資料夾，讓一般瀏覽器也能開元件總表。
//!
//!     cargo run -p anvilkit-theme --example dump -- <輸出資料夾> builtin|fake|game [遊戲版本]
//!
//! `fake` 是自製的假遊戲；`game` 讀取本機遊戲，結果含官方材質，**只能留在本機**。
//! `source/` 是畫標準圖用的原始資料：測試程式由它另外畫一份，不經過這裡的樣式表與字型。
//! `source/textures/` 是遊戲的原檔；`source/builtin/` 是自製的材質，只用來補上遊戲沒有的。

#[path = "../tests/fake/mod.rs"]
mod fake;

use std::error::Error;
use std::fs;
use std::path::Path;

use anvilkit_core::game::Game;
use anvilkit_theme::{Scaling, Sprite, Theme, open_latest};
use serde_json::{Value, json};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let temp = tempfile::tempdir()?;
    let (out, game) = match args[..] {
        [out, "builtin"] => (out, None),
        [out, "fake"] => {
            fake::create(temp.path(), &fake::Faults::default());
            (out, Some(Game::open(temp.path())?))
        }
        [out, "game", ..] => (out, Some(Game::locate(None)?)),
        _ => return Err("用法：dump <輸出資料夾> builtin|fake|game [遊戲版本]".into()),
    };
    let out = Path::new(out);
    let source = out.join("source");
    // 不留下上一次的檔案，否則少了材質也看不出來。
    if source.exists() {
        fs::remove_dir_all(&source)?;
    }
    fs::create_dir_all(source.join("builtin"))?;

    let theme = match (&game, args.get(2)) {
        (Some(game), Some(version)) => Theme::vanilla(game, version.to_string(), game.jar(version)?),
        (game, _) => Theme::load(game.as_ref()),
    };
    fs::write(out.join("theme.css"), theme.css())?;
    fs::write(out.join("theme.json"), serde_json::to_string(&theme.info)?)?;
    fs::write(out.join("regular.ttf"), theme.font(false))?;
    fs::write(out.join("italic.ttf"), theme.font(true))?;

    let mut scaling = serde_json::Map::new();
    for (name, image, how) in &Theme::builtin().sprites {
        fs::write(source.join("builtin").join(format!("{name}.png")), image.encode())?;
        let how = match how {
            Scaling::Stretch => json!({"type": "stretch"}),
            Scaling::Nine { border, stretch } => json!({"type": "nine", "border": border, "stretch": stretch}),
        };
        scaling.insert((*name).into(), how);
    }
    fs::write(source.join("builtin.json"), Value::Object(scaling).to_string())?;

    fs::write(source.join("builtin.zip"), include_bytes!("../font/unifont-subset.zip"))?;
    if let Some(game) = &game {
        let version = theme.info.version.clone().ok_or("沒有可用的遊戲版本")?;
        let mut jar = match args.get(2) {
            Some(version) => game.jar(version)?,
            None => open_latest(game)?.1,
        };
        for (name, path) in
            [("unifont.json", "minecraft/font/include/unifont.json"), ("unifont.zip", "minecraft/font/unifont.zip")]
        {
            fs::write(source.join(name), game.asset(&version, path)?)?;
        }
        // 材質原封不動，照遊戲裡的路徑放；哪個名稱用哪一張，由測試程式自己決定。
        for path in Sprite::ALL.iter().filter_map(|s| s.2) {
            for ending in [".png", ".png.mcmeta"] {
                if let Ok(bytes) = jar.read(&format!("{}{path}{ending}", fake::TEXTURES)) {
                    let file = source.join("textures").join(format!("{path}{ending}"));
                    fs::create_dir_all(file.parent().ok_or("路徑不完整")?)?;
                    fs::write(file, bytes)?;
                }
            }
        }
        fs::write(source.join("default.json"), jar.read("assets/minecraft/font/include/default.json")?)?;
        for name in ["ascii", "accented", "nonlatin_european"] {
            if let Ok(bytes) = jar.read(&format!("{}font/{name}.png", fake::TEXTURES)) {
                fs::write(source.join(format!("{name}.png")), bytes)?;
            }
        }
    }
    println!("{}", serde_json::to_string(&json!({"style": theme.info.style, "missing": theme.info.missing}))?);
    Ok(())
}
