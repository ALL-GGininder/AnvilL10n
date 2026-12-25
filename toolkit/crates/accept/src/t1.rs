//! T1 的伺服器驗收：`cargo run -p accept -- T1 --server …`（計畫 6.2 的 T1）。
//!
//! 1. 8 個代表版本：標準答案的每個物品，用 `item replace block` 放進箱子，再用實體寫法寫入箱子，讀回都要相符。
//! 2. 1.20.6 的 42 種附魔：上限與互斥用 `/enchant` 核對。
//!
//! 只有使用者自己在執行資料夾的 `eula.txt` 寫了 `eula=true` 才會啟動伺服器。這支程式不建立也不修改那個檔案；
//! 所有版本共用同一個執行資料夾，所以同意一次就夠了。

pub mod server;

use std::fs;
use std::path::{Path, PathBuf, absolute};
use std::time::Duration;

use anvilkit_core::data::{EnchantmentData, VersionData, version_data};
use anvilkit_core::{BuildOptions, Item, build_item, compare_items};
use serde::Deserialize;

use crate::data::{Fallible, KEEP};
use crate::proc::wait_until;
use crate::{Outcome, Report, ensure};
use server::Server;

const CASES: &str = include_str!("../../core/tests/golden/cases.json");
const DEFAULT_RUN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../server");
/// 附魔資料要用 `/enchant` 核對的版本：官方沒有資料檔。
const ENCHANT: &str = "1.20.6";
/// 測試用的箱子，放在空中。
pub const CHEST: &str = "0 100 0";
const TARGET: &str = "@e[type=minecraft:armor_stand,tag=accept,limit=1]";

#[derive(Deserialize)]
struct Case {
    name: String,
    item: Item,
}

/// 伺服器的主控台。測試時換成假的。
pub trait Console {
    /// 送出一條指令，回傳伺服器印出的訊息。
    fn ask(&mut self, command: &str) -> Fallible<Vec<String>>;
}

pub fn run(args: &[String], report: &mut Report) {
    if !args.iter().any(|a| a == "--server") {
        report.check("伺服器驗收", || {
            Err("沒有執行。這一項會啟動 Minecraft 伺服器，要加上 --server。不需要伺服器的項目是 `cargo test -p anvilkit-core` 和 `accept -- data`。".into())
        });
        return;
    }
    let started = on_servers(args, report, |server, version, report| {
        report.check(&format!("{version} 讀回"), || read_back(server, version));
        if version_data(version).is_some_and(|data| data.items.iter().any(|i| i.experimental))
            && packs(version).is_empty()
        {
            report.check(&format!("{version} 的實驗物品被拒絕"), || experimental(server, version));
        }
        if version == ENCHANT {
            report.check(&format!("{version} 的附魔上限與互斥"), || enchantments(server, version));
        }
    });
    if started {
        println!(
            "\n讀回通過的版本，請在 crates/core/src/data.rs 的 VERSIONS 改成 Verified，並更新 docs/acceptance/P3/T1.md。"
        );
    }
}

/// 要開啟的實驗資料包。
fn packs(version: &str) -> &'static [&'static str] {
    if version == ENCHANT { &["update_1_21"] } else { &[] }
}

