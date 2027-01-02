//! 建立伺服器、同意 EULA（計畫 6.4）。
//!
//! 先在暫時的資料夾做完，最後才換成正式的名稱，所以取消或失敗時不會留下做到一半的伺服器。

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread::{self, sleep};
use std::time::{Duration, Instant};

use anvilkit_component::{CREATE_NO_WINDOW, Home};
use serde::Serialize;

use crate::backup::retry;
use crate::check::{free, port_used};
use crate::console::Core;
use crate::fetch::{Cancel, FetchError, fetch, matches};
use crate::folder::{BackupPlan, Config, Folder, Place, SERVER_JAR, Servers, hold, write_file};
use crate::jar::About;
use crate::journal::now;
use crate::mojang::Versions;
use crate::paper::Build;
use crate::properties::Properties;
use crate::{backup, check, cores, jar, java, lang, level, paper};

/// 官方程式產生設定檔通常只要幾秒；第一次要先把函式庫解開。
const SETTINGS: Duration = Duration::from_secs(180);
/// `server.jar`、解開的函式庫和 Java 加起來要的空間。
const ROOM: u64 = 1 << 30;

/// 使用者填的內容。
#[derive(Debug, Clone)]
pub struct Wish {
    pub core: Core,
    /// Paper：沒有穩定版時要不要用測試版，以及要不要送匿名統計。
    pub test_build: bool,
    pub statistics: bool,
    pub name: String,
    pub version: String,
    pub memory_mb: u32,
    /// 伺服器檔案放在哪裡；`None` 是 AnvilKit 自己的資料夾。
    pub files: Option<PathBuf>,
    pub backup: BackupPlan,
}

/// 做到哪裡。數字是位元組；不知道時是 0。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum Step {
    List,
    Jar { done: u64, total: u64 },
    Java { done: u64, total: u64 },
    /// 下載 Fabric 的檔案。
    Core,
    Settings,
}

#[derive(Debug)]
pub enum CreateError {
    Cancelled,
    /// 填的內容不能用。
    Name(String),
    Failed(String),
}

impl fmt::Display for CreateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => write!(f, "已經取消。"),
            Self::Name(reason) | Self::Failed(reason) => write!(f, "{reason}"),
        }
    }
}

impl std::error::Error for CreateError {}

impl From<FetchError> for CreateError {
    fn from(error: FetchError) -> Self {
        match error {
            FetchError::Cancelled => Self::Cancelled,
            other => Self::Failed(other.to_string()),
        }
    }
}

fn failed(what: &str) -> impl Fn(io::Error) -> CreateError {
    move |e| CreateError::Failed(format!("{what}（{e}）。"))
}

/// 名稱只用來顯示，所以只擋空白、太長和控制字元。
pub fn check_name(name: &str) -> Result<&str, CreateError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(CreateError::Name("請輸入伺服器的名稱。".into()));
    }
    if name.chars().count() > 60 || name.chars().any(char::is_control) {
        return Err(CreateError::Name("名稱最多 60 個字，不能有換行。".into()));
    }
    Ok(name)
}

/// 建議的記憶體：電腦的四分之一，2～4 GB；電腦的記憶體少時再低一點，不能一建立就說記憶體不夠。
pub fn suggested_memory() -> u32 {
    suggested_from(check::memory())
}

fn suggested_from(total_mb: u64) -> u32 {
    // 取 512 的倍數，畫面才好讀。
    let whole = |mb: u64| u32::try_from(mb / 512 * 512).unwrap_or(4_096);
    let wanted = whole(total_mb / 4).clamp(2_048, 4_096);
    // 要留 2 GB 給 Windows，和 `check` 的規則相同；查不到總共多少時就不管。
    if total_mb == 0 { wanted } else { wanted.min(whole(total_mb.saturating_sub(2_048)).max(1_024)) }
}

/// 做到一半的東西；沒有呼叫 `keep` 就全部刪掉。只包含這裡自己建立的資料夾。
struct Unfinished {
    folders: Vec<PathBuf>,
    /// 使用者選的資料夾原本不存在：空的才刪，裡面可能已經有使用者放的東西。
    empty: Option<PathBuf>,
    /// 已經搬到使用者選的資料夾：（現在, 原來）。先搬回去再刪。
    moved: Vec<(PathBuf, PathBuf)>,
}

impl Unfinished {
    fn new(folder: &Path) -> Self {
        Self { folders: vec![folder.into()], empty: None, moved: vec![] }
    }

    fn keep(mut self) {
        self.folders.clear();
        self.moved.clear();
        self.empty = None;
    }
}

