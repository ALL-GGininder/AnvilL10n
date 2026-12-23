//! 計畫 S1〔自〕：材質齊全、少一個、縮放設定損壞、完全沒有遊戲，都能正常顯示。

mod fake;

use std::collections::BTreeMap;

use anvilkit_core::game::Game;
use anvilkit_theme::{Image, Scaling, Sprite, Style, Theme};
use fake::{Faults, TEXTURES};

const BUTTON: &str = "assets/minecraft/textures/gui/sprites/widget/button.png";
const BUTTON_META: &str = "assets/minecraft/textures/gui/sprites/widget/button.png.mcmeta";

fn load(faults: Faults) -> Theme {
    let dir = tempfile::tempdir().unwrap();
    fake::create(dir.path(), &faults);
    Theme::load(Some(&Game::open(dir.path()).unwrap()))
}

fn sprite<'a>(theme: &'a Theme, name: &str) -> (&'a Image, Scaling) {
    let (_, image, scaling) = theme.sprites.iter().find(|s| s.0 == name).unwrap();
    (image, *scaling)
}

/// 樣式表裡每一張材質都有圖片，沒有空白。
fn assert_complete(theme: &Theme) {
    let css = theme.css();
    for (name, image, _) in &theme.sprites {
        assert!(!image.pixels.is_empty(), "{name}");
        assert!(css.contains(&format!("--u-{name}:url(data:image/png;base64,iVBOR")), "{name}");
        assert!(css.contains(&format!("--s-{name}:var(--u-{name}) ")), "{name}");
        assert!(css.contains(&format!("--w-{name}:")), "{name}");
    }
}

#[test]
fn complete_game_uses_every_texture() {
    let theme = load(Faults::default());
    assert_complete(&theme);
    assert_eq!((theme.info.style, theme.info.version.as_deref()), (Style::Vanilla, Some(fake::VERSION)));
    assert_eq!(theme.info.missing, Vec::<String>::new());
    let builtin = Theme::builtin();
    let same: Vec<_> =
        theme.sprites.iter().zip(&builtin.sprites).filter(|(a, b)| a.1 == b.1).map(|(a, _)| a.0).collect();
    // 只有自製的小圖示和內建風格相同。
    assert_eq!(same, ["unknown", "info", "warning", "warning-ink", "error", "done", "gear"]);
    assert_eq!(sprite(&theme, "button").1, Scaling::Nine { border: [3, 2, 1, 4], stretch: false });
    assert_eq!(sprite(&theme, "tooltip-frame").1, Scaling::Nine { border: [10; 4], stretch: true });
    assert_eq!(sprite(&theme, "checkbox").1, Scaling::Stretch);
    assert!(theme.info.bitmap.contains('A') && theme.info.bitmap.contains('é') && !theme.info.bitmap.contains('中'));
}

/// 每個名稱都取自正確的那張材質。對照表另外寫在 `textures.json`，圖直接從 jar 讀，不經過被測的程式。
#[test]
fn every_name_shows_the_right_texture() {
    let dir = tempfile::tempdir().unwrap();
    fake::create(dir.path(), &Faults::default());
    let game = Game::open(dir.path()).unwrap();
    let theme = Theme::load(Some(&game));
    let mut jar = game.jar(fake::VERSION).unwrap();
    let paths: BTreeMap<String, String> = serde_json::from_str(include_str!("textures.json")).unwrap();
    for (name, path) in &paths {
        let original = Image::decode(&jar.read(&format!("{TEXTURES}{path}.png")).unwrap()).unwrap();
        let image = sprite(&theme, name).0;
        if name != "panel" {
            assert!(*image == original, "{name} 不是 {path}");
            continue;
        }
        // 背包畫面是 176×166；四個角各 4 點照抄，邊取第 20 點，中間是底色。
        assert_eq!((image.width, image.height), (16, 16));
        for (at, from) in [
            ((0, 0), (0, 0)),
            ((3, 2), (3, 2)),
            ((15, 0), (175, 0)),
            ((12, 3), (172, 3)),
            ((0, 15), (0, 165)),
            ((2, 12), (2, 162)),
            ((15, 15), (175, 165)),
            ((8, 1), (20, 1)),
            ((8, 14), (20, 164)),
            ((1, 8), (1, 20)),
            ((14, 8), (174, 20)),
            ((8, 8), (5, 5)),
        ] {
            assert_eq!(image.get(at.0, at.1), original.get(from.0, from.1), "面板的 {at:?}");
        }
    }
    let homemade: Vec<_> = theme.sprites.iter().map(|s| s.0).filter(|name| !paths.contains_key(*name)).collect();
    assert_eq!(homemade, ["unknown", "info", "warning", "warning-ink", "error", "done", "gear"]);
}

