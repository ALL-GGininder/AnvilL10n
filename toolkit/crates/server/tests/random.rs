//! 用固定種子的亂數把合法的內容弄壞，確認讀的程式不會當掉、不會卡住，也不會吃掉太多記憶體。
//!
//! 發現問題時，錯誤訊息裡有第幾次。`ANVILKIT_ROUNDS` 可以多跑幾倍。

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::fs;
use std::io::BufReader;
use std::path::Path;
use std::time::{Duration, Instant};

use anvilkit_component::Home;
use anvilkit_server::backup;
use anvilkit_server::console::{self, Core};
use anvilkit_server::deaths::{self, Death, Sentences};
use anvilkit_server::fetch::Cancel;
use anvilkit_server::folder::{Config, Folder, Servers};
use anvilkit_server::keeper::Happened;
use anvilkit_server::message::{Ask, Tell};
use anvilkit_server::phrases::{Phrases, fill_in};
use anvilkit_server::players::{self, Act};
use anvilkit_server::properties::Properties;
use anvilkit_server::{deliver, jar, journal, lang, level, packs, pipe, settings, trouble, worlds};

/// 記下這個執行緒用了多少記憶體，以及最多的時候。
struct Counting;

thread_local! {
    static USED: Cell<isize> = const { Cell::new(0) };
    static MOST: Cell<isize> = const { Cell::new(0) };
}

fn count(change: isize) {
    let _ = USED.try_with(|used| {
        used.set(used.get() + change);
        let _ = MOST.try_with(|most| most.set(most.get().max(used.get())));
    });
}

