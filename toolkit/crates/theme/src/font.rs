//! 像素字型：依遊戲的規則取字，組成一個 TrueType 字型交給 WebView2。
//!
//! 單位是「半個 GUI 像素」：中文是 16 點的 Unifont 縮成一半，英數是 8 點的點陣放大成兩倍。
//! 字高 16（8 個 GUI 像素），基線在第 14 列。

use std::collections::BTreeMap;
use std::io::{Cursor, Read};

use anvilkit_core::game::{Game, Jar};
use serde::Deserialize;
use zip::ZipArchive;

use crate::image::Image;

/// 自 GNU Unifont 17.0.05 取出，SIL OFL 1.1（`font/OFL.txt`）。由 `scripts/make_font.py` 產生。
const BUILTIN: &[u8] = include_bytes!("../font/unifont-subset.zip");

const BASELINE: i32 = 14;
/// 一個單位對應的字型座標；字高 16 個單位，剛好是 1024。
const UNIT: i32 = 64;

/// 一個字的點陣。
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Glyph {
    /// 每列一個整數，第 0 位是最左邊的點。
    rows: Vec<u32>,
    /// 第一列的位置，0 是字的頂端。
    top: i32,
    /// 到下一個字的距離。
    advance: u16,
}

pub type Glyphs = BTreeMap<u32, Glyph>;

/// 介面用的字。`bitmap` 是取自遊戲點陣圖的字（英數等），陰影位移 1 個 GUI 像素；其他字位移半個。
#[derive(Default)]
pub struct Letters {
    pub glyphs: Glyphs,
    pub bitmap: String,
}

impl Letters {
    /// 內建字型：全部是 Unifont。
    pub fn builtin() -> Self {
        let ranges = [(0x3001, 0x30FF), (0x3200, 0x9FFF), (0xF900, 0xFAFF), (0xFF01, 0xFF5E)];
        let full = ranges.map(|(from, to)| Width { from, to, left: 0, right: 15 });
        let glyphs = read_unifont(BUILTIN, &full, |_| true).expect("內建字型的格式固定");
        Self { glyphs, bitmap: String::new() }
    }

    /// 遊戲的字型。只取內建字型涵蓋的字，加上遊戲點陣圖裡的字；讀不到的部分留用內建的。
    /// 第二個回傳值列出讀不到的部分。
    pub fn from_game(game: &Game, version: &str, jar: &mut Jar) -> (Self, Vec<&'static str>) {
        let mut letters = Self::builtin();
        let mut missing = Vec::new();
        match game_unifont(game, version, &letters.glyphs) {
            Some(found) => letters.glyphs.extend(found),
            None => missing.push("font/unifont"),
        }
        let (found, complete) = game_bitmaps(jar);
        letters.bitmap = found.keys().filter_map(|&code| char::from_u32(code)).collect();
        letters.glyphs.extend(found);
        if !complete {
            missing.push("font/default");
        }
        (letters, missing)
    }

    /// `italic` 是遊戲的斜體：每一列往右移，上多下少。
    pub fn to_ttf(&self, italic: bool) -> Vec<u8> {
        if !italic {
            return to_ttf(&self.glyphs);
        }
        to_ttf(&self.glyphs.iter().map(|(&code, glyph)| (code, slant(glyph))).collect())
    }
}

/// 遊戲把字的四個角斜移：頂端往右 1 個 GUI 像素，底端往左 1 個，中間按比例。
/// 這裡依 2 倍介面換算成每列移動幾點。整個字先往右 2 點，保持座標不是負的。
fn slant(glyph: &Glyph) -> Glyph {
    let shift = |row: i32| (1.875 - 0.25 * f64::from(row) - 0.5).ceil() as i32 + 2;
    Glyph {
        rows: glyph.rows.iter().zip(glyph.top..).map(|(&bits, row)| bits << shift(row).clamp(0, 8)).collect(),
        ..glyph.clone()
    }
}

