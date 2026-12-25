//! 找使用者的遊戲資料夾，讀取 jar 和資產。只讀取，從不寫入。
//!
//! 官方的圖示、材質、字型和譯名都在執行時從這裡讀，不包進程式（計畫 3.4）。

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use zip::ZipArchive;
use zip::result::ZipError;

/// 翻譯鍵 → 文字。
pub type Lang = BTreeMap<String, String>;

/// 測試與開發用：指定遊戲資料夾。
pub const GAME_DIR_ENV: &str = "ANVILKIT_MINECRAFT";

#[derive(Debug)]
pub enum GameError {
    /// 找不到遊戲資料夾，或它不是遊戲資料夾。
    NotFound(PathBuf),
    /// 沒有安裝這個版本，或從沒啟動過，所以沒有 jar。
    NoVersion(String),
    /// jar 或資產裡沒有這個檔案。
    NoFile(String),
    /// 檔案存在但讀不出來。
    Unreadable { path: PathBuf, reason: String },
}

impl fmt::Display for GameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(path) => {
                write!(f, "在「{}」找不到 Minecraft。請先啟動一次遊戲，或手動指定遊戲資料夾。", path.display())
            }
            Self::NoVersion(version) => {
                write!(f, "沒有安裝 {version}。請在啟動器安裝這個版本並啟動一次。")
            }
            Self::NoFile(name) => write!(f, "遊戲檔案裡沒有「{name}」。請在啟動器重新啟動一次這個版本。"),
            Self::Unreadable { path, reason } => {
                write!(f, "讀不到「{}」：{reason}。請在啟動器重新啟動一次這個版本。", path.display())
            }
        }
    }
}

impl std::error::Error for GameError {}

impl GameError {
    /// 沒有完整路徑的說明。路徑常有 Windows 帳號名稱，不必交給 Agent。
    pub fn without_path(&self) -> String {
        match self {
            Self::NotFound(_) => "這台電腦上找不到 Minecraft。請先啟動一次遊戲，或在工具包裡指定遊戲資料夾。".into(),
            Self::Unreadable { path, reason } => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                format!("讀不到遊戲的「{name}」：{reason}。請在啟動器重新啟動一次這個版本。")
            }
            _ => self.to_string(),
        }
    }
}

type Result<T> = std::result::Result<T, GameError>;

/// 已安裝的一個版本（描述檔和 jar 都在）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Installed {
    pub id: String,
    /// 官方正式版是 `true`；快照、模組載入器建立的版本等是 `false`。
    pub release: bool,
    /// ISO 8601，時區相同，可以直接比大小。
    pub release_time: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Descriptor {
    #[serde(rename = "type")]
    kind: String,
    release_time: String,
    asset_index: Option<AssetIndexRef>,
    /// 模組載入器建立的版本才有，指向原本的版本。它的 jar 可能是空的，時間也是安裝時間。
    inherits_from: Option<String>,
}

#[derive(Deserialize)]
struct AssetIndexRef {
    id: String,
}

#[derive(Deserialize)]
struct AssetIndex {
    objects: BTreeMap<String, AssetObject>,
}

#[derive(Deserialize)]
struct AssetObject {
    hash: String,
}

/// 一個遊戲資料夾。
#[derive(Debug, Clone)]
pub struct Game {
    root: PathBuf,
}

impl Game {
    /// 依序找：`ANVILKIT_MINECRAFT`、使用者手動指定的資料夾、`%APPDATA%\.minecraft`。
    /// 前面的有指定但不能用時直接回報，不會悄悄改用後面的。
    pub fn locate(manual: Option<&Path>) -> Result<Self> {
        Self::open(choose_folder(std::env::var_os(GAME_DIR_ENV), manual, std::env::var_os("APPDATA")))
    }