// SAFETY: 全部交給系統的配置器，只多記一個數字。
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size() as isize);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        count(-(layout.size() as isize));
        unsafe { System.dealloc(at, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// 做這件事最多用了多少記憶體，花了多久。
fn cost(action: impl FnOnce()) -> (usize, Duration) {
    let before = USED.get();
    MOST.set(before);
    let begin = Instant::now();
    action();
    ((MOST.get() - before) as usize, begin.elapsed())
}

/// 不能超過 100 MB、2 秒。
fn modest(what: &str, action: impl FnOnce()) {
    let (memory, time) = cost(action);
    assert!(memory < 100 << 20 && time < Duration::from_secs(2), "{what}：{} MB，{time:?}", memory >> 20);
}

fn rounds(normal: u32) -> u32 {
    normal * std::env::var("ANVILKIT_ROUNDS").ok().and_then(|text| text.parse().ok()).unwrap_or(1)
}

struct Random(u64);

impl Random {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as usize % limit.max(1)
    }

    /// 改位元組、截斷、重複、插入、極大的數字、很深的巢狀，做一到四次。
    fn spoil(&mut self, good: &[u8]) -> Vec<u8> {
        let numbers = [
            "-1",
            "0",
            "4294967295",
            "4294967296",
            "18446744073709551615",
            "-9223372036854775808",
            "1e999",
            "99999999999999999999999",
        ];
        let odd = [
            "\u{feff}", "中", "😀", "\u{1b}[", "%s%1$s", "\\", "\\u", "\"", "]: ", "\0", "\r", "\n", "=", "null", "[",
            "{",
        ];
        let mut bytes = good.to_vec();
        for _ in 0..=self.below(4) {
            let (at, to) = (self.below(bytes.len() + 1), self.below(bytes.len() + 1));
            let (at, to) = (at.min(to), at.max(to));
            match self.below(9) {
                0..=2 if at < bytes.len() => bytes[at] = self.below(256) as u8,
                3 => bytes.truncate(at),
                4 => {
                    let part = bytes[at..to.min(at + 200)].to_vec();
                    bytes.splice(at..at, part);
                }
                5 => _ = bytes.splice(at..at, odd[self.below(odd.len())].bytes()),
                6 => {
                    // 換掉一個數字。
                    let number = numbers[self.below(numbers.len())].bytes();
                    if let Some(from) = bytes[at..].iter().position(u8::is_ascii_digit).map(|found| at + found) {
                        let length = bytes[from..].iter().take_while(|byte| byte.is_ascii_digit()).count();
                        bytes.splice(from..from + length, number);
                    }
                }
                7 if self.below(20) == 0 => {
                    let deep = [&b"["[..], b"{\"a\":", b"\x09\0\0\0\x01", b"\x0a\0\x01a"][self.below(4)].repeat(20_000);
                    bytes.splice(at..at, deep);
                }
                _ => _ = bytes.drain(at..to.min(at + 40)),
            }
        }
        bytes
    }
}

fn server(dir: &Path) -> (Folder, Config) {
    let folder = Servers::new(&Home::at(dir)).folder("a").unwrap();
    let config = Config::new("甲", "1.21.11");
    folder.save(&config).unwrap();
    fs::create_dir_all(folder.files(&config).join("world/datapacks")).unwrap();
    (folder, config)
}

const PROPERTIES: &str = "#Minecraft server properties\r\n#Fri Dec 25 00:00:00 CST 2026\r\nlevel-name=world\r\nlevel-type=minecraft\\:normal\r\nmotd=\\u00A7a\\u4f60 \\uD83D\\uDE00\r\n! 註解\r\nserver-port=25565\r\nlong = a\\\r\n   b\r\nview-distance=10\r\nwhite-list=false\r\n";

#[test]
fn damaged_settings_keep_every_other_line() {
    let mut random = Random::new(1);
    for round in 0..rounds(8_000) {
        let bytes = random.spoil(PROPERTIES.as_bytes());
        let mut all = Properties::parse(&bytes);
        // 讀得懂的才要求相同；其他編碼的會換成 UTF-8，記號不留。
        let Ok(text) = std::str::from_utf8(&bytes) else { continue };
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        assert_eq!(String::from_utf8(all.to_bytes()).unwrap(), text, "第 {round} 次");
        let before = all.all();
        let value = ["25570", "", " 甲\\", "a\nb=c", "\u{85}\u{2028}"][random.below(5)];
        all.set("server-port", value);
        let after = Properties::parse(&all.to_bytes());
        let mut expected = before.clone();
        expected.insert("server-port".into(), value.into());
        assert_eq!(after.all(), expected, "第 {round} 次 {text:?}");
        // 只多了或換了一段：前後都和原來的相同。
        let new = String::from_utf8(all.to_bytes()).unwrap();
        let same = |a: &mut dyn Iterator<Item = (u8, u8)>| a.take_while(|(a, b)| a == b).count();
        let head = same(&mut text.bytes().zip(new.bytes()));
        let tail = same(&mut text.bytes().rev().zip(new.bytes().rev()));
        let changed = text.len().saturating_sub(head + tail);
        let old = before.contains_key("server-port");
        assert!(old || changed == 0, "第 {round} 次改到別行：{text:?} → {new:?}");
    }
}

const LANG: &str = r#"{"multiplayer.player.joined":"%s joined the game","multiplayer.player.left":"%s left the game",
"commands.list.players":"There are %s of a max of %s players online: %s","commands.data.entity.query":"%s has the following entity data: %s",
"commands.datapack.list.enabled.success":"There are %s data pack(s) enabled: %s","chat.type.admin":"[%s: %s]","commands.ban.success":"Banned %s: %s",
"death.attack.mob":"%1$s was slain by %2$s","death.attack.mob.item":"%1$s was slain by %2$s using %3$s","death.attack.fall":"%1$s hit the ground too hard",
"death.fell.assist.item":"%1$s was doomed to fall by %2$s using %3$s","death.attack.hot":"%2$s showed %1$s the floor","a":"100%% %d"}"#;

