//! T3 的驗收：`cargo run -p accept -- T3 …`（計畫 6.2 的 T3）。
//!
//! 1. 本機遊戲的每個物品都能用中文名稱找到。
//! 2. 兩條示範指令，經過 `anvilkit.exe mcp items` 讀懂再輸出，21 個版本都相同；看不懂的元件原樣保留。
//! 3. 固定的 5 題中文需求（`t3/tasks.json`）：先由假的 Agent 走一遍，加上 `--claude` 時再由 Claude Code 作答。
//! 4. 加上 `--server` 時，把示範指令和答案放進 8 個代表版本的伺服器再讀回（要使用者自己同意 EULA）。

mod agent;

use std::path::Path;

use anvilkit_core::data::{VERSIONS, short_id, version_data};
use anvilkit_core::game::Game;
use anvilkit_core::search::Names;
use anvilkit_core::{compare_items, parse_item, search_items};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tokio::process::Command;

pub use agent::main as fake_agent;
use agent::{Agent, Trouble, call, with_client};

use crate::data::Fallible;
use crate::t1::{CHEST, Console, load_chunk, on_servers, one};
use crate::{Outcome, Report, ensure};

const TASKS: &str = include_str!("t3/tasks.json");
const DEMOS: &str = include_str!("t3/demos.json");
/// 每題最多試幾次（計畫 6.2）。
const ATTEMPTS: u32 = 2;
const RULES: &str =
    "請用 anvilkit-items 的工具產生指令，不要自己寫。最後只回覆一行 /give 指令，不要加說明，也不要用程式碼區塊。";

/// 一題需求。
#[derive(Deserialize)]
pub struct Task {
    pub name: String,
    pub version: String,
    pub prompt: String,
    /// 答案必須符合的欄位，寫法和中介格式相同。沒有列出的欄位不能多出來，不管在哪一層。
    must: Value,
    /// 題目沒有說、填不填都可以的欄位，例如敘述要不要斜體。
    #[serde(default)]
    free: Vec<String>,
}

impl Task {
    pub fn all() -> Fallible<Vec<Self>> {
        Ok(serde_json::from_str(TASKS)?)
    }
}

/// 一條示範指令。五段寫法各一條，手動照各段的語法寫。
#[derive(Deserialize)]
struct Demo {
    name: String,
    /// 工具看不懂、必須原樣保留的部分。
    kept: Vec<String>,
    commands: Map<String, Value>,
}

impl Demo {
    fn all() -> Fallible<Vec<Self>> {
        Ok(serde_json::from_str(DEMOS)?)
    }

    fn command(&self, version: &str) -> Fallible<&str> {
        let info = VERSIONS.iter().find(|v| v.version == version).ok_or("不支援的版本")?;
        let syntax = serde_json::to_value(info.syntax)?;
        let command = self.commands.get(syntax.as_str().unwrap_or_default()).and_then(Value::as_str);
        Ok(command.ok_or(format!("{} 沒有 {version} 的寫法", self.name))?)
    }
}

/// 要交給伺服器核對的指令。
struct Answer {
    /// 誰的答案、哪一題。
    label: String,
    version: String,
    command: String,
    /// 必須符合的欄位，以及填不填都可以的欄位；示範指令沒有。
    wanted: Option<(Value, Vec<String>)>,
}

pub fn run(args: &[String], exe: &Path, report: &mut Report) {
    if !exe.is_file() {
        report.check("找到主程式", || {
            Err(format!("沒有 {}。請先執行 npm run pack，或用 --exe 指定。", exe.display()).into())
        });
        return;
    }
    let mut answers = Vec::new();
    report.check("用中文名稱找物品", chinese_names);
    report.check("兩條示範指令在 21 版來回相同", || demos(exe, &mut answers));
    report.check("第一次答錯時再試一次", || slip(exe));
    report.check("登入過期就停，不重試", || expired(exe));
    let tasks = match Task::all() {
        Ok(tasks) => tasks,
        Err(e) => return report.check("讀取題目", || Err(e)),
    };
    answers.extend(solve_all(&tasks, Agent::fake(exe, ""), report));
    if args.iter().any(|a| a == "--claude") {
        let model = args.iter().position(|a| a == "--model").and_then(|at| args.get(at + 1));
        answers.extend(solve_all(&tasks, Agent::claude(exe, model.map_or("haiku", String::as_str)), report));
    } else {
        println!("略過  Claude Code 的 5 題：加上 --claude 才會執行，會用掉一些額度。");
    }
    if args.iter().any(|a| a == "--server") {
        on_servers(args, report, |server, version, report| {
            report.check(&format!("{version} 讀回"), || read_back(server, version, &answers));
        });
    } else {
        println!("略過  伺服器讀回：加上 --server 才會執行，要先由使用者同意 EULA。");
    }
}

