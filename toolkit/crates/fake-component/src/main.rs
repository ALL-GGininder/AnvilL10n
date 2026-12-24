//! 假元件：照介面規格第 2、3 節回答，狀態存在工作區資料夾，所以介面與 Agent 兩個程序看得到同一份。
//!
//! 只為了測試工具包，譯文檢查只有「代碼要保留」和「確認過的譯名要照用」兩條。

mod mods;
mod world;

use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::{env, fs, thread};

use serde_json::{Value, json};
use world::World;

/// 兩種模式都有的工具（介面規格 3.1）。
const COMMON: [&str; 5] = ["component_info", "progress", "next_batch", "submit_translations", "lookup_names"];
/// 只有介面模式才有的（3.2）。
const UI: [&str; 17] = [
    "list_workspaces",
    "select_workspace",
    "import_map",
    "list_texts",
    "edit_text",
    "set_status",
    "confirm_names",
    "list_names",
    "add_styles",
    "build",
    "check",
    "export",
    "list_snapshots",
    "restore",
    "export_table",
    "import_table",
    "job_status",
];

/// 寫入的工具，都可以指定 `workspace`。
const WRITES: [&str; 13] = [
    "reload_mods",
    "choose_mods",
    "skip_terms",
    "build_pack",
    "edit_text",
    "set_status",
    "confirm_names",
    "import_table",
    "export_table",
    "add_styles",
    "build",
    "restore",
    "export",
];

/// 模組翻譯多出來的，和沒有的。
const MODS: [&str; 8] = [
    "inspect_mods",
    "import_mods",
    "reload_mods",
    "mods_source",
    "list_mods",
    "choose_mods",
    "skip_terms",
    "build_pack",
];
const MAP_ONLY: [&str; 5] = ["import_map", "add_styles", "build", "check", "export"];

type Reply = Result<Value, Refusal>;

/// 拒絕的原因；`code` 是固定的代碼和有關的工作區（介面規格第 3 節）。
struct Refusal {
    message: String,
    code: Option<(&'static str, String)>,
}

impl<T: Into<String>> From<T> for Refusal {
    fn from(message: T) -> Self {
        Self { message: message.into(), code: None }
    }
}

type Report<'a> = &'a dyn Fn(&str, u8);

struct Service {
    ui: bool,
    /// `--kind mods`：模組翻譯。
    mods: bool,
    root: PathBuf,
    /// `--workspace`：固定的工作區。
    fixed: Option<String>,
    options: Value,
    jobs: Arc<Mutex<BTreeMap<String, Value>>>,
}

fn main() -> ExitCode {
    let exe = env::current_exe().expect("自己的位置");
    let options: Value = fs::read(exe.with_file_name("fake.json"))
        .ok()
        .and_then(|text| serde_json::from_slice(&text).ok())
        .unwrap_or_default();
    let args: Vec<String> = env::args().skip(1).collect();
    if let Some(command) = options["exec"].as_array() {
        let words: Vec<&str> = command.iter().filter_map(Value::as_str).collect();
        let status = Command::new(words[0]).args(&words[1..]).args(&args).status().expect("執行 exec");
        return ExitCode::from(status.code().unwrap_or(1) as u8);
    }
    if let Some(message) = options["crash_on_start"].as_str() {
        eprintln!("{message}");
        return ExitCode::from(3);
    }
    // `--kind mods` 在 `--workspaces` 之後、`--workspace` 之前；地圖沒有這個參數。
    let mods = args.get(5..7).is_some_and(|kind| kind == ["--kind", "mods"]);
    let args: Vec<String> = if mods { [&args[..5], &args[7..]].concat() } else { args };
    let ([serve, mode_flag, mode, root_flag, root, fixed @ ..], true) =
        (args.as_slice(), args.len() == 5 || (args.len() == 7 && args[5] == "--workspace"))
    else {
        eprintln!("參數不符合介面規格第 2 節：{args:?}");
        return ExitCode::from(2);
    };
    if [serve, mode_flag, root_flag] != ["serve", "--mode", "--workspaces"] || !["ui", "agent"].contains(&mode.as_str())
    {
        eprintln!("參數不符合介面規格第 2 節：{args:?}");
        return ExitCode::from(2);
    }
    fs::create_dir_all(root).expect("建立工作區資料夾");
    let fixed = fixed.last().cloned();
    let service = Service { ui: mode == "ui", mods, root: root.into(), fixed, options, jobs: Arc::default() };
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        if service.options["silent"].as_bool() == Some(true) {
            continue;
        }
        if let Some(answer) = service.answer(&line) {
            let mut out = std::io::stdout().lock();
            writeln!(out, "{answer}").and_then(|()| out.flush()).expect("寫到 stdout");
        }
    }
    if service.options["ignore_close"].as_bool() == Some(true) {
        thread::sleep(Duration::from_secs(120));
    }
    ExitCode::SUCCESS
}