#[test]
fn damaged_console_lines_are_only_text() {
    let lines = [
        "[12:00:00] [Server thread/INFO]: Alex joined the game",
        "[12:00:00 INFO]: Alex was slain by Zombie using [\u{1b}[31mSword\u{1b}[0m]",
        "[12:00:00] [Server thread/WARN] (mod) System chat: Alex was doomed to fall by Bob using x",
        "[12:00:00 INFO]: Alex has the following entity data: {pos: [I; 1, 64, -3], dimension: \"minecraft:overworld\"}",
        "[12:00:00] [Server thread/INFO]: There are 2 data pack(s) enabled: [vanilla (built-in)], [file/a.zip (world)]",
        "[12:00:00] [Server thread/INFO]: There are 2 of a max of 20 players online: Alex (00000000-0000-0000-0000-000000000001), 甲",
        "[12:00:00] [User Authenticator #1/INFO]: Alex[/192.168.0.3:50000] logged in with entity id 1 at ([world]1.0, 2.0, 3.0)",
        "[12:00:00] [Server thread/INFO]: Alex[/[2001:db8::1]:50000] logged in",
    ];
    let phrases = Phrases::read(LANG.as_bytes(), |_| true).unwrap();
    let sentences = Sentences::new(&phrases);
    let online = ["Alex".to_owned(), "Bob".into(), "甲".into()];
    let mut random = Random::new(2);
    for _ in 0..rounds(20_000) {
        let line = {
            let line = lines[random.below(lines.len())];
            random.spoil(line.as_bytes())
        };
        let line = String::from_utf8_lossy(&line);
        modest("主控台的一行", || {
            let line = console::plain(&line);
            for core in [Core::Vanilla, Core::Fabric, Core::Paper] {
                let text = console::parse(core, &line).map_or(&*line, |line| line.text);
                phrases.iter().for_each(|(key, _)| _ = phrases.is(key, text));
                let _ =
                    (sentences.read(text, &online), deaths::place(text), packs::names(text), console::by_player(text));
            }
            let _ = (players::hide_addresses(&line), trouble::find([&*line]), trouble::blamed([&*line]));
        });
    }
}

/// 玩家可以用告示牌、書名或聊天做出很長、又一直重複的句子。
#[test]
fn repetitive_lines_do_not_take_long() {
    let phrases = Phrases::read(LANG.as_bytes(), |_| true).unwrap();
    let sentences = Sentences::new(&phrases);
    for part in [
        " was slain by ",
        " using ",
        " was doomed to fall by x using ",
        "Alex ",
        "%s",
        ": ",
        "[",
        "/1.1.1.1:",
        " showed Alex the ",
        "[vanilla (a)], ",
    ] {
        let line = format!("Alex{}", part.repeat(32_000 / part.len()));
        modest(part, || {
            let _ = sentences.read(&line, &["Alex".into()]);
            phrases.iter().for_each(|(key, _)| _ = phrases.is(key, &line));
            let _ = (players::hide_addresses(&line), packs::names(&line), console::plain(&line), deaths::place(&line));
        });
    }
}

#[test]
fn damaged_phrases_do_not_crash() {
    let mut random = Random::new(3);
    for _ in 0..rounds(4_000) {
        let bytes = random.spoil(LANG.as_bytes());
        modest("語言檔", || {
            let Ok(phrases) = Phrases::read(&bytes, |_| true) else { return };
            let sentences = Sentences::new(&phrases);
            for text in ["", "Alex joined the game", "Alex was slain by Bob using x", "甲😀 [: ]"] {
                phrases.iter().for_each(|(key, _)| _ = phrases.is(key, text));
                let _ = sentences.read(text, &["Alex".into()]);
            }
        });
        fill_in(&String::from_utf8_lossy(&bytes), &["a".into()]);
    }
}

