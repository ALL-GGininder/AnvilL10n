//! 介面的材質與字型（計畫 3.5）。
//!
//! - 找得到遊戲：**原版風格**，執行時從使用者的遊戲讀取，不存檔也不散布。
//! - 找不到，或少了某一張：**內建風格**，用 [`art`] 畫的材質和內附的 Unifont，缺哪個補哪個。
//!
//! 結果是一份樣式表（CSS 變數）、一份說明和字型檔，由主程式的 `mcasset` 協定交給介面。

mod art;
mod font;
mod image;

use std::fmt::Write;

use anvilkit_core::game::{Game, GameError, Jar};
use serde::Serialize;
use serde_json::Value;

use font::Letters;
pub use image::Image;

const TEXTURES: &str = "assets/minecraft/textures/";

/// 介面用到的每一張材質。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sprite {
    Button,
    ButtonHover,
    ButtonDisabled,
    Field,
    FieldFocus,
    Slider,
    SliderHandle,
    Checkbox,
    CheckboxOn,
    Tab,
    TabOn,
    Enchant,
    EnchantOn,
    EnchantDisabled,
    Slot,
    SlotBack,
    SlotFront,
    TooltipBack,
    TooltipFrame,
    Scroller,
    ScrollerBack,
    BarBack,
    Bar,
    Toast,
    Popup,
    Panel,
    Header,
    Footer,
    List,
    Background,
    Glint,
    Book,
    Unknown,
    Info,
    Warning,
    WarningInk,
    Error,
    Done,
    Gear,
    Arrow,
    ArrowOn,
}

impl Sprite {
    /// CSS 名稱與遊戲裡的路徑；沒有路徑的一律用自製的。
    pub const ALL: [(Self, &str, Option<&str>); 41] = {
        use Sprite::*;
        [
            (Button, "button", Some("gui/sprites/widget/button")),
            (ButtonHover, "button-hover", Some("gui/sprites/widget/button_highlighted")),
            (ButtonDisabled, "button-disabled", Some("gui/sprites/widget/button_disabled")),
            (Field, "field", Some("gui/sprites/widget/text_field")),
            (FieldFocus, "field-focus", Some("gui/sprites/widget/text_field_highlighted")),
            (Slider, "slider", Some("gui/sprites/widget/slider")),
            (SliderHandle, "slider-handle", Some("gui/sprites/widget/slider_handle")),
            (Checkbox, "checkbox", Some("gui/sprites/widget/checkbox")),
            (CheckboxOn, "checkbox-on", Some("gui/sprites/widget/checkbox_selected")),
            (Tab, "tab", Some("gui/sprites/widget/tab")),
            (TabOn, "tab-on", Some("gui/sprites/widget/tab_selected")),
            (Enchant, "enchant", Some("gui/sprites/container/enchanting_table/enchantment_slot")),
            (EnchantOn, "enchant-on", Some("gui/sprites/container/enchanting_table/enchantment_slot_highlighted")),
            (
                EnchantDisabled,
                "enchant-disabled",
                Some("gui/sprites/container/enchanting_table/enchantment_slot_disabled"),
            ),
            (Slot, "slot", Some("gui/sprites/container/slot")),
            (SlotBack, "slot-back", Some("gui/sprites/container/slot_highlight_back")),
            (SlotFront, "slot-front", Some("gui/sprites/container/slot_highlight_front")),
            (TooltipBack, "tooltip-back", Some("gui/sprites/tooltip/background")),
            (TooltipFrame, "tooltip-frame", Some("gui/sprites/tooltip/frame")),
            (Scroller, "scroller", Some("gui/sprites/widget/scroller")),
            (ScrollerBack, "scroller-back", Some("gui/sprites/widget/scroller_background")),
            (BarBack, "bar-back", Some("gui/sprites/hud/experience_bar_background")),
            (Bar, "bar", Some("gui/sprites/hud/experience_bar_progress")),
            (Toast, "toast", Some("gui/sprites/toast/system")),
            (Popup, "popup", Some("gui/sprites/popup/background")),
            // 四個角和邊取自背包畫面，見 `cut_panel`。
            (Panel, "panel", Some("gui/container/inventory")),
            (Header, "header", Some("gui/header_separator")),
            (Footer, "footer", Some("gui/footer_separator")),
            (List, "list", Some("gui/menu_list_background")),
            (Background, "background", Some("block/deepslate_bricks")),
            (Glint, "glint", Some("misc/enchanted_glint_item")),
            (Book, "book", Some("item/enchanted_book")),
            (Unknown, "unknown", None),
            (Info, "info", None),
            (Warning, "warning", None),
            (WarningInk, "warning-ink", None),
            (Error, "error", None),
            (Done, "done", None),
            // Java 版的材質裡沒有齒輪。
            (Gear, "gear", None),
            (Arrow, "arrow", Some("gui/sprites/recipe_book/page_forward")),
            (ArrowOn, "arrow-on", Some("gui/sprites/recipe_book/page_forward_highlighted")),
        ]
    };
}

