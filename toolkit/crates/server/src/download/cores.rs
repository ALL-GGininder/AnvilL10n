//! 伺服器的種類：原版、Fabric（計畫 6.13）、Paper（6.14）各要哪些檔案、怎麼啟動。
//!
//! 檔案都由使用者的電腦直接從官方下載並核對雜湊，不放進 repo，也不轉發。

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::backup::retry;
use crate::console::Core;
use crate::fetch::{Cancel, FetchError, Remote, Sum, fetch, matches, text};
use crate::folder::{Config, Folder, SERVER_JAR, read_json, write_json};
use crate::jar::{self, About};

const META: &str = "https://meta.fabricmc.net/v2/versions/loader";
const MAVEN: &str = "https://maven.fabricmc.net/";
/// 清單大約幾十 KB。
const LIMIT: u64 = 20 << 20;
/// 一個函式庫最多多大。
const LIBRARY: u64 = 64 << 20;
/// 函式庫放在 AnvilKit 自己的資料夾，不放進伺服器的檔案：匯入的伺服器不能多出東西。
const FOLDER: &str = "fabric-libraries";

/// 測試與開發用：改從本機的假網站拿清單。發佈版沒有。
#[cfg(debug_assertions)]
pub const FABRIC_ENV: &str = "ANVILKIT_FABRIC";

fn address(url: &str) -> String {
    #[cfg(debug_assertions)]
    if let Ok(base) = std::env::var(FABRIC_ENV) {
        let rest = url.strip_prefix(META).map(|rest| format!("/meta{rest}"));
        let rest = rest.or_else(|| url.strip_prefix(MAVEN).map(|rest| format!("/maven/{rest}")));
        return format!("{base}{}", rest.unwrap_or_default());
    }
    url.into()
}

/// 一個下載好的函式庫。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Library {
    /// 用 `/` 分隔，在 `fabric-libraries` 裡的位置。
    path: String,
    sha256: String,
}

impl Library {
    /// 清單沒有可靠的大小，所以用網站說的，由雜湊把關。已經有一樣的就不下載。
    fn fetch(&self, place: &Path, cancel: &Cancel) -> Result<(), FetchError> {
        let url = address(&format!("{MAVEN}{}", self.path));
        let remote = Remote { url, size: LIBRARY, sum: Sum::Sha256(self.sha256.clone()) };
        fetch(&remote, &place.join(&self.path), cancel, &|_| {})
    }
}

/// `fabric.json`：啟動時要用的東西。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Fabric {
    loader: String,
    game: String,
    main: String,
    jvm: Vec<String>,
    libraries: Vec<Library>,
}

fn fabric_file(folder: &Folder) -> PathBuf {
    folder.path().join("fabric.json")
}

/// 準備換過去的清單。
fn new_file(folder: &Folder) -> PathBuf {
    folder.path().join("fabric-new.json")
}

/// 換之前的清單，留到新的成功啟動為止。
fn old_file(folder: &Folder) -> PathBuf {
    folder.path().join("fabric-old.json")
}

fn odd(what: &str, reason: impl std::fmt::Display) -> FetchError {
    FetchError::Network { what: what.into(), reason: format!("官方清單的格式和預期不同（{reason}）") }
}

fn parse<'a, T: Deserialize<'a>>(what: &str, text: &'a [u8]) -> Result<T, FetchError> {
    serde_json::from_slice(text).map_err(|e| odd(what, e))
}

/// 只收開關和數字：`-XX:+名稱`、`-XX:-名稱`、`-XX:名稱=數字`。別的可以讓 Java 執行指令或讀別的檔案。
fn plain_option(arg: &str) -> bool {
    let name = |name: &str| !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric());
    let Some(rest) = arg.strip_prefix("-XX:") else { return false };
    match (rest.strip_prefix(['+', '-']), rest.split_once('=')) {
        (Some(switch), _) => name(switch),
        (None, Some((key, value))) => {
            let digits = value.strip_suffix(['k', 'K', 'm', 'M', 'g', 'G']).unwrap_or(value);
            name(key) && !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
        }
        _ => false,
    }
}

