//! 換遊戲版本、換種類、更新 Paper（計畫 6.6、6.13、6.14）。三種都走同一個流程 [`replace`]：
//!
//! 下載並核對 → 強制備份 → 換檔案 → 存設定。備份沒有成功就不換，換到一半失敗就放回原來的樣子。
//! 換之前先寫下 `replacing.json`；中途斷電時，下次啟動前或下次換之前由 [`recover`] 整理。
//! 舊的 jar 和那份備份都留到新的成功啟動為止，見 [`settled`]；啟動不了時用 [`go_back`] 回去。

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use anvilkit_component::Home;
use anvilkit_core::data::VERSIONS;
use serde::{Deserialize, Serialize};

use crate::backup::retry;
use crate::console::Core;
use crate::create::{CreateError, Step};
use crate::fetch::{Cancel, fetch};
use crate::folder::{Config, Folder, Previous, SERVER_JAR, read_json, write_file, write_json};
use crate::journal::now;
use crate::mojang::Versions;
use crate::paper::{self, Build};
use crate::schedule::Local;
use crate::{backup, cores, jar, java, lang, level, worlds};

/// 做到哪裡。
pub enum Progress {
    /// 正在備份：（做好的, 全部）的位元組。
    Backup(u64, u64),
    Step(Step),
}

fn failed(what: &str) -> impl Fn(io::Error) -> CreateError {
    move |e| if backup::is_cancelled(&e) { CreateError::Cancelled } else { CreateError::Failed(format!("{what}（{e}）。")) }
}

fn no(reason: impl Into<String>) -> CreateError {
    CreateError::Failed(reason.into())
}

/// 比現在新的版本，新的在前。
pub fn newer<'a>(list: &'a Versions, config: &Config) -> Vec<&'a str> {
    let at = |version: &str| VERSIONS.iter().position(|known| known.version == version);
    // 新版的 AnvilKit 建立的，這一版不認得：每一個都比它舊。
    let Some(now) = at(&config.version) else { return vec![] };
    list.supported().into_iter().filter(|version| at(version) > Some(now)).collect()
}

/// 要換成什麼。
#[derive(Debug, Clone, PartialEq, Eq)]
struct Target {
    version: String,
    core: Core,
    /// Paper 才有。
    build: Option<Build>,
}

type Report<'a> = &'a (dyn Fn(Progress) + Sync);

/// 換遊戲版本。只能往新的版本：世界一升級就回不去。`build` 是 Paper 要用哪一次建置。
pub fn upgrade(
    home: &Home, folder: &Folder, version: &str, build: Option<Build>, cancel: &Cancel, progress: Report<'_>,
) -> Result<(), CreateError> {
    let (_lock, config) = begin(folder)?;
    let list = Versions::fetch_until(cancel)?;
    if !newer(&list, &config).contains(&version) {
        return Err(no(format!("只能換成比 {} 新的版本。", config.version)));
    }
    replace(home, folder, &config, &Target { version: version.into(), core: config.core, build }, cancel, progress)
}

/// 換成另一種伺服器，遊戲版本不變。Paper 會搬動世界的檔案，所以不能從 Paper 換成別的，只能用備份。
pub fn switch_core(
    home: &Home, folder: &Folder, to: Core, build: Option<Build>, cancel: &Cancel, progress: Report<'_>,
) -> Result<(), CreateError> {
    let (_lock, config) = begin(folder)?;
    if config.core == to {
        return Ok(());
    }
    if config.core == Core::Paper {
        return Err(no("Paper 會改變世界的檔案位置，不能直接換成別的。請用換成 Paper 之前的備份。"));
    }
    replace(home, folder, &config, &Target { version: config.version.clone(), core: to, build }, cancel, progress)
}

/// 換成同一個遊戲版本比較新的 Paper。
pub fn update_paper(
    home: &Home, folder: &Folder, build: Build, cancel: &Cancel, progress: Report<'_>,
) -> Result<(), CreateError> {
    let (_lock, config) = begin(folder)?;
    if config.core != Core::Paper || config.build.is_some_and(|now| build.number <= now) {
        return Err(no("已經是這一版，或比較新的 Paper。"));
    }
    replace(home, folder, &config, &Target { version: config.version.clone(), core: Core::Paper, build: Some(build) }, cancel, progress)
}

/// 照現在的版本重新下載伺服器自己的檔案：防毒或清理軟體可能刪掉了其中一個，少一個就不能啟動。
///
/// 只補不見或壞掉的，都從官方下載並核對。**世界、設定和模組都不動**，所以不必先備份。
pub fn repair(folder: &Folder, cancel: &Cancel, progress: Report<'_>) -> Result<(), CreateError> {
    let (_lock, config) = begin(folder)?;
    if !folder.files(&config).is_dir() {
        return Err(no("找不到伺服器的資料夾。"));
    }
    let own = folder.jar(&config);
    // 打得開、只是認不出來的，可能是使用者自己換上的別種伺服器，不能蓋掉。
    if config.core != Core::Paper && jar::about(&own).is_err() && jar::opens(&own).is_ok() {
        return Err(no(format!(
            "「{}」不是官方的伺服器，可能是你自己放的，所以沒有動它。請把它移到別的地方，再按一次。",
            paper::jar_name(&config)
        )));
    }
    let of = Source { core: config.core, version: &config.version, build: config.build };
    of.fill(&folder.files(&config), &own, cancel, progress)?;
    if config.core == Core::Fabric {
        progress(Progress::Step(Step::Core));
        cores::repair_fabric(folder, &config.version, cancel)?;
    }
    Ok(())
}