/// 確認使用者同意 EULA 之後，依序啟動 8 個代表版本的伺服器（或 `--only` 指定的），各執行一次 `test`。
/// 還沒同意或參數不對時是 `false`，沒有啟動任何伺服器。
pub fn on_servers(
    args: &[String],
    report: &mut Report,
    mut test: impl FnMut(&mut Server, &'static str, &mut Report),
) -> bool {
    let option = |name: &str| args.iter().position(|a| a == name).and_then(|at| args.get(at + 1));
    let path = |name: &str| option(name).map(PathBuf::from);
    let run = path("--run").unwrap_or_else(|| DEFAULT_RUN.into());
    let run = absolute(&run).unwrap_or(run);
    let mut agreed = false;
    report.check("Minecraft EULA", || {
        require_eula(&run)?;
        agreed = true;
        Ok("使用者已同意".into())
    });
    if !agreed {
        return false;
    }
    let game = path("--game");
    let (Some(servers), Some(java21), Some(java25)) = (path("--servers"), path("--java21"), path("--java25")) else {
        report.check("參數", || Err("需要 --servers、--java21、--java25。".into()));
        return false;
    };
    let only: Vec<&str> = option("--only").map(|list| list.split(',').collect()).unwrap_or_default();
    if let Some(unknown) = only.iter().find(|version| !KEEP.contains(version)) {
        report.check("參數", || Err(format!("--only 只能填代表版本：{}，不是 {unknown}。", KEEP.join("、")).into()));
        return false;
    }

    for version in KEEP.into_iter().filter(|version| only.is_empty() || only.contains(version)) {
        let java = if version.starts_with("1.") { &java21 } else { &java25 };
        let jar = servers.join(version).join("server.jar");
        let mut started = None;
        report.check(&format!("{version} 啟動"), || {
            let server = Server::start(java, &jar, game.as_deref(), &run, version, packs(version))?;
            let detail = format!("{:.0} 秒", server.startup.as_secs_f32());
            started = Some(server);
            Ok(detail)
        });
        let Some(mut server) = started else { continue };
        test(&mut server, version, report);
        report.check(&format!("{version} 關閉"), || server.stop());
    }
    true
}

/// 使用者有沒有自己同意 EULA。只讀取，不建立檔案。
pub fn require_eula(run: &Path) -> Fallible<()> {
    let file = run.join("eula.txt");
    ensure!(
        accepts(&fs::read_to_string(&file).unwrap_or_default()),
        "還沒有同意，沒有啟動伺服器。請先閱讀 https://aka.ms/MinecraftEULA ；同意的話，自己建立 {}，裡面寫一行 eula=true，再執行一次。",
        file.display()
    );
    Ok(())
}

/// 和伺服器一樣，只認 `eula=true` 這一行。
fn accepts(text: &str) -> bool {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .any(|(key, value)| key.trim() == "eula" && value.trim().eq_ignore_ascii_case("true"))
}

/// 強制載入測試用的區塊，等到真的載入為止。
pub fn load_chunk(console: &mut dyn Console) -> Fallible<()> {
    console.ask("forceload add 0 0")?;
    let ready = wait_until(Duration::from_secs(30), || {
        console.ask(&format!("execute if loaded {CHEST}")).is_ok_and(|answer| answer.concat().contains("passed"))
    });
    ready.map(|_| ()).ok_or("等了 30 秒，測試用的區塊沒有載入".into())
}

/// 每個標準答案用兩種寫法放進箱子，再讀回來比對。
fn read_back(console: &mut dyn Console, version: &str) -> Outcome {
    let cases: Vec<Case> = serde_json::from_str(CASES)?;
    load_chunk(console)?;
    let mut problems = Vec::new();
    let mut count = 0;
    for Case { name, item } in &cases {
        let built = build_item(item, version, &BuildOptions::default()).map_err(|e| format!("{name}：{e:?}"))?;
        let inside = built.stack_snbt.strip_prefix('{').ok_or(format!("{name}：沒有實體寫法"))?;
        let forms = [
            ("指令", format!("item replace block {CHEST} container.0 with {} {}", built.argument, item.count)),
            ("實體", format!("data merge block {CHEST} {{Items:[{{Slot:0b,{inside}]}}")),
        ];
        for (form, command) in forms {
            count += 1;
            if let Err(e) = one(console, version, &command, &built.stack_snbt) {
                problems.push(format!("{name}（{form}）：{e}"));
            }
        }
    }
    ensure!(problems.is_empty(), "{} 個不符：\n      {}", problems.len(), problems.join("\n      "));
    Ok(format!("{} 個物品、兩種寫法，{count} 次都相符", cases.len()))
}

/// 清空箱子、執行放進箱子的指令，再讀回來和 `expected` 比對。回傳讀回的內容。
pub fn one(console: &mut dyn Console, version: &str, command: &str, expected: &str) -> Fallible<String> {
    const FOUND: &str = "has the following block data: ";
    console.ask(&format!("setblock {CHEST} minecraft:air"))?;
    console.ask(&format!("setblock {CHEST} minecraft:chest"))?;
    let answer = console.ask(command)?.join("\n");
    let read = console.ask(&format!("data get block {CHEST} Items[0]"))?.join("\n");
    let Some((_, stack)) = read.split_once(FOUND) else {
        return Err(format!("箱子是空的，伺服器回覆：{answer}").into());
    };
    let differences = compare_items(expected, stack, version).map_err(|e| format!("讀不懂 {stack}：{}", e.message))?;
    ensure!(differences.is_empty(), "{}", differences.join("；"));
    Ok(stack.into())
}

/// 沒開實驗功能的世界要拒絕實驗物品；編譯器的提醒是這樣說的。
fn experimental(console: &mut dyn Console, version: &str) -> Outcome {
    let data = version_data(version).ok_or("沒有這個版本的資料")?;
    let mut count = 0;
    for item in data.items.iter().filter(|i| i.experimental) {
        console.ask(&format!("setblock {CHEST} minecraft:air"))?;
        console.ask(&format!("setblock {CHEST} minecraft:chest"))?;
        console.ask(&format!("item replace block {CHEST} container.0 with {}", item.id))?;
        let read = console.ask(&format!("data get block {CHEST} Items"))?.join("\n");
        ensure!(!read.contains(&item.id), "{} 沒有被拒絕", item.id);
        count += 1;
    }
    Ok(format!("{count} 個都被拒絕"))
}

/// 用 `/enchant` 核對附魔的上限與互斥。
fn enchantments(console: &mut dyn Console, version: &str) -> Outcome {
    let data = version_data(version).ok_or("沒有這個版本的資料")?;
    load_chunk(console)?;
    console.ask("summon minecraft:armor_stand 0 101 0 {NoGravity:1b,Invulnerable:1b,Tags:[\"accept\"]}")?;
    let mut problems = Vec::new();
    for enchantment in &data.enchantments {
        let (id, max) = (&enchantment.id, enchantment.max_level);
        let item = enchantment.supported_items.first().ok_or(format!("{id} 沒有適用的物品"))?;
        hold(console, item)?;
        if !applied(console, id, max)? {
            problems.push(format!("{id} 不能到 {max} 級"));
        }
        hold(console, item)?;
        if applied(console, id, max + 1)? {
            problems.push(format!("{id} 可以超過 {max} 級"));
        }
    }

    let (mut checked, mut skipped) = (0, Vec::new());
    for (at, a) in data.enchantments.iter().enumerate() {
        for b in &data.enchantments[at + 1..] {
            let exclusive = a.exclusive.contains(&b.id);
            // `/enchant` 也會檢查適用的物品，所以要找兩種附魔都能用的。
            let Some(item) = shared_item(data, a, b) else {
                if exclusive {
                    skipped.push(format!("{}＋{}", a.id, b.id));
                }
                continue;
            };
            hold(console, item)?;
            ensure!(applied(console, &a.id, 1)?, "{item} 不能加上 {}", a.id);
            if applied(console, &b.id, 1)? == exclusive {
                let says = if exclusive { "可以並存" } else { "互斥" };
                problems.push(format!("{} 和 {}：遊戲說{says}", a.id, b.id));
            }
            checked += 1;
        }
    }
    ensure!(problems.is_empty(), "{} 個不符：{}", problems.len(), problems.join("；"));
    let rest = if skipped.is_empty() {
        String::new()
    } else {
        format!("；沒有共用的物品、無法用這個方法核對：{}", skipped.join("、"))
    };
    Ok(format!("{} 種上限、{checked} 組互斥都相符{rest}", data.enchantments.len()))
}

fn shared_item<'a>(data: &VersionData, a: &'a EnchantmentData, b: &EnchantmentData) -> Option<&'a str> {
    let both = a.supported_items.iter().filter(|item| b.supported_items.contains(item));
    both.map(String::as_str).find(|item| data.item(item).is_some())
}

