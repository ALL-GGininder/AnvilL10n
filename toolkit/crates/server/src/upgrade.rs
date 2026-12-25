//! 換遊戲版本（計畫 6.6）。只能往新的版本：世界一升級就回不去。
//!
//! 先強制備份，再換 `server.jar`。舊的 jar 和那份備份都留到新版成功啟動為止，見 [`settled`]。

use std::fs;
use std::io;
use std::path::PathBuf;

use anvilkit_component::Home;
use anvilkit_core::data::VERSIONS;

use crate::create::{CreateError, Step};
use crate::fetch::{Cancel, fetch};
use crate::folder::{Config, Folder, Previous, SERVER_JAR, write_file};
use crate::mojang::Versions;
use crate::{backup, java, lang};

/// 換版本做到哪裡。
pub enum Progress {
    /// 正在備份：（做好的, 全部）的位元組。
    Backup(u64, u64),
    Step(Step),
}

fn failed(what: &str) -> impl Fn(io::Error) -> CreateError {
    move |e| if backup::is_cancelled(&e) { CreateError::Cancelled } else { CreateError::Failed(format!("{what}（{e}）。")) }
}

/// 比現在新的版本，新的在前。
pub fn newer<'a>(list: &'a Versions, config: &Config) -> Vec<&'a str> {
    let at = |version: &str| VERSIONS.iter().position(|known| known.version == version);
    let now = at(&config.version);
    list.supported().into_iter().filter(|version| at(version) > now).collect()
}

/// 伺服器要已經停止。備份沒有成功就不換；換到一半失敗時維持原來的版本。
pub fn upgrade(
    home: &Home, folder: &Folder, version: &str, cancel: &Cancel, progress: &(dyn Fn(Progress) + Sync),
) -> Result<(), CreateError> {
    let config = folder.config().map_err(|e| CreateError::Failed(e.to_string()))?;
    if config.previous.is_some() {
        return Err(CreateError::Failed("上次換版本之後還沒有成功啟動過。請先啟動一次，或換回原來的版本。".into()));
    }
    progress(Progress::Step(Step::List));
    let list = Versions::fetch()?;
    if !newer(&list, &config).contains(&version) {
        return Err(CreateError::Failed(format!("只能換成比 {} 新的版本。", config.version)));
    }
    let server = list.server(version)?;
    let files = folder.files(&config);

    // 先下載好，才不會備份完了才發現沒有網路。
    let new = files.join(format!("server-{version}.jar"));
    let total = server.jar.size;
    fetch(&server.jar, &new, cancel, &|done| progress(Progress::Step(Step::Jar { done, total })))?;
    let fetched = Remove(Some(new.clone()));
    if java::find(home, &server.java, None).is_none() {
        java::install(home, &server.java, cancel, &|done, total| progress(Progress::Step(Step::Java { done, total })))?;
    }
    let text = lang::read(&new).map_err(failed("讀不到遊戲的語言檔"))?;

    let world = crate::keeper::world(folder, &config);
    // 還沒產生世界時沒有東西要備份。
    let saved = if files.join(&world).join("level.dat").exists() {
        let progress = |done, total| progress(Progress::Backup(done, total));
        let saved = backup::offline(folder, &config, &world, true, true, cancel, &progress);
        Some(saved.map_err(failed("備份沒有成功，所以沒有換版本"))?.file)
    } else {
        None
    };
    cancel.check()?;

    let old = config.jar.clone().unwrap_or_else(|| SERVER_JAR.into());
    let kept = format!("server-{}.jar", config.version);
    let mut next = config.clone();
    next.version = version.into();
    next.jar = None;
    next.previous = Some(Previous { version: config.version.clone(), jar: kept.clone(), named: old.clone(), backup: saved });
    // 指定的 Java 對新版可能太舊，改成自動選。
    next.java = None;
    fs::rename(files.join(&old), files.join(&kept)).map_err(failed("不能換掉舊的檔案"))?;
    let swapped = fs::rename(&new, files.join(SERVER_JAR))
        .and_then(|()| write_file(&folder.lang_file(), text.as_slice()))
        .and_then(|()| folder.save(&next));
    if let Err(e) = swapped {
        // 放回原來的樣子。語言檔刪掉，下次啟動會重讀。
        let _ = fs::remove_file(files.join(SERVER_JAR));
        let _ = fs::rename(files.join(&kept), files.join(&old));
        let _ = fs::remove_file(folder.lang_file());
        return Err(failed("沒有換成新的版本")(e));
    }
    fetched.keep();
    Ok(())
}

/// 沒有換成時，刪掉下載好的新版。
struct Remove(Option<PathBuf>);

impl Remove {
    fn keep(mut self) {
        self.0 = None;
    }
}

impl Drop for Remove {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

/// 新版成功啟動了：舊的 jar 和那份備份不必再特別留著。
pub fn settled(folder: &Folder) -> io::Result<()> {
    let mut config = folder.config().map_err(io::Error::other)?;
    let Some(previous) = config.previous.take() else { return Ok(()) };
    let files = folder.files(&config);
    folder.save(&config)?;
    if let Some(file) = previous.backup {
        backup::change(folder, |book| {
            if let Some(saved) = book.saved.iter_mut().find(|saved| saved.file == file) {
                saved.hold = false;
            }
        })?;
    }
    fs::remove_file(files.join(previous.jar))
}

/// 新版啟動不了：用換版本之前的備份和舊的 jar 回到原來的版本。伺服器要已經停止。
pub fn go_back(folder: &Folder, cancel: &Cancel, progress: &dyn Fn(u64, u64)) -> Result<(), CreateError> {
    let config = folder.config().map_err(|e| CreateError::Failed(e.to_string()))?;
    let Some(previous) = config.previous.clone() else {
        return Err(CreateError::Failed("新的版本已經成功啟動過，不能這樣換回去。".into()));
    };
    let _lock = folder.lock().map_err(failed("不能使用伺服器的資料夾"))?.ok_or_else(|| CreateError::Failed("請先停止伺服器。".into()))?;
    let files = folder.files(&config);
    if !files.join(&previous.jar).is_file() {
        return Err(CreateError::Failed("舊版的檔案不見了。請用備份建立一個新的伺服器。".into()));
    }
    if let Some(file) = &previous.backup {
        let book = backup::book(folder);
        let saved = book.saved.iter().find(|saved| saved.file == *file);
        let zip = saved.and_then(|saved| saved.local.as_ref().or(saved.cloud.as_ref())).filter(|path| path.is_file());
        let zip = zip.ok_or_else(|| CreateError::Failed("找不到換版本之前的備份。".into()))?;
        let world = crate::keeper::world(folder, &config);
        backup::restore(zip, &files, &world, config.core, cancel, progress, &|_| Ok(())).map_err(failed("沒有還原"))?;
    }
    let mut old = config.clone();
    old.version.clone_from(&previous.version);
    old.jar = (previous.named != SERVER_JAR).then(|| previous.named.clone());
    old.previous = None;
    let back = fs::remove_file(files.join(SERVER_JAR))
        .and_then(|()| fs::rename(files.join(&previous.jar), files.join(&previous.named)))
        .and_then(|()| folder.save(&old));
    let _ = fs::remove_file(folder.lang_file());
    back.map_err(failed("沒有換回舊的檔案"))
}