/// 本機遊戲語言檔裡的每個物品，用完整的中文名稱都要找得到，而且排在名稱不同的物品前面。
fn chinese_names() -> Outcome {
    let game = Game::locate(None)?;
    let version = game
        .versions()
        .into_iter()
        .find(|v| v.release && version_data(&v.id).is_some())
        .ok_or("沒有安裝支援的正式版")?
        .id;
    let names = Names::load(&game, &version)?;
    let mut count = 0;
    for item in version_data(&version).ok_or("沒有這個版本的資料")?.items.iter().filter(|i| i.id != "air") {
        let Some(name) = names.item(&item.id) else { continue };
        let found = search_items(name, &version, Some(&names), usize::MAX)?;
        // 有些物品的名稱相同，例如各種旗幟圖案。
        let mut same = found.items.iter().take_while(|hit| hit.name.as_deref().is_some_and(|n| n == name));
        ensure!(!found.approximate && same.any(|hit| hit.id == item.id), "用名稱找不到 {}", item.id);
        count += 1;
    }
    ensure!(count > 1000, "只有 {count} 個物品有中文名稱");
    Ok(format!("{version} 的語言檔，{count} 個物品全部找得到"))
}

/// 用真正的主程式來回一次。結果留給伺服器核對。
fn demos(exe: &Path, answers: &mut Vec<Answer>) -> Outcome {
    let demos = Demo::all()?;
    let mut command = Command::new(exe);
    command.args(["mcp", "items"]);
    let made = with_client(command, async |client| {
        let mut made = Vec::new();
        for demo in &demos {
            for info in &VERSIONS {
                let (version, original) = (info.version, demo.command(info.version)?);
                let label = format!("{}（{version}）", demo.name);
                let parsed = call(client, "parse_item", json!({"command": original, "version": version})).await?;
                let input = json!({"item": parsed["item"], "selector": parsed["selector"], "version": version});
                let built = call(client, "build_item", input).await?;
                let again = built["command"].as_str().ok_or("沒有指令")?;
                let differences = compare_items(original, again, version).map_err(|e| e.message)?;
                ensure!(differences.is_empty(), "{label}：{}", differences.join("；"));
                for kept in &demo.kept {
                    ensure!(again.contains(kept), "{label}：「{kept}」沒有原樣保留");
                }
                // 示範指令已經是工具的標準寫法，所以要逐字相同；這項檢查不經過 parse_item。
                ensure!(again == original, "{label}：文字不同\n{original}\n{again}");
                made.push(Answer { label, version: version.into(), command: again.into(), wanted: None });
            }
        }
        Ok(made)
    })?;
    let detail = format!("{} 次都逐字相同，{} 段看不懂的元件都保留", made.len(), demos[1].kept.len());
    answers.extend(made);
    Ok(detail)
}

fn slip(exe: &Path) -> Outcome {
    let tasks = Task::all()?;
    let mut agent = Agent::fake(exe, "slip")?;
    let (detail, _) = solve(&tasks[0], &mut agent).map_err(|(reason, _)| reason)?;
    ensure!(agent.asked == 2, "問了 {} 次，應該是 2 次", agent.asked);
    Ok(detail)
}

