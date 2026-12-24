//! `/give` 的對象：目標選擇器或玩家名稱。
//!
//! 規則照遊戲的 `EntitySelectorParser`：只收會選到玩家的寫法。用 26.1 的解析器逐一對照過
//! （`docs/acceptance/P3/E2E.md`）。不認得的實體種類不檢查，因為附帶的資料沒有實體清單。

use std::collections::HashSet;

use crate::syntax::rules::Target;
use crate::syntax::snbt::{Reader, SnbtError};

const NOT_PLAYERS: &str = "/give 只能給玩家，這樣寫也會選到其他實體。請改用 @a、@p，或加上 type=player。";
const OPTIONS: &str = "name、distance、level、x、y、z、dx、dy、dz、x_rotation、y_rotation、limit、sort、gamemode、\
                       team、type、tag、nbt、scores、advancements、predicate";

/// 檢查整段對象；`at` 是有問題的位置（位元組）。
pub(crate) fn check(selector: &str, target: Target) -> Result<(), SnbtError> {
    // 名稱和字串的跳脫寫法各版本都一樣，只有 `nbt` 要照版本。
    let mut reader = Reader::new(selector, target.modern());
    if !reader.eat('@') {
        let name = string(&mut reader)?;
        end(&reader)?;
        return check_name(&name);
    }
    let kind = reader.next().unwrap_or(' ');
    let mut state = State { players: true, typed: true, not_typed: false, used: HashSet::new(), alone: false };
    match kind {
        'p' | 'a' | 'r' => {}
        's' => (state.typed, state.alone) = (false, true),
        'e' => (state.typed, state.players) = (false, false),
        'n' if target.at_least("1.21") => (state.typed, state.players) = (false, false),
        'n' => return fail(0, "@n 是 1.21 才有的。請改用 @p。"),
        _ => return fail(0, format!("沒有「@{kind}」這種選擇器。請用 @p、@a、@r、@s，或填玩家名稱。")),
    }
    if reader.eat('[') {
        state.options(&mut reader)?;
    }
    end(&reader)?;
    if state.players { Ok(()) } else { fail(0, NOT_PLAYERS) }
}

fn fail<T>(at: usize, message: impl Into<String>) -> Result<T, SnbtError> {
    Err(SnbtError { at, message: message.into() })
}

fn end(reader: &Reader) -> Result<(), SnbtError> {
    if reader.peek().is_some() { reader.error("對象後面有多餘的內容。") } else { Ok(()) }
}

fn check_name(name: &str) -> Result<(), SnbtError> {
    let hex = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_hexdigit());
    if name.len() <= 36 && name.split('-').count() == 5 && name.split('-').all(hex) {
        return fail(0, "/give 不接受 UUID。請填玩家名稱或 @p 這類選擇器。");
    }
    match name.encode_utf16().count() {
        0 => fail(0, "這裡應該是給予的對象。請填 @p 這類選擇器或玩家名稱。"),
        1..=16 => Ok(()),
        length => fail(0, format!("玩家名稱最多 16 個字，這裡有 {length} 個。")),
    }
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+')
}

/// 一個詞，或用引號包住的文字。引號裡只有反斜線和同一種引號可以跳脫。
fn string(reader: &mut Reader) -> Result<String, SnbtError> {
    let start = reader.at;
    let Some(quote @ ('"' | '\'')) = reader.peek() else { return Ok(reader.take_while(is_word).into()) };
    reader.next();
    let mut text = String::new();
    loop {
        match reader.next() {
            Some('\\') => match reader.next() {
                Some(c) if c == '\\' || c == quote => text.push(c),
                _ => return fail(start, "引號裡的反斜線後面只能接反斜線或同一種引號。"),
            },
            Some(c) if c == quote => return Ok(text),
            Some(c) => text.push(c),
            None => return fail(start, "這個引號沒有結尾。"),
        }
    }
}

/// 命名空間 ID；空的和遊戲一樣可以接受。
fn id<'a>(reader: &mut Reader<'a>) -> Result<&'a str, SnbtError> {
    let start = reader.at;
    let id = reader.take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-./:".contains(c));
    if id.matches(':').count() > 1 { fail(start, format!("「{id}」不是正確的 ID。")) } else { Ok(id) }
}

fn digits<'a>(reader: &mut Reader<'a>) -> &'a str {
    let start = reader.at;
    while let Some(c) = reader.peek() {
        // `1..5` 的兩個點是範圍，不是小數點。
        if !(c.is_ascii_digit() || c == '-' || c == '.' && !reader.src[reader.at + 1..].starts_with('.')) {
            break;
        }
        reader.next();
    }
    &reader.src[start..reader.at]
}