fn hold(console: &mut dyn Console, item: &str) -> Fallible<()> {
    let answer =
        console.ask(&format!("item replace entity {TARGET} weapon.mainhand with minecraft:{item}"))?.join("\n");
    ensure!(answer.starts_with("Replaced"), "盔甲座拿不到 {item}：{answer}");
    Ok(())
}

fn applied(console: &mut dyn Console, enchantment: &str, level: u32) -> Fallible<bool> {
    let answer = console.ask(&format!("enchant {TARGET} minecraft:{enchantment} {level}"))?.join("\n");
    match answer.as_str() {
        text if text.starts_with("Applied enchantment") => Ok(true),
        text if text.contains("cannot support that enchantment") || text.contains("higher than the maximum") => {
            Ok(false)
        }
        other => Err(format!("看不懂 /enchant 的回覆：{other}").into()),
    }
}

#[cfg(test)]
pub mod tests {
    use anvilkit_core::parse_item;

    use super::*;

    /// 假的主控台：箱子和盔甲座只記內容，規則來自內附資料。
    pub struct Fake {
        version: &'static str,
        /// 收到的物品怎麼存進箱子，用來模擬讀回不符。
        pub store: fn(String) -> String,
        chest: Option<String>,
        held: (String, Vec<String>),
        exclusive: fn(&str, &str) -> Option<bool>,
    }

    impl Fake {
        pub fn new(version: &'static str) -> Self {
            Self { version, store: |s| s, chest: None, held: Default::default(), exclusive: |_, _| None }
        }

        fn enchant(&mut self, id: &str, level: u32) -> String {
            let data = version_data(self.version).unwrap();
            let info = data.enchantment(id).unwrap();
            let clash = |other: &String| (self.exclusive)(id, other).unwrap_or_else(|| info.exclusive.contains(other));
            if level > info.max_level {
                return format!(
                    "{level} is higher than the maximum level of {} supported by that enchantment",
                    info.max_level
                );
            }
            if !info.supported_items.contains(&self.held.0) || self.held.1.iter().any(clash) {
                return format!("{} cannot support that enchantment", self.held.0);
            }
            self.held.1.push(id.into());
            format!("Applied enchantment {id} to Armor Stand's item")
        }
    }