/// 遊戲對某一段字指定的左右範圍；沒有指定的字，用實際有點的範圍。
struct Width {
    from: u32,
    to: u32,
    left: u32,
    right: u32,
}

/// 讀取 zip 裡的 .hex。只留 `keep` 選中的字。
fn read_unifont(bytes: &[u8], widths: &[Width], keep: impl Fn(u32) -> bool) -> Option<Glyphs> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).ok()?;
    let mut glyphs = Glyphs::new();
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).ok()?;
        if !file.name().is_ok_and(|name| name.ends_with(".hex")) {
            continue;
        }
        let mut text = String::new();
        file.read_to_string(&mut text).ok()?;
        for line in text.lines() {
            let (code, bits) = line.split_once(':')?;
            let code = u32::from_str_radix(code, 16).ok()?;
            if keep(code) {
                glyphs.insert(code, unifont_glyph(code, bits, widths)?);
            }
        }
    }
    Some(glyphs)
}

fn unifont_glyph(code: u32, bits: &str, widths: &[Width]) -> Option<Glyph> {
    let digits = bits.len() / 16;
    if !matches!(digits, 2 | 4 | 6 | 8) || !bits.is_ascii() {
        return None;
    }
    let wide = digits as u32 * 4;
    let rows: Vec<u32> = (0..16)
        .map(|y| u32::from_str_radix(&bits[y * digits..(y + 1) * digits], 16).map(|r| r.reverse_bits() >> (32 - wide)))
        .collect::<Result<_, _>>()
        .ok()?;
    let all = rows.iter().fold(0, |a, b| a | b);
    if code == 0x20 {
        return Some(Glyph { advance: 8, ..Glyph::default() });
    }
    let (left, right) = match widths.iter().find(|w| (w.from..=w.to).contains(&code)) {
        Some(width) => (width.left, width.right),
        None if all == 0 => (0, wide - 1),
        None => (all.trailing_zeros(), 31 - all.leading_zeros()),
    };
    let rows = rows.iter().map(|r| r >> left).collect();
    Some(Glyph { rows, top: 0, advance: ((right + 1).checked_sub(left)? / 2 * 2 + 2) as u16 })
}

fn game_unifont(game: &Game, version: &str, wanted: &Glyphs) -> Option<Glyphs> {
    #[derive(Deserialize)]
    struct Config {
        providers: Vec<Provider>,
    }
    #[derive(Deserialize)]
    struct Provider {
        #[serde(default)]
        hex_file: String,
        #[serde(default)]
        size_overrides: Vec<Override>,
    }
    #[derive(Deserialize)]
    struct Override {
        from: char,
        to: char,
        left: u32,
        right: u32,
    }
    let config: Config =
        serde_json::from_slice(&game.asset(version, "minecraft/font/include/unifont.json").ok()?).ok()?;
    // 另一個 unifont_jp 只在遊戲語言是日文時使用。
    let provider = config.providers.into_iter().find(|p| p.hex_file == "minecraft:font/unifont.zip")?;
    let widths: Vec<Width> = provider
        .size_overrides
        .iter()
        .map(|o| Width { from: o.from.into(), to: o.to.into(), left: o.left.min(31), right: o.right.min(31) })
        .collect();
    let archive = game.asset(version, "minecraft/font/unifont.zip").ok()?;
    let glyphs = read_unifont(&archive, &widths, |code| wanted.contains_key(&code))?;
    (!glyphs.is_empty()).then_some(glyphs)
}

