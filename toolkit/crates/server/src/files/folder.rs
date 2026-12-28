//! 一個伺服器的資料夾：`%LOCALAPPDATA%\AnvilKit\servers\<編號>`（計畫 4.4）。

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime};

use anvilkit_component::Home;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};

use crate::backup::retry;
use crate::console::Core;

/// `server.json` 的格式。
const FORMAT: u64 = 1;
const SHARING_VIOLATION: i32 = 32;
/// 等別的程序改完，最多等這麼久。改一次只要幾毫秒。
const TURN: Duration = Duration::from_secs(10);
pub const SERVER_JAR: &str = "server.jar";

/// 備份存到哪裡。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    #[default]
    Local,
    Google,
    CloudFolder,
}

/// 什麼時候不讓電腦睡眠。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Awake {
    #[default]
    Off,
    /// 有玩家在線時。
    Players,
    /// 伺服器執行時。
    Running,
}

/// 多久備份一次。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Every {
    #[default]
    Off,
    Hours,
    Day,
    Week,
    Month,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackupPlan {
    pub every: Every,
    /// 每 N 小時、星期幾（0 是星期日）或幾號；依 `every` 而定。
    pub number: u32,
    /// 幾點幾分，例如 `04:00`。
    pub at: String,
    /// 留幾份自動備份。
    pub keep: u32,
    /// 本機的備份資料夾；`None` 是預設的位置。
    pub folder: Option<PathBuf>,
    pub to: Place,
    pub cloud_folder: Option<PathBuf>,
}

impl Default for BackupPlan {
    fn default() -> Self {
        Self {
            every: Every::Day,
            number: 1,
            at: "04:00".into(),
            keep: 10,
            folder: None,
            to: Place::Local,
            cloud_folder: None,
        }
    }
}

/// 換版本之前的樣子。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Previous {
    pub version: String,
    /// 舊的 jar 現在叫什麼，以及原來的名稱。
    pub jar: String,
    pub named: String,
    /// 強制做的那一份備份；還沒有世界時是 `None`。
    #[serde(default)]
    pub backup: Option<String>,
    /// 換之前是哪一種伺服器；沒有換種類時是 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub core: Option<Core>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<u32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub test_build: bool,
    /// 換之前指定的 Java。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub java: Option<PathBuf>,
}

/// `server.json`。`None` 是使用預設值。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    pub format: u64,
    pub core: Core,
    pub name: String,
    pub version: String,
    /// 伺服器檔案的位置；`None` 是資料夾裡的 `files`。
    #[serde(default)]
    pub folder: Option<PathBuf>,
    /// Paper 的第幾次建置，以及是不是測試版。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<u32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub test_build: bool,
    /// 匯入的伺服器用別的檔名；`None` 是 `server.jar`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jar: Option<String>,
    #[serde(default)]
    pub java: Option<PathBuf>,
    pub memory_mb: u32,
    #[serde(default)]
    pub backup: BackupPlan,
    #[serde(default)]
    pub awake: Awake,
    /// 當掉後自動重開。
    #[serde(default)]
    pub restart: bool,
    /// 換版本之後還沒有成功啟動過；可以回到這一版。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<Previous>,
    /// 不認得的欄位照樣留著。
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

impl Config {
    pub fn new(name: &str, version: &str) -> Self {
        Self {
            format: FORMAT,
            core: Core::Vanilla,
            name: name.into(),
            version: version.into(),
            folder: None,
            build: None,
            test_build: false,
            jar: None,
            java: None,
            memory_mb: 2048,
            backup: BackupPlan::default(),
            awake: Awake::Off,
            restart: false,
            previous: None,
            other: Map::new(),
        }
    }
}

/// 設定檔不能用的原因。這種伺服器只列出來，不啟動也不修改。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unusable {
    /// 新版的 AnvilKit 做的。
    Newer,
    Broken(String),
}

impl std::fmt::Display for Unusable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Newer => write!(f, "這個伺服器是新版的 AnvilKit 建立的，請更新 AnvilKit。"),
            Self::Broken(reason) => write!(f, "讀不懂這個伺服器的設定（{reason}）。"),
        }
    }
}

impl std::error::Error for Unusable {}