impl Drop for Unfinished {
    fn drop(&mut self) {
        for (now, before) in self.moved.drain(..).rev() {
            let _ = retry(|| fs::rename(&now, &before));
        }
        for path in &self.folders {
            let _ = fs::remove_dir_all(path);
        }
        if let Some(path) = &self.empty {
            let _ = fs::remove_dir(path);
        }
    }
}

/// 正在建立：獨占 `new-<編號>.lock`，別的視窗才不會把它當成上次留下的。
/// 這個檔案也是記號：旁邊有它的資料夾才是這裡建立的，見 [`sweep`]。
struct Making {
    path: PathBuf,
    file: Option<File>,
}

impl Making {
    fn new(servers: &Servers, name: &str) -> io::Result<Self> {
        fs::create_dir_all(servers.path())?;
        let path = servers.path().join(format!("{name}.lock"));
        let file = OpenOptions::new().write(true).create(true).truncate(false).share_mode(0).open(&path)?;
        Ok(Self { path, file: Some(file) })
    }
}

impl Drop for Making {
    fn drop(&mut self) {
        drop(self.file.take());
        // 資料夾沒有刪乾淨時留著記號，下次才會再清。
        if !self.path.with_extension("").exists() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// 編號後面只有數字，見 [`unused`]。
fn is_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

/// 清掉上次建立到一半留下的 `new-<編號>`。只清旁邊有記號的：使用者可能把自己的伺服器放進這裡，
/// 名稱也用 `new-` 開頭。
fn sweep(servers: &Servers) {
    for entry in fs::read_dir(servers.path()).into_iter().flatten().flatten() {
        let (lock, name) = (entry.path(), entry.file_name());
        let made = name.to_str().and_then(|name| name.strip_suffix(".lock"));
        let Some(name) = made.filter(|name| name.strip_prefix("new-s").is_some_and(is_number)) else { continue };
        // 別的視窗還在做時打不開。
        let Ok(Some(held)) = hold(&lock) else { continue };
        let path = servers.path().join(name);
        // 有 `server.json` 的已經做好了，不能刪；拿掉記號，以後也不會再當成做到一半的。
        // 上次剛被結束時，它叫起來的 Java 還會在裡面執行一下，所以刪不掉時多試幾次。
        let settled = !path.exists() || path.join("server.json").exists() || retry(|| fs::remove_dir_all(&path)).is_ok();
        drop(held);
        if settled {
            let _ = fs::remove_file(lock);
        }
    }
}

/// 選的資料夾裡只有上次建立到一半留下的 `anvilkit-new-<編號>` 時清掉。有別的東西就都不動。
fn sweep_chosen(servers: &Servers, chosen: &Path) {
    let Ok(all) = fs::read_dir(chosen).and_then(Iterator::collect::<io::Result<Vec<_>>>) else { return };
    let ours = |entry: &fs::DirEntry| {
        let name = entry.file_name().to_string_lossy().into_owned();
        let number = name.strip_prefix("anvilkit-new-s")?;
        // 還有這個檔案時，別的視窗可能正在做。
        let busy = servers.path().join(format!("new-s{number}.lock")).exists();
        (is_number(number) && !busy && entry.path().is_dir()).then(|| entry.path())
    };
    for path in all.iter().map(ours).collect::<Option<Vec<_>>>().unwrap_or_default() {
        let _ = fs::remove_dir_all(path);
    }
}

/// 看穿連結和 `..`；還不存在的部分照名稱。
fn real(path: &Path) -> PathBuf {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.into());
    let found = path.ancestors().find_map(|up| Some((fs::canonicalize(up).ok()?, path.strip_prefix(up).ok()?)));
    match found {
        Some((real, rest)) => real.join(rest),
        None => path,
    }
}

/// 選的位置在哪個伺服器自己的資料夾裡：移除那個伺服器時，這裡的東西會一起進資源回收筒。
/// 設定讀不懂的也算，那種常常就是要移除的。
fn inside(servers: &Servers, place: &Path) -> Option<String> {
    let place = real(place);
    let outer = servers.list().into_iter().find(|folder| place.starts_with(real(folder.path())))?;
    Some(outer.config().map_or(outer.id, |config| config.name))
}

/// 資料夾裡的第一個東西；空的就沒有。讀不到時也算有東西。
fn first_inside(folder: &Path) -> Option<String> {
    match fs::read_dir(folder).map(|mut all| all.next()) {
        Ok(None) => None,
        Ok(Some(Ok(entry))) => Some(entry.file_name().to_string_lossy().into_owned()),
        _ => Some("讀不到的檔案".into()),
    }
}

/// 建立好之後還不能啟動：要先由使用者同意 EULA。
pub fn create(
    home: &Home, wish: &Wish, cancel: &Cancel, progress: &(dyn Fn(Step) + Sync),
) -> Result<Folder, CreateError> {
    let name = check_name(&wish.name)?;
    let servers = Servers::new(home);
    if let Some(outer) = wish.files.as_ref().and_then(|files| inside(&servers, files)) {
        return Err(CreateError::Name(format!("選的位置在「{outer}」這個伺服器的資料夾裡面，移除它時會一起不見。請選別的位置。")));
    }
    sweep(&servers);
    let (id, folder) = unused(&servers)?;
    if wish.backup.to == Place::CloudFolder && backup::overlaps(&folder, &wish.backup, &backup::fallback()) {
        return Err(CreateError::Failed(
            "同步資料夾和本機的備份位置是同一個地方，這樣只會有一份。請換一個資料夾。".into(),
        ));
    }
    // 開頭是 `new-` 的在清單裡看不到，因為裡面還沒有 `server.json`。
    let making = servers.folder(&format!("new-{id}")).ok_or_else(|| CreateError::Failed("編號不對。".into()))?;
    let _making = Making::new(&servers, &making.id).map_err(failed("不能建立伺服器的資料夾"))?;
    let mut unfinished = Unfinished::new(making.path());
    if let Some(files) = &wish.files {
        sweep_chosen(&servers, files);
    }
    fs::create_dir_all(making.path()).map_err(failed("不能建立伺服器的資料夾"))?;
    if let Some(name) = wish.files.as_ref().filter(|files| files.exists()).and_then(|files| first_inside(files)) {
        return Err(CreateError::Name(format!(
            "選的資料夾裡已經有東西，例如「{name}」（看不到的話是隱藏的檔案）。請選空的資料夾，或改用「匯入現有的伺服器」。"
        )));
    }
    let files = match &wish.files {
        Some(chosen) => {
            // 先在裡面另外開一個資料夾做，做完才搬出來：這段時間使用者可能會放東西進去。
            if !chosen.exists() {
                unfinished.empty = Some(chosen.clone());
            }
            let files = chosen.join(format!("anvilkit-{}", making.id));
            unfinished.folders.push(files.clone());
            files
        }
        None => making.path().join("files"),
    };
    // 不能用的位置先說，不必等下載完；`files` 比最後的位置長一點。
    java::runs_from(home.path()).map_err(CreateError::Failed)?;
    java::runs_in(&files).map_err(CreateError::Name)?;
    fs::create_dir_all(&files).map_err(failed("不能建立伺服器的資料夾"))?;
    if free(&files).is_ok_and(|free| free < ROOM) {
        return Err(CreateError::Failed("磁碟空間不夠，至少要有 1 GB。".into()));
    }

    progress(Step::List);
    let server = Versions::fetch_until(cancel)?.server(&wish.version)?;
    cancel.check()?;
    if wish.core == Core::Fabric {
        // 還沒有支援的話，不必等下載完才說。
        cores::fabric_loader(&wish.version, cancel)?;
    }
    // 官方原版的 jar。Paper 的另外放，它自己也會用到。
    let (mut game, mut build) = (SERVER_JAR.to_owned(), None);
    if wish.core == Core::Paper {
        let builds = paper::builds_until(&wish.version, cancel)?;
        let chosen = if wish.test_build { builds.test.or(builds.stable) } else { builds.stable };
        let chosen = chosen.ok_or_else(|| CreateError::Failed(format!("{} 的 Paper 還沒有穩定版。", wish.version)))?;
        paper::install(&files, &wish.version, &chosen, &files.join(SERVER_JAR), cancel, &|done, total| progress(Step::Jar { done, total }))?;
        game = format!("cache/mojang_{}.jar", wish.version);
        build = Some(chosen);
        if !wish.statistics {
            paper::stop_statistics(&files).map_err(failed("寫不進檔案"))?;
        }
    } else {
        let total = server.jar.size;
        fetch(&server.jar, &files.join(SERVER_JAR), cancel, &|done| progress(Step::Jar { done, total }))?;
    }
    if wish.core == Core::Fabric {
        progress(Step::Core);
        cores::install_fabric(&making, &wish.version, cancel)?;
    }
    let java = java::prepare(home, &server.java, cancel, &|done, total| progress(Step::Java { done, total }))?;

    progress(Step::Settings);
    settings(&java, &files, &game, cancel)?;
    let text = lang::read(&files.join(&game)).map_err(failed("讀不到遊戲的語言檔"))?;
    write_file(&making.lang_file(), &text).map_err(failed("寫不進檔案"))?;
    let path = files.join("server.properties");
    let mut properties = Properties::parse(&fs::read(&path).map_err(failed("官方程式沒有產生設定檔"))?);
    properties.set("motd", name);
    properties.set("server-port", &free_port(&servers).to_string());
    write_file(&path, &properties.to_bytes()).map_err(failed("寫不進檔案"))?;

    let mut config = Config::new(name, &wish.version);
    config.core = wish.core;
    (config.build, config.test_build) = build.map_or((None, false), |build| (Some(build.number), !build.stable));
    config.memory_mb = wish.memory_mb;
    config.folder.clone_from(&wish.files);
    config.backup = wish.backup.clone();
    cancel.check()?;
    if let Some(chosen) = &wish.files {
        move_out(&files, chosen, &mut unfinished.moved)?;
    }
    // 有 `server.json` 就代表做好了，所以最後才寫。
    making.save(&config).map_err(failed("寫不進檔案"))?;
    // 防毒軟體可能正在看剛寫好的檔案。
    retry(|| fs::rename(making.path(), folder.path())).map_err(failed("不能建立伺服器的資料夾"))?;
    unfinished.keep();
    Ok(folder)
}

/// 把做好的東西搬到使用者選的資料夾。那裡已經有同名的就不搬，不能蓋掉。
fn move_out(files: &Path, chosen: &Path, moved: &mut Vec<(PathBuf, PathBuf)>) -> Result<(), CreateError> {
    for entry in fs::read_dir(files).map_err(failed("讀不到做好的檔案"))? {
        let entry = entry.map_err(failed("讀不到做好的檔案"))?;
        let (from, to) = (entry.path(), chosen.join(entry.file_name()));
        if to.exists() {
            let name = entry.file_name().to_string_lossy().into_owned();
            return Err(CreateError::Failed(format!(
                "選的資料夾裡多了「{name}」，和伺服器的檔案同名。沒有修改它；請移開之後再試一次。"
            )));
        }
        retry(|| fs::rename(&from, &to)).map_err(failed("不能把檔案搬到選的資料夾"))?;
        moved.push((to, from));
    }
    // 空的，刪不掉也沒關係。
    let _ = fs::remove_dir(files);
    Ok(())
}

/// 別種伺服器自己的檔案，原版、Fabric 和 Paper 都不會有。
/// Paper 也會用到 `net/neoforged` 的工具，所以要看到最裡面那一層。
const OTHERS: [(&str, &str); 9] = [
    ("quilt-server-launch.jar", "Quilt"),
    (".quilt", "Quilt"),
    ("libraries/org/quiltmc/quilt-loader", "Quilt"),
    ("libraries/net/neoforged/neoforge", "NeoForge"),
    ("libraries/net/minecraftforge/forge", "Forge"),
    ("purpur.yml", "Purpur"),
    ("pufferfish.yml", "Pufferfish"),
    ("leaves.yml", "Leaves"),
    ("config/leaf-global.yml", "Leaf"),
];

fn is_jar(path: &Path) -> bool {
    path.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("jar")) && path.is_file()
}