/// 遊戲的點陣圖字型：`ascii.png` 和歐洲文字。同一個字以先列出的為準。
/// 第二個回傳值是 `false` 時，至少有一張圖讀不到，那些字會留用內建的。
fn game_bitmaps(jar: &mut Jar) -> (Glyphs, bool) {
    #[derive(Deserialize)]
    struct Config {
        providers: Vec<Provider>,
    }
    let config = jar.read("assets/minecraft/font/include/default.json").ok();
    let Some(config) = config.and_then(|bytes| serde_json::from_slice::<Config>(&bytes).ok()) else {
        return (Glyphs::new(), false);
    };
    let mut glyphs = Glyphs::new();
    let mut complete = true;
    for provider in config.providers.iter().filter(|p| p.kind == "bitmap") {
        complete &= provider.read(jar, &mut glyphs).is_some();
    }
    if !glyphs.is_empty() {
        // 空格由遊戲另外指定寬度：4 個 GUI 像素。
        glyphs.insert(0x20, Glyph { advance: 8, ..Glyph::default() });
    }
    (glyphs, complete)
}

/// 遊戲字型設定裡的一張點陣圖。
#[derive(Deserialize)]
struct Provider {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    file: String,
    height: Option<u32>,
    #[serde(default)]
    ascent: i32,
    /// 圖裡每一列有哪些字，U+0000 是空格子。
    #[serde(default)]
    chars: Vec<String>,
}

impl Provider {
    fn read(&self, jar: &mut Jar, glyphs: &mut Glyphs) -> Option<()> {
        let file = self.file.strip_prefix("minecraft:").unwrap_or(&self.file);
        let image = Image::decode(&jar.read(&format!("assets/minecraft/textures/{file}")).ok()?)?;
        let columns = self.chars.first()?.chars().count() as u32;
        let (wide, high) = (image.width.checked_div(columns)?, image.height.checked_div(self.chars.len() as u32)?);
        // 遊戲自己的圖都是一點對一個 GUI 像素；其他比例畫不準，當成讀不到。
        if !(1..=14).contains(&wide) || high != self.height.unwrap_or(8) {
            return None;
        }
        for (row, line) in self.chars.iter().enumerate() {
            for (column, code) in line.chars().map(u32::from).enumerate().take(columns as usize) {
                let (x0, y0) = (column as u32 * wide, row as u32 * high);
                if code == 0 || glyphs.contains_key(&code) {
                    continue;
                }
                let mut rows = Vec::new();
                for y in 0..high {
                    let solid = |x: &u32| image.get(x0 + x, y0 + y)[3] != 0;
                    let bits = (0..wide).filter(solid).fold(0, |bits, x| bits | 0b11 << (2 * x));
                    rows.extend([bits, bits]);
                }
                let width = (32 - rows.iter().fold(0u32, |a, b| a | b).leading_zeros()) as u16;
                glyphs.insert(code, Glyph { rows, top: BASELINE - 2 * self.ascent, advance: width + 2 });
            }
        }
        Some(())
    }
}

/// 把點陣合併成矩形 (左, 上, 右, 下)：先合併同一列相鄰的點，再合併上下相鄰且左右相同的。
fn rectangles(glyph: &Glyph) -> Vec<[i32; 4]> {
    let mut open: Vec<[i32; 4]> = Vec::new();
    let mut done = Vec::new();
    for (row, y) in glyph.rows.iter().chain([&0]).zip(glyph.top..) {
        let (mut bits, mut next) = (*row, Vec::new());
        while bits != 0 {
            let left = bits.trailing_zeros();
            let length = (bits >> left).trailing_ones();
            bits &= !((((1u64 << length) - 1) as u32) << left);
            let (left, right) = (left as i32, (left + length) as i32);
            let top = open.iter().position(|r| r[0] == left && r[2] == right).map_or(y, |at| open.swap_remove(at)[1]);
            next.push([left, top, right, y + 1]);
        }
        done.append(&mut open);
        open = next;
    }
    done
}

