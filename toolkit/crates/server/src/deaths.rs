//! 死亡紀錄（計畫 6.9）：用那個版本的 `death.*` 句子比對主控台，再查死亡的座標。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::console::by_player;
use crate::folder::Folder;
use crate::phrases::{Phrase, Phrases};

/// `deaths.jsonl` 的一筆。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Death {
    pub time: u64,
    pub player: String,
    /// 語言檔的鍵，例如 `death.attack.fall`；有中文語言檔時用它顯示中文。
    pub key: String,
    /// 句子的參數：玩家、兇手、武器。
    pub args: Vec<String>,
    /// 主控台的原文。
    pub text: String,
    /// 查不到就沒有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    /// 例如 `minecraft:the_nether`。
    pub dimension: String,
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

pub fn file(folder: &Folder) -> PathBuf {
    folder.path().join("deaths.jsonl")
}

/// 全部的死亡句子，字比較多的在前：「被 A 用 B 殺死」也符合「被 A 殺死」，要先試前者。
pub struct Sentences(Vec<(String, Phrase)>);

impl Sentences {
    pub fn new(phrases: &Phrases) -> Self {
        let mut all: Vec<(String, Phrase)> = phrases
            .iter()
            // `death.attack.message_too_long` 等是給畫面用的，不是一種死法。
            .filter(|(key, _)| (key.starts_with("death.attack.") || key.starts_with("death.fell.")) && !key.ends_with("message_too_long"))
            // 沒有參數的是超連結的文字，例如 `badRespawnPoint.link`。
            .filter(|(_, phrase)| phrase.weight().1 > 0)
            .map(|(key, phrase)| (key.to_owned(), phrase.clone()))
            .collect();
        all.sort_by(|(a, one), (b, two)| two.weight().cmp(&one.weight()).then_with(|| a.cmp(b)));
        Self(all)
    }

    /// 這一句是不是線上某位玩家的死亡訊息。
    pub fn read(&self, text: &str, online: &[String]) -> Option<(String, Vec<String>)> {
        // 大多數的行沒有玩家的名稱，不必全部試過。
        if !online.iter().any(|name| text.contains(name.as_str())) {
            return None;
        }
        // 26.4 起有些句子是兇手在前面。這時開頭可以是任何字，所以要擋下聊天（`<`、`[`、`* `），
        // 以及有名字的生物死亡時伺服器自己寫的紀錄。
        let others = by_player(text) || ["Named entity ", "Villager "].iter().any(|start| text.starts_with(start));
        let find = |who: &dyn Fn(&str) -> Option<String>| {
            self.0.iter().filter(|(_, phrase)| !others || phrase.starts_with_first()).find_map(|(key, phrase)| {
                let args = phrase.read(text)?;
                let player = who(args.first()?)?;
                Some((
                    key.clone(),
                    std::iter::once(player).chain(args.into_iter().skip(1).map(str::to_owned)).collect(),
                ))
            })
        };
        let exact = |shown: &str| online.iter().find(|name| *name == shown).cloned();
        find(&exact).or_else(|| find(&|shown| in_team(shown, online)))
    }
}

/// 隊伍可以在名稱前後加字，例如「[紅] Alex」。傳回是線上的哪一位。
/// 聊天和 `/say` 也會有「誰」和「說了什麼」，所以有 `<`、前面是別人的名稱時不算。
pub(crate) fn in_team(shown: &str, online: &[String]) -> Option<String> {
    // 手機版玩家的名稱用「.」開頭。沒有這種玩家時，旁邊的句點是隊伍加的。
    let dotted = online.iter().any(|name| name.starts_with('.'));
    let part = |c: char| c.is_ascii_alphanumeric() || c == '_' || (dotted && c == '.');
    if shown.starts_with("* ")
        || shown.contains(" issued server command: ")
        || shown.starts_with("Named entity ")
        || shown.starts_with("Villager ")
        || shown.contains(['<', '>'])
    {
        return None;
    }
    let names: Vec<&str> = shown.split(|c| !part(c)).filter(|word| !word.is_empty()).collect();
    let mut found = online.iter().filter(|name| names.contains(&name.as_str()));
    let speaker = ["[Not Secure]", "[Server]", "[Rcon]", "[@]"].iter().any(|start| shown.starts_with(start));
    let only = found.next().filter(|name| names.iter().filter(|word| *word == name).count() == 1)?;
    (found.next().is_none() && !speaker).then(|| only.clone())
}