/// 不能猜是哪一種。`signs` 是看出來的檔案，`still` 是還在用的話要怎麼做。
fn another_kind(what: &str, signs: &[String], still: &str) -> CreateError {
    let signs = signs.iter().take(5).map(|sign| format!("「{sign}」")).collect::<Vec<_>>().join("、");
    CreateError::Failed(format!(
        "這個資料夾裡有{signs}，{what}。用錯種類打開，世界裡的東西可能會消失，所以沒有匯入，也沒有修改任何檔案。{still}已經不用了的話，請把{signs}移到別的地方，再匯入一次。"
    ))
}

/// 旁邊常常還留著一個官方的 `server.jar`，所以不能只看 jar。要在當成原版、Fabric 或 Paper 之前先看。
fn refuse_others(files: &Path) -> Result<(), CreateError> {
    let found: Vec<_> = OTHERS.into_iter().filter(|(path, _)| files.join(path).exists()).collect();
    let Some((_, kind)) = found.first() else { return Ok(()) };
    let signs: Vec<_> = found.iter().filter(|(_, other)| other == kind).map(|(path, _)| (*path).to_owned()).collect();
    Err(another_kind(&format!("看起來是 {kind} 的伺服器，只支援原版、Fabric 和 Paper"), &signs, ""))
}

