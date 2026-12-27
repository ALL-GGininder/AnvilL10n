//! 假的伺服器：代替 `java.exe`，照官方的格式輸出（計畫第 8 節）。
//!
//! 句子從測試寫的 `../lang.json` 讀，和官方的不同，才能證明程式是用鍵比對。
//! 啟動的方式寫在 `fake.txt`；其他的用 `fake …` 指令指示。

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::process::exit;
use std::thread::sleep;
use std::time::Duration;

struct Fake {
    lang: HashMap<String, String>,
    paper: bool,
    /// 離線模式：名稱的大小寫不同就是另一個人。
    offline: bool,
    /// 清單的檔案已經寫好，過一下才回答。
    lag: bool,
}

impl Fake {
    fn log(&self, text: &str) {
        self.line("INFO", text);
    }

    /// 保管程序不見之後寫不出去，也要能照樣關閉，所以不用 `println!`。
    fn line(&self, level: &str, text: &str) {
        let head = if self.paper { format!("[12:00:00 {level}]") } else { format!("[12:00:00] [Server thread/{level}]") };
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{head}: {text}").and_then(|()| out.flush());
    }

    fn say(&self, key: &str, args: &[&str]) {
        let mut text = self.lang.get(key).cloned().unwrap_or_else(|| key.into());
        for arg in args {
            text = text.replacen("%s", arg, 1);
        }
        self.log(&text);
    }
}

impl Fake {
    /// 改清單檔，並照真的伺服器回答。名稱是 `Nobody` 時沒有這位玩家。
    fn list(&self, file: &str, key: &str, name: &str, add: bool, say: &str) {
        if name.eq_ignore_ascii_case("Nobody") {
            return self.say("argument.player.unknown", &[]);
        }
        let mut rows: Vec<serde_json::Value> = fs::read(file).ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default();
        let same = |row: &serde_json::Value| row[key].as_str().is_some_and(|other| if self.offline { other == name } else { other.eq_ignore_ascii_case(name) });
        let has = rows.iter().any(same);
        if has == add {
            return self.say(&format!("{say}.failed"), &[]);
        }
        if add {
            let created = format!("{:?}", std::time::SystemTime::now());
            let id = format!("{:08x}-0000-0000-0000-000000000000", name.bytes().fold(7u32, |sum, b| sum.wrapping_mul(31).wrapping_add(b.into())));
            rows.push(serde_json::json!({"uuid": id, key: name, "created": created, "expires": "forever", "level": 4}));
        } else {
            rows.retain(|row| !same(row));
        }
        fs::write(file, serde_json::to_vec(&rows).unwrap()).unwrap();
        if self.lag {
            sleep(Duration::from_millis(1_500));
        }
        self.say(&format!("{say}.success"), &[name]);
    }
}