/// 一張材質怎麼放大到元件的大小。邊界依序是上、右、下、左。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scaling {
    Stretch,
    Nine { border: [u32; 4], stretch: bool },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Style {
    Vanilla,
    Builtin,
}

/// 給介面看的說明。
#[derive(Debug, Serialize)]
pub struct Info {
    pub style: Style,
    /// 材質取自哪個遊戲版本。
    pub version: Option<String>,
    /// 原版風格裡讀不到、由內建風格補上的項目。
    pub missing: Vec<String>,
    /// 陰影位移 1 個 GUI 像素的字；不在裡面的字位移半個。
    pub bitmap: String,
}

pub struct Theme {
    pub info: Info,
    /// 和 `Sprite::ALL` 的順序相同。
    pub sprites: Vec<(&'static str, Image, Scaling)>,
    letters: Letters,
}

/// 介面用已安裝的最新正式版，和指令的目標版本無關。
pub fn open_latest(game: &Game) -> Result<(String, Jar), GameError> {
    let latest = game.latest_release().ok_or_else(|| GameError::NoVersion("任何正式版".into()))?;
    let jar = game.jar(&latest.id)?;
    Ok((latest.id, jar))
}

impl Theme {
    /// 有遊戲就用原版風格；jar 打不開也當成沒有遊戲。
    pub fn load(game: Option<&Game>) -> Self {
        let opened = game.and_then(|game| Some((game, open_latest(game).ok()?)));
        match opened {
            Some((game, (version, jar))) => Self::vanilla(game, version, jar),
            None => Self::builtin(),
        }
    }

    pub fn builtin() -> Self {
        let sprites = Sprite::ALL.map(|(sprite, name, _)| {
            let (image, scaling) = art::builtin(sprite);
            (name, image, scaling)
        });
        let info = Info { style: Style::Builtin, version: None, missing: Vec::new(), bitmap: String::new() };
        Self { info, sprites: sprites.into(), letters: Letters::builtin() }
    }

    pub fn vanilla(game: &Game, version: String, mut jar: Jar) -> Self {
        let mut missing = Vec::new();
        let mut sprites = Vec::new();
        for (sprite, name, path) in Sprite::ALL {
            let found = path.and_then(|path| {
                let found = read_sprite(&mut jar, sprite, path);
                if found.is_none() {
                    missing.push(path.to_owned());
                }
                found
            });
            let (image, scaling) = found.unwrap_or_else(|| art::builtin(sprite));
            sprites.push((name, image, scaling));
        }
        let (letters, lost) = Letters::from_game(game, &version, &mut jar);
        missing.extend(lost.into_iter().map(str::to_owned));
        let bitmap = letters.bitmap.clone();
        let info = Info { style: Style::Vanilla, version: Some(version), missing, bitmap };
        Self { info, sprites, letters }
    }

    /// 每張材質三個變數：`--u-*` 是圖片，`--s-*` 是 `border-image`，`--w-*` 是 `border-width`。
    /// 尺寸都乘上 `--g`（一個 GUI 像素），由介面依縮放設定。
    pub fn css(&self) -> String {
        let mut css = String::from(":root{");
        for (name, image, scaling) in &self.sprites {
            let _ = write!(css, "--u-{name}:url(data:image/png;base64,{});", base64(&image.encode()));
            let (slice, width, repeat) = match scaling {
                Scaling::Stretch => ("0".into(), "0px".into(), "stretch"),
                Scaling::Nine { border, stretch } => (
                    border.map(|v| v.to_string()).join(" "),
                    border.map(|v| format!("calc({v}*var(--g))")).join(" "),
                    if *stretch { "stretch" } else { "repeat" },
                ),
            };
            let _ = write!(css, "--s-{name}:var(--u-{name}) {slice} fill/{width} {repeat};--w-{name}:{width};");
        }
        // 內建的背景比遊戲的大，所以照實際用到的那張圖決定，不看整體是哪種風格。
        if let Some((_, image, _)) = self.sprites.iter().find(|s| s.0 == "background") {
            let _ = write!(css, "--background-size:calc({}*var(--g));", image.width);
        }
        css += match self.info.style {
            // 原版的磚塊太亮，要加暗，文字才看得清楚。
            Style::Vanilla => "--dim:#0009;--accent:#fff;--line:#ffffff2e;--panel-ink:#404040;--enchant-ink:#231a08;",
            Style::Builtin => {
                "--dim:#0000;--accent:#ffa63d;--line:#66748f66;--panel-ink:#1b202a;--enchant-ink:#11141b;"
            }
        };
        css + "}"
    }

