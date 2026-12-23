//! 內建風格：每一張都由程式從頭畫，不取自遊戲，也不描摹原版。

use crate::image::{CLEAR, Image, Rgba};
use crate::{Scaling, Sprite};

const fn rgb(hex: u32) -> Rgba {
    [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8, 255]
}

// 藍灰色的鐵板，用橘色的火光標示焦點與已選取。
const INK: Rgba = rgb(0x11141b);
const DEEP: Rgba = rgb(0x1b202a);
const DARK: Rgba = rgb(0x323b4b);
const BASE: Rgba = rgb(0x4a566c);
const EDGE: Rgba = rgb(0x66748f);
const LITE: Rgba = rgb(0x7f8fab);
const PALE: Rgba = rgb(0xc3cad6);
const EMBER: Rgba = rgb(0xffa63d);
const GLOW: Rgba = rgb(0xffd08f);
const COAL: Rgba = rgb(0xb8691a);
const WHITE: Rgba = rgb(0xffffff);

/// 一塊鐵板：外框、上方亮線、下方 `foot` 點厚的暗邊，四個角各缺一點。
fn slab(width: u32, height: u32, [base, top, bottom, frame]: [Rgba; 4], foot: u32) -> Image {
    let mut image = Image::new(width, height, frame);
    image.fill(1, 1, width - 1, height - 1, base).fill(1, 1, width - 1, 2, top);
    image.fill(1, height - 1 - foot, width - 1, height - 1, bottom);
    for (x, y) in [(0, 0), (width - 1, 0), (0, height - 1), (width - 1, height - 1)] {
        image.set(x, y, CLEAR);
    }
    image
}

/// 單色加外框。
fn plate(width: u32, height: u32, fill: Rgba, frame: Rgba) -> Image {
    slab(width, height, [fill, fill, fill, frame], 0)
}

fn nine(image: Image, border: [u32; 4]) -> (Image, Scaling) {
    (image, Scaling::Nine { border, stretch: false })
}

fn whole(image: Image) -> (Image, Scaling) {
    (image, Scaling::Stretch)
}

