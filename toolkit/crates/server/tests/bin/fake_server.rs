//! 假的伺服器：代替 `java.exe`，照官方的格式輸出（計畫第 8 節）。
//!
//! 句子從測試寫的 `../lang.json` 讀，和官方的不同，才能證明程式是用鍵比對。
//! 啟動的方式寫在 `fake.txt`；其他的用 `fake …` 指令指示。

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, Write};
use std::process::exit;
use std::thread::sleep;
use std::time::Duration;

struct Fake {
    lang: HashMap<String, String>,
    paper: bool,
}

impl Fake {
    fn log(&self, text: &str) {
        let head = if self.paper { "[12:00:00 INFO]" } else { "[12:00:00] [Server thread/INFO]" };
        println!("{head}: {text}");
        let _ = std::io::stdout().flush();
    }

    fn say(&self, key: &str, args: &[&str]) {
        let mut text = self.lang.get(key).cloned().unwrap_or_else(|| key.into());
        for arg in args {
            text = text.replacen("%s", arg, 1);
        }
        self.log(&text);
    }
}

fn main() {
    let lang = fs::read("../lang.json").ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default();
    let mode = fs::read_to_string("fake.txt").unwrap_or_default();
    let has = |word: &str| mode.split_whitespace().any(|mode| mode == word);
    let fake = Fake { lang, paper: has("paper") };
    // 證明 Java 真的被執行過，以及用了哪些參數。
    let args: Vec<String> = std::env::args().skip(1).collect();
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

    fake.log("Starting minecraft server");
    println!("沒有時間開頭的行");
    // `fail:` 後面接主控台的句子，空白用底線代替。
    if let Some(text) = mode.split_whitespace().find_map(|word| word.strip_prefix("fail:")) {
        eprintln!("{}", text.replace('_', " "));
        exit(1);
    }
    if has("slow") {
        sleep(Duration::from_millis(600));
    }
    if !has("never") {
        fake.log("Done (1.234s)! For help, type \"help\"");
    }
    let mut deaf = has("deaf");
    let (mut autosave, mut mute, mut broken) = (true, false, false);
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let words: Vec<&str> = line.splitn(3, ' ').collect();
        match words[..] {
            ["stop"] if deaf => {}
            ["stop"] => {
                fake.say("commands.stop.stopping", &[]);
                exit(0);
            }
            // 自動存檔。`mute` 之後不回覆，但照樣做。
            ["save-off"] => {
                autosave = false;
                if !mute { fake.say("commands.save.disabled", &[]) }
            }
            ["save-on"] => {
                autosave = true;
                let _ = fs::write("autosave.txt", "on");
                if !mute { fake.say("commands.save.enabled", &[]) }
            }
            ["save-all", "flush"] => {
                // 沒有先停下自動存檔就備份的話，測試看得出來。
                let _ = fs::write("autosave.txt", if autosave { "on" } else { "off" });
                if broken { fake.say("commands.save.failed", &[]) } else if !mute { fake.say("commands.save.success", &[]) }
            }
            ["fake", "mute"] => mute = true,
            ["fake", "speak"] => mute = false,
            ["fake", "broken"] => broken = true,
            ["fake", "join", name] => fake.say("multiplayer.player.joined", &[name]),
            ["fake", "leave", name] => fake.say("multiplayer.player.left", &[name]),
            ["fake", "log", text] => fake.log(text),
            ["fake", "raw", text] => println!("{text}"),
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
    // 輸入關掉之後，真的伺服器會繼續執行。
    loop {
        sleep(Duration::from_secs(1));
    }
}
