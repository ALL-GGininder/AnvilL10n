//! 換遊戲版本、換種類、更新 Paper（計畫 6.6、6.13、6.14）。三種都走同一個流程 [`replace`]：
//!
//! 下載並核對 → 強制備份 → 換檔案 → 存設定。備份沒有成功就不換，換到一半失敗就放回原來的樣子。
//! 舊的 jar 和那份備份都留到新的成功啟動為止，見 [`settled`]；啟動不了時用 [`go_back`] 回去。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use anvilkit_component::Home;
use anvilkit_core::data::VERSIONS;

use crate::console::Core;
use crate::create::{CreateError, Step};
use crate::fetch::{Cancel, fetch};
use crate::folder::{Config, Folder, Previous, SERVER_JAR, write_file};
use crate::mojang::Versions;
use crate::paper::{self, Build};
use crate::{backup, cores, java, lang};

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
    let now = at(&config.version);
    list.supported().into_iter().filter(|version| at(version) > now).collect()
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
    let config = folder.config().map_err(|e| no(e.to_string()))?;
    let list = Versions::fetch()?;
    if !newer(&list, &config).contains(&version) {
        return Err(no(format!("只能換成比 {} 新的版本。", config.version)));
    }
    replace(home, folder, &config, &Target { version: version.into(), core: config.core, build }, cancel, progress)
}

/// 換成另一種伺服器，遊戲版本不變。Paper 會搬動世界的檔案，所以不能從 Paper 換成別的，只能用備份。
pub fn switch_core(
    home: &Home, folder: &Folder, to: Core, build: Option<Build>, cancel: &Cancel, progress: Report<'_>,
) -> Result<(), CreateError> {
    let config = folder.config().map_err(|e| no(e.to_string()))?;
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
    let config = folder.config().map_err(|e| no(e.to_string()))?;
    if config.core != Core::Paper || config.build.is_some_and(|now| build.number <= now) {
        return Err(no("已經是這一版，或比較新的 Paper。"));
    }
    replace(home, folder, &config, &Target { version: config.version.clone(), core: Core::Paper, build: Some(build) }, cancel, progress)
}

fn replace(
    home: &Home, folder: &Folder, config: &Config, to: &Target, cancel: &Cancel, progress: Report<'_>,
) -> Result<(), CreateError> {
    if config.previous.is_some() {
        return Err(no("上次換過之後還沒有成功啟動過。請先啟動一次，或換回原來的。"));
    }
    let files = folder.files(config);
    progress(Progress::Step(Step::List));
    let server = Versions::fetch()?.server(&to.version)?;
    // 先下載好，才不會備份完了才發現沒有網路。只在原版和 Fabric 之間換時，遊戲的檔案相同。
    let new = files.join("server-new.jar");
    let _unfinished = Remove(new.clone());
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
    if java::find(home, &server.java, None).is_none() {
        java::install(home, &server.java, cancel, &|done, total| progress(Progress::Step(Step::Java { done, total })))?;
    }
    let text = lang::read(&game).map_err(failed("讀不到遊戲的語言檔"))?;

    let world = crate::keeper::world(folder, config);
    // 還沒產生世界時沒有東西要備份。
    let saved = if files.join(&world).join("level.dat").exists() {
        let progress = |done, total| progress(Progress::Backup(done, total));
        let saved = backup::offline(folder, config, &world, true, true, cancel, &progress);
        Some(saved.map_err(failed("備份沒有成功，所以沒有換"))?.file)
    } else {
        None
    };
    cancel.check()?;

    cores::set_aside(folder).map_err(failed("寫不進檔案"))?;
    let undo = PutBack { folder, on: std::cell::Cell::new(true) };
    if to.core == Core::Fabric {
        progress(Progress::Step(Step::Core));
        cores::install_fabric(folder, &to.version, cancel)?;
    }
    let old = paper::jar_name(config);
    let kept = kept_name(config);
    let mut next = config.clone();
    next.version.clone_from(&to.version);
    next.core = to.core;
    (next.build, next.test_build) = to.build.as_ref().map_or((None, false), |build| (Some(build.number), !build.stable));
    next.previous = Some(Previous {
        version: config.version.clone(),
        jar: if changes_jar { kept.clone() } else { String::new() },
        named: old.clone(),
        backup: saved,
        core: Some(config.core),
        build: config.build,
        test_build: config.test_build,
    });
    if to.version != config.version {
        // 指定的 Java 對新版可能太舊，改成自動選。
        next.java = None;
    }
    if !changes_jar {
        folder.save(&next).map_err(failed("沒有換"))?;
        undo.on.set(false);
        return Ok(());
    }
    next.jar = None;
    fs::rename(files.join(&old), files.join(&kept)).map_err(failed("不能換掉舊的檔案"))?;
    let swapped = fs::rename(&new, files.join(SERVER_JAR))
        .and_then(|()| write_file(&folder.lang_file(), &text))
        .and_then(|()| folder.save(&next));
    if let Err(e) = swapped {
        // 語言檔刪掉，下次啟動會重讀。
        let _ = fs::remove_file(files.join(SERVER_JAR));
        let _ = fs::rename(files.join(&kept), files.join(&old));
        let _ = fs::remove_file(folder.lang_file());
        return Err(failed("沒有換")(e));
    }
    undo.on.set(false);
    Ok(())
}

