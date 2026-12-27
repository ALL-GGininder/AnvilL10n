//! Paper（計畫 6.14）：從 PaperMC 官方的下載服務拿清單和檔案，核對 SHA-256。
//!
//! 官方要求程式表明身分並附上聯絡的網址，所以送出程式名稱、版本和 repo 的公開網址，
//! **不含使用者的任何資料**。

use std::fs;
use std::path::Path;

use anvilkit_component::download::download_as;
use serde::{Deserialize, Serialize};

use crate::fetch::{Cancel, FetchError, Remote, Sum, fetch_as, network, patient};
use crate::folder::{Config, Folder, SERVER_JAR};
use crate::mojang::Versions;

const API: &str = "https://fill.papermc.io/v3/projects/paper/versions";
/// 檔案只能從這裡下載，清單寫別的網址就不要。
const FILES: &str = "https://fill-data.papermc.io/";
const LIMIT: u64 = 20 << 20;

pub const AGENT: &str = concat!("AnvilKit/", env!("CARGO_PKG_VERSION"), " (https://github.com/ALL-GGininder/AnvilL10n)");

/// 測試與開發用：改從本機的假網站拿清單。發佈版沒有。
#[cfg(debug_assertions)]
pub const PAPER_ENV: &str = "ANVILKIT_PAPER";

fn base() -> Option<String> {
    #[cfg(debug_assertions)]
    return std::env::var(PAPER_ENV).ok();
    #[cfg(not(debug_assertions))]
    None
}

fn list(path: &str, cancel: &Cancel) -> Result<Vec<u8>, FetchError> {
    let url = base().map_or_else(|| format!("{API}{path}"), |base| format!("{base}/versions{path}"));
    patient(cancel, || {
        let mut out = Vec::new();
        match download_as(AGENT, &url, &mut out, LIMIT, &|_| {}, &|| cancel.is()) {
            Ok(_) => Ok(out),
            Err(_) if cancel.is() => Err((FetchError::Cancelled, false)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Err((FetchError::Network { what: "Paper".into(), reason: "這個遊戲版本沒有 Paper".into() }, false))
            }
            Err(e) => Err(network("Paper 的清單", &e)),
        }
    })
}

fn odd(reason: impl std::fmt::Display) -> FetchError {
    FetchError::Network { what: "Paper 的清單".into(), reason: format!("格式和預期不同（{reason}）") }
}

/// 有 Paper、我們也支援的遊戲版本，新的在前。
pub fn versions() -> Result<Vec<String>, FetchError> {
    #[derive(Deserialize)]
    struct All {
        versions: Vec<One>,
    }
    #[derive(Deserialize)]
    struct One {
        version: Id,
    }
    #[derive(Deserialize)]
    struct Id {
        id: String,
    }
    let all: All = serde_json::from_slice(&list("", &Cancel::default())?).map_err(odd)?;
    let ours = |id: &String| anvilkit_core::data::VERSIONS.iter().any(|known| known.version == id);
    Ok(all.versions.into_iter().map(|one| one.version.id).filter(ours).collect())
}

/// 一次建置。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Build {
    pub number: u32,
    /// 穩定版；否則是測試版，可能弄壞世界。
    pub stable: bool,
    #[serde(skip)]
    pub remote: Remote,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Builds {
    /// 最新的穩定版。
    pub stable: Option<Build>,
    /// 最新的測試版；比穩定版舊的不列。
    pub test: Option<Build>,
}

pub fn builds(game: &str) -> Result<Builds, FetchError> {
    builds_until(game, &Cancel::default())
}

/// 可以取消的 [`builds`]。
pub fn builds_until(game: &str, cancel: &Cancel) -> Result<Builds, FetchError> {
    let all = every_build(game, cancel)?;
    let stable = all.iter().find(|build| build.stable).cloned();
    let test = all.first().filter(|first| !first.stable).cloned();
    Ok(Builds { stable, test })
}

/// 官方的第 `number` 版，重新下載用。
pub fn exact(game: &str, number: u32, cancel: &Cancel) -> Result<Build, FetchError> {
    let found = every_build(game, cancel)?.into_iter().find(|build| build.number == number);
    found.ok_or_else(|| FetchError::Absent(format!("PaperMC 已經沒有 {game} 的第 {number} 版")))
}

/// 這個檔案是官方的哪一次建置；不是官方的就是 `None`。
pub fn identify(game: &str, jar: &Path) -> Result<Option<Build>, FetchError> {
    let Ok(sum) = crate::backup::sha256(jar, &Cancel::default()) else { return Ok(None) };
    let same = |build: &Build| matches!(&build.remote.sum, Sum::Sha256(other) if other.eq_ignore_ascii_case(&sum));
    match every_build(game, &Cancel::default()) {
        Ok(all) => Ok(all.into_iter().find(same)),
        // 這個版本沒有 Paper。
        Err(FetchError::Network { reason, .. }) if reason.contains("沒有 Paper") => Ok(None),
        Err(e) => Err(e),
    }
}