/// 沒有認出是官方的 Paper 之後：還有外掛、模組，或地獄和終界分開放，就不能當成單純的原版。
fn refuse_unknown(files: &Path, fabric: bool) -> Result<(), CreateError> {
    let has_jar = |folder: &str| fs::read_dir(files.join(folder)).into_iter().flatten().flatten().any(|entry| is_jar(&entry.path()));
    let settings = ["bukkit.yml", "spigot.yml", "config/paper-global.yml"].into_iter().filter(|path| files.join(path).exists());
    let mut signs: Vec<String> = settings.map(str::to_owned).collect();
    if has_jar("plugins") {
        signs.push("plugins".into());
    }
    let world = level_name(files);
    signs.extend(["_nether", "_the_end"].map(|end| format!("{world}{end}")).into_iter().filter(|name| files.join(name).join("level.dat").exists()));
    if !signs.is_empty() {
        let still = "還在用 Paper 的話，請先用原來的方式啟動一次；Spigot 這類的不支援。";
        return Err(another_kind("看起來是 Spigot 或 Paper，但是沒有認得的官方 Paper", &signs, still));
    }
    if !fabric && has_jar("mods") {
        let still = "是 Fabric 的話，請先用原來的方式啟動一次；別種模組伺服器不支援。";
        return Err(another_kind("看起來裝了模組，但是認不出是 Fabric", &["mods".into()], still));
    }
    Ok(())
}

