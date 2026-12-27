//! `server.jar` 是哪個版本、需要哪種 Java。讀裡面的 `version.json`，不執行它。

use std::fs::File;
use std::io;
use std::path::Path;

use serde::Deserialize;
use zip::ZipArchive;

use crate::lang::entry;
use crate::mojang::Needs;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct About {
    pub version: String,
    /// 這一版的世界版本；世界的比較大時就是太新。
    pub world: i64,
    pub java: Needs,
}

/// 是不是完整的 jar。Paper 的 jar 裡沒有我們要讀的東西，只能這樣看有沒有壞掉。
pub fn opens(jar: &Path) -> io::Result<()> {
    ZipArchive::new(File::open(jar)?)?;
    Ok(())
}

pub fn about(jar: &Path) -> io::Result<About> {
    #[derive(Deserialize)]
    struct Raw {
        id: String,
        world_version: i64,
        java_component: String,
        java_version: u32,
    }
    let mut zip = ZipArchive::new(File::open(jar)?)?;
    let text = entry(&mut zip, "version.json", 1 << 20)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "裡面沒有 version.json"))?;
    let raw: Raw = serde_json::from_slice(&text)?;
    let java = Needs { component: raw.java_component, major_version: raw.java_version };
    Ok(About { version: raw.id, world: raw.world_version, java })
}