fn expired(exe: &Path) -> Outcome {
    let tasks = Task::all()?;
    let mut agent = Agent::fake(exe, "expired")?;
    let Err((reason, stop)) = solve(&tasks[0], &mut agent) else { return Err("登入過期卻有答案".into()) };
    ensure!(stop && agent.asked == 1, "問了 {} 次，應該只問 1 次就停", agent.asked);
    Ok(format!("只問 1 次；{reason}"))
}

fn solve_all(tasks: &[Task], agent: Fallible<Agent>, report: &mut Report) -> Vec<Answer> {
    let mut answers = Vec::new();
    let mut agent = match agent {
        Ok(agent) => agent,
        Err(e) => {
            report.check("準備 Agent", || Err(e));
            return answers;
        }
    };
    for (at, task) in tasks.iter().enumerate() {
        let label = format!("{} 第 {} 題（{}）{}", agent.name, at + 1, task.version, task.name);
        let mut stopped = false;
        report.check(&label, || match solve(task, &mut agent) {
            Ok((detail, command)) => {
                let wanted = Some((task.must.clone(), task.free.clone()));
                answers.push(Answer { label: label.clone(), version: task.version.clone(), command, wanted });
                Ok(detail)
            }
            Err((reason, stop)) => {
                stopped = stop;
                Err(reason.into())
            }
        });
        if stopped {
            println!("      其餘 {} 題沒有執行。", tasks.len() - at - 1);
            break;
        }
    }
    answers
}

/// 做一題，回傳說明和指令。失敗時回傳原因，以及是不是該整個停下來。
fn solve(task: &Task, agent: &mut Agent) -> Result<(String, String), (String, bool)> {
    let prompt = format!("{}\n\n{RULES}", task.prompt);
    let mut problems = Vec::new();
    for attempt in 1..=ATTEMPTS {
        match agent.ask(&prompt, attempt) {
            Ok(reply) => match check(&reply.text, task) {
                Ok(command) => {
                    let length = command.encode_utf16().count();
                    let detail = format!("第 {attempt} 次符合，{} 回合，指令 {length} 個字元", reply.turns);
                    return Ok((detail, command));
                }
                Err(e) => problems.push(format!("第 {attempt} 次：{e}")),
            },
            Err(Trouble::Again(reason)) => problems.push(format!("第 {attempt} 次：{reason}")),
            Err(Trouble::Stop(reason)) => return Err((reason, true)),
        }
    }
    Err((problems.join("；"), false))
}

/// 從回覆取出指令，並核對必須符合的欄位。
fn check(reply: &str, task: &Task) -> Fallible<String> {
    let mut commands: Vec<&str> = reply
        .lines()
        .filter_map(|line| line.find("/give ").map(|at| line[at..].trim_end_matches('`').trim_end()))
        .collect();
    commands.dedup();
    ensure!(commands.len() == 1, "回覆裡應該剛好有一條 /give 指令，卻有 {} 條", commands.len());
    let problems = differences(commands[0], &task.must, &task.free, &task.version)?;
    ensure!(problems.is_empty(), "{}", problems.join("；"));
    Ok(commands[0].into())
}

/// 指令（或讀回的物品）和題目不同的地方。
fn differences(command: &str, must: &Value, free: &[String], version: &str) -> Fallible<Vec<String>> {
    let parsed = parse_item(command, version).map_err(|e| format!("遊戲不會接受：{}", e.message))?;
    let actual = serde_json::to_value(parsed.item)?;
    let mut problems = Vec::new();
    matches(must, &actual, "", free, &mut problems);
    Ok(problems)
}