/// 目前使用的世界叫什麼。
fn level_name(files: &Path) -> String {
    let properties = Properties::parse(&fs::read(files.join("server.properties")).unwrap_or_default());
    properties.get("level-name").filter(|name| !name.is_empty()).unwrap_or("world").into()
}

/// 資料夾裡的一個伺服器。`build` 是官方 Paper 的哪一次建置；原版和不認得的沒有。
struct Found {
    path: PathBuf,
    about: About,
    build: Option<Build>,
}

impl Found {
    fn name(&self) -> String {
        self.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }
}

/// 啟動檔的內容（小寫），不含註解；用來看平常啟動的是哪一個 jar。
fn scripts(files: &Path) -> String {
    let script = |path: &PathBuf| {
        let kind = path.extension().and_then(|kind| kind.to_str()).unwrap_or_default().to_lowercase();
        ["bat", "cmd", "ps1", "sh"].contains(&&*kind) && fs::metadata(path).is_ok_and(|about| about.len() < 64 << 10)
    };
    let all = fs::read_dir(files).into_iter().flatten().flatten().map(|entry| entry.path()).filter(script);
    let text: String = all.map(|path| String::from_utf8_lossy(&fs::read(path).unwrap_or_default()).to_lowercase() + "\n").collect();
    let used = |line: &&str| {
        let line = line.trim_start().trim_start_matches('@');
        !["rem ", "::", "#"].iter().any(|comment| line.starts_with(comment))
    };
    text.lines().filter(used).collect::<Vec<_>>().join("\n")
}

/// 有沒有寫到這個檔名：`server.jar` 不能算到 `minecraft_server.jar` 裡面。
fn mentions(text: &str, name: &str) -> bool {
    let edge = |next: Option<char>| next.is_none_or(|c| !c.is_alphanumeric() && !"._-".contains(c));
    let name = name.to_lowercase();
    text.match_indices(&*name).any(|(at, _)| edge(text[..at].chars().next_back()) && edge(text[at + name.len()..].chars().next()))
}

/// 有好幾個時，只留下平常用的：先看和世界同一版的，再看啟動檔寫的是哪一個。選到比較新的，一啟動世界就升級，
/// 回不去；所以還是看不出來時不能猜。傳回的都是同一版。
fn in_use(files: &Path, mut all: Vec<Found>) -> Result<Vec<Found>, CreateError> {
    let world = files.join(level_name(files));
    let level = level::read(&world).ok().and_then(|level| level.data_version);
    let scripts = scripts(files);
    let same_world = |found: &Found| Some(found.about.world) == level;
    let started = |found: &Found| mentions(&scripts, &found.name());
    for fits in [&same_world as &dyn Fn(&Found) -> bool, &started] {
        if all.iter().any(fits) {
            all.retain(fits);
        }
    }
    let Some(newest) = all.iter().max_by_key(|found| found.about.world).map(|found| found.about.version.clone()) else {
        return Err(CreateError::Failed("這個資料夾裡沒有認得的伺服器檔案。支援 1.20.5 以後的原版、Fabric 和 Paper；Paper 要先用原來的方式啟動過一次。".into()));
    };
    if all.iter().any(|found| found.about.version != newest) {
        if ["level.dat", "level.dat_old"].iter().any(|name| world.join(name).exists()) {
            return Err(unclear(&all));
        }
        // 還沒有世界，用新的就好。
        all.retain(|found| found.about.version == newest);
    }
    Ok(all)
}