/// 一個伺服器的 jar 從官方的哪裡來。
struct Source<'a> {
    core: Core,
    version: &'a str,
    build: Option<u32>,
}

impl Source<'_> {
    /// 補上不見或壞掉的：`own` 是伺服器自己的 jar；Paper 另外要一份原版的。
    fn fill(&self, files: &Path, own: &Path, cancel: &Cancel, progress: Report<'_>) -> Result<(), CreateError> {
        let jar = |done, total| progress(Progress::Step(Step::Jar { done, total }));
        let game = if self.core == Core::Paper { paper::game_jar(files, self.version) } else { own.into() };
        if jar::about(&game).is_err() {
            progress(Progress::Step(Step::List));
            let server = Versions::fetch_until(cancel)?.server(self.version)?;
            fetch(&server.jar, &game, cancel, &|done| jar(done, server.jar.size))?;
        }
        if self.core == Core::Paper && jar::opens(own).is_err() {
            progress(Progress::Step(Step::List));
            let build = self.build.ok_or_else(|| no("不知道原來是第幾版 Paper。"))?;
            let build = paper::exact(self.version, build, cancel)?;
            paper::download(&build, own, cancel, &|done| jar(done, build.remote.size))?;
        }
        Ok(())
    }
}

/// 開始換：獨占 `run.lock` 一直到做完，別的視窗才不能啟動伺服器。上次換到一半的先整理好。
fn begin(folder: &Folder) -> Result<(File, Config), CreateError> {
    let lock = hold(folder)?;
    recover(folder).map_err(failed("上次換到一半的檔案整理不好"))?;
    let config = folder.config().map_err(|e| no(e.to_string()))?;
    Ok((lock, config))
}

fn hold(folder: &Folder) -> Result<File, CreateError> {
    folder.lock().map_err(failed("不能使用伺服器的資料夾"))?.ok_or_else(|| no("請先停止伺服器。"))
}

/// 呼叫的一方要已經獨占 `run.lock`。
fn replace(
    home: &Home, folder: &Folder, config: &Config, to: &Target, cancel: &Cancel, progress: Report<'_>,
) -> Result<(), CreateError> {
    if config.previous.is_some() {
        return Err(no("上次換過之後還沒有成功啟動過。請先啟動一次，或換回原來的。"));
    }
    let files = folder.files(config);
    let old = paper::jar_name(config);
    if !files.join(&old).is_file() {
        return Err(no(format!("找不到伺服器現在的檔案「{old}」。請先到「總覽」按「重新下載」。")));
    }
    let world = crate::keeper::world(folder, config);
    // 這種世界不能還原，換了就回不來。
    if files.join(&world).join("level.dat").exists() && !backup::is_inside(&world) {
        return Err(no(format!(
            "世界「{world}」放在伺服器的資料夾外面，換了之後不能換回去，所以沒有換。請先把它移進伺服器的資料夾，並改 server.properties 的 level-name。"
        )));
    }
    progress(Progress::Step(Step::List));
    let server = Versions::fetch_until(cancel)?.server(&to.version)?;
    if to.core == Core::Fabric {
        // 還沒有支援的話，不必等下載完才說。
        cores::fabric_loader(&to.version, cancel)?;
    }
    // 先下載好，才不會備份完了才發現沒有網路。只在原版和 Fabric 之間換時，遊戲的檔案相同。
    let new = files.join(NEW_JAR);
    let _unfinished = Unused { folder, jar: new.clone() };
    let jar = |done, total| progress(Progress::Step(Step::Jar { done, total }));
    let changes_jar = to.version != config.version || to.core == Core::Paper;
    let game = match (&to.build, to.core) {
        (Some(build), Core::Paper) => {
            paper::install(&files, &to.version, build, &new, cancel, &jar)?;
            paper::game_jar(&files, &to.version)
        }
        (None, Core::Paper) => return Err(no("沒有選 Paper 的版本。")),
        _ if changes_jar => {
            fetch(&server.jar, &new, cancel, &|done| jar(done, server.jar.size))?;
            new.clone()
        }
        _ => folder.jar(config),
    };
    java::prepare(home, &server.java, cancel, &|done, total| progress(Progress::Step(Step::Java { done, total })))?;
    let text = lang::read(&game).map_err(failed("讀不到遊戲的語言檔"))?;
    cores::clear(folder).map_err(failed("寫不進檔案"))?;
    if to.core == Core::Fabric {
        progress(Progress::Step(Step::Core));
        cores::prepare_fabric(folder, &to.version, cancel)?;
    }

    // 還沒產生世界時沒有東西要備份。
    let saved = if files.join(&world).join("level.dat").exists() {
        let progress = |done, total| progress(Progress::Backup(done, total));
        let saved = backup::offline_locked(folder, config, &world, true, true, cancel, &progress);
        Some(saved.map_err(failed("備份沒有成功，所以沒有換"))?.file)
    } else {
        None
    };
    cancel.check()?;

    let mut next = config.clone();
    next.version.clone_from(&to.version);
    next.core = to.core;
    (next.build, next.test_build) = to.build.as_ref().map_or((None, false), |build| (Some(build.number), !build.stable));
    let swap = if changes_jar {
        let kept = unused(&files, &kept_name(config), ".jar").map_err(failed("不能換掉舊的檔案"))?;
        // 匯入的資料夾裡可能有使用者自己的 `server.jar`，不能蓋掉。
        let now = if old == SERVER_JAR || !files.join(SERVER_JAR).exists() {
            SERVER_JAR.into()
        } else {
            unused(&files, &kept_name(&next), ".jar").map_err(failed("不能換掉舊的檔案"))?
        };
        next.jar = (now != SERVER_JAR).then(|| now.clone());
        Some(Swap { old: old.clone(), kept, new: NEW_JAR.into(), now })
    } else {
        None
    };
    next.previous = Some(Previous {
        version: config.version.clone(),
        jar: swap.as_ref().map(|swap| swap.kept.clone()).unwrap_or_default(),
        named: old,
        backup: saved,
        core: Some(config.core),
        build: config.build,
        test_build: config.test_build,
        java: config.java.clone(),
    });
    if to.version != config.version {
        // 指定的 Java 對新版可能太舊，改成自動選。
        next.java = None;
    }
    let marked = Replacing { from: Kind::of(config), swap, back: false };
    marked.run(folder, &next).map_err(failed("沒有換"))?;
    if changes_jar {
        // 寫不進去也沒關係，下次啟動會重讀。
        let _ = write_file(&folder.lang_file(), &text);
    }
    Ok(())
}