    impl Console for Fake {
        fn ask(&mut self, command: &str) -> Fallible<Vec<String>> {
            let answer = if let Some((_, item)) = command.split_once("container.0 with ") {
                let parsed = parse_item(item, self.version).map_err(|e| e.message)?.item;
                if version_data(self.version).unwrap().item(&parsed.id).unwrap().experimental {
                    return Ok(vec![format!("Unknown item 'minecraft:{}'", parsed.id)]);
                }
                let stack = build_item(&parsed, self.version, &BuildOptions::default()).unwrap().stack_snbt;
                self.chest = Some((self.store)(stack));
                "Replaced a slot".into()
            } else if let Some((_, items)) = command.split_once("Items:[{Slot:0b,") {
                self.chest = Some((self.store)(format!("{{{}", items.strip_suffix("]}").unwrap())));
                "Modified block data".into()
            } else if command.starts_with("data get") {
                match &self.chest {
                    Some(stack) => format!("0, 100, 0 has the following block data: {stack}"),
                    None => "Found no elements matching Items[0]".into(),
                }
            } else if let Some((_, item)) = command.split_once("mainhand with minecraft:") {
                self.held = (item.into(), vec![]);
                "Replaced a slot on Armor Stand".into()
            } else if let Some((_, rest)) =
                command.split_once("limit=1] minecraft:").filter(|_| command.starts_with("enchant"))
            {
                let (id, level) = rest.split_once(' ').unwrap();
                self.enchant(id, level.parse()?)
            } else {
                if command.starts_with("setblock") {
                    self.chest = None;
                }
                if command.starts_with("execute if loaded") { "Test passed".into() } else { String::new() }
            };
            Ok(vec![answer])
        }
    }

    #[test]
    fn read_back_passes_only_when_everything_matches() {
        for version in KEEP {
            let detail = read_back(&mut Fake::new(version), version).unwrap();
            assert!(detail.contains("48 次都相符"), "{detail}");
        }
        let mut lossy = Fake { store: |s| s.replace("damage:249", "damage:248"), ..Fake::new("26.4.1") };
        let error = read_back(&mut lossy, "26.4.1").unwrap_err().to_string();
        assert!(error.starts_with("2 個不符") && error.contains("248"), "{error}");
        let mut silent = Fake { store: |_| String::new(), ..Fake::new("1.21.4") };
        assert!(read_back(&mut silent, "1.21.4").is_err());
    }

    #[test]
    fn enchantment_rules_are_compared_both_ways() {
        let detail = enchantments(&mut Fake::new(ENCHANT), ENCHANT).unwrap();
        assert!(detail.contains("42 種上限") && detail.contains("looting＋silk_touch"), "{detail}");
        for (rule, says) in [
            (
                (|a, b| (a == "smite" && b == "sharpness" || b == "smite" && a == "sharpness").then_some(false))
                    as fn(&str, &str) -> _,
                "可以並存",
            ),
            (|a, b| (a == "density" && b == "breach" || b == "density" && a == "breach").then_some(true), "互斥"),
        ] {
            let mut other = Fake { exclusive: rule, ..Fake::new(ENCHANT) };
            let error = enchantments(&mut other, ENCHANT).unwrap_err().to_string();
            assert!(error.starts_with("1 個不符") && error.contains(says), "{error}");
        }
    }

    #[test]
    fn experimental_items_must_be_refused() {
        assert_eq!(experimental(&mut Fake::new("1.21.3"), "1.21.3").unwrap(), "24 個都被拒絕");
    }

    #[test]
    fn only_an_explicit_agreement_counts() {
        for text in ["", "eula=false", "#eula=true", "eula=", "eula", "eula=true!"] {
            assert!(!accepts(text), "{text}");
        }
        assert!(accepts("eula=true") && accepts("#說明\r\neula=TRUE\r\n"));
    }

    /// 沒有使用者的同意就不能啟動，也不能替使用者建立檔案。
    #[test]
    fn nothing_starts_without_the_eula() {
        let folder = tempfile::tempdir().unwrap();
        let error = require_eula(folder.path()).unwrap_err().to_string();
        assert!(error.contains("https://aka.ms/MinecraftEULA") && error.contains("eula=true"), "{error}");
        let started = Server::start(Path::new("java"), Path::new("server.jar"), None, folder.path(), "1.21.4", &[]);
        assert_eq!(started.err().unwrap().to_string(), error);

        let mut report = Report::default();
        let args = ["T1", "--server", "--run", folder.path().to_str().unwrap()].map(str::to_owned);
        run(&args, &mut report);
        assert_eq!((report.passed, report.failed), (0, 1));
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
    }
}
