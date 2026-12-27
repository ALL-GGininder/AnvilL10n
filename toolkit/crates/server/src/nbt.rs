//! 讀 NBT（`level.dat` 的格式）。只讀不寫，並限制大小、深度和數量：檔案可能是壞的，也可能是別人給的。

use std::collections::BTreeMap;
use std::io::{self, Read};

use flate2::read::GzDecoder;

const SIZE: u64 = 64 << 20;
const DEPTH: usize = 128;
const COUNT: usize = 500_000;
/// 比這個長的清單只跳過，不留下內容，也不算數量。我們要的清單都很短；改地形的資料包會把
/// 幾萬筆生態域寫進 `level.dat`，不能因此說世界壞了。
const LONG: usize = 2_000;

#[derive(Debug, Clone, PartialEq)]
pub enum Tag {
    Number(i64),
    Real(f64),
    Text(String),
    List(Vec<Tag>),
    Map(BTreeMap<String, Tag>),
    /// 位元組、整數陣列：用不到，只跳過。
    Skipped,
}

impl Tag {
    pub fn get(&self, path: &[&str]) -> Option<&Self> {
        path.iter().try_fold(self, |tag, name| match tag {
            Self::Map(map) => map.get(*name),
            _ => None,
        })
    }

    pub fn number(&self, path: &[&str]) -> Option<i64> {
        if let Self::Number(number) = self.get(path)? { Some(*number) } else { None }
    }

    pub fn text(&self, path: &[&str]) -> Option<&str> {
        if let Self::Text(text) = self.get(path)? { Some(text) } else { None }
    }
}

/// Java 寫的文字：表情符號這類的字拆成兩個，各用 3 個位元組，0 寫成 `C0 80`；其他的和 UTF-8 相同。
fn java_text(bytes: &[u8]) -> String {
    if let Ok(text) = str::from_utf8(bytes) {
        return text.into();
    }
    let mut units = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while let Some(first) = rest.first() {
        let more = |at: usize| rest.get(at).filter(|byte| **byte & 0xC0 == 0x80).map(|byte| u16::from(byte & 0x3F));
        let (unit, length) = match (*first, more(1), more(2)) {
            (0..=0x7F, ..) => (u16::from(*first), 1),
            (0xC0..=0xDF, Some(a), _) => (u16::from(first & 0x1F) << 6 | a, 2),
            (0xE0..=0xEF, Some(a), Some(b)) => (u16::from(first & 0x0F) << 12 | a << 6 | b, 3),
            _ => (0xFFFD, 1),
        };
        units.push(unit);
        rest = &rest[length..];
    }
    String::from_utf16_lossy(&units)
}