/// 組成 TrueType 檔案。每個矩形是一個輪廓，不含提示指令。
fn to_ttf(glyphs: &Glyphs) -> Vec<u8> {
    let (mut glyf, mut loca, mut hmtx) = (Vec::new(), vec![0u32], Out::default());
    hmtx.u16(8 * UNIT as u16).i16(0);
    loca.push(0); // 第 0 個字是空白的 .notdef
    let (mut most_points, mut most_contours) = (0, 0);
    let mut bounds = [i16::MAX, i16::MAX, i16::MIN, i16::MIN];
    for glyph in glyphs.values() {
        let shapes = rectangles(glyph);
        let left = write_outline(&shapes, &mut glyf, &mut bounds);
        hmtx.u16(glyph.advance * UNIT as u16).i16(left);
        loca.push(glyf.len() as u32);
        most_contours = most_contours.max(shapes.len() as u16);
        most_points = most_points.max(shapes.len() as u16 * 4);
    }
    let count = glyphs.len() as u16 + 1;
    let (ascent, descent) = ((BASELINE * UNIT) as i16, ((BASELINE - 16) * UNIT) as i16);
    let widest = glyphs.values().map(|g| g.advance).max().unwrap_or(8) * UNIT as u16;

    let mut head = Out::default();
    head.u32(0x0001_0000).u32(0x0001_0000).u32(0).u32(0x5F0F_3CF5).u16(0b1011).u16(16 * UNIT as u16);
    head.u32(0).u32(0).u32(0).u32(0); // 建立與修改時間固定，內容才會相同
    bounds.iter().for_each(|&b| _ = head.i16(b));
    head.u16(0).u16(8).i16(2).i16(1).i16(0);

    let mut hhea = Out::default();
    hhea.u32(0x0001_0000).i16(ascent).i16(descent).i16(0).u16(widest);
    (0..11).for_each(|_| _ = hhea.i16(0));
    hhea.u16(count);

    let mut maxp = Out::default();
    maxp.u32(0x0001_0000).u16(count).u16(most_points).u16(most_contours).u16(0).u16(0).u16(2);
    (0..8).for_each(|_| _ = maxp.u16(0));

    let mut os2 = Out::default();
    os2.u16(4).i16(8 * UNIT as i16).u16(400).u16(5).u16(0);
    (0..10).for_each(|_| _ = os2.i16(0));
    os2.i16(0); // 字族分類
    (0..5).for_each(|_| _ = os2.u16(0)); // PANOSE
    (0..4).for_each(|_| _ = os2.u32(0)); // 涵蓋範圍
    os2.bytes(b"NONE").u16(0x40).u16(0x20).u16(0xFFFF);
    os2.i16(ascent).i16(descent).i16(0).u16(ascent as u16).u16(-descent as u16);
    os2.u32(1).u32(0).i16(5 * UNIT as i16).i16(7 * UNIT as i16).u16(0).u16(0x20).u16(1);

    let mut post = Out::default();
    post.u32(0x0003_0000);
    (0..7).for_each(|_| _ = post.u32(0));

    let mut offsets = Out::default();
    loca.iter().for_each(|&at| _ = offsets.u32(at));

    write_file([
        (b"OS/2", os2.0),
        (b"cmap", cmap(glyphs)),
        (b"glyf", glyf),
        (b"head", head.0),
        (b"hhea", hhea.0),
        (b"hmtx", hmtx.0),
        (b"loca", offsets.0),
        (b"maxp", maxp.0),
        (b"name", names()),
        (b"post", post.0),
    ])
}