    pub fn open(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        if root.join("versions").is_dir() { Ok(Self { root }) } else { Err(GameError::NotFound(root)) }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 有 jar 的版本名稱，照名稱排。不讀描述檔所以很快，用來看有沒有裝了新的版本。
    pub fn installed(&self) -> Vec<String> {
        let mut found: Vec<String> = fs::read_dir(self.root.join("versions"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| self.jar_path(name).is_file())
            .collect();
        found.sort();
        found
    }

    /// 已安裝的版本，新的在前。描述檔損壞或沒有 jar 的跳過。
    pub fn versions(&self) -> Vec<Installed> {
        let mut found: Vec<Installed> = fs::read_dir(self.root.join("versions"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                if !self.jar_path(&name).is_file() {
                    return None;
                }
                let info = self.descriptor(&name).ok()?;
                let release = info.kind == "release" && info.inherits_from.is_none();
                Some(Installed { id: name, release, release_time: info.release_time })
            })
            .collect();
        found.sort_by(|a, b| b.release_time.cmp(&a.release_time));
        found
    }

    /// 介面材質用的版本：已安裝的最新正式版（計畫 3.5），和指令的目標版本無關。jar 損壞的跳過，改用次新的。
    pub fn latest_release(&self) -> Option<Installed> {
        self.versions().into_iter().find(|v| v.release && self.jar(&v.id).is_ok())
    }

    /// 開啟一個版本的 jar。要讀很多檔案時，留著它重複使用。
    pub fn jar(&self, version: &str) -> Result<Jar> {
        let path = self.jar_path(version);
        if !is_plain_name(version) || !path.is_file() {
            return Err(GameError::NoVersion(version.into()));
        }
        let file = File::open(&path).map_err(|e| unreadable(&path, e))?;
        let archive = ZipArchive::new(BufReader::new(file)).map_err(|e| unreadable(&path, e))?;
        Ok(Jar { path, archive })
    }

    /// 讀取不在 jar 裡的資產（語言檔、音效），`name` 例如 `minecraft/lang/zh_tw.json`。
    pub fn asset(&self, version: &str, name: &str) -> Result<Vec<u8>> {
        let index = self
            .descriptor(version)?
            .asset_index
            .map(|i| i.id)
            .filter(|id| is_plain_name(id))
            .ok_or_else(|| GameError::NoFile(name.into()))?;
        let index: AssetIndex = read_json(&self.root.join("assets/indexes").join(format!("{index}.json")))?;
        let hash = index
            .objects
            .get(name)
            .map(|object| object.hash.as_str())
            .filter(|hash| hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(|| GameError::NoFile(name.into()))?;
        let path = self.root.join("assets/objects").join(&hash[..2]).join(hash);
        fs::read(&path).map_err(|e| unreadable(&path, e))
    }

    /// 讀取語言檔，`code` 例如 `zh_tw`。`en_us` 在 jar 裡，其他語言在資產裡。
    pub fn lang(&self, version: &str, code: &str) -> Result<Lang> {
        let name = format!("minecraft/lang/{code}.json");
        let bytes = match self.asset(version, &name) {
            Err(GameError::NoFile(_)) => self.jar(version)?.read(&format!("assets/{name}"))?,
            other => other?,
        };
        serde_json::from_slice(&bytes).map_err(|e| unreadable(Path::new(&name), e))
    }

    fn jar_path(&self, version: &str) -> PathBuf {
        self.root.join("versions").join(version).join(format!("{version}.jar"))
    }

    fn descriptor(&self, version: &str) -> Result<Descriptor> {
        let path = self.root.join("versions").join(version).join(format!("{version}.json"));
        if !is_plain_name(version) || !path.is_file() {
            return Err(GameError::NoVersion(version.into()));
        }
        read_json(&path)
    }
}

fn choose_folder(env: Option<OsString>, manual: Option<&Path>, appdata: Option<OsString>) -> PathBuf {
    let set = |value: Option<OsString>| value.filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(dir) = set(env) {
        return dir;
    }
    if let Some(dir) = manual {
        return dir.into();
    }
    match set(appdata) {
        Some(dir) => dir.join(".minecraft"),
        // 不能用相對路徑，否則會找到目前資料夾裡的東西。
        None => PathBuf::from("%APPDATA%/.minecraft"),
    }
}

/// 開著的 jar。
pub struct Jar {
    path: PathBuf,
    archive: ZipArchive<BufReader<File>>,
}

impl Jar {
    /// `name` 是 jar 裡的完整路徑，例如 `assets/minecraft/textures/item/apple.png`。
    pub fn read(&mut self, name: &str) -> Result<Vec<u8>> {
        let mut file = self.archive.by_name(name).map_err(|e| match e {
            ZipError::FileNotFound => GameError::NoFile(name.into()),
            e => unreadable(&self.path, e),
        })?;
        let mut bytes = Vec::with_capacity(file.size().min(16 << 20) as usize);
        file.read_to_end(&mut bytes).map_err(|e| unreadable(&self.path, e))?;
        Ok(bytes)
    }

    /// 全部檔案的路徑。
    pub fn names(&self) -> impl Iterator<Item = String> + '_ {
        self.archive.file_names().flatten().map(|name| name.into_owned())
    }
}

/// 只接受單純的名稱，避免 `..` 或路徑分隔符號跑到別的資料夾。
fn is_plain_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\', ':'])
}

fn unreadable(path: &Path, reason: impl fmt::Display) -> GameError {
    GameError::Unreadable { path: path.into(), reason: reason.to_string() }
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = match fs::read(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(GameError::NoFile(path.file_name().unwrap_or_default().to_string_lossy().into()));
        }
        other => other.map_err(|e| unreadable(path, e))?,
    };
    serde_json::from_slice(&bytes).map_err(|e| unreadable(path, e))
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use zip::write::SimpleFileOptions;