/// 舊的 jar 換下來之後的名稱，不含 `.jar`。
fn kept_name(config: &Config) -> String {
    match config.build {
        Some(build) => format!("server-{}-{build}", config.version),
        None => format!("server-{}", config.version),
    }
}

/// 沒有人用的名稱；有同名的就加編號，不蓋掉使用者的東西。
fn unused(files: &Path, name: &str, end: &str) -> io::Result<String> {
    (1..1_000)
        .map(|number| if number == 1 { format!("{name}{end}") } else { format!("{name}-{number}{end}") })
        .find(|name| !files.join(name).exists())
        .ok_or_else(|| io::ErrorKind::AlreadyExists.into())
}

/// 下載好、還沒有換過去的 jar。匯入的資料夾裡可能有使用者自己的檔案，所以用不會撞到的名稱。
const NEW_JAR: &str = "anvilkit-new.jar";
/// 換回去時，新的 jar 先放在這裡。
const BACK_JAR: &str = "server-back";

/// 沒有換成時，刪掉下載好的新檔案。換成了就已經改名，刪不到東西；整理不好時還用得到，不能刪。
struct Unused<'a> {
    folder: &'a Folder,
    jar: PathBuf,
}

impl Drop for Unused<'_> {
    fn drop(&mut self) {
        if !marker(self.folder).exists() {
            let _ = fs::remove_file(&self.jar);
            cores::drop_new(self.folder);
            release(self.folder);
        }
    }
}

/// `replacing.json`：換檔案之前寫好，做完就刪掉。看到它代表上次換到一半就停了。
///
/// 存設定的那一刻才算換好：還沒存就全部退回去，存了就把剩下的做完。
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Replacing {
    /// 換之前的樣子；設定已經不是這樣時，代表存好了。
    from: Kind,
    /// 不換 jar 時是 `None`。
    swap: Option<Swap>,
    /// 換回原來的，而且世界已經還原好。
    back: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Kind {
    version: String,
    core: Core,
    build: Option<u32>,
}

impl Kind {
    fn of(config: &Config) -> Self {
        Self { version: config.version.clone(), core: config.core, build: config.build }
    }
}

/// 先把 `old` 改名成 `kept`，再把 `new` 改名成 `now`。`kept` 開始時一定沒有人用。
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Swap {
    old: String,
    kept: String,
    new: String,
    now: String,
}

/// 換到哪一步。測試用它在每一步中斷。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Marked,
    Kept,
    Moved,
    Saved,
}

fn marker(folder: &Folder) -> PathBuf {
    folder.path().join("replacing.json")
}

impl Replacing {
    fn run(&self, folder: &Folder, next: &Config) -> io::Result<()> {
        let result = self.steps(folder, next, &|_| Ok(()));
        // 不管成不成功，都整理成其中一邊的樣子。這裡整理不好的，下次啟動前會再做。
        let _ = recover(folder);
        result
    }