/// `org.ow2.asm:asm:9.10.1` 換成 Maven 的路徑。
fn maven_path(name: &str) -> Option<String> {
    let parts: Vec<&str> = name.split(':').collect();
    let [group, artifact, version] = parts[..] else { return None };
    let plain = |part: &str| !part.is_empty() && !part.starts_with('.') && part.chars().all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c));
    let valid = [artifact, version].into_iter().all(plain) && group.split('.').all(plain);
    valid.then(|| format!("{}/{artifact}/{version}/{artifact}-{version}.jar", group.replace('.', "/")))
}

/// 這個遊戲版本最新的穩定版 Loader。沒有支援時是錯誤。
pub fn fabric_loader(game: &str, cancel: &Cancel) -> Result<String, FetchError> {
    #[derive(Deserialize)]
    struct Entry {
        loader: Loader,
    }
    #[derive(Deserialize)]
    struct Loader {
        version: String,
        stable: bool,
    }
    let what = "Fabric 的清單";
    let none = || FetchError::Absent(format!("Fabric 還沒有支援 {game}，請先用別的版本"));
    let all = text(&address(&format!("{META}/{game}")), LIMIT, cancel);
    let all: Vec<Entry> = parse(what, &all.map_err(|e| if matches!(e, FetchError::Absent(_)) { none() } else { e })?)?;
    let version = all.into_iter().find(|entry| entry.loader.stable).map(|entry| entry.loader.version).ok_or_else(none)?;
    // 版本會放進網址，不能有奇怪的字。
    if version.chars().all(|c| c.is_ascii_alphanumeric() || ".+-_".contains(c)) { Ok(version) } else { Err(odd(what, "版本")) }
}

/// 下載 Fabric 要的檔案並核對，寫好 `fabric.json`。伺服器的 `server.jar` 照原版的方式另外下載。
/// 任何一個檔案不符或中斷時，不寫 `fabric.json`，所以不能啟動；再做一次會從還沒有的接著下載。
pub fn install_fabric(folder: &Folder, game: &str, cancel: &Cancel) -> Result<String, FetchError> {
    download_fabric(folder, game, cancel, &fabric_file(folder))
}

/// 換版本或換種類之前先下載好。清單寫在旁邊，[`use_new`] 才換過去。
pub fn prepare_fabric(folder: &Folder, game: &str, cancel: &Cancel) -> Result<String, FetchError> {
    download_fabric(folder, game, cancel, &new_file(folder))
}

fn download_fabric(folder: &Folder, game: &str, cancel: &Cancel, list: &Path) -> Result<String, FetchError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Profile {
        main_class: String,
        #[serde(default)]
        arguments: Arguments,
        libraries: Vec<Item>,
    }
    #[derive(Default, Deserialize)]
    struct Arguments {
        #[serde(default)]
        jvm: Vec<String>,
    }
    #[derive(Deserialize)]
    struct Item {
        name: String,
        #[serde(default)]
        sha256: Option<String>,
    }
    let what = "Fabric 的清單";
    let loader = fabric_loader(game, cancel)?;
    cancel.check()?;
    let profile: Profile =
        parse(what, &text(&address(&format!("{META}/{game}/{loader}/server/json")), LIMIT, cancel)?)?;
    // 只接受 Fabric 自己的進入點和看得懂的參數：清單不能讓我們執行別的東西，或略過 EULA。
    if !profile.main_class.starts_with("net.fabricmc.") {
        return Err(odd(what, "進入點"));
    }
    let jvm: Vec<String> = profile.arguments.jvm.into_iter().filter(|arg| plain_option(arg)).collect();
    let place = folder.path().join(FOLDER);
    let mut libraries = Vec::new();
    for item in profile.libraries {
        cancel.check()?;
        let path = maven_path(&item.name).ok_or_else(|| odd(what, &item.name))?;
        let url = address(&format!("{MAVEN}{path}"));
        // Loader 本身在清單裡沒有雜湊，要另外向官方拿。
        let sha256 = match item.sha256 {
            Some(sum) => sum,
            None => String::from_utf8_lossy(&text(&format!("{url}.sha256"), 1 << 10, cancel)?).trim().to_owned(),
        };
        if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(odd(what, "雜湊"));
        }
        let library = Library { path, sha256 };
        library.fetch(&place, cancel)?;
        libraries.push(library);
    }
    let fabric = Fabric { loader: loader.clone(), game: game.into(), main: profile.main_class, jvm, libraries };
    write_json(list, &fabric).map_err(FetchError::Disk)?;
    Ok(loader)
}

