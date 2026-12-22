//! 產生內附的版本資料：`cargo run -p accept -- data …`（計畫 5.5）。
//!
//! 1. 依 Mojang 官方版本清單下載 `server.jar`，核對 SHA-1。
//! 2. 執行 jar 裡的官方資料產生器 `net.minecraft.data.Main`。這不會啟動伺服器，也不需要 EULA。
//! 3. 整理成 `crates/core/data/versions.zip`。
//! 4. 從寫好的檔案讀回來，和 `misode/mcmeta` 比對（有給 `--mcmeta` 時）。
//!
//! 每一版完成後會留下標記，重跑時跳過；要重新產生就刪掉那個版本的資料夾。

mod compare;
mod convert;

use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::thread;

use anvilkit_core::data::{Bundle, VERSIONS, VersionData};
use serde_json::Value;
use sha1::{Digest, Sha1};

use crate::{Outcome, Report, ensure};

pub type Fallible<T> = Result<T, Box<dyn std::error::Error>>;

const MANIFEST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const OUTPUT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../core/data/versions.zip");
/// 後面還要啟動伺服器的 8 個代表版本，保留 `server.jar`；其他的產生資料後就刪除（計畫 5.5）。
pub const KEEP: [&str; 8] = ["1.20.6", "1.21.1", "1.21.3", "1.21.4", "1.21.8", "1.21.11", "26.1", "26.4.1"];
const JOBS: usize = 4;
/// 資料產生器輸出裡需要的部分，其他的不留。舊版的標籤資料夾是 `items`，新版是 `item`。
const NEEDED: [&str; 5] = [
    "reports",
    "data/minecraft/enchantment",
    "data/minecraft/tags/enchantment",
    "data/minecraft/tags/item",
    "data/minecraft/tags/items",
];