/// 每一個 `Sprite` 都有內建的版本，所以缺少遊戲材質時不會出現空白。
pub fn builtin(sprite: Sprite) -> (Image, Scaling) {
    use Sprite::*;
    match sprite {
        Button => nine(slab(16, 20, [BASE, LITE, DARK, INK], 2), [4; 4]),
        ButtonHover => nine(slab(16, 20, [rgb(0x5a6985), rgb(0xa9b8d3), DARK, EMBER], 2), [4; 4]),
        ButtonDisabled => nine(plate(16, 20, rgb(0x262c38), INK), [4; 4]),
        Field => nine(plate(16, 20, INK, EDGE), [3; 4]),
        FieldFocus => nine(plate(16, 20, INK, EMBER), [3; 4]),
        Slider => nine(slab(16, 20, [DEEP, INK, DEEP, EDGE], 0), [3; 4]),
        SliderHandle => nine(slab(8, 20, [EMBER, GLOW, COAL, INK], 2), [3, 3, 4, 3]),
        Checkbox => whole(plate(20, 20, INK, EDGE)),
        CheckboxOn => {
            let mut image = plate(20, 20, INK, EDGE);
            for (x, y) in (5..9).zip(9..13).chain((9..15).zip((6..12).rev())) {
                image.fill(x, y, x + 1, y + 1, GLOW).fill(x, y + 1, x + 1, y + 3, EMBER);
            }
            whole(image)
        }
        Tab => nine(tab(DEEP, DARK), [3, 3, 0, 3]),
        TabOn => nine(tab(DARK, EMBER), [3, 3, 0, 3]),
        Enchant => whole(slab(108, 19, [rgb(0xa5aebd), PALE, rgb(0x7f899b), rgb(0x5d6779)], 1)),
        EnchantOn => whole(slab(108, 19, [rgb(0xffc680), rgb(0xffe3bf), rgb(0xd88f38), rgb(0x5d6779)], 1)),
        EnchantDisabled => whole(plate(108, 19, rgb(0x5d6779), rgb(0x3c4454))),
        Slot => whole(slab(18, 18, [rgb(0x8d97a8), rgb(0x5d6779), PALE, rgb(0x5d6779)], 0)),
        // 遊戲的這張圖比格子大 3 點；內建風格只往外畫 1 點，才不會蓋到隔壁。
        SlotBack => {
            let mut image = Image::new(24, 24, CLEAR);
            image.fill(2, 2, 22, 22, EMBER).fill(3, 3, 21, 21, rgb(0xffc680));
            nine(image, [4; 4])
        }
        SlotFront => whole(Image::new(24, 24, CLEAR)),
        TooltipBack => {
            let mut image = Image::new(100, 100, CLEAR);
            image.fill(8, 8, 92, 92, rgb(0x0d1017));
            nine(image, [9; 4])
        }
        TooltipFrame => {
            let mut image = Image::new(100, 100, CLEAR);
            image.fill(9, 9, 91, 91, EMBER).fill(10, 10, 90, 90, CLEAR);
            (image, Scaling::Nine { border: [10; 4], stretch: true })
        }
        Scroller => nine(slab(6, 32, [LITE, PALE, BASE, INK], 1), [2; 4]),
        ScrollerBack => nine(Image::new(6, 32, INK), [1; 4]),
        BarBack => whole(bar(DEEP, INK)),
        Bar => whole(bar(EMBER, GLOW)),
        Toast => {
            let mut image = slab(32, 34, [DEEP, DARK, DEEP, EMBER], 0);
            image.fill(7, 7, 10, 16, EMBER).fill(7, 7, 10, 8, GLOW).fill(7, 18, 10, 21, EMBER);
            nine(image, [30, 4, 3, 17])
        }
        Popup => nine(slab(32, 32, [DEEP, DARK, INK, EDGE], 2), [6; 4]),
        Panel => nine(slab(16, 16, [PALE, rgb(0xe6eaf0), rgb(0x8e98aa), INK], 1), [4; 4]),
        Header | Footer => {
            let mut image = Image::new(2, 2, INK);
            image.fill(0, 0, 2, 1, EDGE);
            whole(image)
        }
        List => whole(Image::new(16, 16, [17, 20, 27, 150])),
        Background => whole(rivets()),
        Glint => whole(Image::new(16, 16, CLEAR)),
        Book => whole(book()),
        Unknown => whole(unknown()),
        Info | Warning | WarningInk | Error | Done => whole(sign(sprite)),
        Gear => whole(gear()),
        Arrow => whole(arrow(PALE, WHITE)),
        ArrowOn => whole(arrow(rgb(0x5b8cff), rgb(0xb3ccff))),
    }
}

fn tab(fill: Rgba, top: Rgba) -> Image {
    let mut image = slab(16, 24, [fill, top, fill, INK], 0);
    image.fill(0, 23, 1, 24, INK).fill(15, 23, 16, 24, INK).fill(1, 23, 15, 24, fill);
    image
}

/// 進度條：182×5，每 10 點一個刻度。
fn bar(fill: Rgba, top: Rgba) -> Image {
    let mut image = slab(182, 5, [fill, top, fill, INK], 0);
    for x in (10..180).step_by(10) {
        image.fill(x, 1, x + 1, 4, INK);
    }
    image
}

/// 背景：鉚釘鐵板。
fn rivets() -> Image {
    let mut image = Image::new(32, 32, DARK);
    image.fill(0, 0, 32, 1, rgb(0x3d4759)).fill(0, 0, 1, 32, rgb(0x3d4759));
    image.fill(0, 31, 32, 32, rgb(0x28303d)).fill(31, 0, 32, 32, rgb(0x28303d));
    for (x, y) in [(3, 3), (28, 3), (3, 28), (28, 28)] {
        image.set(x, y, BASE).set(x, y + 1, rgb(0x212834));
    }
    image
}

