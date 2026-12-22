//! 小張 RGBA 圖片：讀寫 PNG，以及畫內建材質用的簡單筆刷。

use std::io::Cursor;

pub type Rgba = [u8; 4];

pub const CLEAR: Rgba = [0; 4];

/// 介面材質都很小；超過這個邊長的當成損壞，避免壞檔案吃光記憶體。
const MAX_SIDE: u32 = 4096;

#[derive(Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<Rgba>,
}

impl Image {
    pub fn new(width: u32, height: u32, fill: Rgba) -> Self {
        Self { width, height, pixels: vec![fill; (width * height) as usize] }
    }

    /// 任何色彩格式的 PNG 都轉成 8 位元 RGBA；損壞時回 `None`。
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut decoder = png::Decoder::new(Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info().ok()?;
        let (width, height) = (reader.info().width, reader.info().height);
        if width > MAX_SIDE || height > MAX_SIDE {
            return None;
        }
        let mut buffer = vec![0; reader.output_buffer_size()?];
        let frame = reader.next_frame(&mut buffer).ok()?;
        let bytes = &buffer[..frame.buffer_size()];
        let pixels: Vec<Rgba> = match frame.color_type {
            png::ColorType::Grayscale => bytes.iter().map(|&v| [v, v, v, 255]).collect(),
            png::ColorType::GrayscaleAlpha => {
                bytes.as_chunks::<2>().0.iter().map(|p| [p[0], p[0], p[0], p[1]]).collect()
            }
            png::ColorType::Rgb => bytes.as_chunks::<3>().0.iter().map(|p| [p[0], p[1], p[2], 255]).collect(),
            png::ColorType::Rgba => bytes.as_chunks::<4>().0.iter().map(|p| [p[0], p[1], p[2], p[3]]).collect(),
            png::ColorType::Indexed => return None,
        };
        (pixels.len() == (width * height) as usize).then_some(Self { width, height, pixels })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("寫進記憶體不會失敗");
        writer.write_image_data(self.pixels.as_flattened()).expect("大小固定相符");
        writer.finish().expect("寫進記憶體不會失敗");
        bytes
    }

    pub fn get(&self, x: u32, y: u32) -> Rgba {
        self.pixels[(y * self.width + x) as usize]
    }

    pub fn set(&mut self, x: u32, y: u32, color: Rgba) -> &mut Self {
        self.pixels[(y * self.width + x) as usize] = color;
        self
    }

    /// 填滿矩形，座標含左上、不含右下。
    pub fn fill(&mut self, x0: u32, y0: u32, x1: u32, y1: u32, color: Rgba) -> &mut Self {
        for y in y0..y1 {
            for x in x0..x1 {
                self.set(x, y, color);
            }
        }
        self
    }

    /// 一個字元一點的圖案，左上角在 (x, y)；`.` 不畫。
    pub fn draw(&mut self, x: u32, y: u32, rows: &[&str], colors: &[(char, Rgba)]) -> &mut Self {
        for (dy, row) in rows.iter().enumerate() {
            for (dx, mark) in row.chars().enumerate() {
                if let Some((_, color)) = colors.iter().find(|(c, _)| *c == mark) {
                    self.set(x + dx as u32, y + dy as u32, *color);
                }
            }
        }
        self
    }
}
