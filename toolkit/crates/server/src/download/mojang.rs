//! Mojang 官方清單：每個版本的 `server.jar`，以及它需要的 Java。
//!
//! 檔案都由使用者的電腦直接從 Mojang 下載並核對 SHA-1，不放進 repo，也不轉發。

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::fetch::{Cancel, FetchError, Remote, Sum, text};

const VERSIONS: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const JAVA: &str =
    "https://piston-meta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json";
/// 清單目前不到 1 MB，每一版的描述檔更小。
const LIMIT: u64 = 20 << 20;

/// 測試與開發用：改從本機的假網站拿清單。發佈版沒有。
#[cfg(debug_assertions)]
pub const MOJANG_ENV: &str = "ANVILKIT_MOJANG";

fn address(url: &str) -> String {
    #[cfg(debug_assertions)]
    if let Ok(base) = std::env::var(MOJANG_ENV) {
        return format!("{base}/{}", url.rsplit('/').next().unwrap_or_default());
    }
    url.into()
}

/// 一個版本要下載的 `server.jar`，以及需要的 Java。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    pub jar: Remote,
    pub java: Needs,
}

/// 需要哪一種 Java。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Needs {
    /// 例如 `java-runtime-delta`。
    pub component: String,
    /// 例如 21。
    pub major_version: u32,
}

/// 官方的 Java 裡的一個檔案。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaFile {
    /// 用 `/` 分隔的相對路徑。
    pub path: String,
    pub remote: Remote,
}

#[derive(Deserialize)]
struct Link {
    #[serde(default)]
    url: String,
    #[serde(default)]
    sha1: String,
    #[serde(default)]
    size: u64,
}

impl Link {
    fn remote(self) -> Remote {
        Remote { url: self.url, size: self.size, sum: Sum::Sha1(self.sha1) }
    }
}

fn parse<'a, T: Deserialize<'a>>(what: &str, text: &'a [u8]) -> Result<T, FetchError> {
    serde_json::from_slice(text)
        .map_err(|e| FetchError::Network { what: what.into(), reason: format!("官方清單的格式和預期不同（{e}）") })
}

fn verified(what: &str, remote: &Remote, cancel: &Cancel) -> Result<Vec<u8>, FetchError> {
    let bytes = text(&remote.url, LIMIT, cancel)?;
    if crate::fetch::sum_matches(&bytes, &remote.sum) { Ok(bytes) } else { Err(FetchError::Mismatch { what: what.into() }) }
}

/// 官方清單上的正式版，新的在前。
#[derive(Debug, Clone)]
pub struct Versions(Vec<(String, Remote)>, Cancel);

impl Versions {
    pub fn fetch() -> Result<Self, FetchError> {
        Self::fetch_until(&Cancel::default())
    }

    /// 可以取消的 [`Self::fetch`]；之後的 [`Self::server`] 也看同一個 `cancel`。
    pub fn fetch_until(cancel: &Cancel) -> Result<Self, FetchError> {
        #[derive(Deserialize)]
        struct List {
            versions: Vec<Entry>,
        }
        #[derive(Deserialize)]
        struct Entry {
            id: String,
            #[serde(rename = "type")]
            kind: String,
            url: String,
            sha1: String,
        }
        let list: List = parse("版本清單", &text(&address(VERSIONS), LIMIT, cancel)?)?;
        let releases = list.versions.into_iter().filter(|entry| entry.kind == "release");
        Ok(Self(
            releases
                .map(|entry| (entry.id, Remote { url: entry.url, size: LIMIT, sum: Sum::Sha1(entry.sha1) }))
                .collect(),
            cancel.clone(),
        ))
    }

    /// 我們支援、官方清單上也有的版本，新的在前。
    pub fn supported(&self) -> Vec<&str> {
        let ours = &anvilkit_core::data::VERSIONS;
        self.0.iter().map(|(id, _)| id.as_str()).filter(|id| ours.iter().any(|v| v.version == *id)).collect()
    }

    pub fn server(&self, version: &str) -> Result<Server, FetchError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Info {
            downloads: BTreeMap<String, Link>,
            java_version: Needs,
        }
        let none = || FetchError::Network { what: version.into(), reason: "官方清單上沒有這個版本".into() };
        let (_, remote) = self.0.iter().find(|(id, _)| id == version).ok_or_else(none)?;
        let mut info: Info = parse(version, &verified(version, remote, &self.1)?)?;
        let jar = info.downloads.remove("server").ok_or_else(none)?.remote();
        Ok(Server { jar, java: info.java_version })
    }
}

/// 官方的 Java 有哪些檔案。
pub fn java(component: &str, cancel: &Cancel) -> Result<Vec<JavaFile>, FetchError> {
    #[derive(Deserialize)]
    struct Build {
        manifest: Link,
    }
    #[derive(Deserialize)]
    struct Files {
        files: BTreeMap<String, File>,
    }
    #[derive(Deserialize)]
    struct File {
        #[serde(rename = "type")]
        kind: String,
        #[serde(default)]
        downloads: BTreeMap<String, Link>,
    }
    let what = "Java 的清單";
    let mut all: BTreeMap<String, BTreeMap<String, Vec<Build>>> = parse(what, &text(&address(JAVA), LIMIT, cancel)?)?;
    let build = all.remove("windows-x64").and_then(|mut kinds| kinds.remove(component)).and_then(|mut b| b.pop());
    let build = build.ok_or_else(|| FetchError::Network { what: what.into(), reason: format!("沒有 {component}") })?;
    let list: Files = parse(what, &verified(what, &build.manifest.remote(), cancel)?)?;
    let mut files = Vec::new();
    for (path, mut file) in list.files {
        if file.kind != "file" {
            continue;
        }
        let safe = !path.contains(['\\', ':']) && path.split('/').all(|part| !["", ".", ".."].contains(&part));
        let (true, Some(raw)) = (safe, file.downloads.remove("raw")) else {
            return Err(FetchError::Network { what: what.into(), reason: format!("「{path}」不能使用") });
        };
        files.push(JavaFile { path, remote: raw.remote() });
    }
    Ok(files)
}