#[test]
fn damaged_records_do_not_crash() {
    let dir = tempfile::tempdir().unwrap();
    let (folder, config) = server(dir.path());
    let files = folder.files(&config);
    let uuid = "00000000-0000-0000-0000-000000000001";
    let list = format!(
        r#"[{{"uuid":"{uuid}","name":"Alex","ip":"1.2.3.4","level":4,"bypassesPlayerLimit":true,"created":"2026-12-25 20:00:00 +0800","source":"甲","expires":"2027-01-01 00:00:00 +0800","reason":"壞"}}]"#
    );
    let book = r#"{"saved":[{"file":"world-20261225-0400.zip","world":"world","version":"1.21.11","core":"vanilla","time":1766600000,"manual":false,"size":100,"sha256":"00","local":"C:/a.zip","cloud":null}],"last":1766600000,"dirty":true,"waiting":["甲"]}"#;
    let history = r#"{"time":1766600000,"act":"ban","who":"Alex","here":true,"problem":""}"#;
    let pending = r#"{"acts":[{"act":"ban","name":"Alex","reason":"","until":1766600000},{"act":"level","name":"Alex","level":2,"bypass":false}],"packs":[]}"#;
    let settings = fs::read(folder.path().join("server.json")).unwrap();
    // 確認拿來弄壞的內容本來是讀得懂的。
    fs::write(folder.path().join("backups.json"), book).unwrap();
    assert_eq!(backup::book(&folder).saved.len(), 1);
    fs::write(files.join("banned-players.json"), &list).unwrap();
    assert_eq!(players::read(&folder, &config).banned[0].until, Some(1_798_732_800));
    let mut random = Random::new(4);
    for _ in 0..rounds(120) {
        for file in players::FILES {
            fs::write(files.join(file), random.spoil(list.as_bytes())).unwrap();
        }
        fs::write(folder.path().join("backups.json"), random.spoil(book.as_bytes())).unwrap();
        fs::write(folder.path().join("server.json"), random.spoil(&settings)).unwrap();
        fs::write(players::history(&folder), random.spoil(history.repeat(3).as_bytes())).unwrap();
        fs::write(folder.path().join("pending.json"), random.spoil(pending.as_bytes())).unwrap();
        fs::write(folder.path().join("bans.json"), random.spoil(br#"{"alex":1766600000}"#)).unwrap();
        fs::write(files.join("server.properties"), random.spoil(PROPERTIES.as_bytes())).unwrap();
        modest("紀錄", || {
            let read = folder.config();
            let lists = players::read(&folder, &config);
            let _ = (players::changes(&lists, &lists.clone()), players::pending(&folder), players::timers(&folder));
            let _ = (
                journal::read::<players::Done>(&players::history(&folder)),
                journal::read::<Happened>(&players::history(&folder)),
            );
            let _ = (journal::read::<Death>(&players::history(&folder)), backup::left_behind(&folder, &config));
            let _ = (settings::view(&folder, &config), worlds::list(&folder, &config));
            let _ = players::write_expiry(&folder, &config);
            let _ = players::before_start(&folder, &config);
            if let Ok(read) = read {
                let _ = anvilkit_server::schedule::due(&read.backup, backup::book(&folder).last, journal::now());
            }
        });
    }
}

#[test]
fn damaged_worlds_do_not_crash() {
    let text = |text: &str| [&(text.len() as u16).to_be_bytes()[..], text.as_bytes()].concat();
    let tag = |kind: u8, name: &str, value: &[u8]| [&[kind][..], &text(name), value].concat();
    let inside = [
        tag(3, "DataVersion", &4_671i32.to_be_bytes()),
        tag(8, "LevelName", &text("甲")),
        tag(4, "RandomSeed", &i64::MIN.to_be_bytes()),
        tag(4, "LastPlayed", &i64::MAX.to_be_bytes()),
        tag(9, "list", &[&[8][..], &2i32.to_be_bytes(), &text("a"), &text("b")].concat()),
        tag(11, "ints", &[&2i32.to_be_bytes()[..], &[0; 8]].concat()),
    ]
    .concat();
    let good = [&[10, 0, 0][..], &tag(10, "Data", &inside), &[0, 0]].concat();
    assert_eq!(level::parse(&good).unwrap().name.as_deref(), Some("甲"));
    let mut random = Random::new(5);
    for _ in 0..rounds(20_000) {
        let bytes = random.spoil(&good);
        modest("level.dat", || _ = level::parse(&bytes));
    }
    // 很小的檔案，宣稱或真的有很多項目。
    let many = |kind: u8, each: &[u8]| {
        let count = 499_000;
        [&[10, 0, 0, 9, 0, 0, kind][..], &(count as i32).to_be_bytes(), &each.repeat(count), &[0]].concat()
    };
    for (kind, each) in [(10, &[0][..]), (9, &[1, 0, 0, 0, 0]), (8, &[0, 0]), (1, &[0])] {
        let bytes = many(kind, each);
        modest("很多項目", || _ = level::parse(&bytes));
    }
}

#[test]
fn damaged_archives_do_not_crash() {
    let dir = tempfile::tempdir().unwrap();
    let (folder, config) = server(dir.path());
    let files = folder.files(&config);
    let meta = r#"{"pack":{"description":["甲",{"text":"b","extra":["c"]}],"pack_format":94,"min_format":[94,1],"max_format":95,"supported_formats":{"min_inclusive":1,"max_inclusive":2}}}"#;
    let about = r#"{"id":"1.21.11","world_version":4671,"java_component":"x","java_version":21,"pack_version":{"data_major":94,"data_minor":1,"resource_major":75}}"#;
    let level = common::level(4_671);
    let mut random = Random::new(6);
    let path = dir.path().join("a.zip");
    let limits = Cancel::default();
    for round in 0..rounds(400) {
        // 一半弄壞裡面的檔案，一半弄壞 zip 本身。
        let inner = round % 2 == 0;
        let mut part = |bytes: &[u8]| if inner { random.spoil(bytes) } else { bytes.to_vec() };
        let (meta, about, lang, level) =
            (part(meta.as_bytes()), part(about.as_bytes()), part(LANG.as_bytes()), part(&level));
        let mut bytes = common::zip(&[
            ("pack.mcmeta", &meta),
            ("version.json", &about),
            ("assets/minecraft/lang/en_us.json", &lang),
            ("world/level.dat", &level),
            ("world/region/r.0.0.mca", b"abc"),
            ("data/a/worldgen/b.json", b"{}"),
        ]);
        if !inner {
            bytes = random.spoil(&bytes);
        }
        fs::write(&path, &bytes).unwrap();
        modest("zip", || {
            let _ = (
                packs::inspect(&path, (94, 1)),
                packs::formats(&path),
                lang::read(&path),
                jar::about(&path),
                worlds::peek(&path),
            );
            let _ = backup::restore(&path, &files, "world", Core::Paper, &limits, &|_, _| {}, &|_| Ok(()));
        });
        let left: Vec<_> =
            fs::read_dir(&files).unwrap().flatten().map(|entry| entry.file_name().into_string().unwrap()).collect();
        assert!(left.iter().all(|name| name.starts_with("world")), "留下半成品：{left:?}");
        assert!(files.join("world").is_dir(), "世界不見了");
        // 還原成功時舊的會留著，太多時測試會變慢。
        left.iter().filter(|name| *name != "world").for_each(|name| _ = fs::remove_dir_all(files.join(name)));
    }
}

#[test]
fn damaged_messages_do_not_crash() {
    let asks = [
        r#"{"do":"hello","protocol":1,"app":"3.0.0","run":1,"after":2}"#,
        r#"{"do":"player","id":3,"act":{"act":"ban","name":"Alex","reason":"壞","until":1766600000}}"#,
        r#"{"do":"deliver","id":3,"command":"give @s minecraft:stone[custom_name='\"甲\"'] 1","version":"1.21.11","to":"Alex"}"#,
        r#"{"is":"state","state":"running","since":5,"players":["Alex"],"saving":40,"again":9}"#,
        r#"{"is":"lines","lines":[{"number":1,"level":"info","text":"甲"}]}"#,
    ];
    let mut random = Random::new(7);
    for _ in 0..rounds(20_000) {
        let ask = asks[random.below(asks.len())];
        let mut bytes = random.spoil(ask.as_bytes());
        bytes.push(b'\n');
        modest("訊息", || {
            let mut input = BufReader::new(&bytes[..]);
            while let Ok(Some(line)) = pipe::read_line(&mut input) {
                let _ = serde_json::from_str::<Tell>(&line);
                match serde_json::from_str::<Ask>(&line) {
                    Ok(Ask::Player { act, .. }) => check(&act),
                    Ok(Ask::Deliver { command, to, .. }) => _ = deliver::prepare(&command, to.as_deref()),
                    _ => {}
                }
            }
        });
    }
}

/// 通過檢查的動作做成的指令只有一行，不能多帶一個指令。
fn check(act: &Act) {
    if act.check().is_ok()
        && let Some((command, ..)) = act.command()
    {
        assert!(!command.contains(char::is_control), "{command:?}");
    }
}