/// `5`、`1..`、`..5`、`1..5`。
struct Range {
    whole: bool,
    /// 不能是負的，兩邊的大小也要對。角度沒有這個限制。
    positive: bool,
    ordered: bool,
}

const COUNT: Range = Range { whole: true, positive: true, ordered: true };
const LENGTH: Range = Range { whole: false, positive: true, ordered: true };
const SCORE: Range = Range { whole: true, positive: false, ordered: true };
const ANGLE: Range = Range { whole: false, positive: false, ordered: false };

fn bound(reader: &mut Reader, rule: &Range) -> Result<Option<f64>, SnbtError> {
    let start = reader.at;
    let text = digits(reader);
    if text.is_empty() {
        return Ok(None);
    }
    let number = if rule.whole { text.parse::<i32>().ok().map(f64::from) } else { text.parse().ok() };
    match number {
        Some(number) => Ok(Some(number)),
        None => fail(start, format!("「{text}」不是正確的{}。", if rule.whole { "整數" } else { "數字" })),
    }
}

fn range(reader: &mut Reader, rule: &Range) -> Result<(), SnbtError> {
    let start = reader.at;
    let low = bound(reader, rule)?;
    let high = if reader.src[reader.at..].starts_with("..") {
        reader.at += 2;
        bound(reader, rule)?
    } else {
        low
    };
    match (low, high) {
        (None, None) => fail(start, "這裡要填數字或範圍，例如 5、1..5、..5。"),
        (Some(low), Some(high)) if rule.ordered && low > high => fail(start, "範圍的前面不能比後面大。"),
        _ if rule.positive && low.into_iter().chain(high).any(|v| v < 0.0) => fail(start, "這裡不能是負數。"),
        _ => Ok(()),
    }
}

struct State {
    /// 只會選到玩家。
    players: bool,
    /// 已經限定種類，不能再寫 `type`。
    typed: bool,
    /// 寫過 `type=!…`，後面只能再排除。
    not_typed: bool,
    /// 寫過的選項；排除的寫法記成 `!name`。
    used: HashSet<String>,
    /// `@s` 只有一個，不能用 `limit`、`sort`。
    alone: bool,
}

impl State {
    fn options(&mut self, reader: &mut Reader) -> Result<(), SnbtError> {
        reader.skip_space();
        while !reader.eat(']') {
            reader.skip_space();
            let start = reader.at;
            let name = string(reader)?;
            reader.skip_space();
            if reader.peek().is_none() {
                return fail(0, "選擇器的括號沒有結尾，少了「]」。");
            }
            if !OPTIONS.split('、').any(|known| known == name) {
                return fail(start, format!("選擇器沒有「{name}」這個選項。可以用的有 {OPTIONS}。"));
            }
            if !reader.eat('=') {
                return fail(start, format!("選項「{name}」後面要接「=」和內容。"));
            }
            reader.skip_space();
            self.value(reader, &name, start)?;
            reader.skip_space();
            if !reader.eat(',') && reader.peek() != Some(']') {
                return match reader.peek() {
                    None => fail(0, "選擇器的括號沒有結尾，少了「]」。"),
                    Some(c) => reader.error(format!("「{name}」的內容後面應該是「,」或「]」，卻是「{c}」。")),
                };
            }
        }
        Ok(())
    }

    /// 只能寫一次的選項。
    fn once(&mut self, name: &str, start: usize) -> Result<(), SnbtError> {
        if self.used.insert(name.into()) { Ok(()) } else { fail(start, format!("選項「{name}」重複了。")) }
    }

    /// 排除的寫法可以有好幾個；指定的只能有一個，也不能和排除一起用。
    fn exclusive(&mut self, name: &str, not: bool, start: usize) -> Result<(), SnbtError> {
        let excluded = format!("!{name}");
        if self.used.contains(name) || !not && self.used.contains(&excluded) {
            return fail(start, format!("選項「{name}」重複了。只有「{name}=!…」可以寫好幾個。"));
        }
        self.used.insert(if not { excluded } else { name.into() });
        Ok(())
    }