    /// 只往前做，不整理。
    fn steps(&self, folder: &Folder, next: &Config, step: &dyn Fn(Stage) -> io::Result<()>) -> io::Result<()> {
        let files = folder.files(next);
        write_json(&marker(folder), self)?;
        step(Stage::Marked)?;
        if let Some(Swap { old, kept, new, now }) = &self.swap {
            // 換回去時，新的 jar 可能已經不見了；那也要能換回去。
            if !self.back || files.join(old).try_exists()? {
                retry(|| fs::rename(files.join(old), files.join(kept)))?;
            }
            step(Stage::Kept)?;
            retry(|| fs::rename(files.join(new), files.join(now)))?;
            step(Stage::Moved)?;
        }
        folder.change(|now| {
            // 下載和備份要好幾分鐘，這段時間改過的名稱、記憶體和備份方式要留著。
            *now = Config {
                name: now.name.clone(),
                memory_mb: now.memory_mb,
                backup: now.backup.clone(),
                awake: now.awake,
                restart: now.restart,
                // 指定的 Java 對別的版本不一定能用。
                java: if now.version == next.version { now.java.clone() } else { next.java.clone() },
                ..next.clone()
            };
        })?;
        step(Stage::Saved)
    }

    /// 還沒存設定：把改過的名稱改回去。
    fn undo(&self, files: &Path) -> io::Result<()> {
        let Some(Swap { old, kept, new, now }) = &self.swap else { return Ok(()) };
        let [old, kept, new, now] = [old, kept, new, now].map(|name| files.join(name));
        let moved = kept.try_exists()?;
        // 換回去時 `new` 是留著的舊 jar，一定有；不見了就是已經改名。
        if (moved || self.back) && !new.try_exists()? && now.try_exists()? {
            retry(|| fs::rename(&now, &new))?;
        }
        if moved { retry(|| fs::rename(&kept, &old)) } else { Ok(()) }
    }

    /// 存好設定了：做完剩下的。
    fn finish(&self, folder: &Folder, files: &Path) -> io::Result<()> {
        if !self.back {
            return cores::use_new(folder);
        }
        if let Some(swap) = &self.swap {
            // 刪不掉只是多占空間。
            let _ = fs::remove_file(files.join(&swap.kept));
        }
        cores::put_back(folder)
    }
}

/// 上次換到一半就停了：退回去或做完，看設定存好了沒有。伺服器要已經停止。
pub fn recover(folder: &Folder) -> io::Result<()> {
    let config = folder.config().map_err(io::Error::other)?;
    let files = folder.files(&config);
    let Some(marked) = read_json::<Replacing>(&marker(folder))? else {
        release(folder);
        return mend(folder, &config, &files);
    };
    if !files.is_dir() {
        // 隨身碟沒有插上之類的：先不要動，紀錄留著。
        return Err(io::Error::new(io::ErrorKind::NotFound, "找不到伺服器的資料夾"));
    }
    let undone = marked.from == Kind::of(&config);
    if undone {
        marked.undo(&files)?
    } else {
        marked.finish(folder, &files)?
    }
    let _ = fs::remove_file(folder.lang_file());
    fs::remove_file(marker(folder))?;
    if undone && !marked.back {
        cores::drop_new(folder);
        if let Some(swap) = &marked.swap {
            let _ = fs::remove_file(files.join(&swap.new));
        }
    }
    release(folder);
    Ok(())
}

/// 換回去用不到的備份，不必再特別留在本機。寫不進去時下次再做。
fn release(folder: &Folder) {
    let Ok(config) = folder.config() else { return };
    let needed = config.previous.and_then(|previous| previous.backup);
    let done = |saved: &backup::Saved| saved.hold && Some(&saved.file) != needed.as_ref();
    if backup::book(folder).saved.iter().any(done) {
        let _ = backup::change(folder, |book| {
            book.saved.iter_mut().filter(|saved| done(saved)).for_each(|saved| saved.hold = false);
        });
    }
}

/// 沒有紀錄，檔案卻停在一半：找得到留著的舊檔案時放回去。
fn mend(folder: &Folder, config: &Config, files: &Path) -> io::Result<()> {
    if config.previous.is_some() {
        return Ok(());
    }
    cores::mend(folder, config)?;
    let (now, kept) = (files.join(paper::jar_name(config)), files.join(format!("{}.jar", kept_name(config))));
    let same = || config.core == Core::Paper || jar::about(&kept).is_ok_and(|about| about.version == config.version);
    if !now.exists() && kept.is_file() && same() { retry(|| fs::rename(&kept, &now)) } else { Ok(()) }
}

/// 新的成功啟動了：舊的 jar 和那份備份不必再特別留著。
pub fn settled(folder: &Folder) -> io::Result<()> {
    let (previous, config) = folder.change(|config| (config.previous.take(), config.clone()))?;
    let Some(previous) = previous else { return Ok(()) };
    let files = folder.files(&config);
    cores::forget(folder, config.core);
    release(folder);
    if previous.core == Some(Core::Paper) && previous.version != config.version {
        let _ = fs::remove_file(paper::game_jar(&files, &previous.version));
    }
    if previous.jar.is_empty() { Ok(()) } else { fs::remove_file(files.join(previous.jar)) }
}