fn main() {
    let lang = fs::read("../lang.json").ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default();
    let mode = fs::read_to_string("fake.txt").unwrap_or_default();
    let has = |word: &str| mode.split_whitespace().any(|mode| mode == word);
    let fake = Fake { lang, paper: has("paper"), offline: has("offline"), lag: has("lag") };
    // 證明 Java 真的被執行過，以及用了哪些參數。
    let args: Vec<String> = std::env::args().skip(1).collect();
    // `fake later` 開的程式：伺服器結束之後還占著輸出，過一陣子才說話。
    if let [later, ms, text] = &args[..]
        && later == "later"
    {
        sleep(Duration::from_millis(ms.parse().unwrap()));
        return fake.log(text);
    }
    // 和真的 Java 相同，`_JAVA_OPTIONS` 排在後面，比指令列優先。
    let args: Vec<String> = args.into_iter().chain(std::env::var("_JAVA_OPTIONS")).collect();
    let _ = fs::write("ran.txt", args.join("\n"));

    if args.iter().any(|arg| arg == "--initSettings") {
        if fs::read("server.jar").is_ok_and(|jar| jar.ends_with(b"broken")) {
            exit(1);
        }
        fs::write("server.properties", "#Minecraft server properties\nlevel-name=world\nmotd=A Minecraft Server\nserver-port=25565\nwhite-list=false\n").unwrap();
        fs::write("eula.txt", "#自編的說明\neula=false\n").unwrap();
        fs::write("started-settings.txt", args.join("\n")).unwrap();
        let _ = fs::remove_file("ran.txt");
        return;
    }

    // 只是轉接的 `java.exe`：真的在同名的子程序裡執行。
    if has("stub") && !args.iter().any(|arg| arg == "inner") {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap()).args(&args).arg("inner").spawn().unwrap();
        fs::write("inner.json", serde_json::to_vec(&anvilkit_server::process::Identity::of(&child).unwrap()).unwrap()).unwrap();
        exit(child.wait().unwrap().code().unwrap_or(1));
    }
    // 沒有主控台也停得掉：出現 `exit.txt` 就像有人在遊戲裡打了 `/stop`。伺服器自己的紀錄在 `logs/latest.log`。
    if has("log") {
        fs::create_dir_all("logs").unwrap();
        fs::write("logs/latest.log", "[12:00:00] [Server thread/INFO]: Starting minecraft server\n").unwrap();
        std::thread::spawn(|| {
            while !fs::exists("exit.txt").unwrap_or(false) {
                sleep(Duration::from_millis(20));
            }
            let mut log = fs::OpenOptions::new().append(true).open("logs/latest.log").unwrap();
            log.write_all(b"[12:00:01] [Server thread/INFO]: Stopping server\n[12:00:01] [Server thread/INFO]: Saving worlds\n").unwrap();
            exit(0);
        });
    }

    fake.log("Starting minecraft server");
    println!("沒有時間開頭的行");
    // `fail:` 後面接主控台的句子，空白用底線、換行用 `|` 代替。`stay` 是失敗了卻不結束；`say:` 是說了照樣啟動。
    // 和真的一樣寫在標準輸出：分成兩邊的話，和前面那幾行的先後順序會不一定。
    let said = |start: &str| mode.split_whitespace().find_map(|word| word.strip_prefix(start)).map(|text| text.replace('_', " ").replace('|', "\n"));
    if let Some(text) = said("say:") {
        println!("{text}");
    }
    if let Some(text) = said("fail:") {
        println!("{text}");
        while has("stay") {
            sleep(Duration::from_secs(1));
        }
        exit(1);
    }
    if has("slow") {
        sleep(Duration::from_millis(600));
    }
    // 真的伺服器一開始就讀設定，之後存檔的下次啟動才會用。
    let settings = fs::read_to_string("server.properties").ok();
    let number = |key: &str| mode.split_whitespace().find_map(|word| word.strip_prefix(key)?.parse::<u64>().ok());
    // `start:` 後面是啟動要幾毫秒。
    sleep(Duration::from_millis(number("start:").unwrap_or(0)));
    // 啟動要比「關閉算慢」的 3 秒更久。
    if has("loading") {
        sleep(Duration::from_millis(3_500));
    }
    if !has("never") {
        fake.log("Done (1.234s)! For help, type \"help\"");
    }
    // 外掛用完 `System.in` 就關掉它：之後什麼指令都收不到。
    if has("closein") {
        // SAFETY: 只關自己的標準輸入，之後不再讀它。
        drop(unsafe { OwnedHandle::from_raw_handle(std::io::stdin().as_raw_handle()) });
        fs::write("closed.txt", "").unwrap();
        loop {
            sleep(Duration::from_secs(1));
        }
    }
    // 重開之後，自動存檔又是開著的。
    if fs::exists("autosave.txt").unwrap_or(false) {
        let _ = fs::write("autosave.txt", "on");
    }
    // 真的伺服器：改其中一項時，把啟動時讀到的整份設定寫回去，只換這一項。每次寫檔，開頭都有時間。
    let store = |key: &str, value: &str| {
        let mut all = vec!["#Minecraft server properties".to_owned(), format!("#{:?}", std::time::SystemTime::now())];
        all.extend(settings.iter().flat_map(|text| text.lines()).filter(|line| !line.starts_with('#') && !line.starts_with(&format!("{key}="))).map(str::to_owned));
        all.push(format!("{key}={value}"));
        fs::write("server.properties", all.join("\n") + "\n").unwrap();
    };
    let mut gate = settings.as_deref().is_some_and(|text| text.lines().any(|line| line == "white-list=true"));
    let mut deaf = has("deaf");
    let (mut autosave, mut mute, mut broken, mut saves) = (true, false, false, 0);
    let mut places: HashMap<String, String> = HashMap::new();
    let mut renamed = String::new();
    let mut enabled = vec!["vanilla".to_owned(), "file/a.zip".to_owned()];
    // 和真的伺服器一樣：沒有列過清單，就不認得剛放進去的資料包。
    let (mut known, mut looked) = (enabled.clone(), false);
    // `online:` 後面是一開始就在線上的人。
    let mut online = mode.split_whitespace().find_map(|word| word.strip_prefix("online:")).unwrap_or_default().replace(',', ", ");
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        // Paper 替原版的指令多留一個 `minecraft:` 開頭的；沒有開頭的可能被外掛蓋掉，回答就不同。
        let bare = line.strip_prefix("minecraft:").filter(|_| fake.paper);
        if has("plugin") && bare.is_none() && ["list", "ban ", "kick ", "give "].iter().any(|start| line.starts_with(start)) {
            fake.log("外掛自己的回答");
            continue;
        }
        let line = bare.unwrap_or(&line).to_owned();
        let words: Vec<&str> = line.splitn(3, ' ').collect();
        match words[..] {
            ["stop"] if deaf => {}
            ["stop"] => {
                fake.say("commands.stop.stopping", &[]);
                // `stopms:` 是存檔要幾毫秒，`stopcode:` 是結束代碼。
                sleep(Duration::from_millis(number("stopms:").unwrap_or(0)));
                exit(number("stopcode:").unwrap_or(0) as i32);
            }
            // 自動存檔。`mute` 之後不回覆，但照樣做。
            ["save-off"] => {
                let already = !std::mem::replace(&mut autosave, false);
                if !mute { fake.say(if already { "commands.save.alreadyOff" } else { "commands.save.disabled" }, &[]) }
            }
            ["save-on"] => {
                autosave = true;
                let _ = fs::write("autosave.txt", "on");
                if !mute { fake.say("commands.save.enabled", &[]) }
            }
            // 平常多存的一次：記下存過幾次。
            ["save-all"] => {
                saves += 1;
                let _ = fs::write("saves.txt", saves.to_string());
                if !mute { fake.say("commands.save.saving", &[]) }
                if !mute { fake.say("commands.save.success", &[]) }
            }
            ["save-all", "flush"] => {
                // 沒有先停下自動存檔就備份的話，測試看得出來。
                let _ = fs::write("autosave.txt", if autosave { "on" } else { "off" });
                if !mute { fake.say("commands.save.saving", &[]) }
                // `flush:` 是要幾毫秒；這時才把玩家剛蓋好的東西寫進世界。
                if let Some(ms) = number("flush:") {
                    sleep(Duration::from_millis(ms));
                    fs::write("world/region/r.0.0.mca", "new").unwrap();
                }
                if broken { fake.say("commands.save.failed", &[]) } else if !mute { fake.say("commands.save.success", &[]) }
            }
            ["whitelist", "add", name] => fake.list("whitelist.json", "name", name, true, "commands.whitelist.add"),
            ["whitelist", "remove", name] => fake.list("whitelist.json", "name", name, false, "commands.whitelist.remove"),
            // 已經是這樣時只說一聲，不會重寫設定檔。
            ["whitelist", rest @ ("on" | "off")] if settings.is_some() && gate == (rest == "on") => {
                fake.say(if gate { "commands.whitelist.alreadyOn" } else { "commands.whitelist.alreadyOff" }, &[]);
            }
            ["whitelist", rest @ ("on" | "off")] if settings.is_some() => {
                gate = rest == "on";
                store("white-list", if gate { "true" } else { "false" });
                fake.say(if gate { "commands.whitelist.enabled" } else { "commands.whitelist.disabled" }, &[]);
            }
            ["setidletimeout", minutes] => {
                store("player-idle-timeout", minutes);
                fake.say("commands.setidletimeout.success", &[minutes]);
            }
            ["whitelist", rest] => fake.say(if rest == "on" { "commands.whitelist.enabled" } else { "commands.whitelist.disabled" }, &[]),
            ["op", name] => fake.list("ops.json", "name", name, true, "commands.op"),
            ["deop", name] => fake.list("ops.json", "name", name, false, "commands.deop"),
            ["ban", name] | ["ban", name, _] => fake.list("banned-players.json", "name", name, true, "commands.ban"),
            // 這個名稱現在是別人的，伺服器找到的是沒有封鎖的那一位。
            ["pardon", name] if renamed == name => fake.say("commands.pardon.failed", &[]),
            ["fake", "renamed", name] => renamed = name.into(),
            ["pardon", name] => fake.list("banned-players.json", "name", name, false, "commands.pardon"),
            ["ban-ip", ip] | ["ban-ip", ip, _] => fake.list("banned-ips.json", "ip", ip, true, "commands.banip"),
            ["pardon-ip", ip] => fake.list("banned-ips.json", "ip", ip, false, "commands.pardonip"),
            // 死亡的座標。`fake place 名稱 …` 先設定要回答什麼；沒有設定的當成還查不到。
            ["data", "get", rest] => {
                let name = rest.split(' ').nth(1).unwrap_or_default().to_owned();
                match places.get(&name) {
                    Some(place) if place == "gone" => fake.say("argument.entity.notfound.entity", &[]),
                    // 有隊伍時，回覆的名稱也有隊伍的字：`fake place 名稱 隊伍|座標`。
                    Some(place) => match place.split_once('|') {
                        Some((team, place)) => fake.say("commands.data.entity.query", &[&format!("{team}{name}"), place]),
                        None => fake.say("commands.data.entity.query", &[&name, place]),
                    },
                    None => fake.say("commands.data.get.unknown", &["LastDeathLocation"]),
                }
            }
            ["fake", "place", rest] => {
                if let Some((name, place)) = rest.split_once(' ') {
                    places.insert(name.to_owned(), place.to_owned());
                }
            }
            // 資料包：啟用的清單照順序記著。名稱裡有「不行」的啟用不了。
            ["datapack", "list", _] => {
                looked = true;
                let all: Vec<String> = enabled.iter().map(|name| format!("[{name} (world)]")).collect();
                fake.say("commands.datapack.list.enabled.success", &[&enabled.len().to_string(), &all.join(", ")]);
            }
            ["datapack", what, rest] => {
                let mut parts = rest.split('"');
                let (name, after) = (parts.nth(1).unwrap_or_default().to_owned(), parts.next().unwrap_or_default().trim().to_owned());
                let other = parts.next().unwrap_or_default();
                let at = enabled.iter().position(|one| *one == name);
                match (what, at) {
                    ("enable", _) if name.contains("沒有") => fake.say("commands.datapack.unknown", &[&name]),
                    // 先說啟用才重新載入；內容有錯時不會換。
                    ("enable", None) if name.contains("壞掉") => {
                        fake.say("commands.datapack.modify.enable", &[&name]);
                        sleep(Duration::from_millis(300));
                        fake.log("重新載入失敗，沿用原來的");
                    }
                    ("enable", None) if after == "after" && name.contains("不行") => fake.say("commands.datapack.unknown", &[&name]),
                    ("enable", None) if !looked && !known.contains(&name) => fake.say("commands.datapack.unknown", &[&name]),
                    ("enable", None) => {
                        looked = false;
                        known.push(name.clone());
                        let place = match after.as_str() {
                            "first" => 0,
                            "after" => enabled.iter().position(|one| one == other).map_or(enabled.len(), |at| at + 1),
                            _ => enabled.len(),
                        };
                        enabled.insert(place, name.clone());
                        fake.say("commands.datapack.modify.enable", &[&name]);
                    }
                    ("disable", Some(at)) => {
                        enabled.remove(at);
                        fake.say("commands.datapack.modify.disable", &[&name]);
                    }
                    ("enable", _) => fake.say("commands.datapack.enable.failed", &[&name]),
                    _ => fake.say("commands.datapack.disable.failed", &[&name]),
                }
            }
            ["execute", "in", rest] if rest.contains(" run difficulty ") => {
                let _ = fs::OpenOptions::new().create(true).append(true).open("difficulty.txt").and_then(|mut file| writeln!(file, "{rest}"));
                fake.say("commands.difficulty.success", &[rest.rsplit(' ').next().unwrap_or_default()]);
            }
            // 物品產生器送來的。收到什麼就寫下來。
            ["give", ..] | ["execute", ..] => {
                let _ = fs::write("delivered.txt", &line);
                if line.contains("寫錯") {
                    fake.log("Some other problem at position 5");
                    fake.log("...give Alex<--[這裡]");
                } else if line.starts_with("give") {
                    fake.say("commands.give.success.single", &["1", "x", if words[1] == "@a" { "Alex" } else { words[1] }]);
                } else {
                    fake.say(if line.contains(" summon ") { "commands.summon.success" } else { "commands.setblock.success" }, &["x", "y", "z"]);
                }
            }
            // 和真的伺服器一樣，名稱後面有 UUID。
            ["list", "uuids"] => {
                let all: Vec<String> = online
                    .split(", ")
                    .filter(|name| !name.is_empty())
                    .map(|name| format!("{name} (00000000-0000-0000-0000-000000000001)"))
                    .collect();
                fake.say("commands.list.players", &[&all.len().to_string(), "20", &all.join(", ")]);
            }
            ["fake", "online", names] => online = names.into(),
            ["fake", "online"] => online.clear(),
            ["fake", "pause", ms] => sleep(Duration::from_millis(ms.parse().unwrap_or(0))),
            ["fake", "mute"] => mute = true,
            ["fake", "speak"] => mute = false,
            ["fake", "broken"] => broken = true,
            ["fake", "join", name] => {
                online = online.split(", ").filter(|one| !one.is_empty()).chain([name]).collect::<Vec<_>>().join(", ");
                fake.say("multiplayer.player.joined", &[name]);
            }
            ["fake", "leave", name] => {
                online = online.split(", ").filter(|one| *one != name).collect::<Vec<_>>().join(", ");
                fake.say("multiplayer.player.left", &[name]);
            }
            ["fake", "log", text] => fake.log(text),
            ["fake", "error", text] => fake.line("ERROR", text),
            // 記憶體爆掉：主執行緒死了，Java 卻一直留著，之後什麼都不處理。順序和真的伺服器相同。
            ["fake", "die", rest] => {
                fake.line("ERROR", "Encountered an unexpected exception");
                println!("java.lang.OutOfMemoryError: Java heap space");
                fake.log("Stopping server");
                fake.log("Saving worlds");
                if rest == "told" {
                    fake.line("ERROR", "Exception stopping the server");
                }
                loop {
                    sleep(Duration::from_secs(1));
                }
            }
            // 大的世界還在存：另一個執行緒一直寫磁碟。
            ["fake", "write", ms] => {
                let end = std::time::Instant::now() + Duration::from_millis(ms.parse().unwrap());
                std::thread::spawn(move || {
                    while std::time::Instant::now() < end {
                        fs::write("saving.bin", [1; 4_096]).unwrap();
                        sleep(Duration::from_millis(100));
                    }
                });
            }
            ["fake", "exit", code] => exit(code.parse().unwrap_or(0)),
            ["fake", "later", rest] => {
                let (ms, text) = rest.split_once(' ').unwrap();
                let mut later = std::process::Command::new(std::env::current_exe().unwrap());
                later.args(["later", ms, text]).stdin(std::process::Stdio::null()).spawn().unwrap();
            }
            ["fake", "raw", text] => println!("{text}"),
            // 名稱裡有換行的物品：主控台會真的換行。這裡用 `|` 代替。
            ["fake", "split", text] => fake.log(&text.replace('|', "\n")),
            // 很長、又都是控制字元的行，例如印出二進位的內容。
            ["fake", "wide", count] => (0..count.parse().unwrap_or(0)).for_each(|_| fake.log(&"\u{1}".repeat(8_000))),
            ["fake", "deaf"] => deaf = true,
            ["fake", "crash"] => exit(7),
            ["fake", "flood", count] => {
                let mut out = std::io::stdout().lock();
                for number in 0..count.parse().unwrap_or(0) {
                    let _ = writeln!(out, "[12:00:00] [Server thread/INFO]: 第 {number} 行");
                }
                let _ = out.flush();
            }
            _ => fake.log(&format!("收到：{line}")),
        }
    }
    // 輸入關掉之後，真的伺服器會繼續執行。有 `quit.txt` 就像玩家輸入了 `/stop`。
    while !fs::exists("quit.txt").unwrap_or(false) {
        sleep(Duration::from_millis(50));
    }
}