fn unclear(all: &[Found]) -> CreateError {
    let names: Vec<_> = all.iter().take(5).map(|found| format!("「{}」（{}）", found.name(), found.about.version)).collect();
    CreateError::Failed(format!(
        "這個資料夾裡有好幾個伺服器：{}，看不出平常用的是哪一個。用錯的話，世界可能會升級或壞掉，所以沒有匯入，也沒有修改任何檔案。請把不用的移到別的地方，再匯入一次。",
        names.join("、")
    ))
}

/// 匯入現有的伺服器：檔案留在原來的地方，**不搬動、不複製，也不修改**。
///
/// 遊戲本身要是官方的：`jar` 的雜湊要和 Mojang 或 PaperMC 給的相同。看得出是 Fabric 的，就當成 Fabric。
pub fn adopt(home: &Home, name: &str, files: &Path) -> Result<Folder, CreateError> {
    adopt_until(home, name, files, &Cancel::default())
}

/// 可以取消的 [`adopt`]。
pub fn adopt_until(home: &Home, name: &str, files: &Path, cancel: &Cancel) -> Result<Folder, CreateError> {
    let name = check_name(name)?;
    let servers = Servers::new(home);
    let same = |other: &Path| fs::canonicalize(other).ok().is_some_and(|other| fs::canonicalize(files).is_ok_and(|f| f == other));
    if servers.list().iter().any(|folder| folder.config().is_ok_and(|config| same(&folder.files(&config)))) {
        return Err(CreateError::Name("這個伺服器已經在清單裡了。".into()));
    }
    if let Some(outer) = inside(&servers, files) {
        return Err(CreateError::Name(format!("這個資料夾在「{outer}」這個伺服器的資料夾裡面，移除它時會一起不見。請先把它移到別的地方，再匯入。")));
    }
    let entries = fs::read_dir(files).map_err(failed("打不開這個資料夾"))?;
    java::runs_in(files).map_err(CreateError::Name)?;
    refuse_others(files)?;
    let mut jars: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).filter(|path| is_jar(path)).collect();
    // 新的 Fabric 啟動檔把遊戲放在這裡。
    jars.extend(fs::read_dir(files.join(".fabric/server")).into_iter().flatten().flatten().map(|entry| entry.path()));
    // Fabric 自己的啟動檔裡沒有 `version.json`，所以只看檔名和資料夾。
    let fabric = files.join("fabric-server-launch.jar").is_file()
        || files.join(".fabric").is_dir()
        || jars.iter().any(|path| path.file_name().and_then(|name| name.to_str()).is_some_and(|name| name.starts_with("fabric-server-mc.")));
    let mut all: Vec<Found> =
        jars.iter().filter_map(|path| Some(Found { about: jar::about(path).ok()?, path: path.clone(), build: None })).collect();
    // Paper 第一次啟動時會把原版的檔案放在這裡，檔名有遊戲版本。
    let games = fs::read_dir(files.join("cache")).into_iter().flatten().flatten().map(|entry| entry.path());
    let games: Vec<(PathBuf, About)> = games
        .filter_map(|path| jar::about(&path).ok().map(|about| (path, about)))
        .filter(|(path, about)| *path == paper::game_jar(files, &about.version))
        .collect();
    let list = if all.is_empty() && games.is_empty() { None } else { Some(Versions::fetch_until(cancel)?) };
    let official = |path: &Path, version: &str| match &list {
        Some(list) if list.supported().contains(&version) => {
            matches(path, &list.server(version)?.jar.sum).map_err(failed("讀不到伺服器的檔案"))
        }
        _ => Ok(false),
    };
    if !games.is_empty() {
        // 資料夾裡可能有很多 jar：每個只讀一次，一個遊戲版本也只向 PaperMC 要一次清單。
        let sums: Vec<_> = jars.iter().filter_map(|path| Some((path, backup::sha256(path, cancel).ok()?))).collect();
        for (game, about) in games {
            if !official(&game, &about.version)? {
                continue;
            }
            let builds = paper::known(&about.version, cancel)?;
            for (path, sum) in &sums {
                let Some(build) = builds.iter().find(|build| build.is(sum)) else { continue };
                all.retain(|found| found.path != **path);
                all.push(Found { path: path.to_path_buf(), about: about.clone(), build: Some(build.clone()) });
            }
        }
    }
    let mut all = in_use(files, all)?;
    let version = all[0].about.version.clone();
    if !list.as_ref().is_some_and(|list| list.supported().contains(&version.as_str())) {
        return Err(CreateError::Failed(format!("不支援 {version}。目前只支援 1.20.5 以後的正式版。")));
    }
    // 同一版的裡面，不是官方的不能混在一起猜。
    let mut good = vec![];
    for found in &all {
        good.push(found.build.is_some() || official(&found.path, &version)?);
    }
    match (good.contains(&true), good.contains(&false)) {
        (true, true) => return Err(unclear(&all)),
        (false, _) => {
            return Err(CreateError::Failed(format!(
                "「{}」不是官方的原版伺服器，不能匯入。沒有修改任何檔案。是 Paper 的話，要先用原來的方式啟動過一次。",
                all[0].name()
            )));
        }
        _ => {}
    }
    // Paper 用最新的建置；一樣的有好幾個時先用 `server.jar`。
    all.sort_by_key(|found| (std::cmp::Reverse(found.build.as_ref().map(|build| build.number)), found.name() != SERVER_JAR, found.name()));
    let Found { path, build, .. } = all.swap_remove(0);
    if build.is_none() {
        refuse_unknown(files, fabric)?;
    }

    let _turn = Making::new(&servers, "adopt").map_err(failed("另一個視窗可能正在匯入，請等它完成"))?;
    let (_, folder) = unused(&servers)?;
    let unfinished = Unfinished::new(folder.path());
    let game = if build.is_some() { paper::game_jar(files, &version) } else { path.clone() };
    let text = lang::read(&game).map_err(failed("讀不到遊戲的語言檔"))?;
    write_file(&folder.lang_file(), &text).map_err(failed("寫不進檔案"))?;
    let mut config = Config::new(name, &version);
    if let Some(build) = build {
        (config.core, config.build, config.test_build) = (Core::Paper, Some(build.number), !build.stable);
    } else if fabric {
        // 用我們自己核對過的 Loader 啟動，放在 AnvilKit 的資料夾，不改它原來的檔案。
        cores::install_fabric(&folder, &version, cancel)?;
        config.core = Core::Fabric;
    }
    config.folder = Some(files.into());
    let inside = path.strip_prefix(files).ok().and_then(|path| path.to_str()).map(|path| path.replace('\\', "/"));
    config.jar = inside.filter(|name| name != SERVER_JAR);
    config.memory_mb = suggested_memory();
    cancel.check()?;
    folder.save(&config).map_err(failed("寫不進檔案"))?;
    unfinished.keep();
    Ok(folder)
}

