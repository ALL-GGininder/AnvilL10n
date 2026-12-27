//! 把物品產生器做好的指令送進伺服器（計畫 6.12，P6-U8）。
//!
//! 主控台沒有位置，`@p` 會選到別人，所以一定要指定玩家。只收 `/give`、`/summon`、`/setblock`：
//! 這條路不能變成執行任意指令的入口。

/// 一個指令最長多少字；和聊天欄、指令方塊的上限相同。更長的還沒有在真的伺服器試過。
pub const LONGEST: usize = 32_500;

const BOTH: &[&str] = &["commands.give.failed.toomanyitems", "commands.summon.failed", "commands.summon.invalidPosition", "commands.setblock.failed", "argument.pos.unloaded", "argument.pos.outofbounds"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ready {
    pub command: String,
    pub good: &'static [&'static str],
    pub bad: &'static [&'static str],
}

/// `to` 是線上玩家的名稱（呼叫的一方已經確認過）；`None` 是全部的人，只有 `/give` 可以。
pub fn prepare(command: &str, to: Option<&str>) -> Result<Ready, String> {
    let command = command.trim();
    let command = command.strip_prefix('/').unwrap_or(command);
    if command.chars().any(char::is_control) {
        return Err("指令裡不能有換行或控制字元。".into());
    }
    let (kind, rest) = command.split_once(' ').ok_or("只能送出 /give、/summon 和 /setblock。")?;
    let placed = |good: &'static [&'static str]| match to {
        Some(player) => Ok((format!("execute at {player} run {command}"), good)),
        None => Err("請選一位玩家。".to_owned()),
    };
    let (command, good): (String, &'static [&'static str]) = match kind {
        "give" => {
            let (_, item) = target(rest).ok_or("這個 /give 沒有物品。")?;
            (format!("give {} {item}", to.unwrap_or("@a")), &["commands.give.success.single", "commands.give.success.multiple"])
        }
        "summon" => placed(&["commands.summon.success"])?,
        "setblock" => placed(&["commands.setblock.success"])?,
        _ => return Err("只能送出 /give、/summon 和 /setblock。".into()),
    };
    let length = command.encode_utf16().count();
    if length > LONGEST {
        return Err(format!("指令有 {length} 個字，超過 {LONGEST} 個。請改用指令方塊，或減少內容。"));
    }
    Ok(Ready { command, good, bad: BOTH })
}

/// 把 `@p[name=a, x=1] minecraft:…` 分成對象和後面。方括號裡可能有空白和引號。
fn target(rest: &str) -> Option<(&str, &str)> {
    let (mut depth, mut quoted, mut escaped) = (0u32, false, false);
    for (at, c) in rest.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            _ if quoted => {}
            '[' | '{' => depth += 1,
            ']' | '}' => depth = depth.checked_sub(1)?,
            ' ' if depth == 0 => return Some((&rest[..at], rest[at + 1..].trim_start())).filter(|(_, item)| !item.is_empty()),
            _ => {}
        }
    }
    None
}

/// 沒有做到的原因。
pub fn explain(key: &str) -> &'static str {
    match key {
        "commands.give.failed.toomanyitems" => "數量太多，遊戲不收。",
        "commands.summon.failed" => "沒有出現，這個位置可能不能放。",
        "commands.setblock.failed" => "沒有放好，那個位置可能已經是一樣的方塊。",
        "argument.pos.unloaded" | "argument.pos.outofbounds" | "commands.summon.invalidPosition" => "玩家附近的位置不能放東西。",
        "argument.entity.notfound.player" | "argument.entity.notfound.entity" => "這位玩家現在不在線上。",
        "command.unknown.command" | "command.unknown.argument" => "伺服器看不懂這個指令，請確認版本相同。原因在主控台。",
        _ => "伺服器說沒有做到，原因請看主控台。",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(text: &str, to: Option<&str>) -> String {
        prepare(text, to).unwrap().command
    }

    /// P6-U8 第 4 條：對象是選的玩家，座標以那位玩家為準。
    #[test]
    fn the_chosen_player_gets_it() {
        assert_eq!(command("/give @p minecraft:stone[custom_name='\"a b\"'] 3", Some("Alex")), "give Alex minecraft:stone[custom_name='\"a b\"'] 3");
        assert_eq!(command("give @a[name=\"x ] y\", distance=..5] minecraft:stone", None), "give @a minecraft:stone");
        assert_eq!(command("/summon minecraft:villager ~ ~1 ~ {a:1}", Some("Alex")), "execute at Alex run summon minecraft:villager ~ ~1 ~ {a:1}");
        assert_eq!(command("/setblock ~ ~ ~2 minecraft:spawner{b:2} replace", Some("Alex")), "execute at Alex run setblock ~ ~ ~2 minecraft:spawner{b:2} replace");
        assert!(prepare("/summon minecraft:villager", None).is_err());
    }

    /// 第 5、6 條：不是這三種、太長、含換行的都不送；奇怪的名稱只會是一個指令。
    #[test]
    fn nothing_else_gets_through() {
        for bad in ["stop", "/op Alex", "give", "give @p", "give @p ", "execute as @a run op Alex", "gives @p a", "", "/", "give @p a\nstop", "give @p a\rstop", "give ] a", "/kill @a"] {
            assert!(prepare(bad, Some("Alex")).is_err(), "{bad:?}");
        }
        let long = format!("give @p a[custom_name=\"{}\"]", "長".repeat(LONGEST));
        assert!(prepare(&long, Some("Alex")).unwrap_err().contains("32500"));
        let mut seed = 11u32;
        for _ in 0..5_000 {
            let name: String = (0..6)
                .map(|_| {
                    seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                    ['"', '\\', '\n', '\r', '😀', '中', ' ', ']', '[', 'a', '\u{85}', '/'][(seed >> 16) as usize % 12]
                })
                .collect();
            let text = format!("give @p minecraft:stone[custom_name={}]", serde_json::to_string(&name).unwrap());
            if let Ok(ready) = prepare(&text, Some("Alex")) {
                assert!(ready.command.starts_with("give Alex minecraft:stone[") && !ready.command.chars().any(char::is_control));
                assert!(ready.command.ends_with(&text["give @p ".len()..]), "內容不能改變");
            }
        }
    }
}
