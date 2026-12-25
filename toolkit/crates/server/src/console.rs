//! 拆解伺服器主控台的一行。原版和 Fabric 的開頭相同，Paper 不同；後面的句子都一樣。

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

/// 伺服器的種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Core {
    Vanilla,
    Fabric,
    Paper,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Info,
    Warn,
    Error,
}

impl Level {
    fn parse(name: &str) -> Self {
        match name {
            "WARN" => Self::Warn,
            "ERROR" | "FATAL" => Self::Error,
            _ => Self::Info,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Line<'a> {
    pub level: Level,
    /// 去掉時間和等級的內容。
    pub text: &'a str,
}

/// 拆不開時是 `None`，例如錯誤訊息的第二行以後；呼叫的一方照原文顯示。
pub fn parse(core: Core, line: &str) -> Option<Line<'_>> {
    let (head, text) = line.split_once("]: ")?;
    let head = head.strip_prefix('[')?;
    let (time, level) = match core {
        // [12:00:00] [Server thread/INFO]: 內容
        Core::Vanilla | Core::Fabric => {
            let (time, thread) = head.split_once("] [")?;
            // Fabric 的模組可能在中間多寫自己的名稱：[Server thread/INFO] (模組) 內容。
            (time, thread.rsplit_once('/')?.1)
        }
        // [12:00:00 INFO]: 內容
        Core::Paper => head.split_once(' ')?,
    };
    // 開頭只有大寫的等級。不是的話，這個「]: 」在內容裡，可能是玩家打的字。
    if level.is_empty() || !level.bytes().all(|b| b.is_ascii_uppercase()) {
        return None;
    }
    if time.len() != 8 || !time.bytes().all(|b| b.is_ascii_digit() || b == b':') {
        return None;
    }
    // 26.4 起，指令的回覆前面多了「System chat: 」。
    let text = text.strip_prefix("System chat: ").unwrap_or(text);
    Some(Line { level: Level::parse(level), text })
}

/// 這一句是玩家打的字：聊天、`/say`、`/me`，以及 Paper 寫下的「誰打了什麼指令」。
/// 裡面可以是任何內容，不能當成指令的回覆。
pub fn by_player(text: &str) -> bool {
    ["<", "[", "* "].iter().any(|start| text.starts_with(start))
        || text.split_once(' ').is_some_and(|(_, rest)| rest.starts_with("issued server command: "))
}

/// 拿掉終端機的色碼；沒有時不複製。
pub fn plain(line: &str) -> Cow<'_, str> {
    if !line.contains('\u{1b}') {
        return Cow::Borrowed(line);
    }
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find('\u{1b}') {
        out += &rest[..at];
        rest = &rest[at + 1..];
        // ESC [ 參數 結尾的字母。其他的只拿掉 ESC。
        if let Some(code) = rest.strip_prefix('[') {
            rest = match code.find(|c: char| ('@'..='~').contains(&c)) {
                Some(end) => &code[end + 1..],
                None => "",
            };
        }
    }
    Cow::Owned(out + rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(core: Core, line: &str) -> Option<&str> {
        parse(core, line).map(|line| line.text)
    }

    #[test]
    fn each_core_has_its_own_prefix() {
        let vanilla = "[12:34:56] [Server thread/INFO]: a]: b";
        let paper = "[12:34:56 WARN]: a]: b";
        assert_eq!(parse(Core::Vanilla, vanilla), Some(Line { level: Level::Info, text: "a]: b" }));
        assert_eq!(parse(Core::Fabric, vanilla), parse(Core::Vanilla, vanilla));
        assert_eq!(parse(Core::Paper, paper), Some(Line { level: Level::Warn, text: "a]: b" }));
        assert_eq!(parse(Core::Vanilla, paper), None);
        assert_eq!(parse(Core::Paper, vanilla), None);
    }

    #[test]
    fn command_replies_lose_the_extra_words() {
        assert_eq!(text(Core::Vanilla, "[12:34:56] [Server thread/INFO]: System chat: a"), Some("a"));
        // 玩家打的字不會在開頭，所以不會被拿掉。
        let chat = "[12:34:56] [Server thread/INFO]: <Alex> System chat: a";
        assert_eq!(text(Core::Vanilla, chat), Some("<Alex> System chat: a"));
    }

    #[test]
    fn other_lines_are_left_alone() {
        for line in ["", "\tat java.base/x", "[I;1]: x", "[12:34] [a/INFO]: x", "[aa:bb:cc] [a/INFO]: x", "[]: x", "]: "] {
            for core in [Core::Vanilla, Core::Fabric, Core::Paper] {
                assert_eq!(parse(core, line), None, "{line}");
            }
        }
    }

    /// 內容裡的「]: 」是玩家打的，不能當成開頭。
    #[test]
    fn chat_is_not_part_of_the_heading() {
        assert_eq!(parse(Core::Fabric, "[12:00:00] [Server thread/INFO] (Chat) <Alex> 哈]: 要關門了"), None);
        assert_eq!(parse(Core::Paper, "[12:00:00 INFO] <Alex> 哈]: 要關門了"), None);
    }

    #[test]
    fn typed_words_are_told_apart() {
        for text in ["<Alex> a", "[Not Secure] <Alex> a", "[Alex: a]", "* Alex a", "Alex issued server command: /a"] {
            assert!(by_player(text), "{text}");
        }
        for text in ["Alex joined the game", "...a<--[HERE]", "*a"] {
            assert!(!by_player(text), "{text}");
        }
    }

    #[test]
    fn levels() {
        for (name, level) in
            [("INFO", Level::Info), ("WARN", Level::Warn), ("ERROR", Level::Error), ("FATAL", Level::Error)]
        {
            assert_eq!(parse(Core::Paper, &format!("[00:00:00 {name}]: x")).unwrap().level, level);
        }
    }

    #[test]
    fn colours_are_removed() {
        assert_eq!(plain("沒有色碼"), "沒有色碼");
        assert_eq!(plain("\u{1b}[31m紅\u{1b}[0m字\u{1b}[38;5;1m"), "紅字");
        assert_eq!(plain("a\u{1b}[31"), "a");
        assert_eq!(plain("a\u{1b}b\u{1b}"), "ab");
    }
}