/// `actual` 有沒有符合 `must`。每一層都不能有多的欄位，除非 `may_add` 說可以。
fn matches(must: &Value, actual: &Value, path: &str, free: &[String], problems: &mut Vec<String>) {
    let inside = |key: &str| if path.is_empty() { key.to_owned() } else { format!("{path}.{key}") };
    match (must, actual) {
        (Value::Object(must), Value::Object(actual)) => {
            for (key, value) in must {
                match actual.get(key) {
                    Some(actual) => matches(value, actual, &inside(key), free, problems),
                    None => problems.push(format!("少了 {}", inside(key))),
                }
            }
            let more = actual.iter().filter(|(key, _)| !must.contains_key(*key));
            let more = more.filter(|(key, value)| !free.contains(&inside(key)) && !may_add(path, key, value));
            problems.extend(more.map(|(key, value)| format!("多了 {}：{value}", inside(key))));
        }
        (Value::Array(must), Value::Array(actual)) if must.len() == actual.len() => {
            for (at, (must, actual)) in must.iter().zip(actual).enumerate() {
                matches(must, actual, &inside(&at.to_string()), free, problems);
            }
        }
        (Value::Number(a), Value::Number(b))
            if a.as_f64().zip(b.as_f64()).is_some_and(|(a, b)| (a - b).abs() <= 1e-6) => {}
        (Value::String(a), Value::String(b)) if short_id(a) == short_id(b) => {}
        (must, actual) if must == actual => {}
        _ => problems.push(format!("{path} 應該是 {must}，實際是 {actual}")),
    }
}

/// 題目沒有列出，但不影響結果的欄位。
fn may_add(path: &str, key: &str, value: &Value) -> bool {
    match key {
        // 屬性的 ID 和名稱由工具產生，遊戲裡看不到。
        "id" | "name" => path.starts_with("attributes."),
        // 寫明沒有這些樣式，和不寫相同。斜體不同：名稱和敘述預設是斜體。
        "bold" | "underlined" | "strikethrough" | "obfuscated" => *value == Value::Bool(false),
        _ => false,
    }
}

/// 這個版本的每條指令，物品部分放進箱子再讀回，內容要和指令相同，也要符合題目。
fn read_back(console: &mut dyn Console, version: &str, answers: &[Answer]) -> Outcome {
    load_chunk(console)?;
    let mut problems = Vec::new();
    let mut count = 0;
    for answer in answers.iter().filter(|a| a.version == version) {
        count += 1;
        if let Err(e) = put(console, answer) {
            problems.push(format!("{}：{e}", answer.label));
        }
    }
    ensure!(problems.is_empty(), "{} 條不符：\n      {}", problems.len(), problems.join("\n      "));
    Ok(format!("{count} 條指令都被接受，讀回相符"))
}