fn parse(text: &[u8]) -> Result<Config, Unusable> {
    let value: Value = serde_json::from_slice(text).map_err(|e| Unusable::Broken(e.to_string()))?;
    // 先看格式和種類，才分得出是比較新，還是真的壞了。
    match value["format"].as_u64() {
        Some(FORMAT) => {}
        Some(format) if format > FORMAT => return Err(Unusable::Newer),
        _ => return Err(Unusable::Broken("沒有 format".into())),
    }
    if value["core"].is_string() && serde_json::from_value::<Core>(value["core"].clone()).is_err() {
        return Err(Unusable::Newer);
    }
    // 新版多出來的選項，這一版不認得。
    let newer = |e: &serde_json::Error| e.to_string().starts_with("unknown variant");
    serde_json::from_value(value).map_err(|e| if newer(&e) { Unusable::Newer } else { Unusable::Broken(e.to_string()) })
}

/// 全部的伺服器。
#[derive(Debug, Clone)]
pub struct Servers(PathBuf);

impl Servers {
    pub fn new(home: &Home) -> Self {
        Self(home.path().join("servers"))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// 編號只能是小寫英數字和 `-`，才不會跑到別的資料夾，也能直接當管道的名稱。
    pub fn folder(&self, id: &str) -> Option<Folder> {
        let valid = (1..=40).contains(&id.len())
            && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !id.starts_with('-');
        valid.then(|| Folder { id: id.into(), path: self.0.join(id) })
    }

    /// 有 `server.json` 的資料夾，照編號排。沒有開過這個功能時是空的，也不建立資料夾。
    pub fn list(&self) -> Vec<Folder> {
        let mut found: Vec<Folder> = fs::read_dir(&self.0)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| self.folder(entry.file_name().to_str()?))
            .filter(|folder| folder.config_file().is_file())
            .collect();
        found.sort_by(|a, b| a.id.cmp(&b.id));
        found
    }
}

#[derive(Debug, Clone)]
pub struct Folder {
    pub id: String,
    path: PathBuf,
}

impl Folder {
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn config_file(&self) -> PathBuf {
        self.path.join("server.json")
    }

    pub fn config(&self) -> Result<Config, Unusable> {
        let text = fs::read(self.config_file()).map_err(|e| Unusable::Broken(e.to_string()))?;
        parse(&text)
    }

    /// 寫入設定。現在的檔案讀不懂時不蓋掉。
    pub fn save(&self, config: &Config) -> io::Result<()> {
        if self.config_file().exists() {
            self.config().map_err(io::Error::other)?;
        }
        write_json(&self.config_file(), config)
    }

    /// 讀出設定、改好再寫回去。視窗和保管程序是不同的程序，一次只讓一個改，才不會蓋掉對方剛改的。
    pub fn change<T>(&self, action: impl FnOnce(&mut Config) -> T) -> io::Result<T> {
        let _turn = self.turn("config.lock")?;
        let before = self.config().map_err(io::Error::other)?;
        let mut after = before.clone();
        let result = action(&mut after);
        if after != before {
            write_json(&self.config_file(), &after)?;
        }
        Ok(result)
    }

    /// 伺服器本身的檔案。
    pub fn files(&self, config: &Config) -> PathBuf {
        config.folder.clone().unwrap_or_else(|| self.path.join("files"))
    }

    pub fn jar(&self, config: &Config) -> PathBuf {
        self.files(config).join(config.jar.as_deref().unwrap_or(SERVER_JAR))
    }

    /// 遊戲本身的 jar：讀版本、語言檔和格式。Paper 的 jar 裡沒有這些，另外放一份官方的。
    pub fn game_jar(&self, config: &Config) -> PathBuf {
        if config.core == Core::Paper { crate::paper::official(self, config) } else { self.jar(config) }
    }

    pub fn run_file(&self) -> PathBuf {
        self.path.join("run.json")
    }

    /// 上次關閉花了多久。
    pub fn stop_file(&self) -> PathBuf {
        self.path.join("stop.json")
    }

    pub fn events(&self) -> PathBuf {
        self.path.join("events.jsonl")
    }

    /// 上次當掉或啟動失敗時，主控台的最後幾行。
    pub fn last_lines(&self) -> PathBuf {
        self.path.join("last.txt")
    }

    /// 從 `server.jar` 讀出來的英文語言檔；換版本時要刪掉。
    pub fn lang_file(&self) -> PathBuf {
        self.path.join("lang.json")
    }

    /// 保管程序獨占這個檔案；已經有另一個時是 `None`。程序不管怎麼結束，Windows 都會放開。
    pub fn lock(&self) -> io::Result<Option<File>> {
        self.hold("run.lock")
    }

    /// 獨占這個資料夾裡的一個檔案，用來和別的程序輪流；正被別人獨占時是 `None`。
    pub fn hold(&self, name: &str) -> io::Result<Option<File>> {
        fs::create_dir_all(&self.path)?;
        hold(&self.path.join(name))
    }