fn broken(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

/// 有沒有用 gzip 壓縮都可以。
pub fn read(bytes: &[u8]) -> io::Result<Tag> {
    read_up_to(bytes, SIZE)
}

fn read_up_to(bytes: &[u8], size: u64) -> io::Result<Tag> {
    let mut plain = Vec::new();
    if bytes.starts_with(&[0x1f, 0x8b]) {
        GzDecoder::new(bytes).take(size + 1).read_to_end(&mut plain)?;
        if plain.len() as u64 > size {
            return Err(broken("內容太大"));
        }
    } else {
        plain.extend_from_slice(bytes);
    }
    let mut reader = Reader { rest: &plain, left: COUNT };
    if reader.byte()? != 10 {
        return Err(broken("開頭不是 NBT"));
    }
    reader.text()?;
    reader.value(10, 0)
}

struct Reader<'a> {
    rest: &'a [u8],
    /// 還可以有幾個值。
    left: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> io::Result<&'a [u8]> {
        let (part, rest) = self.rest.split_at_checked(length).ok_or_else(|| broken("內容不完整"))?;
        self.rest = rest;
        Ok(part)
    }

    fn fixed<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        self.take(N)?.try_into().map_err(|_| broken("內容不完整"))
    }

    fn byte(&mut self) -> io::Result<u8> {
        Ok(self.fixed::<1>()?[0])
    }

    /// Java 的「改過的 UTF-8」：特殊字元不能直接當成 UTF-8，這裡只用來顯示，所以換成替代字元就好。
    fn text(&mut self) -> io::Result<String> {
        let length = u16::from_be_bytes(self.fixed()?);
        Ok(java_text(self.take(length.into())?))
    }

    fn length(&mut self) -> io::Result<usize> {
        usize::try_from(i32::from_be_bytes(self.fixed()?)).map_err(|_| broken("長度不對"))
    }

    fn value(&mut self, kind: u8, depth: usize) -> io::Result<Tag> {
        self.left = self.left.checked_sub(1).ok_or_else(|| broken("內容太多"))?;
        if depth > DEPTH {
            return Err(broken("巢狀太深"));
        }
        Ok(match kind {
            1 => Tag::Number(i8::from_be_bytes(self.fixed()?).into()),
            2 => Tag::Number(i16::from_be_bytes(self.fixed()?).into()),
            3 => Tag::Number(i32::from_be_bytes(self.fixed()?).into()),
            4 => Tag::Number(i64::from_be_bytes(self.fixed()?)),
            5 => Tag::Real(f32::from_be_bytes(self.fixed()?).into()),
            6 => Tag::Real(f64::from_be_bytes(self.fixed()?)),
            7 | 11 | 12 => {
                let width = match kind {
                    7 => 1,
                    11 => 4,
                    _ => 8,
                };
                let length = self.length()?.checked_mul(width).ok_or_else(|| broken("長度不對"))?;
                self.take(length)?;
                Tag::Skipped
            }
            8 => Tag::Text(self.text()?),
            9 => {
                let kind = self.byte()?;
                let length = self.length()?;
                if kind == 0 && length > 0 {
                    return Err(broken("清單的內容不對"));
                }
                if length > LONG {
                    self.skip_items(kind, length, depth)?;
                    return Ok(Tag::Skipped);
                }
                Tag::List((0..length).map(|_| self.value(kind, depth + 1)).collect::<io::Result<_>>()?)
            }
            10 => {
                let mut map = BTreeMap::new();
                loop {
                    let kind = self.byte()?;
                    if kind == 0 {
                        break;
                    }
                    let name = self.text()?;
                    map.insert(name, self.value(kind, depth + 1)?);
                }
                Tag::Map(map)
            }
            _ => return Err(broken("不認得的類型")),
        })
    }

    /// 走過 `length` 個值，不占記憶體。大小和深度照樣有上限。
    fn skip_items(&mut self, kind: u8, length: usize, depth: usize) -> io::Result<()> {
        if let Some(width) = match kind {
            1 => Some(1),
            2 => Some(2),
            3 | 5 => Some(4),
            4 | 6 => Some(8),
            _ => None,
        } {
            return self.take(length.checked_mul(width).ok_or_else(|| broken("長度不對"))?).map(drop);
        }
        (0..length).try_for_each(|_| self.skip(kind, depth + 1))
    }

    fn skip(&mut self, kind: u8, depth: usize) -> io::Result<()> {
        if depth > DEPTH {
            return Err(broken("巢狀太深"));
        }
        match kind {
            7 | 11 | 12 => {
                let length = self.length()?;
                self.skip_items([1, 3, 4][usize::from(kind.saturating_sub(10))], length, depth)
            }
            8 => {
                let length = u16::from_be_bytes(self.fixed()?);
                self.take(length.into()).map(drop)
            }
            9 => {
                let (kind, length) = (self.byte()?, self.length()?);
                if kind == 0 && length > 0 { Err(broken("清單的內容不對")) } else { self.skip_items(kind, length, depth) }
            }
            10 => loop {
                let kind = self.byte()?;
                if kind == 0 {
                    return Ok(());
                }
                self.skip(8, depth)?;
                self.skip(kind, depth + 1)?;
            },
            1..=6 => self.skip_items(kind, 1, depth),
            _ => Err(broken("不認得的類型")),
        }
    }
}

/// 測試用：做出 NBT。
#[cfg(test)]
pub mod make {
    use std::io::Write;

    pub fn name(text: &str) -> Vec<u8> {
        [&(text.len() as u16).to_be_bytes()[..], text.as_bytes()].concat()
    }

    pub fn int(key: &str, value: i32) -> Vec<u8> {
        [&[3][..], &name(key), &value.to_be_bytes()].concat()
    }

    pub fn byte(key: &str, value: i8) -> Vec<u8> {
        [&[1][..], &name(key), &value.to_be_bytes()].concat()
    }

    pub fn long(key: &str, value: i64) -> Vec<u8> {
        [&[4][..], &name(key), &value.to_be_bytes()].concat()
    }

    pub fn text(key: &str, value: &str) -> Vec<u8> {
        [&[8][..], &name(key), &name(value)].concat()
    }

    pub fn map(key: &str, inside: &[Vec<u8>]) -> Vec<u8> {
        [&[10][..], &name(key), &inside.concat(), &[0]].concat()
    }