/// 寫入一個字的輪廓，回傳左邊界。
fn write_outline(shapes: &[[i32; 4]], glyf: &mut Vec<u8>, bounds: &mut [i16; 4]) -> i16 {
    if shapes.is_empty() {
        return 0;
    }
    let points: Vec<(i32, i32)> = shapes
        .iter()
        .flat_map(|&[left, top, right, bottom]| {
            let (top, bottom) = (BASELINE - top, BASELINE - bottom);
            [(left, bottom), (left, top), (right, top), (right, bottom)]
        })
        .map(|(x, y)| (x * UNIT, y * UNIT))
        .collect();
    let xs = || points.iter().map(|p| p.0 as i16);
    let ys = || points.iter().map(|p| p.1 as i16);
    let own = [xs().min(), ys().min(), xs().max(), ys().max()].map(|v| v.expect("至少有一個矩形"));
    *bounds = [bounds[0].min(own[0]), bounds[1].min(own[1]), bounds[2].max(own[2]), bounds[3].max(own[3])];

    let mut out = Out::default();
    out.i16(shapes.len() as i16);
    own.iter().for_each(|&b| _ = out.i16(b));
    (0..shapes.len()).for_each(|n| _ = out.u16(n as u16 * 4 + 3));
    out.u16(0);
    let (mut flags, mut across, mut down) = (Vec::new(), Out::default(), Out::default());
    let mut last = (0, 0);
    for &(x, y) in &points {
        flags.push(1 | delta(x - last.0, 0x02, 0x10, &mut across) | delta(y - last.1, 0x04, 0x20, &mut down));
        last = (x, y);
    }
    out.bytes(&flags).bytes(&across.0).bytes(&down.0);
    glyf.extend(out.0);
    glyf.resize(glyf.len().next_multiple_of(4), 0);
    own[0]
}

/// 座標差：0 不佔空間，255 以內一個位元組，其他兩個。回傳對應的旗標。
fn delta(value: i32, short: u8, same: u8, out: &mut Out) -> u8 {
    match value {
        0 => same,
        1..=255 => {
            out.0.push(value as u8);
            short | same
        }
        -255..=-1 => {
            out.0.push(-value as u8);
            short
        }
        _ => {
            out.i16(value as i16);
            0
        }
    }
}

/// 字碼 → 字的編號（格式 12），連續的字碼合成一段。
fn cmap(glyphs: &Glyphs) -> Vec<u8> {
    let mut runs: Vec<[u32; 3]> = Vec::new();
    for (&code, id) in glyphs.keys().zip(1..) {
        match runs.last_mut() {
            Some(run) if run[1] + 1 == code => run[1] = code,
            _ => runs.push([code, code, id]),
        }
    }
    let mut out = Out::default();
    out.u16(0).u16(1).u16(3).u16(10).u32(12);
    out.u16(12).u16(0).u32(16 + 12 * runs.len() as u32).u32(0).u32(runs.len() as u32);
    runs.as_flattened().iter().for_each(|&v| _ = out.u32(v));
    out.0
}

/// 字型檔必須有名稱；介面用 `FontFace` 另外命名，這裡只是佔位。
fn names() -> Vec<u8> {
    let text: Vec<u8> = "AnvilKit Pixel".encode_utf16().flat_map(u16::to_be_bytes).collect();
    let ids = [1u16, 4, 6];
    let mut out = Out::default();
    out.u16(0).u16(ids.len() as u16).u16(6 + 12 * ids.len() as u16);
    ids.iter().for_each(|&id| _ = out.u16(3).u16(1).u16(0x409).u16(id).u16(text.len() as u16).u16(0));
    out.bytes(&text);
    out.0
}

fn write_file<const N: usize>(tables: [(&[u8; 4], Vec<u8>); N]) -> Vec<u8> {
    let power = N.ilog2() as u16;
    let mut out = Out::default();
    out.u32(0x0001_0000).u16(N as u16).u16(16 << power).u16(power).u16(N as u16 * 16 - (16 << power));
    let mut at = 12 + 16 * N;
    for (tag, bytes) in &tables {
        let sum = bytes.chunks(4).fold(0u32, |sum, word| {
            let mut padded = [0; 4];
            padded[..word.len()].copy_from_slice(word);
            sum.wrapping_add(u32::from_be_bytes(padded))
        });
        out.bytes(*tag).u32(sum).u32(at as u32).u32(bytes.len() as u32);
        at += bytes.len().next_multiple_of(4);
    }
    for (_, bytes) in tables {
        out.0.extend(bytes);
        out.0.resize(out.0.len().next_multiple_of(4), 0);
    }
    out.0
}

/// 高位元組在前的輸出。
#[derive(Default)]
struct Out(Vec<u8>);

