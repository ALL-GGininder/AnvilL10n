//! 用遊戲語言檔（`en_us.json`）的句子比對主控台的內容。
//!
//! 句子隨版本改變，所以從那個版本的 jar 讀，程式裡只寫鍵。比對一定要整句相符，
//! 玩家才不能用聊天假裝成系統訊息。

use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Text(String),
    /// 第幾個參數，從 0 開始。
    Arg(usize),
}

/// 一個句子，例如 `%s was slain by %s`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Phrase {
    parts: Vec<Part>,
    args: usize,
}

impl Phrase {
    pub fn new(template: &str) -> Self {
        let mut parts = Vec::new();
        let mut text = String::new();
        let (mut next, mut args) = (0, 0);
        let mut rest = template;
        while let Some(at) = rest.find('%') {
            text += &rest[..at];
            rest = &rest[at + 1..];
            if let Some(after) = rest.strip_prefix('%') {
                text.push('%');
                rest = after;
                continue;
            }
            let Some((index, after)) = argument(rest, &mut next) else {
                text.push('%');
                continue;
            };
            if !text.is_empty() {
                parts.push(Part::Text(std::mem::take(&mut text)));
            }
            parts.push(Part::Arg(index));
            args = args.max(index + 1);
            rest = after;
        }
        text += rest;
        if !text.is_empty() {
            parts.push(Part::Text(text));
        }
        Self { parts, args }
    }

    /// 固定的字有多少，參數有幾個。越大的越具體：「用魔法」要比「用 <武器>」先試。
    pub fn weight(&self) -> (usize, usize) {
        let fixed = |part: &Part| if let Part::Text(text) = part { text.len() } else { 0 };
        (self.parts.iter().map(fixed).sum(), self.args)
    }

    /// 第一個就是第一個參數，前面沒有別的字。
    pub fn starts_with_first(&self) -> bool {
        self.parts.first() == Some(&Part::Arg(0))
    }

    /// 整句相符時，依編號傳回參數。句子沒有用到的編號是空字串。
    pub fn read<'a>(&self, text: &'a str) -> Option<Vec<&'a str>> {
        let mut found = vec![None; self.args];
        fill(&self.parts, text, &mut found)
            .then(|| found.into_iter().map(Option::unwrap_or_default).collect())
    }
}

/// 把參數填進句子，例如中文語言檔的 `%1$s 被 %2$s 殺死了`。沒有給的參數留空。
pub fn fill_in(template: &str, args: &[String]) -> String {
    let phrase = Phrase::new(template);
    let value = |part: &Part| match part {
        Part::Text(text) => text.clone(),
        Part::Arg(index) => args.get(*index).cloned().unwrap_or_default(),
    };
    phrase.parts.iter().map(value).collect()
}

/// `%s`、`%d` 或 `%2$s` 去掉 `%` 之後的部分；不是參數時是 `None`。
fn argument<'a>(rest: &'a str, next: &mut usize) -> Option<(usize, &'a str)> {
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let (index, rest) = match rest[..digits].parse::<usize>() {
        Ok(number) => (number.checked_sub(1).filter(|index| *index < 16)?, rest[digits..].strip_prefix('$')?),
        Err(_) => (*next, rest),
    };
    let after = rest.strip_prefix(['s', 'd'])?;
    if digits == 0 {
        *next += 1;
    }
    Some((index, after))
}

/// 參數取最短的；後面對不起來才往後找。同一個參數出現兩次時，內容要相同。
fn fill<'a>(parts: &[Part], text: &'a str, found: &mut Vec<Option<&'a str>>) -> bool {
    match parts {
        [] => text.is_empty(),
        [Part::Text(head), rest @ ..] => text.strip_prefix(head.as_str()).is_some_and(|text| fill(rest, text, found)),
        [Part::Arg(index), rest @ ..] => {
            if let Some(value) = found[*index] {
                return text.strip_prefix(value).is_some_and(|text| fill(rest, text, found));
            }
            let mut ends: Box<dyn Iterator<Item = usize>> = match rest.first() {
                None => Box::new(std::iter::once(text.len())),
                Some(Part::Text(next)) => Box::new(text.match_indices(next.as_str()).map(|(at, _)| at)),
                Some(Part::Arg(_)) => Box::new(text.char_indices().map(|(at, _)| at).chain([text.len()])),
            };
            let matched = ends.any(|end| {
                // 參數不會是空的，否則「 joined the game」也會被當成有人加入。
                // 只有句尾的可以：沒有人在線上時，`list` 的名單就是空的。
                if end == 0 && !rest.is_empty() {
                    return false;
                }
                found[*index] = Some(&text[..end]);
                fill(rest, &text[end..], found) || {
                    found[*index] = None;
                    false
                }
            });
            matched
        }
    }
}

/// 一個版本的全部句子。
#[derive(Debug, Default)]
pub struct Phrases(HashMap<String, Phrase>);

impl Phrases {
    /// `lang` 是 `en_us.json` 的內容；只留 `keep` 傳回 `true` 的鍵。
    pub fn read(lang: &[u8], keep: impl Fn(&str) -> bool) -> serde_json::Result<Self> {
        let all: HashMap<String, String> = serde_json::from_slice(lang)?;
        Ok(Self(all.into_iter().filter(|(key, _)| keep(key)).map(|(key, text)| (key, Phrase::new(&text))).collect()))
    }