/// 補上不見或壞掉的函式庫。照原來的清單，所以 Loader 的版本不變；清單不見了才重新安裝。
pub fn repair_fabric(folder: &Folder, game: &str, cancel: &Cancel) -> Result<(), FetchError> {
    let list = read_json::<Fabric>(&fabric_file(folder)).ok().flatten().filter(|fabric| fabric.game == game);
    let Some(fabric) = list else { return install_fabric(folder, game, cancel).map(drop) };
    fabric.libraries.iter().try_for_each(|library| library.fetch(&folder.path().join(FOLDER), cancel))
}

/// 目前裝的 Loader 版本。
pub fn installed_loader(folder: &Folder) -> Option<String> {
    read_json::<Fabric>(&fabric_file(folder)).ok().flatten().map(|fabric| fabric.loader)
}

/// 伺服器自己的檔案：遊戲是哪一版，以及第一個不能用的和原因（給使用者看的）。
/// 不能用的可以重新下載，見 [`crate::upgrade::repair`]。
pub fn look(folder: &Folder, config: &Config) -> (Option<About>, Option<String>) {
    let bad = |path: PathBuf, e: io::Error| {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        match e.kind() {
            io::ErrorKind::NotFound => format!("找不到「{name}」"),
            io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => format!("「{name}」的內容壞了"),
            _ => format!("讀不到「{name}」：{e}"),
        }
    };
    let (game, own) = (folder.game_jar(config), folder.jar(config));
    let about = jar::about(&game).map_err(|e| bad(game, e));
    let rest = match config.core {
        Core::Vanilla => Ok(()),
        Core::Fabric => arguments(folder, config).map(drop).map_err(|e| e.to_string()),
        Core::Paper => jar::opens(&own).map_err(|e| bad(own, e)),
    };
    let reason = about.as_ref().err().cloned().or(rest.err());
    (about.ok(), reason)
}