fn put(console: &mut dyn Console, answer: &Answer) -> Fallible<()> {
    let selector = parse_item(&answer.command, &answer.version).map_err(|e| e.message)?.selector.unwrap_or_default();
    // 沒有玩家在線上，不能真的執行 /give；放進箱子用的是同一個物品參數。
    let (_, rest) = answer.command.split_once("give ").ok_or("不是 /give 指令")?;
    let item = rest.trim_start().strip_prefix(&selector).ok_or("指令裡沒有對象")?.trim_start();
    let replace = format!("item replace block {CHEST} container.0 with {item}");
    let stack = one(console, &answer.version, &replace, item)?;
    if let Some((must, free)) = &answer.wanted {
        let problems = differences(&stack, must, free, &answer.version)?;
        ensure!(problems.is_empty(), "讀回後{}", problems.join("；"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use anvilkit_core::{BuildOptions, Item, build_item};

    use super::*;
    use crate::data::KEEP;
    use crate::t1::tests::Fake;

    fn answer(task: &Task, change: impl Fn(&mut Value)) -> String {
        let mut item = task.must.clone();
        change(&mut item);
        let item: Item = serde_json::from_value(item).unwrap();
        build_item(&item, &task.version, &BuildOptions::default()).unwrap().command
    }

    /// 題目本身要合理：照必須符合的欄位產生的指令一定通過。
    #[test]
    fn the_required_fields_are_a_valid_answer() {
        let tasks = Task::all().unwrap();
        assert_eq!(tasks.len(), 5);
        for task in &tasks {
            let command = answer(task, |_| {});
            assert_eq!(check(&command, task).unwrap(), command, "{}", task.name);
            assert_eq!(check(&format!("好了：\n`{command}`\n"), task).unwrap(), command);
            assert!(KEEP.contains(&task.version.as_str()), "{} 不能用伺服器核對", task.name);
        }
    }

    #[test]
    fn wrong_answers_are_found() {
        let tasks = Task::all().unwrap();
        let wrong = |task: usize, change: fn(&mut Value)| {
            check(&answer(&tasks[task], change), &tasks[task]).unwrap_err().to_string()
        };
        for (error, part) in [
            (wrong(0, |item| item["base_stats"]["attack_damage"] = 8.into()), "base_stats.attack_damage 應該是 7"),
            (wrong(0, |item| item["custom_name"]["italic"] = Value::Null), "少了 custom_name.italic"),
            (wrong(1, |item| item["count"] = 1.into()), "少了 count"),
            (wrong(1, |item| item["enchantments"]["unbreaking"] = 3.into()), "多了 enchantments.unbreaking"),
            (wrong(2, |item| item["attributes"][0]["slot"] = "any".into()), "attributes.0.slot"),
            (wrong(3, |item| item["lore"][1]["color"] = "gray".into()), "lore.1.color"),
            (wrong(4, |item| item["glint"] = true.into()), "多了 glint"),
            // 題目沒有要求的內容，在哪一層都要發現。
            (wrong(0, |item| item["base_stats"]["attack_speed"] = 4.into()), "多了 base_stats.attack_speed"),
            (wrong(0, |item| item["custom_name"]["bold"] = true.into()), "多了 custom_name.bold"),
            (wrong(0, |item| item["custom_name"]["extra"] = json!([{"text": "XX"}])), "多了 custom_name.extra"),
            (
                wrong(0, |item| {
                    item["attributes"] = json!([{"attribute": "luck", "amount": 1, "operation": "add_value"}])
                }),
                "多了 attributes",
            ),
            (wrong(3, |item| item["lore"][0]["extra"] = json!([{"text": "XX"}])), "多了 lore.0.extra"),
            (wrong(3, |item| item["lore"][0]["bold"] = true.into()), "多了 lore.0.bold"),
        ] {
            assert!(error.contains(part), "{error}");
        }
        // 意思相同，或題目沒有說的寫法，不能算錯。
        let same = |task: usize, change: fn(&mut Value)| check(&answer(&tasks[task], change), &tasks[task]).unwrap();
        same(0, |item| item["custom_name"]["bold"] = false.into());
        same(0, |item| item["base_stats"]["attack_speed"] = 1.6.into());
        same(2, |item| item["attributes"][0]["id"] = "my_health".into());
        same(3, |item| item["lore"][0]["italic"] = false.into());
        // 蓋掉原本的防禦值：遊戲會接受，但不符合題目。
        let bare = r#"/give @p netherite_chestplate[unbreakable={},attribute_modifiers={modifiers:[{type:"generic.max_health",id:"hp",amount:20,operation:"add_value",slot:"chest"}]}]"#;
        assert!(check(bare, &tasks[2]).unwrap_err().to_string().contains("多了 extra"));
        assert!(check("我不會", &tasks[0]).unwrap_err().to_string().contains("0 條"));
        let broken = check("/give @p iron_sword[", &tasks[0]).unwrap_err().to_string();
        assert!(broken.contains("遊戲不會接受"), "{broken}");
    }

    /// 伺服器這一段還沒有真正執行過，先用假的主控台確認：相同才通過，改到內容會被發現。
    #[test]
    fn read_back_needs_the_same_item() {
        let tasks = Task::all().unwrap();
        for version in KEEP {
            let demos = Demo::all().unwrap().into_iter().map(|demo| Answer {
                command: demo.command(version).unwrap().into(),
                label: demo.name,
                version: version.into(),
                wanted: None,
            });
            let tasks = tasks.iter().filter(|task| task.version == version).map(|task| Answer {
                label: task.name.clone(),
                version: version.into(),
                command: answer(task, |_| {}),
                wanted: Some((task.must.clone(), task.free.clone())),
            });
            let answers: Vec<_> = demos.chain(tasks).collect();
            let detail = read_back(&mut Fake::new(version), version, &answers).unwrap();
            assert!(detail.starts_with(&format!("{} 條", answers.len())), "{detail}");
            let mut lossy = Fake::new(version);
            lossy.store = |s| s.replace("王者", "國王");
            assert!(read_back(&mut lossy, version, &answers).is_err());
        }
    }
}