/// 沒有用過的編號。
fn unused(servers: &Servers) -> Result<(String, Folder), CreateError> {
    let start = now();
    (start..start + 1_000)
        .map(|number| format!("s{number}"))
        // 別的視窗可能正在用同一個編號建立；資料夾還在的可能已經做好，只差改名，不能蓋掉。
        .filter(|id| ["", ".lock"].iter().all(|end| !servers.path().join(format!("new-{id}{end}")).exists()))
        .find_map(|id| servers.folder(&id).filter(|folder| !folder.path().exists()).map(|folder| (id, folder)))
        .ok_or_else(|| CreateError::Failed("找不到可以用的編號。".into()))
}

/// 預設的連接埠；別的伺服器或程式在用時，往後找一個。
fn free_port(servers: &Servers) -> u16 {
    let taken: Vec<u16> = servers
        .list()
        .iter()
        .filter_map(|folder| fs::read(folder.files(&folder.config().ok()?).join("server.properties")).ok())
        .map(|text| check::port(Properties::parse(&text).get("server-port")))
        .collect();
    (25_565..25_600).find(|port| !taken.contains(port) && !port_used(*port)).unwrap_or(25_565)
}

/// 用官方程式產生 `server.properties` 和 `eula.txt`（內容是 `eula=false`）。
///
/// 一律用官方原版的 `jar`：Fabric 和 Paper 的設定檔相同，用原版比較快。
/// `--initSettings` 只寫這兩個檔案就結束，不會啟動伺服器，所以不需要先同意 EULA。
pub fn settings(java: &Path, files: &Path, jar: &str, cancel: &Cancel) -> Result<(), CreateError> {
    let mut child = Command::new(java)
        // 錯誤固定用英文，才不會變成亂碼。
        .args(["-Xmx1G", "-Dfile.encoding=UTF-8", "-Duser.language=en", "-jar", jar, "--initSettings", "--nogui"])
        .current_dir(files)
        .env_remove("_JAVA_OPTIONS")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(failed("不能執行 Java"))?;
    // 開不起來時，原因在最前面幾行。要一直收，不然它寫滿了會停下來等。
    let said = child.stderr.take().map(|mut out| {
        thread::spawn(move || {
            let mut text = Vec::new();
            let _ = (&mut out).take(16 << 10).read_to_end(&mut text);
            let _ = io::copy(&mut out, &mut io::sink());
            text
        })
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if !cancel.is() && start.elapsed() < SETTINGS => sleep(Duration::from_millis(50)),
            other => {
                let _ = child.kill();
                let _ = child.wait();
                cancel.check()?;
                let reason = other.err().map_or("太久沒有做完".into(), |e| e.to_string());
                return Err(CreateError::Failed(format!("不能產生設定檔（{reason}）。")));
            }
        }
    };
    if !status.success() || !files.join("server.properties").is_file() {
        let said = said.and_then(|said| said.join().ok()).unwrap_or_default();
        let said = String::from_utf8_lossy(&said);
        let aside = |line: &str| line.starts_with("WARNING") || line.starts_with("Picked up ") || line.contains(" VM warning:");
        let line = said.lines().map(str::trim).find(|line| !line.is_empty() && !aside(line));
        let line = line.map(|line| format!("Java 說：{}", line.chars().take(300).collect::<String>())).unwrap_or_default();
        return Err(CreateError::Failed(format!("官方程式沒有產生設定檔（{status}）。{line}")));
    }
    Ok(())
}