    /// 字型裡有沒有這個字；沒有時介面改用系統字型。
    pub fn covers(&self, letter: char) -> bool {
        self.letters.glyphs.contains_key(&u32::from(letter))
    }

    /// TrueType 字型檔。
    pub fn font(&self, italic: bool) -> Vec<u8> {
        self.letters.to_ttf(italic)
    }
}

/// 圖片或縮放設定任何一個壞掉，就整張改用內建的。
fn read_sprite(jar: &mut Jar, sprite: Sprite, path: &str) -> Option<(Image, Scaling)> {
    let file = format!("{TEXTURES}{path}.png");
    let image = Image::decode(&jar.read(&file).ok()?)?;
    if sprite == Sprite::Panel {
        return cut_panel(&image);
    }
    let scaling = match jar.read(&format!("{file}.mcmeta")) {
        Err(GameError::NoFile(_)) => Scaling::Stretch,
        Err(_) => return None,
        Ok(meta) => read_scaling(&serde_json::from_slice(&meta).ok()?, &image)?,
    };
    Some((image, scaling))
}

/// 沒有寫縮放方式時，遊戲把整張圖拉成元件的大小。
fn read_scaling(meta: &Value, image: &Image) -> Option<Scaling> {
    let Some(scaling) = meta.pointer("/gui/scaling") else {
        return meta.is_object().then_some(Scaling::Stretch);
    };
    match scaling["type"].as_str()? {
        "stretch" => Some(Scaling::Stretch),
        "nine_slice" => {
            let side = |value: &Value| value.as_u64().and_then(|v| u32::try_from(v).ok());
            let border = match &scaling["border"] {
                all @ Value::Number(_) => [side(all)?; 4],
                sides => [side(&sides["top"])?, side(&sides["right"])?, side(&sides["bottom"])?, side(&sides["left"])?],
            };
            let [top, right, bottom, left] = border;
            let fits = left.checked_add(right)? < image.width && top.checked_add(bottom)? < image.height;
            // 邊界以設定的大小為單位；和圖片大小不同時（高解析度材質）無法直接套用。
            let same = side(&scaling["width"])? == image.width && side(&scaling["height"])? == image.height;
            let stretch = scaling["stretch_inner"].as_bool().unwrap_or(false);
            (fits && same).then_some(Scaling::Nine { border, stretch })
        }
        // 第一版用到的材質都不是 `tile`；以後的遊戲版本改用時，先由內建風格補上。
        _ => None,
    }
}

/// 背包畫面的邊框，縮成 16×16 的九宮格：四個角照抄，邊取一格，中間填面板的底色。
fn cut_panel(inventory: &Image) -> Option<(Image, Scaling)> {
    const WIDTH: u32 = 176;
    const HEIGHT: u32 = 166;
    if inventory.width < WIDTH || inventory.height < HEIGHT {
        return None;
    }
    // 0～3 是左（上）邊，12～15 是右（下）邊，中間都取第 20 點。
    let source = |at: u32, size: u32| match at {
        0..4 => at,
        12.. => size - 16 + at,
        _ => 20,
    };
    let mut image = Image::new(16, 16, inventory.get(5, 5));
    for y in 0..16 {
        for x in 0..16 {
            if !((4..12).contains(&x) && (4..12).contains(&y)) {
                image.set(x, y, inventory.get(source(x, WIDTH), source(y, HEIGHT)));
            }
        }
    }
    Some((image, Scaling::Nine { border: [4; 4], stretch: false }))
}

fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for group in bytes.chunks(3) {
        let bits = group.iter().fold(0u32, |bits, &b| bits << 8 | u32::from(b)) << (8 * (3 - group.len()));
        for n in 0..4 {
            text.push(if n > group.len() { '=' } else { DIGITS[(bits >> (18 - 6 * n) & 63) as usize] as char });
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_pads_short_groups() {
        assert_eq!(
            ["", "f", "fo", "foo", "foob"].map(|t| base64(t.as_bytes())),
            ["", "Zg==", "Zm8=", "Zm9v", "Zm9vYg=="]
        );
    }

    #[test]
    fn every_sprite_has_its_own_name_and_a_visible_builtin_version() {
        let theme = Theme::builtin();
        let mut names: Vec<_> = theme.sprites.iter().map(|s| s.0).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), Sprite::ALL.len());
        // 這兩張蓋在物品上，內建風格刻意不畫。
        let hidden: Vec<_> =
            theme.sprites.iter().filter(|(_, image, _)| image.pixels.iter().all(|p| p[3] == 0)).map(|s| s.0).collect();
        assert_eq!(hidden, ["slot-front", "glint"]);
    }
}