impl Service {
    /// 一行 JSON-RPC；通知不必回答。
    fn answer(&self, line: &str) -> Option<Value> {
        let request: Value = serde_json::from_str(line).ok()?;
        let id = request.get("id")?.clone();
        let params = &request["params"];
        let result = match request["method"].as_str()? {
            "initialize" => json!({
                "protocolVersion": params["protocolVersion"],
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "anvill10n", "version": self.options["version"]},
            }),
            "ping" => json!({}),
            "tools/list" => {
                let names = COMMON.iter().chain(&UI).chain(&MODS).filter(|name| self.has(name));
                let tools: Vec<_> = names
                    .map(|name| json!({"name": name, "description": "假元件的工具", "inputSchema": {"type": "object"}}))
                    .collect();
                json!({"tools": tools})
            }
            "tools/call" => {
                let name = params["name"].as_str().unwrap_or_default();
                if self.options["crash_on_tool"].as_str() == Some(name) {
                    eprintln!("測試用的當機");
                    std::process::exit(3);
                }
                let reply = if self.has(name) {
                    self.call(name, &params["arguments"])
                } else {
                    Err(format!("沒有這個工具：{name}").into())
                };
                match reply {
                    Ok(value) => json!({
                        "content": [{"type": "text", "text": value.to_string()}], "structuredContent": value, "isError": false,
                    }),
                    Err(Refusal { message, code }) => {
                        let mut result = json!({"content": [{"type": "text", "text": message}], "isError": true});
                        if let Some((code, workspace)) = code {
                            result["structuredContent"] =
                                json!({"code": code, "message": message, "workspace": workspace});
                        }
                        result
                    }
                }
            }
            method => {
                let error = json!({"code": -32601, "message": format!("沒有這個方法：{method}")});
                return Some(json!({"jsonrpc": "2.0", "id": id, "error": error}));
            }
        };
        Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
    }

    fn has(&self, name: &str) -> bool {
        let is_ui = UI.contains(&name) && !(self.mods && MAP_ONLY.contains(&name));
        COMMON.contains(&name) || (self.ui && (is_ui || (self.mods && MODS.contains(&name))))
    }

    fn call(&self, name: &str, args: &Value) -> Reply {
        let word = |key: &str| args[key].as_str().ok_or_else(|| format!("缺少 {key}"));
        let words = |key: &str| -> Vec<String> {
            args[key].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()
        };
        let number = |key: &str, default: u64| args[key].as_u64().unwrap_or(default) as usize;
        if let Some(wanted) = args["workspace"].as_str().filter(|_| WRITES.contains(&name)) {
            let selected = self.selected()?;
            if selected != wanted {
                let message = format!("目前選的地圖是「{selected}」，不是「{wanted}」，所以沒有寫入任何內容。");
                return Err(Refusal { message, code: Some(("workspace_changed", selected)) });
            }
        }
        match name {
            "component_info" => Ok(json!({
                "game": env::var("ANVILL10N_MINECRAFT").ok(),
                "name": "anvill10n", "version": self.options["version"], "protocol": self.options["protocol"],
                "mode": if self.ui { "ui" } else { "agent" }, "pid": std::process::id(),
            })),
            "progress" => Ok(self.world()?.progress(&self.selected()?, self.ui)),
            "next_batch" => {
                if self.options["confirm_before_batch"].as_bool() == Some(true) {
                    self.change(|world| Ok(json!(world.finish_names())))?;
                }
                let answer = self.change(|world| Ok(world.next_batch(number("max_items", 40))))?;
                // 測試用這個檔案數取了幾批、是哪個階段的。
                let mut log = fs::OpenOptions::new().create(true).append(true).open(self.folder()?.join("batches.log"));
                writeln!(log.as_mut().expect("batches.log"), "{}", answer["stage"]).expect("寫入 batches.log");
                Ok(answer)
            }
            "submit_translations" => {
                let batch = word("batch")?;
                let items = args["translations"].as_array().ok_or("缺少 translations")?;
                self.change(|world| Ok(world.submit(batch, items)))
            }
            "lookup_names" => {
                let names: Vec<_> = self
                    .world()?
                    .entries
                    .iter()
                    .filter(|e| e.is_name() && e.translation.is_some())
                    .map(|e| json!({"source": e.source, "target": e.target(), "confirmed": e.confirmed}))
                    .collect();
                Ok(json!({"names": names}))
            }
            "list_workspaces" => {
                let selected = self.selected().unwrap_or_default();
                let mut found = Vec::new();
                for entry in fs::read_dir(&self.root).into_iter().flatten().flatten() {
                    let name = entry.file_name().into_string().unwrap_or_default();
                    let Ok(world) = World::load(&entry.path()) else { continue };
                    let progress = world.progress(&name, self.ui);
                    found.push(json!({
                        "name": name, "map_name": world.map_name, "version": "1.21.4", "form": world.form,
                        "stage": progress["stage"],
                        "translated": progress["counts"]["translated"], "total": progress["counts"]["total"],
                        "selected": name == selected, "problem": null,
                    }));
                }
                Ok(json!({"workspaces": found}))
            }
            "select_workspace" => {
                let name = word("name")?;
                World::load(&self.root.join(name)).map_err(|_| format!("找不到工作區：{name}"))?;
                self.select(name);
                Ok(json!({"workspace": name}))
            }
            "import_map" => {
                let source = PathBuf::from(word("path")?);
                if !source.exists() {
                    return Err(format!("找不到地圖：{}；請重新選擇", source.display()).into());
                }
                let wanted = args["name"].as_str().map(str::to_owned);
                let (root, texts) = (self.root.clone(), self.options["texts"].as_u64().unwrap_or(6) as usize);
                let styles = self.options["styles"].as_str().map(str::to_owned);
                self.start(move |report| {
                    report("複製地圖", 10);
                    let name = source.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    if name.contains("壞掉") {
                        return Err("這不是 Minecraft 地圖：找不到 level.dat。請選擇世界資料夾或 zip。".into());
                    }
                    report("抽取文字", 50);
                    let form = if source.is_dir() { "folder" } else { "zip" };
                    let world = World::new(&name, form, texts, styles.as_deref());
                    // 資料夾裡還有鎖定檔和目前選取的地圖，不能算進去。
                    let maps = fs::read_dir(&root).into_iter().flatten().flatten().filter(|e| e.path().is_dir()).count();
                    // 和真的元件一樣，檔名有英文時用檔名，已經有的不能再用。
                    let slug = name.to_lowercase().replace(|c: char| !c.is_ascii_alphanumeric(), "-");
                    let slug = Some(slug.trim_matches('-').to_owned()).filter(|slug| slug.len() >= 3);
                    let workspace = wanted.or(slug).unwrap_or_else(|| format!("map-{}", maps + 1));
                    let folder = root.join(&workspace);
                    if folder.exists() {
                        // 句子和真的元件不同：介面只能看代碼。
                        let message = "這個名稱已經有人用了".into();
                        return Err(Refusal { message, code: Some(("workspace_exists", workspace)) });
                    }
                    world.save(&folder);
                    Ok(json!({
                        "workspace": workspace, "map_name": name, "version": "1.21.4", "total": world.entries.len(), "warnings": [],
                    }))
                })
            }
            "list_texts" => {
                let world = self.world()?;
                let (filter, query) = (args["filter"].as_str().unwrap_or("all"), args["query"].as_str().unwrap_or(""));
                let filter = if filter == "skipped" { "skip" } else { filter };
                let found: Vec<_> = world
                    .entries
                    .iter()
                    .filter(|e| args["kind"].as_str().is_none_or(|kind| kind == e.kind))
                    .filter(|e| filter == "all" || filter == e.status)
                    .filter(|e| e.contains(query) && !e.is_hidden())
                    .filter(|e| args["mod"].as_str().is_none_or(|id| e.place.split('.').nth(1) == Some(id)))
                    .collect();
                let page: Vec<_> = found
                    .iter()
                    .skip(number("offset", 0))
                    .take(number("limit", 100))
                    .map(|e| e.view(world.colored))
                    .collect();
                Ok(json!({"total": found.len(), "revision": world.revision, "items": page}))
            }
            "list_names" => {
                let world = self.world()?;
                let query = args["query"].as_str().unwrap_or("");
                let found: Vec<_> = world.entries.iter().filter(|e| e.is_name() && e.contains(query)).collect();
                let page: Vec<_> = found
                    .iter()
                    .skip(number("offset", 0))
                    .take(number("limit", 100))
                    .map(|e| e.name_view(world.colored))
                    .collect();
                Ok(json!({"total": found.len(), "items": page}))
            }
            "add_styles" => {
                let folder = self.folder()?;
                self.start(move |report| {
                    report("讀取原始地圖的顏色", 20);
                    Ok(World::change(&folder, |world| {
                        world.colored = true;
                        world.revision += 1;
                        Ok(json!({"styles": world.entries.iter().filter(|e| e.markup.is_some()).count()}))
                    })?)
                })
            }
            "edit_text" => {
                let (id, text, base) = (word("id")?, word("translation")?, word("base_version")?);
                self.change(|world| world.edit(id, text, base, args["keep_simplified"] == json!(true)))
            }
            "set_status" => {
                let (ids, action) = (words("ids"), word("action")?);
                self.change(|world| Ok(json!({"changed": world.set_status(&ids, action)?})))
            }
            "confirm_names" => {
                let ids = if args["all"] == json!(true) { None } else { Some(words("ids")) };
                self.change(|world| {
                    Ok(json!({"confirmed": world.confirm_names(ids.as_deref()), "stage": world.stage()}))
                })
            }
            "build" => {
                let folder = self.folder()?;
                let batches: Option<Vec<u64>> =
                    args["batches"].as_array().map(|all| all.iter().filter_map(Value::as_u64).collect());
                self.start(move |report| {
                    report("從原圖重建", 20);
                    report("寫入譯文", 60);
                    let answer = World::change(&folder, |world| Ok(world.build(batches, true)))?;
                    report("檢查", 90);
                    Ok(answer)
                })
            }
            "inspect_mods" => {
                let paths = words("paths");
                if let Some(lost) = paths.iter().find(|path| !PathBuf::from(path).exists()) {
                    return Err(format!("找不到模組：{lost}；請重新選擇").into());
                }
                let version = self.options["mods_version"].clone();
                self.start(move |report| {
                    report("讀取模組", 50);
                    let name = PathBuf::from(&paths[0]).file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    let world = World::with_mods(&name);
                    Ok(json!({
                        "version": version, "name": name, "jars": world.mods.len(), "mods": world.mods.len(),
                        "missing": world.entries.len(), "versions": mods::VERSIONS,
                    }))
                })
            }
            "import_mods" => {
                let (paths, version) = (words("paths"), word("version")?.to_owned());
                let (root, wanted) = (self.root.clone(), args["name"].as_str().map(str::to_owned));
                self.start(move |report| {
                    report("讀取模組", 30);
                    let name = PathBuf::from(&paths[0]).file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    report("整理文字", 75);
                    let world = World::with_mods(&name);
                    let workspace = wanted.unwrap_or_else(|| "mods-1".into());
                    if root.join(&workspace).exists() {
                        let message = "這個名稱已經有人用了".into();
                        return Err(Refusal { message, code: Some(("workspace_exists", workspace)) });
                    }
                    world.save(&root.join(&workspace));
                    Ok(json!({
                        "workspace": workspace, "map_name": name, "version": version, "mods": world.mods.len(),
                        "missing": world.entries.len(), "warnings": [],
                    }))
                })
            }
            "mods_source" => {
                let is_new = self.world()?.mods.len() > 3;
                let outdated = self.options["outdated"].as_bool() == Some(true) && !is_new;
                Ok(json!({"paths": ["D:\\遊戲\\mods"], "version": "1.21.1", "versions": mods::VERSIONS, "outdated": outdated}))
            }
            "list_mods" => {
                let found = self.world()?.list_mods(args["query"].as_str().unwrap_or(""));
                let page: Vec<_> = found.iter().skip(number("offset", 0)).take(number("limit", 100)).collect();
                Ok(json!({"total": found.len(), "items": page, "include_same": false}))
            }
            "choose_mods" => self.change(|world| world.choose(args)),
            "skip_terms" => self.change(|world| Ok(world.skip_terms())),
            "reload_mods" => {
                let folder = self.folder()?;
                self.start(move |report| {
                    report("讀取模組", 40);
                    Ok(World::change(&folder, |world| Ok(world.reload()))?)
                })
            }
            "build_pack" => {
                let (folder, target) = (self.folder()?, PathBuf::from(word("path")?));
                self.start(move |report| {
                    report("整理譯文", 20);
                    let world = World::load(&folder)?;
                    let files = world.packed();
                    if files.is_empty() {
                        return Err("還沒有翻好的文字，所以沒有建立資源包。請先翻譯幾筆。".into());
                    }
                    report("寫入資源包", 60);
                    let entries: usize = world.list_mods("").iter().filter_map(|m| m["translated"].as_u64()).sum::<u64>() as usize;
                    fake_component::write_zip(&target, files.iter().map(|(name, text)| (name.clone(), text.as_slice())));
                    Ok(json!({"path": target, "mods": files.len(), "entries": entries, "untranslated": world.left()}))
                })
            }
            "restore" => {
                let (folder, id) = (self.folder()?, word("id")?.to_owned());
                let is_mods = self.mods;
                let blocked = self.options["block_restore"].as_bool() == Some(true);
                self.start(move |report| {
                    report("換回當時的譯文", 20);
                    World::change(&folder, |world| world.restore(&id).map(|()| Value::Null))?;
                    if is_mods {
                        return Ok(json!({"translated": 0}));
                    }
                    if blocked {
                        return Err(
                            "新的成品已經做好並保留，但舊的成品正被遊戲使用，還沒有換上。請關閉遊戲，再按一次產生"
                                .into(),
                        );
                    }
                    report("從原圖重建", 60);
                    Ok(World::change(&folder, |world| Ok(world.build(None, false)))?)
                })
            }
            "check" => Ok(json!({
                "errors": [], "warnings": [],
                "leftovers": [{"file": "data/harbor/dialog.json", "where": "第 4 行", "text": "Lost and found", "reason": "格式無法解析"}],
            })),
            "export" => {
                let (folder, target) = (self.folder()?, PathBuf::from(word("path")?));
                let replace = args["replace"].as_bool().unwrap_or(false);
                self.start(move |report| {
                    report("匯出", 20);
                    let world = World::load(&folder)?;
                    let built = world.built.as_ref().ok_or("還沒有建立中文地圖。請先建立再匯出。")?;
                    if target.exists() && !(replace && world.form == "zip" && target.is_file()) {
                        return Err(format!("匯出位置已經有東西，請先移走或換一個位置：{}", target.display()).into());
                    }
                    let text = serde_json::to_vec_pretty(built).unwrap();
                    if world.form == "zip" {
                        fake_component::write_zip(&target, [("lang.json".to_owned(), text.as_slice())]);
                    } else {
                        fs::create_dir_all(&target)
                            .and_then(|()| fs::write(target.join("lang.json"), &text))
                            .map_err(|e| e.to_string())?;
                    }
                    let not_built = world.translations().iter().filter(|(k, v)| built.get(*k) != Some(v)).count();
                    Ok(json!({"path": target, "files": 1, "not_built": not_built}))
                })
            }
            "list_snapshots" => {
                let world = self.world()?;
                let found: Vec<_> = world
                    .snapshots
                    .iter()
                    .rev()
                    .map(|s| json!({"id": s.id, "time": s.time, "note": s.note, "translated": s.translated}))
                    .collect();
                Ok(json!({"snapshots": found}))
            }
            "export_table" => {
                let world = self.world()?;
                let rows: Vec<_> = world
                    .entries
                    .iter()
                    .map(|e| format!("{}\t{}\t{}\t{}", e.id, e.place, e.source, e.translation.as_deref().unwrap_or("")))
                    .collect();
                fs::write(word("path")?, rows.join("\n"))
                    .map_err(|e| format!("不能寫入表格（{e}）。請先關閉 Excel。"))?;
                Ok(json!({"rows": rows.len(), "too_long": []}))
            }
            "import_table" => {
                let text =
                    fs::read_to_string(word("path")?).map_err(|e| format!("讀不到表格（{e}）。請先關閉 Excel。"))?;
                let (apply, keep) = (args["apply"] == json!(true), words("keep_simplified"));
                self.change(|world| Ok(world.import_table(&text, apply, &keep)))
            }
            "job_status" => {
                let job = word("job")?;
                let jobs = self.jobs.lock().unwrap();
                let lost = || format!("沒有這個工作：{job}；元件重新啟動後，先前的工作不會保留").into();
                jobs.get(job).cloned().ok_or_else(lost)
            }
            _ => unreachable!("上面已經檢查過名稱"),
        }
    }

    fn select(&self, name: &str) {
        fs::write(self.root.join("selected.json"), json!({"workspace": name}).to_string()).expect("寫入 selected.json");
    }

    fn selected(&self) -> Result<String, String> {
        if let Some(name) = &self.fixed {
            return if self.root.join(name).is_dir() { Ok(name.clone()) } else { Err(format!("找不到工作區：{name}")) };
        }
        let text = fs::read(self.root.join("selected.json")).unwrap_or_default();
        let found: Value = serde_json::from_slice(&text).unwrap_or_default();
        let name = found["workspace"].as_str().unwrap_or_default();
        if name.is_empty() || !self.root.join(name).is_dir() {
            return Err("請先在工具包裡選一張地圖".into());
        }
        Ok(name.into())
    }

    fn folder(&self) -> Result<PathBuf, String> {
        Ok(self.root.join(self.selected()?))
    }

    fn world(&self) -> Result<World, String> {
        World::load(&self.folder()?)
    }

    fn change(&self, action: impl FnOnce(&mut World) -> Result<Value, String>) -> Reply {
        Ok(World::change(&self.folder()?, action)?)
    }

    /// 背景工作；`work` 用收到的函式回報進度。
    fn start(&self, work: impl FnOnce(Report) -> Reply + Send + 'static) -> Reply {
        let mut jobs = self.jobs.lock().unwrap();
        if jobs.values().any(|job| job["state"] == "running") {
            return Err("另一個工作還在執行，請等它完成再試".into());
        }
        let id = format!("job-{}", jobs.len() + 1);
        jobs.insert(id.clone(), json!({"state": "running", "message": "準備中", "percent": 0}));
        let (all, name) = (self.jobs.clone(), id.clone());
        let crash = self.options["crash_in_job"].as_str().map(str::to_owned);
        let pause = Duration::from_millis(self.options["job_ms"].as_u64().unwrap_or(150));
        thread::spawn(move || {
            let set = |value: Value| all.lock().unwrap().insert(name.clone(), value);
            let report = |message: &str, percent: u8| {
                set(json!({"state": "running", "message": message, "percent": percent}));
                thread::sleep(pause);
                if crash.as_deref() == Some(message) {
                    eprintln!("測試用的當機");
                    std::process::exit(3);
                }
            };
            let done = match work(&report) {
                Ok(result) => json!({"state": "done", "message": "完成", "percent": 100, "result": result}),
                Err(Refusal { message, code }) => {
                    let mut failed = json!({"state": "failed", "message": message, "percent": 0, "error": message});
                    if let Some((code, workspace)) = code {
                        (failed["code"], failed["workspace"]) = (code.into(), workspace.into());
                    }
                    failed
                }
            };
            set(done);
        });
        Ok(json!({"job": id}))
    }
}