/// `eula.txt` 的內容算不算同意，讀法和遊戲相同：後面多一個空白、用 UTF-16 存的都不算，用 `:` 的算。
pub fn agreed(text: &[u8]) -> bool {
    // 遊戲不會略過開頭的 BOM，`Properties` 會；前面多一個換行，它就不在開頭了。
    let all = Properties::parse(&[b"\n", text].concat());
    all.get("eula").is_some_and(|value| value.eq_ignore_ascii_case("true"))
}

/// 使用者按了「我已閱讀並同意」。只改 `eula` 那一行，其他內容不動；沒有這一行，或還沒有這個檔案
/// （匯入的伺服器沒有啟動過）時才加上去。
///
/// 只能由畫面上的按鈕呼叫。AI 助理不能代按；測試只能對假伺服器使用。
pub fn accept_eula(folder: &Folder) -> io::Result<()> {
    let config = folder.config().map_err(io::Error::other)?;
    let files = folder.files(&config);
    if !files.is_dir() {
        // 例如隨身碟沒有接上。不能在那個位置另外建立一個資料夾。
        return Err(io::Error::new(io::ErrorKind::NotFound, "找不到伺服器的資料夾"));
    }
    let path = files.join("eula.txt");
    let text = match fs::read(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => vec![],
        read => read?,
    };
    let mut next = Vec::with_capacity(text.len() + 16);
    for line in text.split_inclusive(|byte| *byte == b'\n') {
        let own = line.trim_ascii_start().strip_prefix(b"eula").and_then(|rest| rest.first());
        if own.is_some_and(|byte| b"=: \t".contains(byte)) {
            let end = line.iter().rposition(|byte| !b"\r\n".contains(byte)).map_or(0, |at| at + 1);
            next.extend(b"eula=true");
            next.extend(&line[end..]);
        } else {
            next.extend(line);
        }
    }
    if !agreed(&next) {
        let end: &[u8] = if text.windows(2).any(|two| two == b"\r\n") { b"\r\n" } else { b"\n" };
        if !next.is_empty() && !next.ends_with(b"\n") {
            next.extend(end);
        }
        // 有好幾行時，遊戲用最後的。
        next.extend(b"eula=true");
        next.extend(end);
    }
    if !agreed(&next) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "看不懂 eula.txt 的內容，請刪掉它再按一次"));
    }
    write_file(&path, &next)
}

#[cfg(test)]
mod tests {
    use super::suggested_from;

    #[test]
    fn the_suggested_memory_is_always_allowed() {
        for (total, wanted) in [(0, 2_048), (2_048, 1_024), (3_072, 1_024), (4_076, 1_536), (4_096, 2_048), (6_000, 2_048), (8_100, 2_048), (16_000, 3_584), (32_600, 4_096), (u64::MAX, 4_096)] {
            assert_eq!(suggested_from(total), wanted, "{total} MB");
            // 和 `check` 的規則相同：要留 2 GB。少於 3 GB 的電腦連最少的 1 GB 都不夠，照實說。
            assert!(total < 3_072 || u64::from(wanted) + 2_048 <= total, "{total} MB");
        }
    }
}