    fn value(&mut self, reader: &mut Reader, name: &str, start: usize) -> Result<(), SnbtError> {
        if self.alone && matches!(name, "limit" | "sort") {
            return fail(start, format!("@s 只有一個人，不能用「{name}」。"));
        }
        let at = reader.at;
        match name {
            "limit" => {
                self.once(name, start)?;
                let text = reader.take_while(|c| c.is_ascii_digit() || matches!(c, '-' | '.'));
                match text.parse::<i32>() {
                    Ok(1..) => Ok(()),
                    _ => fail(at, "limit 要是 1 以上的整數。"),
                }
            }
            "sort" => {
                self.once(name, start)?;
                match reader.take_while(is_word) {
                    "nearest" | "furthest" | "random" | "arbitrary" => Ok(()),
                    _ => fail(at, "sort 要是 nearest、furthest、random 或 arbitrary。"),
                }
            }
            "distance" | "level" | "x_rotation" | "y_rotation" => {
                self.once(name, start)?;
                self.players |= name == "level";
                let rule = match name {
                    "distance" => LENGTH,
                    "level" => COUNT,
                    _ => ANGLE,
                };
                range(reader, &rule)
            }
            "x" | "y" | "z" | "dx" | "dy" | "dz" => {
                self.once(name, start)?;
                let text = reader.take_while(|c| c.is_ascii_digit() || matches!(c, '-' | '.'));
                let valid = text.parse::<f64>().is_ok();
                if valid { Ok(()) } else { fail(at, format!("{name} 要是數字，不能用 ~ 或 ^。")) }
            }
            "scores" => {
                self.once(name, start)?;
                entries(reader, &|reader| range(reader, &SCORE))
            }
            "advancements" => {
                self.once(name, start)?;
                entries(reader, &|reader| {
                    if reader.peek() == Some('{') { entries(reader, &truth) } else { truth(reader) }
                })
            }
            _ => self.invertible(reader, name, start),
        }
    }

    /// 可以在前面加「!」排除的選項。
    fn invertible(&mut self, reader: &mut Reader, name: &str, start: usize) -> Result<(), SnbtError> {
        let not = reader.eat('!');
        reader.skip_space();
        let at = reader.at;
        match name {
            "name" => {
                self.exclusive(name, not, start)?;
                string(reader).map(|_| ())
            }
            "gamemode" => {
                self.exclusive(name, not, start)?;
                self.players = true;
                match reader.take_while(is_word) {
                    "survival" | "creative" | "adventure" | "spectator" => Ok(()),
                    _ => fail(at, "gamemode 要是 survival、creative、adventure 或 spectator。"),
                }
            }
            "team" => {
                if !not {
                    self.once(name, start)?;
                } else if self.used.contains(name) {
                    return fail(start, "選項「team」重複了。");
                }
                reader.take_while(is_word);
                Ok(())
            }
            "type" => {
                if self.typed {
                    return fail(start, "這裡不能再寫 type：這個選擇器已經限定種類了。");
                }
                if self.not_typed && !not {
                    return fail(start, "寫過 type=!… 之後，只能再排除其他種類。");
                }
                self.not_typed |= not;
                let tag = reader.eat('#');
                let kind = id(reader)?;
                if kind.is_empty() {
                    return fail(at, "type 要是實體的 ID，例如 player。");
                }
                if !tag && !not {
                    self.typed = true;
                    self.players |= matches!(kind, "player" | "minecraft:player" | ":player");
                }
                Ok(())
            }
            "tag" => {
                reader.take_while(is_word);
                Ok(())
            }
            "nbt" => match reader.value()?.entries() {
                Some(_) => Ok(()),
                None => fail(at, "nbt 要用大括號 {…}。"),
            },
            _ => id(reader).map(|_| ()),
        }
    }
}

fn truth(reader: &mut Reader) -> Result<(), SnbtError> {
    let at = reader.at;
    match string(reader)?.as_str() {
        "true" | "false" => Ok(()),
        _ => fail(at, "這裡要填 true 或 false。"),
    }
}

/// `{名稱=內容,…}`。
fn entries(reader: &mut Reader, value: &dyn Fn(&mut Reader) -> Result<(), SnbtError>) -> Result<(), SnbtError> {
    if !reader.eat('{') {
        return reader.error("這裡要用大括號，例如 {名稱=1}。");
    }
    reader.skip_space();
    while !reader.eat('}') {
        reader.skip_space();
        // 計分板是一個詞，進度是 ID；兩邊的字元合起來收。
        reader.take_while(|c| is_word(c) || matches!(c, ':' | '/'));
        reader.skip_space();
        if !reader.eat('=') {
            return reader.error("名稱後面要接「=」。");
        }
        reader.skip_space();
        value(reader)?;
        reader.skip_space();
        if !reader.eat(',') && reader.peek() != Some('}') {
            return reader.error("大括號裡的項目要用「,」分開，最後加上「}」。");
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "selector_tests.rs"]
mod tests;
