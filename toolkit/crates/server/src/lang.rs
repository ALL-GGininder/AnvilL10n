//! 從 `server.jar` 讀英文的語言檔。
//!
//! 官方的 `server.jar` 外面還包一層：真正的內容在 `META-INF/versions/<版本>/server-<版本>.jar`。

use std::fs::File;
use std::io::{self, Cursor, Read, Seek};
use std::path::Path;

use zip::ZipArchive;
use zip::result::ZipError;

const LANG: &str = "assets/minecraft/lang/en_us.json";
/// 裡面那一個 jar 目前大約 20～60 MB。
const INNER: u64 = 300 << 20;
const TEXT: u64 = 20 << 20;

pub fn read(jar: &Path) -> io::Result<Vec<u8>> {
    let mut outer = ZipArchive::new(File::open(jar)?)?;
    if let Some(text) = entry(&mut outer, LANG, TEXT)? {
        return Ok(text);
    }
    let missing = || io::Error::new(io::ErrorKind::NotFound, "server.jar 裡沒有語言檔");
    let inner = outer
        .file_names()
        .flatten()
        .find(|name| name.starts_with("META-INF/versions/") && name.ends_with(".jar"))
        .map(|name| name.into_owned())
        .ok_or_else(missing)?;
    let inner = entry(&mut outer, &inner, INNER)?.ok_or_else(missing)?;
    entry(&mut ZipArchive::new(Cursor::new(inner))?, LANG, TEXT)?.ok_or_else(missing)
}

/// 沒有這個檔案時是 `None`；比 `limit` 大時是錯誤。
pub fn entry<R: Read + Seek>(zip: &mut ZipArchive<R>, name: &str, limit: u64) -> io::Result<Option<Vec<u8>>> {
    let file = match zip.by_name(name) {
        Ok(file) => file,
        Err(ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::other(format!("{name} 太大")));
    }
    Ok(Some(bytes))
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    use super::*;

    fn pack(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in files {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn the_inner_jar_is_opened() {
        let dir = tempfile::tempdir().unwrap();
        let jar = dir.path().join("server.jar");
        let plain = pack(&[(LANG, b"{}")]);
        std::fs::write(&jar, &plain).unwrap();
        assert_eq!(read(&jar).unwrap(), b"{}");
        std::fs::write(&jar, pack(&[("META-INF/versions/1.2/server-1.2.jar", &plain)])).unwrap();
        assert_eq!(read(&jar).unwrap(), b"{}");
        std::fs::write(&jar, pack(&[("a", b"")])).unwrap();
        assert_eq!(read(&jar).unwrap_err().kind(), io::ErrorKind::NotFound);
        std::fs::write(&jar, b"x").unwrap();
        assert!(read(&jar).is_err());
    }

    #[test]
    fn oversized_entries_are_refused() {
        let mut zip = ZipArchive::new(Cursor::new(pack(&[("a", &[0; 100])]))).unwrap();
        assert!(entry(&mut zip, "a", 99).is_err());
        assert_eq!(entry(&mut zip, "a", 100).unwrap().unwrap().len(), 100);
        assert!(entry(&mut zip, "b", 1).unwrap().is_none());
    }

    /// 這台電腦有官方的 `server.jar` 時，確認每一版都讀得到，要用的句子也都在。
    #[test]
    fn official_jars_have_the_sentences() {
        let Some(folder) = std::env::var_os("ANVILKIT_SERVER_JARS") else { return };
        let mut seen = 0;
        for version in std::fs::read_dir(folder).unwrap() {
            let jar = version.unwrap().path().join("server.jar");
            if !jar.is_file() {
                continue;
            }
            let phrases = crate::phrases::Phrases::read(&read(&jar).unwrap(), |_| true).unwrap();
            for key in ["multiplayer.player.joined", "multiplayer.player.left", "commands.save.success"] {
                assert!(phrases.has(key), "{}：{key}", jar.display());
            }
            assert_eq!(phrases.is("multiplayer.player.joined", "Alex joined the game"), Some(vec!["Alex"]));
            assert_eq!(phrases.is("multiplayer.player.joined", "<Alex> Bob joined the game!"), None);
            seen += 1;
        }
        assert!(seen > 0);
    }
}