/// 舊的 jar 換下來之後的名稱。
fn kept_name(config: &Config) -> String {
    match config.build {
        Some(build) => format!("server-{}-{build}.jar", config.version),
        None => format!("server-{}.jar", config.version),
    }
}

/// 沒有換成時，刪掉下載好的新檔案。換成了就已經改名，刪不到東西。
struct Remove(PathBuf);

impl Drop for Remove {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// 沒有換成時，把 Fabric 的清單換回來。
struct PutBack<'a> {
    folder: &'a Folder,
    on: std::cell::Cell<bool>,
}

impl Drop for PutBack<'_> {
    fn drop(&mut self) {
        if self.on.get() {
            cores::put_back(self.folder);
        }
    }
}

/// 新的成功啟動了：舊的 jar 和那份備份不必再特別留著。
pub fn settled(folder: &Folder) -> io::Result<()> {
    let mut config = folder.config().map_err(io::Error::other)?;
    let Some(previous) = config.previous.take() else { return Ok(()) };
    let files = folder.files(&config);
    folder.save(&config)?;
    cores::forget(folder, config.core);
    if let Some(file) = previous.backup {
        backup::change(folder, |book| {
            if let Some(saved) = book.saved.iter_mut().find(|saved| saved.file == file) {
                saved.hold = false;
            }
        })?;
    }
    if previous.core == Some(Core::Paper) && previous.version != config.version {
        let _ = fs::remove_file(paper::game_jar(&files, &previous.version));
    }
    if previous.jar.is_empty() { Ok(()) } else { fs::remove_file(files.join(previous.jar)) }
}

/// 新的啟動不了：用換之前的備份和舊的檔案回到原來的樣子。伺服器要已經停止。
pub fn go_back(folder: &Folder, cancel: &Cancel, progress: &dyn Fn(u64, u64)) -> Result<(), CreateError> {
    let config = folder.config().map_err(|e| no(e.to_string()))?;
    let Some(previous) = config.previous.clone() else {
        return Err(no("新的已經成功啟動過，不能這樣換回去。"));
    };
    let _lock = folder.lock().map_err(failed("不能使用伺服器的資料夾"))?.ok_or_else(|| no("請先停止伺服器。"))?;
    let files = folder.files(&config);
    if !previous.jar.is_empty() && !files.join(&previous.jar).is_file() {
        return Err(no("舊的檔案不見了。請用備份建立一個新的伺服器。"));
    }
    if let Some(file) = &previous.backup {
        let book = backup::book(folder);
        let saved = book.saved.iter().find(|saved| saved.file == *file);
        let zip = saved.and_then(|saved| saved.local.as_ref().or(saved.cloud.as_ref())).filter(|path| path.is_file());
        let zip = zip.ok_or_else(|| no("找不到換之前的備份。"))?;
        let world = crate::keeper::world(folder, &config);
        // 用現在的種類還原：換成 Paper 之後多出來的兩個資料夾也會一起收起來。
        backup::restore(zip, &files, &world, config.core, cancel, progress, &|_| Ok(())).map_err(failed("沒有還原"))?;
    }
    let mut old = config.clone();
    old.version.clone_from(&previous.version);
    old.core = previous.core.unwrap_or(config.core);
    (old.build, old.test_build, old.previous) = (previous.build, previous.test_build, None);
    if !previous.jar.is_empty() {
        old.jar = (previous.named != SERVER_JAR).then(|| previous.named.clone());
        put_jar_back(&files, &previous).map_err(failed("沒有換回舊的檔案"))?;
    }
    folder.save(&old).map_err(failed("沒有換回去"))?;
    cores::put_back(folder);
    let _ = fs::remove_file(folder.lang_file());
    Ok(())
}

fn put_jar_back(files: &Path, previous: &Previous) -> io::Result<()> {
    fs::remove_file(files.join(SERVER_JAR))?;
    fs::rename(files.join(&previous.jar), files.join(&previous.named))
}
