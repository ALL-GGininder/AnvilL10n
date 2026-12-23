//! 自製的假遊戲資料夾：檔案的位置與格式和真的遊戲相同，內容是亂數畫的圖和字。

use std::fs::{self, File};
use std::io::{Cursor, Write};
use std::path::Path;

use anvilkit_theme::{Image, Sprite};
use serde_json::{Value, json};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

pub const VERSION: &str = "98.2";
pub const TEXTURES: &str = "assets/minecraft/textures/";

/// 要弄壞哪些東西。
#[derive(Default)]
pub struct Faults<'a> {
    /// jar 裡不放這些檔案（完整路徑）。
    pub without: &'a [&'a str],
    /// 換掉這些檔案的內容。
    pub replace: &'a [(&'a str, &'a [u8])],
    /// 不放字型資產。
    pub without_assets: bool,
}

pub fn create(root: &Path, faults: &Faults) {
    let dir = root.join("versions").join(VERSION);
    fs::create_dir_all(&dir).unwrap();
    let info = json!({"id": VERSION, "type": "release", "releaseTime": "2030-01-01T00:00:00+00:00", "assetIndex": {"id": "9"}});
    fs::write(dir.join(format!("{VERSION}.json")), info.to_string()).unwrap();

    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut random = Random(0x2545_f491);
    for (sprite, _, path) in Sprite::ALL {
        let Some(path) = path else { continue };
        let (image, meta) = texture(sprite, &mut random);
        files.push((format!("{TEXTURES}{path}.png"), image.encode()));
        files.extend(meta.map(|m| (format!("{TEXTURES}{path}.png.mcmeta"), m.to_string().into_bytes())));
    }
    files.extend(bitmap_font(&mut random));
    for (name, bytes) in &mut files {
        if let Some((_, other)) = faults.replace.iter().find(|(n, _)| n == name) {
            *bytes = other.to_vec();
        }
    }
    files.retain(|(name, _)| !faults.without.contains(&name.as_str()));
    fs::write(dir.join(format!("{VERSION}.jar")), archive(&files)).unwrap();

    if !faults.without_assets {
        assets(root, &mut random);
    }
}

/// 亂數圖。大小和元件的比例相近，九宮格的邊界每張不同。
fn texture(sprite: Sprite, random: &mut Random) -> (Image, Option<Value>) {
    use Sprite::*;
    let (width, height, border) = match sprite {
        Checkbox | CheckboxOn => (20, 20, None),
        Enchant | EnchantOn | EnchantDisabled => (108, 19, None),
        Slot => (18, 18, None),
        BarBack | Bar => (182, 5, None),
        Panel => (256, 256, None),
        Header | Footer => (32, 2, None),
        List | Background | Book => (16, 16, None),
        Glint => (64, 64, None),
        Arrow | ArrowOn => (12, 17, None),
        SliderHandle => (8, 20, Some([2, 3, 4, 1])),
        SlotBack | SlotFront => (24, 24, Some([4; 4])),
        TooltipBack | TooltipFrame => (100, 100, Some([10; 4])),
        Scroller | ScrollerBack => (6, 32, Some([1, 2, 3, 1])),
        Tab | TabOn => (130, 24, Some([3, 2, 0, 1])),
        Toast => (160, 64, Some([30, 4, 5, 17])),
        Popup => (120, 34, Some([5, 6, 7, 8])),
        _ => (200, 20, Some([3, 2, 1, 4])),
    };
    let mut image = Image::new(width, height, [0; 4]);
    for pixel in &mut image.pixels {
        let [r, g, b, _] = random.next().to_le_bytes();
        // 半透明的只有這幾張，其餘照遊戲用不透明的。
        let alpha = if matches!(sprite, List | SlotBack | SlotFront | TooltipBack) { 160 } else { 255 };
        *pixel = [r / 2, g / 2, b / 2, alpha];
    }
    let meta = border.map(|[top, right, bottom, left]| {
        json!({"gui": {"scaling": {
            "type": "nine_slice", "width": width, "height": height, "stretch_inner": sprite == TooltipFrame,
            "border": {"top": top, "right": right, "bottom": bottom, "left": left},
        }}})
    });
    (image, meta)
}