    /// 主控台的這一句是不是 `key`；是的話傳回參數。
    pub fn is<'a>(&self, key: &str, text: &'a str) -> Option<Vec<&'a str>> {
        self.0.get(key)?.read(text)
    }

    /// 這一句是不是「[名稱: 做了什麼]」（`frame`，兩個參數），而且做的是 `key`、名稱符合 `who`。
    /// 不用一般的比對：內容可以很長，又有很多「: 」和「]」，每一種組合都試的話會卡住很久。
    pub fn framed(&self, frame: &str, key: &str, text: &str, who: impl Fn(&str) -> bool) -> bool {
        let (Some(frame), Some(phrase)) = (self.0.get(frame), self.0.get(key)) else { return false };
        let [Part::Text(head), Part::Arg(0), Part::Text(middle), Part::Arg(1), Part::Text(tail)] = frame.parts.as_slice() else {
            return false;
        };
        let Some(inner) = text.strip_prefix(head.as_str()).and_then(|text| text.strip_suffix(tail.as_str())) else { return false };
        inner.match_indices(middle.as_str()).any(|(at, _)| at > 0 && phrase.read(&inner[at + middle.len()..]).is_some() && who(&inner[..at]))
    }

    /// 沒有參數的句子原文。
    pub fn text(&self, key: &str) -> Option<&str> {
        match self.0.get(key)?.parts.as_slice() {
            [Part::Text(text)] => Some(text),
            _ => None,
        }
    }

    pub fn has(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Phrase)> {
        self.0.iter().map(|(key, phrase)| (key.as_str(), phrase))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read<'a>(template: &str, text: &'a str) -> Option<Vec<&'a str>> {
        Phrase::new(template).read(text)
    }

    #[test]
    fn whole_sentences_only() {
        assert_eq!(read("Saved it", "Saved it"), Some(vec![]));
        assert_eq!(read("Saved it", "Saved it!"), None);
        assert_eq!(read("%s came in", "Alex came in"), Some(vec!["Alex"]));
        assert_eq!(read("%s came in", " came in"), None);
        assert_eq!(read("%s online: %s", "0 online: "), Some(vec!["0", ""]));
        assert_eq!(read("%s came in", "<Alex> Bob came in later"), None);
    }

    #[test]
    fn arguments_keep_their_numbers() {
        assert_eq!(read("%2$s hit %1$s", "甲 hit 乙"), Some(vec!["乙", "甲"]));
        assert_eq!(read("%s hit %s with %s", "a hit b with c with d"), Some(vec!["a", "b", "c with d"]));
        assert_eq!(read("%s: %d%%", "a: 50%"), Some(vec!["a", "50"]));
        assert_eq!(read("%1$s and %1$s", "a and a"), Some(vec!["a"]));
        assert_eq!(read("%1$s and %1$s", "a and b"), None);
        assert_eq!(read("%3$s", "x"), Some(vec!["", "", "x"]));
        assert_eq!(read("%s%s", "ab"), Some(vec!["a", "b"]));
    }

    #[test]
    fn sentences_can_be_filled_in() {
        let args = ["甲".to_owned(), "乙".to_owned()];
        assert_eq!(fill_in("%2$s 打倒了 %1$s，100%%", &args), "乙 打倒了 甲，100%");
        assert_eq!(fill_in("%s 和 %s 和 %s", &args), "甲 和 乙 和 ");
    }

    /// 後面對不起來時要往後找，不能停在第一個。
    #[test]
    fn a_name_can_contain_the_next_words() {
        assert_eq!(read("%s hit %s!", "a hit b hit c!"), Some(vec!["a", "b hit c"]));
        assert_eq!(read("[%s] ok", "[a] ok] ok"), Some(vec!["a] ok"]));
    }

    #[test]
    fn what_an_operator_did_is_recognised() {
        let lang = br#"{"frame":"[%s: %s]","stop":"Stopping","idle":"Now %s minutes","odd":"%s"}"#;
        let phrases = Phrases::read(lang, |_| true).unwrap();
        let is = |key: &str, text: &str| phrases.framed("frame", key, text, |who| !who.contains('<'));
        assert!(is("stop", "[Alex: Stopping]") && is("stop", "[a: b: Stopping]") && is("idle", "[Alex: Now 5 minutes]"));
        for other in ["Stopping", "[Alex: Stopping", "Alex: Stopping]", "[Alex: Stopping]]", "[Alex: Stopping] x", "[<Alex>: Stopping]", "[: Stopping]", "[]", "["] {
            assert!(!is("stop", other), "{other}");
        }
        assert!(!phrases.framed("odd", "stop", "[Alex: Stopping]", |_| true) && !phrases.framed("none", "stop", "[Alex: Stopping]", |_| true));
        // 指令方塊最長可以寫 32,500 個字。
        let long = format!("[a{}{}", ": a".repeat(8_000), "]".repeat(8_000));
        let begin = std::time::Instant::now();
        assert!(!is("stop", &long));
        assert!(begin.elapsed().as_millis() < 500, "{:?}", begin.elapsed());
    }

    #[test]
    fn strange_templates_do_not_panic() {
        for template in ["%", "%%", "%0$s", "%99999999999999999999$s", "100% sure", "%1$", "%x", "甲%"] {
            let phrase = Phrase::new(template);
            phrase.read("");
            phrase.read(template);
        }
        assert_eq!(read("100% sure", "100% sure"), Some(vec![]));
    }

    #[test]
    fn only_the_wanted_keys_are_kept() {
        let phrases = Phrases::read(br#"{"a.b":"%s in","c.d":"x"}"#, |key| key.starts_with("a.")).unwrap();
        assert!(phrases.has("a.b") && !phrases.has("c.d"));
        assert_eq!(phrases.is("a.b", "Alex in"), Some(vec!["Alex"]));
        assert_eq!(phrases.is("c.d", "x"), None);
        assert_eq!(phrases.iter().count(), 1);
        assert!(Phrases::read(b"[]", |_| true).is_err());
    }
}