    use super::*;

    const TEXTURE: &str = "assets/minecraft/textures/item/apple.png";
    const HASH: &str = "0123456789abcdef0123456789abcdef01234567";

    fn install(root: &Path, id: &str, kind: &str, time: &str) {
        let dir = root.join("versions").join(id);
        fs::create_dir_all(&dir).unwrap();
        let info = serde_json::json!({"id": id, "type": kind, "releaseTime": time, "assetIndex": {"id": "9"}});
        fs::write(dir.join(format!("{id}.json")), info.to_string()).unwrap();
        let mut jar = zip::ZipWriter::new(File::create(dir.join(format!("{id}.jar"))).unwrap());
        jar.start_file("assets/minecraft/lang/en_us.json", SimpleFileOptions::default()).unwrap();
        jar.write_all(br#"{"item.minecraft.apple":"Apple"}"#).unwrap();
        jar.start_file(TEXTURE, SimpleFileOptions::default()).unwrap();
        jar.write_all(b"self-made pixels").unwrap();
        jar.finish().unwrap();
    }

    fn fake() -> (tempfile::TempDir, Game) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        install(root, "98.1", "release", "2030-01-01T00:00:00+00:00");
        install(root, "98.2", "release", "2030-06-01T00:00:00+00:00");
        install(root, "99w01a", "snapshot", "2031-01-01T00:00:00+00:00");
        fs::create_dir_all(root.join("assets/indexes")).unwrap();
        fs::create_dir_all(root.join("assets/objects/01")).unwrap();
        let index = serde_json::json!({"objects": {
            "minecraft/lang/zh_tw.json": {"hash": HASH, "size": 1},
            "minecraft/lang/bad.json": {"hash": "../../secret", "size": 1},
        }});
        fs::write(root.join("assets/indexes/9.json"), index.to_string()).unwrap();
        fs::write(root.join("assets/objects/01").join(HASH), r#"{"item.minecraft.apple":"測試蘋果"}"#).unwrap();
        let game = Game::open(root).unwrap();
        (dir, game)
    }

    #[test]
    fn newest_release_wins_over_snapshots() {
        let (_dir, game) = fake();
        let ids: Vec<_> = game.versions().into_iter().map(|v| v.id).collect();
        assert_eq!(ids, ["99w01a", "98.2", "98.1"]);
        assert_eq!(game.latest_release().unwrap().id, "98.2");
    }

    #[test]
    fn a_new_version_shows_up_in_the_installed_list() {
        let (dir, game) = fake();
        fs::create_dir_all(dir.path().join("versions/98.3")).unwrap(); // 啟動器剛開始下載，還沒有 jar
        assert_eq!(game.installed(), ["98.1", "98.2", "99w01a"]);
        install(dir.path(), "98.3", "release", "2030-09-01T00:00:00+00:00");
        assert_eq!(game.installed(), ["98.1", "98.2", "98.3", "99w01a"]);
    }

    #[test]
    fn reads_languages_from_assets_and_jar() {
        let (_dir, game) = fake();
        assert_eq!(game.lang("98.2", "zh_tw").unwrap()["item.minecraft.apple"], "測試蘋果");
        assert_eq!(game.lang("98.2", "en_us").unwrap()["item.minecraft.apple"], "Apple");
        assert!(matches!(game.lang("98.2", "xx_xx"), Err(GameError::NoFile(_))));
    }

    #[test]
    fn missing_things_are_reported() {
        let (dir, game) = fake();
        assert!(matches!(Game::open(dir.path().join("nowhere")), Err(GameError::NotFound(_))));
        assert!(matches!(game.jar("1.0"), Err(GameError::NoVersion(_))));
        assert!(matches!(game.jar("98.2").unwrap().read("nope"), Err(GameError::NoFile(_))));
    }

    #[test]
    fn names_cannot_escape_the_game_folder() {
        let (_dir, game) = fake();
        for name in ["..", "../98.2", "a/b", r"a\b", "C:", ""] {
            assert!(matches!(game.jar(name), Err(GameError::NoVersion(_))), "{name}");
        }
        assert!(matches!(game.asset("98.2", "minecraft/lang/bad.json"), Err(GameError::NoFile(_))));
    }

    #[test]
    fn folder_order_is_env_then_manual_then_default() {
        let manual = Path::new("D:/manual");
        let some = |text: &str| Some(OsString::from(text));
        assert_eq!(choose_folder(some("D:/env"), Some(manual), some("D:/roaming")), Path::new("D:/env"));
        assert_eq!(choose_folder(some(""), Some(manual), some("D:/roaming")), manual);
        assert_eq!(choose_folder(None, None, some("D:/roaming")), Path::new("D:/roaming/.minecraft"));
        assert!(matches!(Game::open(choose_folder(None, None, None)), Err(GameError::NotFound(_))));
    }

    #[test]
    fn manual_folder_is_used_and_checked() {
        let (dir, _) = fake();
        // 執行測試的環境有指定遊戲資料夾時，它優先，這裡就測不到手動指定。
        if std::env::var_os(GAME_DIR_ENV).is_none() {
            assert_eq!(Game::locate(Some(dir.path())).unwrap().root(), dir.path());
        }
        // 選到遊戲資料夾裡面一層時，要說明，不能當成沒有版本。
        let error = Game::open(dir.path().join("assets")).unwrap_err();
        assert!(error.to_string().contains("手動指定遊戲資料夾"), "{error}");
    }

    #[test]
    fn reads_textures_from_the_jar() {
        let (_dir, game) = fake();
        let mut jar = game.jar("98.2").unwrap();
        assert_eq!(jar.read(TEXTURE).unwrap(), b"self-made pixels");
        assert!(jar.names().any(|name| name == TEXTURE));
    }

    #[test]
    fn missing_language_files_are_reported() {
        let (dir, game) = fake();
        let assets = dir.path().join("assets");
        // 索引有寫，但檔案不在：下載到一半，或被清掉。
        fs::remove_file(assets.join("objects/01").join(HASH)).unwrap();
        let error = game.lang("98.2", "zh_tw").unwrap_err();
        assert!(matches!(error, GameError::Unreadable { .. }));
        assert!(error.to_string().contains("重新啟動一次這個版本"), "{error}");
        // 索引裡沒有這個語言：不能拿別的語言代替。
        fs::write(assets.join("indexes/9.json"), r#"{"objects":{}}"#).unwrap();
        assert!(matches!(game.lang("98.2", "zh_tw"), Err(GameError::NoFile(_))));
        // 連索引都沒有。
        fs::remove_file(assets.join("indexes/9.json")).unwrap();
        assert!(matches!(game.lang("98.2", "zh_tw"), Err(GameError::NoFile(_))));
    }

    #[test]
    fn broken_language_file_is_reported() {
        let (dir, game) = fake();
        fs::write(dir.path().join("assets/objects/01").join(HASH), r#"{"item.minecraft"#).unwrap();
        assert!(matches!(game.lang("98.2", "zh_tw"), Err(GameError::Unreadable { .. })));
    }

    #[test]
    fn broken_jar_is_reported() {
        let (dir, game) = fake();
        let jar = dir.path().join("versions/98.2/98.2.jar");
        let bytes = fs::read(&jar).unwrap();
        for broken in [&b""[..], b"not a zip", &bytes[..bytes.len() / 2]] {
            fs::write(&jar, broken).unwrap();
            let error = game.jar("98.2").err().unwrap();
            assert!(matches!(error, GameError::Unreadable { .. }), "{error:?}");
        }
        // 壞掉的只有它，其他版本照常，介面也改用次新的。
        assert!(game.jar("98.1").is_ok());
        assert_eq!(game.latest_release().unwrap().id, "98.1");
        fs::write(dir.path().join("versions/98.1/98.1.jar"), b"").unwrap();
        assert!(game.latest_release().is_none());
    }

    #[test]
    fn incomplete_versions_are_skipped() {
        let (dir, game) = fake();
        let versions = dir.path().join("versions");
        // 只有描述檔、從沒啟動過。
        fs::remove_file(versions.join("98.2/98.2.jar")).unwrap();
        // 描述檔損壞。
        fs::write(versions.join("99w01a/99w01a.json"), "{").unwrap();
        fs::create_dir_all(versions.join("empty")).unwrap();
        let ids: Vec<_> = game.versions().into_iter().map(|v| v.id).collect();
        assert_eq!(ids, ["98.1"]);
        assert!(matches!(game.jar("98.2"), Err(GameError::NoVersion(_))));
    }

    #[test]
    fn mod_loader_versions_are_not_the_latest_release() {
        let (dir, game) = fake();
        install(dir.path(), "loader-98.2", "release", "2032-01-01T00:00:00+00:00");
        let info = r#"{"type":"release","releaseTime":"2032-01-01T00:00:00+00:00","inheritsFrom":"98.2"}"#;
        fs::write(dir.path().join("versions/loader-98.2/loader-98.2.json"), info).unwrap();
        assert_eq!(game.versions()[0].id, "loader-98.2");
        assert_eq!(game.latest_release().unwrap().id, "98.2");
    }
}