/// 從 `data get entity … LastDeathLocation` 的回覆讀出座標：
/// `{pos: [I; 1, 64, -3], dimension: "minecraft:overworld"}`，欄位的順序不一定。
pub fn place(snbt: &str) -> Option<Place> {
    let after = |key: &str| {
        let at = snbt.find(&format!("{key}:")).or_else(|| snbt.find(&format!("\"{key}\":")))?;
        snbt[at..].split_once(':').map(|(_, rest)| rest.trim_start())
    };
    let numbers = after("pos")?.strip_prefix("[I;")?.split_once(']')?.0;
    let numbers: Vec<i32> = numbers.split(',').map(|text| text.trim().parse().ok()).collect::<Option<_>>()?;
    let [x, y, z] = numbers[..].try_into().ok()?;
    let dimension = after("dimension")?.strip_prefix('"')?.split_once('"')?.0;
    let known = dimension.len() <= 200 && dimension.chars().all(|c| c.is_ascii_alphanumeric() || "_:./-".contains(c));
    known.then(|| Place { dimension: dimension.into(), x, y, z })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn online(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn the_longest_sentence_wins() {
        let lang = r#"{"death.attack.mob":"%1$s was slain by %2$s","death.attack.mob.item":"%1$s was slain by %2$s using %3$s",
            "death.attack.fall":"%1$s hit the ground too hard","death.attack.hot":"%2$s showed %1$s the floor","death.attack.message_too_long":"Actually, message was too long: %s"}"#;
        let all = Sentences::new(&Phrases::read(lang.as_bytes(), |_| true).unwrap());
        let read = |text: &str| all.read(text, &online(&["Alex", "Al"]));
        assert_eq!(read("Alex was slain by Bob using [神劍 of using]"), Some(("death.attack.mob.item".into(), vec!["Alex".into(), "Bob".into(), "[神劍 of using]".into()])));
        assert_eq!(read("Al was slain by [Big] Zombie"), Some(("death.attack.mob".into(), vec!["Al".into(), "[Big] Zombie".into()])));
        assert_eq!(read("Magma Cube showed Alex the floor"), Some(("death.attack.hot".into(), vec!["Alex".into(), "Magma Cube".into()])));
        for text in ["<Bob> I showed Alex the floor", "[Not Secure] <Bob> I showed Alex the floor", "* Bob showed Alex the floor", "Named entity X died: Bob showed Alex the floor", "<Alex> Alex hit the ground too hard", "Zed hit the ground too hard", "Alex hit the ground too hard!", "Alexa hit the ground too hard", "Named entity Villager['Alex'] died: Alex hit the ground too hard"] {
            assert_eq!(read(text), None, "{text}");
        }
    }

    /// 隊伍的前後綴不影響紀錄；聊天和別人說的話不算。
    #[test]
    fn players_in_a_team_are_recognised() {
        let lang =
            r#"{"death.attack.fall":"%1$s hit the ground too hard","death.attack.mob":"%1$s was slain by %2$s"}"#;
        let all = Sentences::new(&Phrases::read(lang.as_bytes(), |_| true).unwrap());
        let read = |text: &str| all.read(text, &online(&["Alex", "Al", "Bob"])).map(|(_, args)| args[0].clone());
        for text in ["[紅] Alex hit the ground too hard", "★ Alex [VIP] was slain by Zombie"] {
            assert_eq!(read(text).as_deref(), Some("Alex"), "{text}");
        }
        for text in [
            "[Bob] Alex hit the ground too hard",
            "[Server] Alex hit the ground too hard",
            "[Not Secure] [x] Alex hit the ground too hard",
            "* Bob Alex hit the ground too hard",
            "Alex issued server command: /me hit the ground too hard",
            "[紅] Alexa hit the ground too hard",
        ] {
            assert_eq!(read(text), None, "{text}");
        }
    }

    #[test]
    fn places_are_read_carefully() {
        let expected = Some(Place { dimension: "minecraft:the_nether".into(), x: 1, y: -64, z: 3 });
        assert_eq!(place("{pos: [I; 1, -64, 3], dimension: \"minecraft:the_nether\"}"), expected);
        assert_eq!(place("{\"dimension\": \"minecraft:the_nether\", \"pos\": [I;1,-64,3]}"), expected);
        for bad in ["", "{}", "{pos: [I; 1, 2], dimension: \"a\"}", "{pos: [I; 1, 2, x], dimension: \"a\"}", "{pos: [I; 1, 2, 3], dimension: \"a b\"}", "{pos: [I; 1, 2, 3]"] {
            assert_eq!(place(bad), None, "{bad}");
        }
    }

    /// P6-U6 第 1 條：官方語言檔裡的每一種死亡訊息都認得出來，名稱含空白、方括號、中文也一樣。
    /// 這台電腦有官方的 `server.jar` 時才跑。
    #[test]
    fn every_official_sentence_is_recognised() {
        let Some(folder) = std::env::var_os("ANVILKIT_SERVER_JARS") else { return };
        let mut versions = 0;
        for version in std::fs::read_dir(folder).unwrap() {
            let jar = version.unwrap().path().join("server.jar");
            if !jar.is_file() {
                continue;
            }
            versions += 1;
            let lang = crate::lang::read(&jar).unwrap();
            let texts: std::collections::HashMap<String, String> = serde_json::from_slice(&lang).unwrap();
            let all = Sentences::new(&Phrases::read(&lang, |_| true).unwrap());
            for (key, _) in &all.0 {
                for (killer, weapon) in [("Zombie", "[Sword]"), ("[Big] Bad Zombie", "[神 劍]"), ("殭屍 王", "[a] b")] {
                    let mut said = texts[key].replacen("%s", "Alex", 1).replacen("%s", killer, 1).replacen("%s", weapon, 1);
                    said = said.replace("%1$s", "Alex").replace("%2$s", killer).replace("%3$s", weapon);
                    if said.starts_with('[') {
                        // 看起來像聊天，寧可不記。
                        assert_eq!(all.read(&said, &online(&["Alex"])), None);
                        continue;
                    }
                    let (found, args) = all.read(&said, &online(&["Alex"])).unwrap_or_else(|| panic!("{}：{key}：{said}", jar.display()));
                    // 有些鍵的句子完全相同，分不出來也沒有差別。
                    assert_eq!(texts[&found], texts[key], "{said}");
                    let expected = ["Alex", killer, weapon];
                    for (at, arg) in args.iter().enumerate().filter(|(_, arg)| !arg.is_empty()) {
                        assert_eq!(arg, expected[at], "{key}：{said}");
                    }
                }
            }
        }
        assert!(versions > 0);
    }
}