pub fn run(args: &[String], report: &mut Report) {
    let option = |name: &str| args.iter().position(|a| a == name).and_then(|at| args.get(at + 1)).map(PathBuf::from);
    let (Some(servers), Some(java21), Some(java25)) = (option("--servers"), option("--java21"), option("--java25"))
    else {
        report.check("參數", || Err("需要 --servers、--java21、--java25。".into()));
        return;
    };

    let mut manifest = None;
    report.check("官方版本清單", || {
        let list = download_json(MANIFEST, &servers.join("manifest.json"), None)?;
        let detail = same_releases(&list)?;
        manifest = Some(list);
        Ok(detail)
    });
    let Some(manifest) = manifest else { return };

    let queue = Mutex::new(VERSIONS.iter().map(|v| v.version).collect::<VecDeque<_>>());
    let results = Mutex::new(Vec::new());
    thread::scope(|scope| {
        for _ in 0..JOBS {
            scope.spawn(|| {
                while let Some(version) = { queue.lock().unwrap().pop_front() } {
                    let java = if version.starts_with("1.") { &java21 } else { &java25 };
                    // 執行緒之間只傳文字，錯誤型別不必能跨執行緒。
                    let result = generate(version, &manifest, &servers, java).map_err(|e| e.to_string());
                    eprintln!("{version}：{}", result.as_deref().unwrap_or_else(|e| e));
                    results.lock().unwrap().push((version, result));
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|(version, _)| VERSIONS.iter().position(|v| v.version == *version));
    let complete = results.iter().all(|(_, result)| result.is_ok());
    for (version, result) in results {
        report.check(&format!("產生 {version}"), || Ok(result?));
    }
    if !complete {
        return;
    }

    let mut written = None;
    report.check("整理成內附資料", || {
        let (detail, versions) = bundle(&servers)?;
        written = Some(versions);
        Ok(detail)
    });
    let (Some(versions), Some(mcmeta)) = (written, option("--mcmeta")) else { return };
    compare::run(&versions, &mcmeta, report);
}

/// 程式支援的版本，必須就是官方清單裡 1.20.5 起的全部正式版。
fn same_releases(manifest: &Value) -> Outcome {
    let mut official: Vec<&str> = entries(manifest)
        .filter(|v| v["type"] == "release")
        .map(|v| v["id"].as_str().unwrap_or_default())
        .take_while(|id| *id != "1.20.4")
        .collect();
    official.reverse();
    let supported: Vec<&str> = VERSIONS.iter().map(|v| v.version).collect();
    let new: Vec<_> = official.iter().filter(|id| !supported.contains(id)).collect();
    let gone: Vec<_> = supported.iter().filter(|id| !official.contains(id)).collect();
    ensure!(gone.is_empty(), "官方清單裡沒有：{gone:?}");
    ensure!(new.is_empty(), "官方有新版本，還沒加進 VERSIONS：{new:?}");
    ensure!(official == supported, "順序和官方清單不同");
    Ok(format!("{} 個正式版，和程式的清單相同", official.len()))
}

fn entries(manifest: &Value) -> impl Iterator<Item = &Value> {
    manifest["versions"].as_array().into_iter().flatten()
}

fn generate(version: &str, manifest: &Value, servers: &Path, java: &Path) -> Outcome {
    let dir = servers.join(version);
    let jar = dir.join("server.jar");
    let generated = dir.join("generated");
    if generated.join("done").is_file() && (jar.is_file() || !KEEP.contains(&version)) {
        return Ok("先前已完成".into());
    }
    fs::create_dir_all(&dir)?;

    let entry = entries(manifest).find(|v| v["id"] == version).ok_or("官方清單裡沒有這個版本")?;
    let info = download_json(text(&entry["url"])?, &dir.join("version.json"), Some(text(&entry["sha1"])?))?;
    let server = &info["downloads"]["server"];
    let sha1 = text(&server["sha1"])?;
    if !jar.is_file() || sha1_of(&jar)? != sha1 {
        download(text(&server["url"])?, &jar, Some(sha1))?;
    }
    let size = fs::metadata(&jar)?.len();
    ensure!(Some(size) == server["size"].as_u64(), "server.jar 的大小和官方描述檔不同");

    // jar 會把函式庫解到目前的資料夾，所以在暫時的資料夾執行，用完就刪。
    let run = dir.join("run");
    if run.exists() {
        fs::remove_dir_all(&run)?;
    }
    fs::create_dir_all(&run)?;
    let log = File::create(dir.join("datagen.log"))?;
    let status = Command::new(java)
        .args(["-DbundlerMainClass=net.minecraft.data.Main", "-Xmx2G", "-jar"])
        .arg(&jar)
        .args(["--reports", "--server", "--output", "out"])
        .current_dir(&run)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .status()?;
    ensure!(status.success(), "資料產生器失敗（{status}），記錄在 {}", dir.join("datagen.log").display());

    if generated.exists() {
        fs::remove_dir_all(&generated)?;
    }
    for part in NEEDED {
        let from = run.join("out").join(part);
        if from.is_dir() {
            let to = generated.join(part);
            fs::create_dir_all(to.parent().unwrap())?;
            fs::rename(from, to)?;
        }
    }
    let mut about = zip::ZipArchive::new(File::open(&jar)?)?;
    io::copy(&mut about.by_name("version.json")?, &mut File::create(generated.join("version.json"))?)?;
    fs::remove_dir_all(&run)?;
    File::create(generated.join("done"))?;
    let kept = KEEP.contains(&version);
    if !kept {
        fs::remove_file(&jar)?;
    }
    Ok(format!("SHA-1 相符，{:.1} MB{}", size as f64 / 1e6, if kept { "，保留 jar" } else { "，jar 已刪除" }))
}

fn bundle(servers: &Path) -> Fallible<(String, Vec<VersionData>)> {
    let mut versions = Vec::new();
    for info in &VERSIONS {
        let dir = servers.join(info.version).join("generated");
        versions.push(convert::version(info, &dir).map_err(|e| format!("{}：{e}", info.version))?);
    }
    convert::borrow_enchantments(&mut versions, servers)?;
    convert::fill_armor(&mut versions)?;
    convert::mark_experimental(&mut versions)?;
    let bytes = Bundle::pack(&versions).write()?;
    let output = Path::new(OUTPUT);
    fs::create_dir_all(output.parent().unwrap())?;
    fs::write(output, &bytes)?;

    // 後面的比對用讀回來的資料，才會連壓縮與合併一起檢查。
    let stored = Bundle::read(&fs::read(output)?)?;
    let read: Vec<_> = (0..versions.len()).map(|at| stored.clone().unpack(at)).collect();
    ensure!(read == versions, "寫入後讀回的內容不同");
    let raw = serde_json::to_vec(&stored)?.len();
    Ok((format!("{} 位元組（壓縮前 {raw}）", bytes.len()), read))
}

fn text(value: &Value) -> Fallible<&str> {
    Ok(value.as_str().ok_or("官方描述檔的格式和預期不同")?)
}

fn download_json(url: &str, to: &Path, sha1: Option<&str>) -> Fallible<Value> {
    download(url, to, sha1)?;
    Ok(serde_json::from_slice(&fs::read(to)?)?)
}

/// 用系統的 curl 下載；雜湊不符時不留下檔案。
fn download(url: &str, to: &Path, sha1: Option<&str>) -> Fallible<()> {
    ensure!(url.starts_with("https://piston-"), "不是 Mojang 的下載網址：{url}");
    fs::create_dir_all(to.parent().unwrap())?;
    let part = to.with_extension("part");
    let status = Command::new("curl")
        .args([
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--proto-redir",
            "=https",
            "--retry",
            "5",
            "--output",
        ])
        .arg(&part)
        .arg(url)
        .status()?;
    ensure!(status.success(), "下載失敗（curl {status}）：{url}");
    if let Some(expected) = sha1 {
        let actual = sha1_of(&part)?;
        if actual != expected {
            fs::remove_file(&part)?;
            return Err(format!("SHA-1 不符：{url} 應為 {expected}，實際 {actual}").into());
        }
    }
    fs::rename(part, to)?;
    Ok(())
}

fn sha1_of(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha1::new();
    let mut buffer = vec![0; 1 << 16];
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect()),
            n => hasher.update(&buffer[..n]),
        }
    }
}
