//! 讀寫 `server.properties`。只改動過的那幾行，其他內容、順序和註解都原樣保留。
//!
//! 格式是 Java 的 `Properties`：`\:`、`\u4e2d` 這類跳脫、行尾的 `\` 接下一行。
//! 遊戲寫出的是 UTF-8；讀不懂時當成 ISO-8859-1，和遊戲相同。

use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Line {
    /// 原文，含續行與換行。
    raw: String,
    /// 註解和空行沒有。
    pair: Option<(String, String)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Properties(Vec<Line>);

impl Properties {
    pub fn parse(bytes: &[u8]) -> Self {
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
        let text = match std::str::from_utf8(bytes) {
            Ok(text) => text.to_owned(),
            Err(_) => bytes.iter().map(|b| char::from(*b)).collect(),
        };
        let mut lines = Vec::new();
        let mut rest = text.as_str();
        while !rest.is_empty() {
            let (mut raw, mut logical, mut first) = (String::new(), String::new(), true);
            loop {
                let (line, after) = split_line(rest);
                rest = after;
                raw += line;
                let body = line.trim_end_matches(['\r', '\n']);
                let body = body.trim_start_matches([' ', '\t', '\u{c}']);
                let comment = first && (body.is_empty() || body.starts_with(['#', '!']));
                // 結尾是單數個反斜線時，接著下一行。註解沒有續行。
                let slashes = body.len() - body.trim_end_matches('\\').len();
                if comment || slashes % 2 == 0 || rest.is_empty() {
                    logical += if !comment && slashes % 2 == 1 { &body[..body.len() - 1] } else { body };
                    break;
                }
                logical += &body[..body.len() - 1];
                first = false;
            }
            // 續行接起來的內容可以用 `#` 開頭，第一行就是註解的才不算。
            let comment = first && logical.starts_with(['#', '!']);
            let pair = (!logical.is_empty() && !comment).then(|| split_pair(&logical));
            lines.push(Line { raw, pair });
        }
        Self(lines)
    }

    /// 同一個鍵出現兩次時，後面的算數，和 Java 相同。
    pub fn get(&self, key: &str) -> Option<&str> {
        self.iter().filter(|(name, _)| *name == key).last().map(|(_, value)| value)
    }

    fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().filter_map(|line| line.pair.as_ref()).map(|(key, value)| (key.as_str(), value.as_str()))
    }

    pub fn all(&self) -> BTreeMap<String, String> {
        self.iter().map(|(key, value)| (key.into(), value.into())).collect()
    }

    /// 值相同時什麼都不改；沒有這個鍵時加在最後。
    pub fn set(&mut self, key: &str, value: &str) {
        if self.get(key) == Some(value) {
            return;
        }
        let end = if self.0.iter().any(|line| line.raw.ends_with("\r\n")) { "\r\n" } else { "\n" };
        let line = Line {
            raw: format!("{}={}{end}", escape(key, true), escape(value, false)),
            pair: Some((key.into(), value.into())),
        };
        let same = |line: &Line| line.pair.as_ref().is_some_and(|(name, _)| name == key);
        match self.0.iter().rposition(same) {
            Some(at) => self.0[at] = line,
            None => {
                if let Some(last) = self.0.last_mut()
                    && !last.raw.ends_with('\n')
                {
                    last.raw += end;
                }
                // 最後一行用 `\` 接下一行：多空一行，新的設定才不會變成它的內容。
                if let Some(last) = self.0.last_mut()
                    && last.pair.is_some()
                    && last.raw.trim_end_matches(['\r', '\n']).ends_with('\\')
                    && Self::parse(format!("{}x", last.raw).as_bytes()).0.len() == 1
                {
                    last.raw += end;
                }
                self.0.push(line);
            }
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        self.0.iter().map(|line| line.raw.as_str()).collect::<String>().into_bytes()
    }
}

/// 第一行（含換行）和剩下的。`\r`、`\n`、`\r\n` 都算換行。
fn split_line(text: &str) -> (&str, &str) {
    let Some(at) = text.find(['\r', '\n']) else { return (text, "") };
    let end = if text[at..].starts_with("\r\n") { at + 2 } else { at + 1 };
    text.split_at(end)
}

fn split_pair(line: &str) -> (String, String) {
    let mut escaped = false;
    let end = line.char_indices().find(|(_, c)| {
        let stop = !escaped && matches!(c, '=' | ':' | ' ' | '\t' | '\u{c}');
        escaped = !escaped && *c == '\\';
        stop
    });
    let Some((end, _)) = end else { return (unescape(line), String::new()) };
    let blank = [' ', '\t', '\u{c}'];
    let rest = line[end..].trim_start_matches(blank);
    let rest = rest.strip_prefix(['=', ':']).map_or(rest, |rest| rest.trim_start_matches(blank));
    (unescape(&line[..end]), unescape(rest))
}

fn unescape(text: &str) -> String {
    // 先轉成 UTF-16：表情符號會寫成兩個 \u。
    let mut out: Vec<u16> = Vec::with_capacity(text.len());
    let mut chars = text.chars();
    let mut buffer = [0; 2];
    while let Some(c) = chars.next() {
        let c = if c == '\\' {
            match chars.next() {
                Some('t') => '\t',
                Some('n') => '\n',
                Some('r') => '\r',
                Some('f') => '\u{c}',
                Some('u') => {
                    let digits: String = chars.clone().take(4).collect();
                    match u16::from_str_radix(&digits, 16) {
                        Ok(unit) if digits.len() == 4 && !digits.starts_with('+') => {
                            chars.by_ref().take(4).for_each(drop);
                            out.push(unit);
                            continue;
                        }
                        // 寫錯的跳脫，Java 會整個檔案讀不了；這裡照原文留著。
                        _ => 'u',
                    }
                }
                Some(other) => other,
                None => break,
            }
        } else {
            c
        };
        out.extend_from_slice(c.encode_utf16(&mut buffer));
    }
    String::from_utf16_lossy(&out)
}

/// 和 Java 寫出的相同；中文不用跳脫。
fn escape(text: &str, key: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for (at, c) in text.char_indices() {
        match c {
            '\t' => out += "\\t",
            '\n' => out += "\\n",
            '\r' => out += "\\r",
            '\u{c}' => out += "\\f",
            ' ' if key || at == 0 => out += "\\ ",
            '\\' | '=' | ':' | '#' | '!' => out.extend(['\\', c]),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const OFFICIAL: &str = "#Minecraft server properties\r\n#Thu Dec 25 00:00:00 CST 2026\r\nlevel-type=minecraft\\:normal\r\nmotd=\\u00A7a\\u4f60\\u597d \\uD83D\\uDE00\r\nserver-port=25565\r\nlevel-seed=\r\n";

    #[test]
    fn reads_what_the_game_writes() {
        let all = Properties::parse(OFFICIAL.as_bytes());
        assert_eq!(all.get("level-type"), Some("minecraft:normal"));
        assert_eq!(all.get("motd"), Some("§a你好 😀"));
        assert_eq!(all.get("level-seed"), Some(""));
        assert_eq!(all.get("none"), None);
        assert_eq!(all.to_bytes(), OFFICIAL.as_bytes());
    }

    #[test]
    fn unusual_ways_to_write_it() {
        let text = "a:1\n b = 2 \n c 3\n! 註解\\\nd=4\\\n   5\ne\\=f=6\n\n#x\\\ng=\\\\\nh\ni=7\ni=8";
        let all = Properties::parse(text.as_bytes());
        let expected =
            [("a", "1"), ("b", "2 "), ("c", "3"), ("d", "45"), ("e=f", "6"), ("g", "\\"), ("h", ""), ("i", "8")];
        assert_eq!(all.all(), expected.map(|(k, v)| (k.to_owned(), v.to_owned())).into());
        assert_eq!(all.to_bytes(), text.as_bytes());
        for text in ["", "\\", "\\\n", "\\\n\\\n", "=", "a=\\u12", "a=\\uzzzz", "a\\", "\r\r\n\n"] {
            let all = Properties::parse(text.as_bytes());
            assert_eq!(all.to_bytes(), text.as_bytes(), "{text:?}");
        }
    }

    /// P6-U2 第 2 條。
    #[test]
    fn old_encodings_are_readable() {
        assert_eq!(Properties::parse(b"motd=caf\xe9\n").get("motd"), Some("café"));
        assert_eq!(Properties::parse("\u{feff}motd=甲\r\n".as_bytes()).get("motd"), Some("甲"));
    }

    #[test]
    fn only_the_changed_line_is_rewritten() {
        let mut all = Properties::parse(OFFICIAL.as_bytes());
        all.set("server-port", "25565");
        assert_eq!(all.to_bytes(), OFFICIAL.as_bytes(), "值相同時不動");
        all.set("server-port", "25570");
        all.set("新的 鍵", " a=b:c\\");
        let text = String::from_utf8(all.to_bytes()).unwrap();
        assert_eq!(text, OFFICIAL.replace("25565", "25570") + "新的\\ 鍵=\\ a\\=b\\:c\\\\\r\n");
        let again = Properties::parse(text.as_bytes());
        assert_eq!(again.get("新的 鍵"), Some(" a=b:c\\"));
        // 結尾沒有換行時，新的一行不能接在同一行。
        let mut all = Properties::parse(b"a=1");
        all.set("b", "2");
        assert_eq!(all.to_bytes(), b"a=1\nb=2\n");
    }

    /// 最後一行用 `\` 結尾時，後面加的設定不能變成它的內容。
    #[test]
    fn a_setting_added_after_an_open_line_is_its_own() {
        for text in ["motd=a\\", "motd=a\\\n", "motd=a\\\r\n", "motd=a\\\n  b\\", "motd=a\\\\", "# a\\", "motd=a\\\n\n"] {
            let mut all = Properties::parse(text.as_bytes());
            let mut expected = all.all();
            all.set("server-port", "25570");
            expected.insert("server-port".into(), "25570".into());
            let bytes = all.to_bytes();
            assert_eq!(Properties::parse(&bytes).all(), expected, "{text:?}");
            assert!(bytes.starts_with(text.as_bytes()), "{text:?}");
        }
    }

    /// P6-U2 第 1 條：隨機的內容，改一個欄位時其他的都相同。
    #[test]
    fn random_values_survive() {
        let mut seed = 20_261_225u64;
        let mut next = move |limit: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % limit
        };
        let letters: Vec<char> = "ab=:#! \\\t\n\r\u{c}中😀§é\"'u0".chars().collect();
        for _ in 0..2_000 {
            let mut all = Properties::parse(b"# head\n");
            let mut expected = BTreeMap::new();
            for at in 0..6 {
                let mut word = |length: usize| (0..length).map(|_| letters[next(letters.len())]).collect::<String>();
                let (key, value) = (format!("k{at}{}", word(3)), word(8));
                all.set(&key, &value);
                expected.insert(key, value);
            }
            let mut read = Properties::parse(&all.to_bytes());
            assert_eq!(read.all(), expected);
            let key = expected.keys().next().unwrap().clone();
            read.set(&key, "changed");
            expected.insert(key, "changed".into());
            assert_eq!(Properties::parse(&read.to_bytes()).all(), expected);
        }
    }
}