    /// 和 [`Self::hold`] 相同，但是等別的程序放開。
    ///
    /// 先占住「下一個」再等：放開之後馬上又要拿的，要排在後面。只隔一陣子看一次的話，
    /// 對方放開的空檔太短，一直看不到，磁碟慢的時候會等到放棄。
    pub fn turn(&self, name: &str) -> io::Result<File> {
        let begin = Instant::now();
        let wait = |name: &str| loop {
            if let Some(held) = self.hold(name)? {
                return Ok(held);
            }
            if begin.elapsed() > TURN {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "別的程式一直占著伺服器的紀錄"));
            }
            sleep(Duration::from_millis(5));
        };
        let _next = wait(&format!("{name}.next"))?;
        wait(name)
    }
}

/// 獨占一個檔案；正被別人獨占時是 `None`。程序不管怎麼結束，Windows 都會放開。
pub fn hold(path: &Path) -> io::Result<Option<File>> {
    match OpenOptions::new().write(true).create(true).truncate(false).share_mode(0).open(path) {
        Ok(file) => Ok(Some(file)),
        Err(e) if e.raw_os_error() == Some(SHARING_VIOLATION) => Ok(None),
        Err(e) => Err(e),
    }
}

/// 還沒寫完的檔名：後面多了 `.part`。
pub fn part(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".part");
    name.into()
}

/// 先寫暫存檔再換名，中途當掉時舊的還在。
pub fn write_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let part = part(path);
    let written = File::create(&part).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    // 防毒軟體可能正在看剛寫好的檔案。
    written.and_then(|()| retry(|| fs::rename(&part, path))).inspect_err(|_| _ = fs::remove_file(&part))
}

/// 改過之後過了一陣子，時間相同才能當成沒有再改。Windows 記的時間大約 16 毫秒才跳一次，
/// 剛看過、馬上又改一次的，時間可能完全相同。每秒看一次，所以每次改變都至少會看兩次。
pub fn is_settled(changed: SystemTime) -> bool {
    changed.elapsed().is_ok_and(|passed| passed > Duration::from_secs(2))
}

pub fn write_json(path: &Path, value: &impl Serialize) -> io::Result<()> {
    let mut text = serde_json::to_vec_pretty(value)?;
    text.push(b'\n');
    write_file(path, &text)
}