/// 附魔列的書本圖示。
fn book() -> Image {
    let rows = [
        "..kkkkkkkkkk....",
        ".kccoooooooook..",
        ".kcoooooooooook.",
        ".kcooggggggoook.",
        ".kcoogkkkkgoook.",
        ".kcoogkGGkgoook.",
        ".kcoogkkkkgoook.",
        ".kcooggggggoook.",
        ".kcoooooooooook.",
        ".kcoooooooooook.",
        ".kccccccccccock.",
        ".kcwwwwwwwwwwck.",
        ".kcssssssssssck.",
        ".kccccccccccock.",
        "..kkkkkkkkkkkk..",
    ];
    let colors = [
        ('k', INK),
        ('c', rgb(0x7d4610)),
        ('o', COAL),
        ('g', GLOW),
        ('G', EMBER),
        ('w', rgb(0xe6eaf0)),
        ('s', rgb(0xa5aebd)),
    ];
    let mut image = Image::new(16, 16, CLEAR);
    image.draw(0, 0, &rows, &colors);
    image
}

/// 沒有圖示時的「？」。
fn unknown() -> Image {
    let mut image = slab(16, 16, [EDGE, rgb(0x93a2bd), BASE, INK], 2);
    let mark = ["..www..", ".ww.ww.", ".....ww", "....ww.", "...ww..", ".......", "...ww.."];
    image.draw(5, 5, &mark, &[('w', rgb(0x212834))]).draw(4, 4, &mark, &[('w', WHITE)]);
    image
}

/// 往右的箭頭，左邊有亮線。
fn arrow(fill: Rgba, light: Rgba) -> Image {
    let mut image = Image::new(12, 17, CLEAR);
    for y in 0..17u32 {
        let reach = y.min(16 - y);
        image.fill(1, y, reach + 4, y + 1, INK);
        if reach > 0 {
            image.fill(2, y, reach + 2, y + 1, fill).fill(2, y, 3, y + 1, light);
        }
    }
    image
}

/// 設定的齒輪，兩種風格都用。光從左上來，和遊戲的圖示一樣有深色外框。
fn gear() -> Image {
    let rows = [
        "....kkkkkk....",
        ".kkkkhhhhkkkk.",
        ".khhkhllhkllk.",
        ".khlhlhhllllk.",
        "kkkhlhkklllkkk",
        "khhlhk..kllssk",
        "khlhk....kslsk",
        "khlhk....kslsk",
        "khhllk..kslssk",
        "kkklllkkslskkk",
        ".kllllsslslsk.",
        ".kllksllskssk.",
        ".kkkksssskkkk.",
        "....kkkkkk....",
    ];
    let mut image = Image::new(14, 14, CLEAR);
    image.draw(0, 0, &rows, &[('k', rgb(0x2b2b2b)), ('h', WHITE), ('l', rgb(0xc6c6c6)), ('s', rgb(0x8b8b8b))]);
    image
}

/// 說明、提醒、錯誤、完成的小圖示，兩種風格都用。
fn sign(sprite: Sprite) -> Image {
    const TRIANGLE: [&str; 9] = [
        "....#....",
        "...###...",
        "...#o#...",
        "..##o##..",
        "..##o##..",
        ".###o###.",
        ".#######.",
        "####o####",
        "#########",
    ];
    let (color, inner, rows) = match sprite {
        Sprite::Warning => (rgb(0xffd83d), CLEAR, TRIANGLE),
        // 放在淺色附魔列上：深色底、黃色驚嘆號。
        Sprite::WarningInk => (rgb(0x231a08), rgb(0xffd83d), TRIANGLE),
        Sprite::Error => (
            rgb(0xff5555),
            CLEAR,
            [
                "..#####..",
                ".#######.",
                "##.###.##",
                "###.#.###",
                "####.####",
                "###.#.###",
                "##.###.##",
                ".#######.",
                "..#####..",
            ],
        ),
        Sprite::Done => (
            rgb(0x55ff55),
            CLEAR,
            [
                ".........",
                "........#",
                ".......##",
                "......##.",
                "#....##..",
                "##..##...",
                ".####....",
                "..##.....",
                ".........",
            ],
        ),
        _ => (
            rgb(0xa9b8d3),
            CLEAR,
            [
                "..#####..",
                ".###.###.",
                "#########",
                "###..####",
                "####.####",
                "####.####",
                "###...###",
                ".#######.",
                "..#####..",
            ],
        ),
    };
    let mut image = Image::new(9, 9, CLEAR);
    image.draw(0, 0, &rows, &[('#', color), ('o', inner)]);
    image
}