/// 新的在前。
fn every_build(game: &str, cancel: &Cancel) -> Result<Vec<Build>, FetchError> {
    #[derive(Deserialize)]
    struct Raw {
        id: u32,
        channel: String,
        downloads: std::collections::BTreeMap<String, File>,
    }
    #[derive(Deserialize)]
    struct File {
        checksums: Sums,
        size: u64,
        url: String,
    }
    #[derive(Deserialize)]
    struct Sums {
        sha256: String,
    }
    if !anvilkit_core::data::VERSIONS.iter().any(|known| known.version == game) {
        return Err(odd(game));
    }
    let raw: Vec<Raw> = serde_json::from_slice(&list(&format!("/{game}/builds"), cancel)?).map_err(odd)?;
    let allowed = base().unwrap_or_else(|| FILES.into());
    let mut all: Vec<Build> = raw
        .into_iter()
        .filter_map(|mut raw| {
            let file = raw.downloads.remove("server:default")?;
            let remote = Remote { url: file.url, size: file.size, sum: Sum::Sha256(file.checksums.sha256) };
            remote.url.starts_with(&allowed).then_some(Build { number: raw.id, stable: raw.channel == "STABLE" || raw.channel == "RECOMMENDED", remote })
        })
        .collect();
    all.sort_by_key(|build| std::cmp::Reverse(build.number));
    Ok(all)
}

/// 原版的 `server.jar` 放在 Paper 自己找的位置：它就不必再下載一次，我們也從這裡讀語言檔。
pub fn game_jar(files: &Path, game: &str) -> std::path::PathBuf {
    files.join("cache").join(format!("mojang_{game}.jar"))
}

/// 下載 Paper 和它需要的原版檔案。`to` 是 Paper 的 jar 要放在哪裡。
pub fn install(
    files: &Path, game: &str, build: &Build, to: &Path, cancel: &Cancel, progress: &dyn Fn(u64, u64),
) -> Result<(), FetchError> {
    let server = Versions::fetch_until(cancel)?.server(game)?;
    let total = server.jar.size + build.remote.size;
    crate::fetch::fetch(&server.jar, &game_jar(files, game), cancel, &|done| progress(done, total))?;
    download(build, to, cancel, &|done| progress(server.jar.size + done, total))
}

/// 只下載 Paper 自己的 jar。
pub fn download(build: &Build, to: &Path, cancel: &Cancel, progress: &dyn Fn(u64)) -> Result<(), FetchError> {
    fetch_as(AGENT, &build.remote, to, cancel, progress)
}

/// Paper 會把匿名統計送到 bStats，預設是開的。使用者選關閉時，在第一次啟動之前就寫好設定。
pub fn stop_statistics(files: &Path) -> std::io::Result<()> {
    let path = files.join("plugins/bStats/config.yml");
    // 其他內容照原來的位元組留著：使用者可能用別的編碼存過。
    let text = match fs::read(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
        read => read?,
    };
    let mut found = false;
    let mut all = Vec::with_capacity(text.len() + 20);
    for line in text.split_inclusive(|byte| *byte == b'\n') {
        if line.starts_with(b"enabled:") {
            found = true;
            all.extend(b"enabled: false\n");
        } else {
            all.extend(line);
        }
    }
    if !found {
        if !all.is_empty() && !all.ends_with(b"\n") {
            all.push(b'\n');
        }
        all.extend(b"enabled: false\n");
    }
    crate::folder::write_file(&path, &all)
}

/// 同一個遊戲版本有沒有更新的建置。只有測試版時，原本就用測試版的人才會看到。
pub fn newer(config: &Config, builds: &Builds) -> Option<Build> {
    let now = config.build?;
    let choice = if config.test_build { builds.test.as_ref().or(builds.stable.as_ref()) } else { builds.stable.as_ref() };
    choice.filter(|build| build.number > now).cloned()
}

/// 目前的 jar 叫什麼。
pub fn jar_name(config: &Config) -> String {
    config.jar.clone().unwrap_or_else(|| SERVER_JAR.into())
}

/// 遊戲本身的 jar：讀版本、語言檔和資料包的格式。Paper 的 jar 裡沒有這些。
pub fn official(folder: &Folder, config: &Config) -> std::path::PathBuf {
    game_jar(&folder.files(config), &config.version)
}