    pub fn gzip(bytes: &[u8]) -> Vec<u8> {
        let mut out = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
        out.write_all(bytes).unwrap();
        out.finish().unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_found_by_name() {
        let bytes = make::map("", &[make::map("Data", &[make::int("DataVersion", 4671), make::text("名稱", "甲")])]);
        for bytes in [bytes.clone(), make::gzip(&bytes)] {
            let tag = read(&bytes).unwrap();
            assert_eq!(tag.number(&["Data", "DataVersion"]), Some(4671));
            assert_eq!(tag.text(&["Data", "名稱"]), Some("甲"));
            assert_eq!(tag.number(&["Data", "名稱"]), None);
            assert_eq!(tag.get(&["Data", "none", "x"]), None);
        }
    }

    /// 名稱有表情符號的資料包：Java 的寫法不是標準的 UTF-8。
    #[test]
    fn java_writes_some_letters_differently() {
        // 用 JDK 的 `DataOutputStream.writeUTF` 寫「包😀」得到的位元組。
        assert_eq!(java_text(b"\xE5\x8C\x85\xED\xA0\xBD\xED\xB8\x80"), "包😀");
        assert_eq!(java_text("包😀 é\0".as_bytes()), "包😀 é\0");
        assert_eq!(java_text(b"a\xC0\x80\xC3\xA9\xED\xA0\xBD\xED\xB8\x80"), "a\0é😀");
        for bad in [&b"\xFF"[..], b"\xED\xA0", b"\xC0", b"a\x80\xE5", b"\xED\xA0\xBDx"] {
            assert!(java_text(bad).contains('\u{FFFD}'), "{bad:?}");
        }
    }

    /// 很長的清單跳過去，前後的欄位照樣讀得到；裡面壞掉還是看得出來。
    #[test]
    fn long_lists_are_skipped() {
        let item = [make::text("biome", "a"), make::int("x", 1), [&[9][..], &make::name("p"), &[6, 0, 0, 0, 2], &[0; 16]].concat(),
            [&[7][..], &make::name("b"), &[0, 0, 0, 3], &[1; 3]].concat(), [&[12][..], &make::name("l"), &[0, 0, 0, 1], &[1; 8]].concat(),
            make::map("m", &[make::byte("y", 1)]), vec![0]].concat();
        let list = |kind: u8, count: i32, one: &[u8]| [&[9][..], &make::name("清單"), &[kind], &count.to_be_bytes(), &one.repeat(count as usize)].concat();
        let all = |list: Vec<u8>| make::map("", &[make::int("前", 1), list, make::int("後", 2)]);
        for (kind, one) in [(10, &item[..]), (6, &[0; 8]), (8, b"\0\x01a"), (9, &[3, 0, 0, 0, 1, 0, 0, 0, 9]), (11, &[0, 0, 0, 1, 0, 0, 0, 9])] {
            let good = all(list(kind, 120_000, one));
            let tag = read(&good).unwrap();
            assert_eq!((tag.number(&["前"]), tag.get(&["清單"]), tag.number(&["後"])), (Some(1), Some(&Tag::Skipped), Some(2)), "{kind}");
            assert!(read(&good[..good.len() / 2]).is_err(), "{kind}");
        }
        assert!(read(&all(list(13, 3_000, b"x"))).is_err());
        let deep = [&[9u8, 0, 0, 0, 1][..]].concat().repeat(300);
        assert!(read(&all([&[9][..], &make::name("清單"), &[9], &3_000i32.to_be_bytes(), &deep].concat())).is_err());
    }

    /// P6-U5 第 5 條：壞掉、太大、太深的都只是錯誤。
    #[test]
    fn broken_files_are_errors() {
        let deep = [[9u8, 0, 0].repeat(1), [9, 0, 0, 0, 1].repeat(5_000)].concat();
        let deep = [&[10u8, 0, 0][..], &deep].concat();
        let huge_list = [&[10u8, 0, 0, 9, 0, 0, 1][..], &i32::MAX.to_be_bytes()].concat();
        let empty_items = [&[10u8, 0, 0, 9, 0, 0, 0][..], &i32::MAX.to_be_bytes()].concat();
        let negative = [&[10u8, 0, 0, 7, 0, 0][..], &(-1i32).to_be_bytes()].concat();
        for bytes in [&b""[..], b"x", b"\x0a", b"\x0a\0\0", b"\x1f\x8bxx", &deep, &huge_list, &empty_items, &negative] {
            assert!(read(bytes).is_err());
        }
        // 壓縮炸彈：解到上限就停。
        let bomb = make::gzip(&vec![0; 100_000]);
        assert_eq!(read_up_to(&bomb, 1_000).unwrap_err().to_string(), "內容太大");
        let good = make::map("", &[make::map("Data", &[make::int("a", 1), make::text("b", "c"), make::long("d", 5)])]);
        for cut in 0..good.len() {
            assert!(read(&good[..cut]).is_err());
        }
        let mut seed = 1u32;
        for _ in 0..5_000 {
            let mut bytes = good.clone();
            for _ in 0..3 {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                let at = (seed >> 8) as usize % bytes.len();
                bytes[at] = (seed >> 24) as u8;
            }
            let _ = read(&bytes);
        }
    }
}