/// 新的啟動不了：用換之前的備份和舊的檔案回到原來的樣子。伺服器要已經停止。
pub fn go_back(folder: &Folder, cancel: &Cancel, progress: &dyn Fn(u64, u64)) -> Result<(), CreateError> {
    let _lock = hold(folder)?;
    // 上次換回去時世界已經還原好、檔案沒有換成：接著做，不再還原一次。
    let restored = read_json::<Replacing>(&marker(folder)).ok().flatten().is_some_and(|marked| marked.back);
    recover(folder).map_err(failed("上次換到一半的檔案整理不好"))?;
    let config = folder.config().map_err(|e| no(e.to_string()))?;
    let Some(previous) = config.previous.clone() else {
        return if restored { Ok(()) } else { Err(no("新的已經成功啟動過，不能這樣換回去。")) };
    };
    let files = folder.files(&config);
    if !previous.jar.is_empty() && !files.join(&previous.jar).is_file() {
        // 再下載一次，否則新的啟動不了、舊的也回不去。
        let of = Source { core: previous.core.unwrap_or(config.core), version: &previous.version, build: previous.build };
        of.fill(&files, &files.join(&previous.jar), cancel, &|_| {}).map_err(|e| match e {
            CreateError::Cancelled => e,
            e => no(format!("舊的檔案不見了，要重新下載。{e}")),
        })?;
    }
    let saved = match &previous.backup {
        Some(file) => {
            let saved = backup::book(folder).saved.into_iter().find(|saved| saved.file == *file);
            Some(saved.ok_or_else(|| no("找不到換之前的備份。"))?)
        }
        None => None,
    };
    let mut marked = Replacing { from: Kind::of(&config), swap: None, back: true };
    if !restored {
        if let Some(saved) = &saved {
            let zip = zip_of(folder, &config, saved, cancel)?;
            // 還原到備份的那一個世界，現在用的可能已經換成別的。
            // 用現在的種類還原：換成 Paper 之後多出來的兩個資料夾也會一起收起來。
            backup::restore(&zip, &files, &saved.world, config.core, cancel, progress, &|_| Ok(()))
                .map_err(failed("沒有還原"))?;
        } else {
            put_away(folder, &files, &config, &previous).map_err(failed("沒有收起新版的世界"))?;
        }
    }
    write_json(&marker(folder), &marked).map_err(failed("沒有換回去"))?;
    if let Some(saved) = &saved {
        worlds::switch(folder, &config, &saved.world, &|_| Ok(())).map_err(failed("沒有換回原來的世界"))?;
    }
    let mut old = config.clone();
    old.version.clone_from(&previous.version);
    old.java.clone_from(&previous.java);
    old.core = previous.core.unwrap_or(config.core);
    (old.build, old.test_build, old.previous) = (previous.build, previous.test_build, None);
    if !previous.jar.is_empty() {
        old.jar = (previous.named != SERVER_JAR).then(|| previous.named.clone());
        let kept = unused(&files, BACK_JAR, ".jar").map_err(failed("沒有換回舊的檔案"))?;
        marked.swap = Some(Swap { old: paper::jar_name(&config), kept, new: previous.jar, now: previous.named });
    }
    marked.run(folder, &old).map_err(|e| {
        // 檔案已經退回去了；記下世界還原好了，再按一次時接著做。
        if !marker(folder).exists() {
            let _ = write_json(&marker(folder), &Replacing { swap: None, ..marked.clone() });
        }
        failed("沒有換回去")(e)
    })
}

/// 備份的檔案現在在哪裡。整個搬到別台電腦，或磁碟代號改了之後，記下的位置已經不對，
/// 檔案在目前設定的備份位置裡；要核對內容，同名的可能是別的。
fn zip_of(folder: &Folder, config: &Config, saved: &backup::Saved, cancel: &Cancel) -> Result<PathBuf, CreateError> {
    if let Some(path) = [&saved.local, &saved.cloud].into_iter().flatten().find(|path| path.is_file()) {
        return Ok(path.clone());
    }
    let local = backup::local_folder(folder, &config.backup, &backup::fallback());
    let cloud = config.backup.cloud_folder.as_ref().map(|cloud| cloud.join(&folder.id));
    for path in [Some(local.clone()), cloud].into_iter().flatten().map(|place| place.join(&saved.file)) {
        if path.is_file() && backup::sha256(&path, cancel).map_err(failed("讀不到換之前的備份"))? == saved.sha256 {
            return Ok(path);
        }
    }
    Err(no(format!(
        "找不到換之前的備份「{}」。請把它放進「{}」再按一次；備份在別的位置時，可以先到「備份」頁改本機的位置。",
        saved.file,
        local.display()
    )))
}