/// 有遊戲但只缺背景時，補上的內建背景比較大，不能照遊戲的大小縮小。
#[test]
fn the_background_keeps_whole_pixels_when_replaced() {
    let background = format!("{TEXTURES}block/deepslate_bricks.png");
    let size = |theme: &Theme| {
        let css = theme.css();
        let (_, rest) = css.split_once("--background-size:calc(").unwrap();
        rest.split_once('*').unwrap().0.parse::<u32>().unwrap()
    };
    assert_eq!(size(&load(Faults::default())), 16);
    let theme = load(Faults { without: &[&background], ..Faults::default() });
    assert_eq!((theme.info.style, size(&theme)), (Style::Vanilla, 32));
    assert_eq!(size(&Theme::builtin()), 32);
}

#[test]
fn one_missing_texture_is_replaced_by_the_builtin_one() {
    let theme = load(Faults { without: &[BUTTON], ..Faults::default() });
    assert_complete(&theme);
    assert_eq!(theme.info.style, Style::Vanilla);
    assert_eq!(theme.info.missing, ["gui/sprites/widget/button"]);
    let (builtin, complete) = (Theme::builtin(), load(Faults::default()));
    assert!(sprite(&theme, "button") == sprite(&builtin, "button"));
    assert!(sprite(&theme, "button-hover") == sprite(&complete, "button-hover"));
}

#[test]
fn broken_scaling_or_image_is_replaced_by_the_builtin_one() {
    let nine = |rest: &str| format!(r#"{{"gui":{{"scaling":{{"type":"nine_slice",{rest}}}}}}}"#).into_bytes();
    let broken: [(&str, Vec<u8>); 8] = [
        (BUTTON_META, b"{ not json".to_vec()),
        (BUTTON_META, b"[]".to_vec()),
        (BUTTON_META, nine(r#""width":200,"height":20,"border":-3"#)),
        (BUTTON_META, nine(r#""width":200,"height":20,"border":10"#)),
        (BUTTON_META, nine(r#""width":200,"height":20,"border":{"left":3}"#)),
        (BUTTON_META, nine(r#""width":200,"height":20,"border":4294967295"#)),
        (BUTTON_META, nine(r#""border":3"#)),
        (BUTTON, b"\x89PNG\r\n\x1a\n broken".to_vec()),
    ];
    let builtin = Theme::builtin();
    for (name, bytes) in &broken {
        let theme = load(Faults { replace: &[(name, bytes)], ..Faults::default() });
        let shown = String::from_utf8_lossy(bytes);
        assert_complete(&theme);
        assert_eq!(theme.info.missing, ["gui/sprites/widget/button"], "{shown}");
        assert!(sprite(&theme, "button") == sprite(&builtin, "button"), "{shown}");
    }
}

#[test]
fn no_game_uses_the_builtin_style() {
    let empty = tempfile::tempdir().unwrap();
    assert!(Game::open(empty.path()).is_err());
    std::fs::create_dir(empty.path().join("versions")).unwrap();
    for theme in [Theme::load(None), Theme::load(Some(&Game::open(empty.path()).unwrap()))] {
        assert_complete(&theme);
        assert_eq!((theme.info.style, theme.info.version, theme.info.bitmap.as_str()), (Style::Builtin, None, ""));
        assert!(theme.info.missing.is_empty());
    }
}

#[test]
fn a_damaged_jar_uses_the_builtin_style() {
    let dir = tempfile::tempdir().unwrap();
    fake::create(dir.path(), &Faults::default());
    let jar = dir.path().join(format!("versions/{0}/{0}.jar", fake::VERSION));
    std::fs::write(jar, b"not a zip").unwrap();
    let theme = Theme::load(Some(&Game::open(dir.path()).unwrap()));
    assert_eq!(theme.info.style, Style::Builtin);
    assert_complete(&theme);
}

#[test]
fn missing_font_files_fall_back_to_the_builtin_letters() {
    let ascii = format!("{TEXTURES}font/ascii.png");
    let theme = load(Faults { without: &[&ascii], ..Faults::default() });
    assert_eq!(theme.info.missing, ["font/default"]);
    assert!(theme.info.bitmap.contains('é') && !theme.info.bitmap.contains('A'));

    let theme = load(Faults { without_assets: true, ..Faults::default() });
    assert_eq!(theme.info.missing, ["font/unifont"]);
    assert!(theme.info.bitmap.contains('A'));
    assert_ne!(theme.font(false), Theme::builtin().font(false));
}

#[test]
fn results_are_repeatable() {
    let (first, second) = (load(Faults::default()), load(Faults::default()));
    assert_eq!(first.css(), second.css());
    assert!(first.font(false) == second.font(false));
    assert!(first.font(true) != first.font(false));
}

#[test]
fn a_game_without_any_known_texture_still_shows_everything() {
    let all: Vec<String> = Sprite::ALL.iter().filter_map(|s| s.2).map(|path| format!("{TEXTURES}{path}.png")).collect();
    let without: Vec<&str> = all.iter().map(String::as_str).collect();
    let theme = load(Faults { without: &without, without_assets: true, ..Faults::default() });
    assert_complete(&theme);
    assert_eq!(theme.info.missing.iter().filter(|m| !m.starts_with("font/")).count(), all.len());
    let builtin = Theme::builtin();
    assert!(theme.sprites == builtin.sprites);
}