impl Out {
    fn bytes(&mut self, bytes: &[u8]) -> &mut Self {
        self.0.extend_from_slice(bytes);
        self
    }

    fn u16(&mut self, value: u16) -> &mut Self {
        self.bytes(&value.to_be_bytes())
    }

    fn i16(&mut self, value: i16) -> &mut Self {
        self.bytes(&value.to_be_bytes())
    }

    fn u32(&mut self, value: u32) -> &mut Self {
        self.bytes(&value.to_be_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dots_become_the_fewest_rectangles() {
        let glyph = Glyph { rows: vec![0b0110, 0b0110, 0b1001, 0b1111], top: 0, advance: 10 };
        let mut found = rectangles(&glyph);
        found.sort();
        assert_eq!(found, [[0, 2, 1, 3], [0, 3, 4, 4], [1, 0, 3, 2], [3, 2, 4, 3]]);
        let dots: i32 = found.iter().map(|r| (r[2] - r[0]) * (r[3] - r[1])).sum();
        assert_eq!(dots, glyph.rows.iter().map(|r| r.count_ones() as i32).sum::<i32>());
    }

    #[test]
    fn full_width_dots_do_not_overflow() {
        let glyph = Glyph { rows: vec![u32::MAX], top: 0, advance: 34 };
        assert_eq!(rectangles(&glyph), [[0, 0, 32, 1]]);
    }

    #[test]
    fn narrow_letters_are_trimmed_and_wide_ones_are_not() {
        let bar = format!("{}{}", "10".repeat(8), "10".repeat(8)); // 每列只有第 3 點
        let glyph = unifont_glyph(0x7C, &bar, &[]).unwrap();
        assert_eq!((glyph.rows[0], glyph.advance), (1, 2));
        let wide = "0100".repeat(16); // 每列只有第 7 點
        let full = [Width { from: 0x4E00, to: 0x9FFF, left: 0, right: 15 }];
        let glyph = unifont_glyph(0x4E00, &wide, &full).unwrap();
        assert_eq!((glyph.rows[0], glyph.advance), (1 << 7, 18));
        assert!(unifont_glyph(0x41, "XYZ", &[]).is_none());
    }

    /// 內建字型涵蓋：介面與錯誤訊息（Rust 這邊的也會顯示在介面上）、繁中語言檔用到的每個字、英數。
    #[test]
    fn builtin_font_covers_the_interface_and_the_language_file() {
        let letters = Letters::builtin();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut wanted = std::fs::read_to_string(root.join("font/required.txt")).unwrap();
        let hanzi = wanted.chars().filter(|c| ('\u{4E00}'..='\u{9FFF}').contains(c)).count();
        assert!(hanzi >= 1877, "required.txt 只有 {hanzi} 個漢字");
        wanted.extend(' '..='~');
        let mut folders: Vec<_> =
            ["ui/src", "src-tauri/src", "crates/core/src", "crates/component/src", "crates/theme/src"]
                .map(|folder| root.join("../..").join(folder))
                .into();
        let mut files = 0;
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap().flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                if path.is_dir() {
                    folders.push(path);
                } else if name.ends_with(".ts") || (name.ends_with(".rs") && !name.ends_with("_tests.rs")) {
                    let source = std::fs::read_to_string(path).unwrap();
                    // 測試的內容和註解不會出現在畫面上。
                    let source = source.split("#[cfg(test)]").next().unwrap();
                    wanted.extend(source.lines().filter(|line| !line.trim_start().starts_with(['/', '*'])));
                    files += 1;
                }
            }
        }
        assert!(files > 20, "沒有讀到介面原始碼");
        let lost: String =
            wanted.chars().filter(|&c| !c.is_control() && !letters.glyphs.contains_key(&c.into())).collect();
        assert!(lost.is_empty(), "內建字型缺字：{lost}。請重新執行 scripts/make_font.py");
    }
}