/// Java 後面的參數，從 JVM 的到 `--nogui`。啟動前確認要用的檔案都在，而且內容正確。
///
/// 這裡是唯一決定啟動參數的地方：**沒有任何略過 EULA 的參數**。
pub fn arguments(folder: &Folder, config: &Config) -> io::Result<Vec<OsString>> {
    let jar = config.jar.as_deref().unwrap_or(SERVER_JAR);
    let mut all: Vec<OsString> = Vec::new();
    match config.core {
        Core::Vanilla => all.extend(["-jar".into(), jar.into()]),
        // 不要游標移動和色碼，主控台才拆得開。
        Core::Paper => all.extend(["-Dterminal.jline=false", "-Dterminal.ansi=false", "-jar", jar].map(OsString::from)),
        Core::Fabric => {
            let missing = |reason: String| io::Error::new(io::ErrorKind::NotFound, reason);
            let fabric: Fabric = read_json(&fabric_file(folder))?.ok_or_else(|| missing("Fabric 還沒有裝好".into()))?;
            if fabric.game != config.version {
                return Err(missing(format!("Fabric 是給 {} 用的", fabric.game)));
            }
            let place = folder.path().join(FOLDER);
            let mut paths = Vec::new();
            for library in &fabric.libraries {
                let path = place.join(&library.path);
                if !matches(&path, &Sum::Sha256(library.sha256.clone())).unwrap_or(false) {
                    let name = library.path.rsplit('/').next().unwrap_or_default();
                    return Err(missing(format!("Fabric 的檔案「{name}」不見了或內容不同")));
                }
                paths.push(path);
            }
            // 出錯時 Fabric 會開一個視窗等人按，在背景執行就永遠不會結束。
            all.push("-Djava.awt.headless=true".into());
            // 它的錯誤訊息會跟著系統的語言翻譯，固定用英文才認得出原因。
            all.push("-Duser.language=en".into());
            all.push(format!("-Dfabric.gameJarPath={jar}").into());
            all.extend(fabric.jvm.into_iter().map(OsString::from));
            all.push("-cp".into());
            all.push(std::env::join_paths(paths).map_err(io::Error::other)?);
            all.push(fabric.main.into());
        }
    }
    all.push("--nogui".into());
    Ok(all)
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// 開始換之前：以前留下的不能混進來。
pub fn clear(folder: &Folder) -> io::Result<()> {
    remove(&new_file(folder)).and_then(|()| remove(&old_file(folder)))
}

/// 沒有換成：準備好的清單不要了。
pub fn drop_new(folder: &Folder) {
    let _ = remove(&new_file(folder));
}

/// 換成準備好的清單，現在的留著；[`put_back`] 換回來，[`forget`] 是不需要了。做到一半時可以再做一次。
pub fn use_new(folder: &Folder) -> io::Result<()> {
    let (now, new, old) = (fabric_file(folder), new_file(folder), old_file(folder));
    if !new.try_exists()? {
        return Ok(());
    }
    if now.try_exists()? && !old.try_exists()? {
        retry(|| fs::rename(&now, &old))?;
    }
    retry(|| fs::rename(&new, &now))
}

pub fn put_back(folder: &Folder) -> io::Result<()> {
    let old = old_file(folder);
    if old.try_exists()? { retry(|| fs::rename(&old, fabric_file(folder))) } else { Ok(()) }
}

/// 沒有紀錄、清單卻是別的版本的：留著的那一份才是目前要用的時，換回來。
pub fn mend(folder: &Folder, config: &Config) -> io::Result<()> {
    let game = |path: PathBuf| read_json::<Fabric>(&path).ok().flatten().map(|fabric| fabric.game);
    let fits = |path: PathBuf| game(path).is_some_and(|game| game == config.version);
    if config.core == Core::Fabric && fits(old_file(folder)) && !fits(fabric_file(folder)) {
        put_back(folder)
    } else {
        Ok(())
    }
}

pub fn forget(folder: &Folder, core: Core) {
    let _ = fs::remove_file(old_file(folder));
    if core != Core::Fabric {
        // 模組不動，之後換回 Fabric 還用得到。
        let _ = fs::remove_file(fabric_file(folder));
        let _ = fs::remove_dir_all(folder.path().join(FOLDER));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maven_names_stay_inside() {
        assert_eq!(maven_path("net.fabricmc:sponge-mixin:0.17.5+mixin.0.8.7").unwrap(), "net/fabricmc/sponge-mixin/0.17.5+mixin.0.8.7/sponge-mixin-0.17.5+mixin.0.8.7.jar");
        for bad in ["a:b", "a:b:c:d", "a:..:c", "a:b:../c", "..:b:c", "a:b/c:d", "a:b:", "a b:c:d", "C:\\a:b:c"] {
            assert_eq!(maven_path(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_switches_and_numbers_are_passed_to_java() {
        for good in
            ["-XX:+UseG1GC", "-XX:-OmitStackTraceInFastThrow", "-XX:MaxGCPauseMillis=200", "-XX:G1HeapRegionSize=8M"]
        {
            assert!(plain_option(good), "{good}");
        }
        for bad in [
            "-XX:OnError=cmd",
            "-XX:OnOutOfMemoryError=1 & x",
            "-XX:Flags=a",
            "-XX:VMOptionsFile=a",
            "-XX:+",
            "-XX:a",
            "-XX:a=",
            "-XX:a=M",
            "-Xmx1G",
            "-javaagent:a.jar",
        ] {
            assert!(!plain_option(bad), "{bad}");
        }
    }
}