/// 兩張點陣圖：一般英數 8×8，加上一張 9×12、基線不同的。
fn bitmap_font(random: &mut Random) -> Vec<(String, Vec<u8>)> {
    let mut sheet = |columns: u32, rows: u32, wide: u32, high: u32| {
        let mut image = Image::new(columns * wide, rows * high, [0; 4]);
        for row in 0..rows {
            for column in 0..columns {
                // 每個字的寬度不同；最左和最上一定有點。
                let width = 2 + random.next() % (wide - 3);
                for y in 0..high - 1 {
                    for x in 0..width {
                        if x == 0 || random.next().is_multiple_of(3) {
                            image.set(column * wide + x, row * high + y, [255; 4]);
                        }
                    }
                }
            }
        }
        image.encode()
    };
    let ascii: Vec<String> = (0..8u8)
        .map(|row| (0..16).map(|c| row * 16 + c).map(|c| if c.is_ascii_graphic() { c as char } else { '\0' }).collect())
        .collect();
    let config = json!({"providers": [
        {"type": "bitmap", "file": "minecraft:font/accented.png", "height": 12, "ascent": 10, "chars": ["ÀÉ", "éñ"]},
        {"type": "bitmap", "file": "minecraft:font/ascii.png", "ascent": 7, "chars": ascii},
    ]});
    vec![
        ("assets/minecraft/font/include/default.json".into(), config.to_string().into_bytes()),
        (format!("{TEXTURES}font/accented.png"), sheet(2, 2, 9, 12)),
        (format!("{TEXTURES}font/ascii.png"), sheet(16, 8, 8, 8)),
    ]
}

/// 亂數畫的 Unifont。字碼是 3 的倍數時不放，測試內建字型有沒有補上。
fn assets(root: &Path, random: &mut Random) {
    let mut hex = String::new();
    for code in (0x21..0x7F).chain(0x3001..0x3020).chain(0x4E00..0x9FFF).chain(0xFF01..0xFF5F).filter(|c| c % 3 != 0) {
        let digits = if code < 0x7F { 2 } else { 4 };
        let rows: String = (0..16)
            .map(|_| random.next() & random.next())
            .map(|bits| format!("{:0digits$X}", bits & if digits == 2 { 0xFF } else { 0xFFFF }))
            .collect();
        hex += &format!("{code:04X}:{rows}\n");
    }
    let config = json!({"providers": [
        {"type": "unihex", "hex_file": "minecraft:font/unifont_jp.zip", "size_overrides": []},
        {"type": "unihex", "hex_file": "minecraft:font/unifont.zip", "size_overrides": [
            {"from": "\u{3001}", "to": "\u{30FF}", "left": 0, "right": 15},
            {"from": "\u{3200}", "to": "\u{9FFF}", "left": 0, "right": 15},
        ]},
    ]});
    let files = [
        ("minecraft/font/include/unifont.json", config.to_string().into_bytes()),
        ("minecraft/font/unifont.zip", archive(&[("fake.hex".into(), hex.into_bytes())])),
    ];
    let mut objects = serde_json::Map::new();
    for (n, (name, bytes)) in files.into_iter().enumerate() {
        let hash = format!("{n:02x}").repeat(20);
        let dir = root.join("assets/objects").join(&hash[..2]);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(&hash), &bytes).unwrap();
        objects.insert(name.into(), json!({"hash": hash, "size": bytes.len()}));
    }
    fs::create_dir_all(root.join("assets/indexes")).unwrap();
    serde_json::to_writer(File::create(root.join("assets/indexes/9.json")).unwrap(), &json!({"objects": objects}))
        .unwrap();
}

fn archive(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in files {
        zip.start_file(name.as_str(), SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// 固定種子，每次產生的內容都相同。
struct Random(u32);

impl Random {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0.wrapping_mul(0x9E37_79B1) >> 3
    }
}