/// 沒有這個檔案時是 `None`。
pub fn read_json<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    match fs::read(path) {
        Ok(text) => Ok(Some(serde_json::from_slice(&text)?)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn servers() -> (tempfile::TempDir, Servers) {
        let dir = tempfile::tempdir().unwrap();
        let servers = Servers::new(&Home::at(dir.path()));
        (dir, servers)
    }

    #[test]
    fn ids_stay_inside_the_folder() {
        let (_dir, servers) = servers();
        for bad in ["", "..", "a/b", r"a\b", "A", "a b", "中文", "-a", &"a".repeat(41)] {
            assert!(servers.folder(bad).is_none(), "{bad}");
        }
        assert!(servers.folder("weekend-2").is_some());
        assert!(servers.list().is_empty());
        assert!(!servers.path().exists(), "只看清單不建立資料夾");
    }

    #[test]
    fn unknown_fields_survive() {
        let (_dir, servers) = servers();
        let folder = servers.folder("a").unwrap();
        let mut config = Config::new("週末生存", "1.21.11");
        config.other.insert("later".into(), Value::from(3));
        folder.save(&config).unwrap();
        assert_eq!(folder.config().unwrap(), config);
        assert_eq!(servers.list().len(), 1);
        assert_eq!(folder.files(&config), folder.path().join("files"));
    }

    #[test]
    fn the_example_in_the_plan_is_readable() {
        let text = r#"{ "format": 1, "core": "vanilla", "name": "週末生存", "version": "1.21.11", "folder": null,
            "java": null, "memory_mb": 4096, "backup": { "every": "day", "at": "04:00", "keep": 10, "folder": null,
            "to": "local", "cloud_folder": null } }"#;
        let config = parse(text.as_bytes()).unwrap();
        assert_eq!((config.memory_mb, config.backup), (4096, BackupPlan::default()));
    }

    /// P6-U1 第 14 條：不認得的只列出來，也不蓋掉。
    #[test]
    fn newer_or_broken_settings_are_not_touched() {
        let (_dir, servers) = servers();
        let folder = servers.folder("a").unwrap();
        fs::create_dir_all(folder.path()).unwrap();
        for (text, newer) in [
            (r#"{"format":2}"#, true),
            (r#"{"format":1,"core":"forge","name":"a","version":"1","memory_mb":1}"#, true),
            (r#"{"format":1,"core":"vanilla","name":"a","version":"1","memory_mb":1,"awake":"night"}"#, true),
            (r#"{"format":1,"core":"vanilla"}"#, false),
            ("{}", false),
            ("", false),
        ] {
            fs::write(folder.config_file(), text).unwrap();
            assert_eq!(folder.config().unwrap_err() == Unusable::Newer, newer, "{text}");
            assert!(folder.save(&Config::new("b", "1")).is_err());
            assert_eq!(fs::read_to_string(folder.config_file()).unwrap(), text);
            assert_eq!(servers.list().len(), 1);
        }
    }

    #[test]
    fn only_one_keeper_at_a_time() {
        let (_dir, servers) = servers();
        let folder = servers.folder("a").unwrap();
        let first = folder.lock().unwrap();
        assert!(first.is_some());
        assert!(folder.lock().unwrap().is_none());
        drop(first);
        assert!(folder.lock().unwrap().is_some());
        // 只是看狀態時，剛移到資源回收筒的資料夾不能又冒出來。
        fs::remove_dir_all(folder.path()).unwrap();
        assert_eq!(crate::link::presence(&folder).unwrap(), crate::link::Presence::Stopped);
        assert!(!folder.path().exists());
    }

    /// 視窗存備份的方式時，保管程序可能正好在記下新版啟動成功：兩邊改的都要留著。
    #[test]
    fn settings_changed_at_the_same_time_are_both_kept() {
        let (_dir, servers) = servers();
        let folder = servers.folder("a").unwrap();
        folder.save(&Config::new("0", "1.21.11")).unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for number in 1..=100 {
                    folder.change(|config| config.name = number.to_string()).unwrap();
                    assert_eq!(folder.config().unwrap().name, number.to_string());
                }
            });
            for number in 1..=100 {
                folder.change(|config| config.memory_mb = number).unwrap();
                assert_eq!(folder.config().unwrap().memory_mb, number);
            }
        });
    }

    /// 一放開就馬上再拿的，不能讓等著的一直輪不到。看的是次數，不是秒數，電腦忙不忙都一樣。
    #[test]
    fn the_waiting_one_goes_next() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};

        let (_dir, servers) = servers();
        let folder = servers.folder("a").unwrap();
        let (stop, taken) = (AtomicBool::new(false), AtomicUsize::new(0));
        let waited: io::Result<Vec<usize>> = std::thread::scope(|scope| {
            let other = scope.spawn(|| {
                while !stop.load(SeqCst) {
                    let _turn = folder.turn("a.lock").unwrap();
                    taken.fetch_add(1, SeqCst);
                    sleep(Duration::from_millis(20));
                }
            });
            let waited = (0..20).map(|_| {
                // 對方又拿到之後才開始等，不然會趁對方還在等的時候連續拿好幾次。
                let before = taken.load(SeqCst);
                while taken.load(SeqCst) == before && !other.is_finished() {
                    sleep(Duration::from_millis(1));
                }
                let begin = taken.load(SeqCst);
                let _turn = folder.turn("a.lock")?;
                Ok(taken.load(SeqCst) - begin)
            });
            let waited = waited.collect();
            stop.store(true, SeqCst);
            waited
        });
        // 每次等的時候，對方又拿了幾次。輪流的話幾乎都是 0。
        assert!(waited.as_ref().is_ok_and(|waited| waited.iter().sum::<usize>() < 40), "{waited:?}");
    }

    #[test]
    fn a_failed_write_keeps_the_old_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.json");
        write_file(&path, b"old").unwrap();
        // 別的程式開著、不准改名時換不掉。
        let held = OpenOptions::new().read(true).share_mode(1).open(&path).unwrap();
        assert!(write_file(&path, b"new").is_err());
        drop(held);
        assert_eq!(fs::read(&path).unwrap(), b"old");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1, "暫存檔要清掉");
        write_file(&path, b"new").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
    }

    /// 防毒軟體常在檔案剛寫好時打開它看一下，不能因此說沒有存檔。
    #[test]
    fn a_file_that_is_busy_for_a_moment_is_still_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.json");
        write_file(&path, b"old").unwrap();
        let held = OpenOptions::new().read(true).share_mode(1).open(&path).unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                sleep(Duration::from_millis(200));
                drop(held);
            });
            write_file(&path, b"new").unwrap();
        });
        assert_eq!(fs::read(&path).unwrap(), b"new");
    }
}