/// 換的時候還沒有世界，之後才產生：舊版打不開的改名留著，和還原時相同。
fn put_away(folder: &Folder, files: &Path, config: &Config, previous: &Previous) -> io::Result<()> {
    let world = crate::keeper::world(folder, config);
    let Some(level) = level::read(&files.join(&world)).ok() else { return Ok(()) };
    let core = previous.core.unwrap_or(config.core);
    let game = match core {
        Core::Paper => paper::game_jar(files, &previous.version),
        _ if previous.jar.is_empty() => folder.jar(config),
        _ => files.join(&previous.jar),
    };
    let newer = level.data_version.is_some_and(|version| jar::about(&game).is_ok_and(|about| version > about.world));
    // Paper 會把地獄和終界放在另外的資料夾，別的讀不到。
    if !newer && (config.core != Core::Paper || core == Core::Paper) {
        return Ok(());
    }
    let time = now();
    let stamp = Local::at(time).map(|local| local.stamp()).unwrap_or_else(|| time.to_string());
    // 主世界最後才改名，中途失敗時再做一次會接著做。
    for from in backup::folders(files, config.core, &world).iter().rev() {
        let name = from.file_name().unwrap_or_default().to_string_lossy();
        let to = files.join(unused(files, &format!("{name}-還原前-{stamp}"), "")?);
        retry(|| fs::rename(from, &to))?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "../tests/common/mod.rs"]
mod common;

#[cfg(test)]
mod tests {
    use anvilkit_component::Home;

    use super::*;
    use crate::folder::Servers;

    const STAGES: [Stage; 4] = [Stage::Marked, Stage::Kept, Stage::Moved, Stage::Saved];

    struct Setup {
        _dir: tempfile::TempDir,
        folder: Folder,
        files: PathBuf,
    }

    impl Setup {
        /// 每個檔案的內容就是它是哪一版的。
        fn new(core: Core) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let folder = Servers::new(&Home::at(dir.path())).folder("a").unwrap();
            let config = Config { core, build: (core == Core::Paper).then_some(1), ..Config::new("甲", "1.21.11") };
            folder.save(&config).unwrap();
            let files = folder.files(&config);
            fs::create_dir_all(&files).unwrap();
            fs::write(files.join(SERVER_JAR), "舊").unwrap();
            fs::write(files.join(NEW_JAR), "新").unwrap();
            if core == Core::Fabric {
                fs::write(folder.path().join("fabric.json"), "舊").unwrap();
            }
            Self { _dir: dir, folder, files }
        }

        fn config(&self) -> Config {
            self.folder.config().unwrap()
        }

        /// 目前的設定、jar 和 Fabric 的清單各是哪一版。
        fn now(&self) -> (String, String, Option<String>) {
            let list = fs::read_to_string(self.folder.path().join("fabric.json")).ok();
            (self.config().version, fs::read_to_string(self.files.join(SERVER_JAR)).unwrap_or_default(), list)
        }

        /// 換版本要做的事，和換好之後的設定。
        fn forward(&self) -> (Replacing, Config) {
            let config = self.config();
            if config.core == Core::Fabric {
                fs::write(self.folder.path().join("fabric-new.json"), "新").unwrap();
            }
            let kept = format!("{}.jar", kept_name(&config));
            let next = Config {
                version: "26.1".into(),
                build: config.build.map(|build| build + 1),
                previous: Some(Previous {
                    version: config.version.clone(),
                    jar: kept.clone(),
                    named: SERVER_JAR.into(),
                    backup: None,
                    core: Some(config.core),
                    build: config.build,
                    test_build: false,
                    java: None,
                }),
                ..config.clone()
            };
            let swap = Swap { old: SERVER_JAR.into(), kept, new: NEW_JAR.into(), now: SERVER_JAR.into() };
            (Replacing { from: Kind::of(&config), swap: Some(swap), back: false }, next)
        }

        fn stop_at(&self, (marked, next): &(Replacing, Config), at: Stage) {
            let stop = |stage| if stage == at { Err(io::ErrorKind::Other.into()) } else { Ok(()) };
            assert!(marked.steps(&self.folder, next, &stop).is_err());
        }

        /// 整理好之後不留下紀錄和暫時的檔案；再整理一次也不變。
        fn recovered(&self) -> (String, String, Option<String>) {
            recover(&self.folder).unwrap();
            let now = self.now();
            recover(&self.folder).unwrap();
            assert_eq!(self.now(), now);
            for gone in [
                marker(&self.folder),
                self.folder.path().join("fabric-new.json"),
                self.files.join("server-back.jar"),
                self.files.join(NEW_JAR),
            ] {
                assert!(!gone.exists(), "{}", gone.display());
            }
            now
        }
    }

    fn side(core: Core, version: &str, which: &str) -> (String, String, Option<String>) {
        (version.into(), which.into(), (core == Core::Fabric).then(|| which.into()))
    }

    /// 每一步斷電之後，不是舊的就是新的，不會混在一起；兩邊都能接著換。
    #[test]
    fn an_interrupted_change_ends_on_one_side() {
        for core in [Core::Vanilla, Core::Fabric, Core::Paper] {
            for at in STAGES {
                let setup = Setup::new(core);
                setup.stop_at(&setup.forward(), at);
                let expected =
                    if at == Stage::Saved { side(core, "26.1", "新") } else { side(core, "1.21.11", "舊") };
                assert_eq!(setup.recovered(), expected, "{core:?} {at:?}");
                if at != Stage::Saved {
                    fs::write(setup.files.join(NEW_JAR), "新").unwrap();
                    let (marked, next) = setup.forward();
                    marked.run(&setup.folder, &next).unwrap();
                    assert_eq!(setup.recovered(), side(core, "26.1", "新"), "{core:?} {at:?}");
                }
                go_back(&setup.folder, &Cancel::default(), &|_, _| {}).unwrap();
                assert_eq!(setup.recovered(), side(core, "1.21.11", "舊"), "{core:?} {at:?}");
            }
        }
    }

    /// 換回去的每一步斷電也一樣，再按一次就換回去。
    #[test]
    fn an_interrupted_return_can_be_done_again() {
        for core in [Core::Vanilla, Core::Fabric, Core::Paper] {
            for (at, jar_is_there) in STAGES.into_iter().flat_map(|at| [(at, true), (at, false)]) {
                for swept in [true, false] {
                    let setup = Setup::new(core);
                    let old = setup.config();
                    let (marked, next) = setup.forward();
                    marked.run(&setup.folder, &next).unwrap();
                    if !jar_is_there {
                        fs::remove_file(setup.files.join(SERVER_JAR)).unwrap();
                    }
                    let kept = next.previous.clone().unwrap().jar;
                    let swap = Swap {
                        old: SERVER_JAR.into(),
                        kept: "server-back.jar".into(),
                        new: kept,
                        now: SERVER_JAR.into(),
                    };
                    let back = Replacing { from: Kind::of(&next), swap: Some(swap), back: true };
                    setup.stop_at(&(back, old), at);
                    if swept {
                        let now = setup.recovered();
                        assert_eq!(now.0, if at == Stage::Saved { "1.21.11" } else { "26.1" });
                        let jar = if at == Stage::Saved {
                            "舊"
                        } else if jar_is_there {
                            "新"
                        } else {
                            ""
                        };
                        assert_eq!(now.1, jar, "{core:?} {at:?}");
                    }
                    if at != Stage::Saved || !swept {
                        go_back(&setup.folder, &Cancel::default(), &|_, _| {}).unwrap();
                    }
                    assert_eq!(setup.recovered(), side(core, "1.21.11", "舊"), "{core:?} {at:?}");
                }
            }
        }
    }

    /// 換 Fabric 的清單有兩次改名，中間斷電也要接得下去。
    #[test]
    fn the_fabric_list_is_finished_after_the_first_rename() {
        let setup = Setup::new(Core::Fabric);
        setup.stop_at(&setup.forward(), Stage::Saved);
        fs::rename(setup.folder.path().join("fabric.json"), setup.folder.path().join("fabric-old.json")).unwrap();
        assert_eq!(setup.recovered(), side(Core::Fabric, "26.1", "新"));
        assert_eq!(fs::read_to_string(setup.folder.path().join("fabric-old.json")).unwrap(), "舊");
    }

    /// 伺服器的檔案在還沒接上的磁碟時不能亂猜，紀錄要留著。
    #[test]
    fn nothing_is_decided_while_the_files_are_away() {
        let setup = Setup::new(Core::Vanilla);
        setup.stop_at(&setup.forward(), Stage::Moved);
        let away = setup.folder.path().join("away");
        fs::rename(&setup.files, &away).unwrap();
        assert!(recover(&setup.folder).is_err());
        assert!(marker(&setup.folder).exists());
        fs::rename(&away, &setup.files).unwrap();
        assert_eq!(setup.recovered(), side(Core::Vanilla, "1.21.11", "舊"));
    }

    /// 固定種子的亂數，失敗時可以重現。
    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, sides: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 20) as usize % sides
        }
    }

    fn copy_all(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap().flatten() {
            let target = to.join(entry.file_name());
            if entry.path().is_dir() {
                copy_all(&entry.path(), &target);
            } else if entry.path().extension().is_none_or(|kind| kind != "lock") {
                fs::copy(entry.path(), target).unwrap();
            }
        }
    }

    /// 全部的 `內容` 檔案，不管在哪個資料夾。
    fn contents(root: &Path) -> Vec<String> {
        let mut found = vec![];
        for entry in fs::read_dir(root).into_iter().flatten().flatten() {
            if entry.path().is_dir() {
                found.extend(contents(&entry.path()));
            } else if entry.file_name() == "內容" {
                found.push(fs::read_to_string(entry.path()).unwrap());
            }
        }
        found
    }

    /// 換版本、換回去、換世界、還原照任意的順序做，隨時斷電：使用中的世界一定在，設定和 jar 是同一版，
    /// 每個世界最後的內容和使用者自己的檔案都沒有少。
    #[test]
    fn any_order_of_interrupted_work_keeps_everything() {
        let mut returned = 0;
        for seed in 1..=15u64 {
            let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let setup = Setup::new(if seed % 2 == 0 { Core::Fabric } else { Core::Vanilla });
            let (folder, files) = (&setup.folder, &setup.files);
            let outside = tempfile::tempdir().unwrap();
            let (backups, image) = (outside.path().join("備份"), outside.path().join("斷電"));
            fs::remove_file(files.join(NEW_JAR)).unwrap();
            fs::write(files.join(SERVER_JAR), "0").unwrap();
            folder.save(&Config { version: "0".into(), ..setup.config() }).unwrap();
            fs::write(files.join("server.properties"), "level-name=甲\nmotd=x\n").unwrap();
            fs::write(files.join("使用者的.txt"), "x").unwrap();
            for world in ["甲", "乙"] {
                fs::create_dir_all(files.join(world)).unwrap();
                fs::write(files.join(world).join("level.dat"), common::level(1)).unwrap();
                fs::write(files.join(world).join("內容"), format!("{world} 0")).unwrap();
            }
            let (go, cancel) = (|_: u64, _: u64| {}, Cancel::default());
            let mut log = vec![];
            for round in 1..=25 {
                let before = contents(files);
                // 斷電：做到選中的那一步時留下整個資料夾的樣子，做完之後換成那個樣子。
                let cut = dice.roll(12);
                let step = std::cell::Cell::new(0);
                let shot = || {
                    if step.get() == cut {
                        copy_all(folder.path(), &image);
                    }
                    step.set(step.get() + 1);
                };
                let config = setup.config();
                let world = crate::keeper::world(folder, &config);
                let what = dice.roll(6);
                log.push((round, what, cut));
                match what {
                    // 玩一下：啟動前整理，世界的內容改變；有時候新版啟動成功。
                    0 | 1 => {
                        worlds::sweep(folder, &config).unwrap();
                        let config = setup.config();
                        let world = crate::keeper::world(folder, &config);
                        fs::write(files.join(&world).join("內容"), format!("{world} {round}")).unwrap();
                        if what == 0 {
                            settled(folder).unwrap();
                        }
                        backup::save(folder, &config, &world, false, false, &backups, &cancel, &go).unwrap();
                    }
                    2 => {
                        recover(folder).unwrap();
                        let config = setup.config();
                        if config.previous.is_some() {
                            continue;
                        }
                        let world = crate::keeper::world(folder, &config);
                        let Ok(saved) = backup::save(folder, &config, &world, true, true, &backups, &cancel, &go) else {
                            panic!("{seed} {log:?}")
                        };
                        fs::write(files.join(NEW_JAR), round.to_string()).unwrap();
                        cores::clear(folder).unwrap();
                        let (marked, mut next) = setup.forward();
                        next.version = round.to_string();
                        next.previous.as_mut().unwrap().backup = Some(saved.file);
                        let stop = |stage| {
                            if STAGES.get(cut) == Some(&stage) { Err(io::ErrorKind::Other.into()) } else { Ok(()) }
                        };
                        if marked.steps(folder, &next, &stop).is_ok() {
                            recover(folder).unwrap();
                        }
                    }
                    3 => {
                        returned += usize::from(go_back(folder, &cancel, &|_, _| shot()).is_ok());
                    }
                    4 => {
                        let to = if world == "甲" { "乙" } else { "甲" };
                        let _ = worlds::switch(folder, &config, to, &|_| {
                            shot();
                            Ok(())
                        });
                    }
                    _ => {
                        let saved = backup::book(folder).saved;
                        let Some(saved) = saved.get(dice.roll(saved.len().max(1))) else { continue };
                        let zip = saved.local.as_ref().unwrap();
                        let step = |_| {
                            shot();
                            Ok(())
                        };
                        backup::restore(zip, files, &world, config.core, &cancel, &go, &step).unwrap();
                    }
                }
                if image.exists() {
                    fs::remove_dir_all(folder.path()).unwrap();
                    copy_all(&image, folder.path());
                    fs::remove_dir_all(&image).unwrap();
                    // 解到一半的資料夾名稱是秒數；測試做得太快，下一次還原會用到同一個。
                    if !files.join(".anvilkit-restoring.json").exists() {
                        for entry in fs::read_dir(files).unwrap().flatten() {
                            if entry.file_name().to_string_lossy().starts_with(".anvilkit-restore-") {
                                fs::remove_dir_all(entry.path()).unwrap();
                            }
                        }
                    }
                }
                // 有時候不整理就接著做下一件事。
                if dice.roll(2) == 0 {
                    continue;
                }
                worlds::sweep(folder, &setup.config()).unwrap_or_else(|e| panic!("{seed} {log:?}：{e}"));
                let config = setup.config();
                let world = crate::keeper::world(folder, &config);
                assert!(files.join(&world).join("level.dat").is_file(), "{seed} {log:?}");
                assert_eq!(fs::read_to_string(folder.jar(&config)).unwrap(), config.version, "{seed} {log:?}");
                assert!(files.join("使用者的.txt").is_file() && files.join("甲").is_dir() && files.join("乙").is_dir());
                if what > 1 {
                    let after = contents(files);
                    assert!(before.iter().all(|text| after.contains(text)), "{seed} {log:?}：{before:?} {after:?}");
                }
            }
        }
        assert!(returned > 5, "換回去只做了 {returned} 次");
    }
}
