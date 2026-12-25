//! 外部元件（地圖翻譯）的位置、核對與啟動方式（介面規格第 2、4 節）。
//!
//! | 檔案 | 內容 |
//! |---|---|
//! | `lib.rs` | 找到已安裝的元件，組出啟動指令 |
//! | `install.rs` | 下載、核對、解開、換掉舊的、清理 |
//! | `download.rs` | 用 WinHTTP 下載 |
//! | `library.rs` | 玩家的存檔 |
//! | `log.rs` | 元件的記錄檔 |
//! | `settings.rs` | 使用者的設定 |

pub mod download;
mod install;
pub mod library;
mod log;
mod settings;

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

pub use install::{InstallError, Installer, Source, clean, previous};
pub use settings::{Scale, Settings, TableFont, check_writable, try_write};

/// 測試與開發用：換掉 `%LOCALAPPDATA%\AnvilKit`。
pub const HOME_ENV: &str = "ANVILKIT_HOME";

/// 只有開發版（debug）認得：改用另一份 `component.lock.json`，測試才能裝假元件、從本機的伺服器下載。
/// 發佈版只從內建的網址下載，`npm run pack` 會檢查執行檔裡沒有這個名稱。
#[cfg(debug_assertions)]
pub const LOCK_ENV: &str = "ANVILKIT_LOCK";

/// 主程式沒有主控台，啟動子程序時不加這個旗標會跳出黑色視窗。
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 主程式固定要用的元件版本（計畫 3.2）。
pub static LOCK: LazyLock<Lock> = LazyLock::new(|| {
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os(LOCK_ENV) {
        let text = std::fs::read(path).expect("讀不到 ANVILKIT_LOCK 指定的檔案");
        return serde_json::from_slice(&text).expect("ANVILKIT_LOCK 指定的檔案格式錯誤");
    }
    serde_json::from_str(include_str!("../../../component.lock.json")).expect("component.lock.json 格式錯誤")
});

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lock {
    pub name: String,
    pub version: String,
    pub protocol: u32,
    /// 空字串代表測試版：不能下載，改從本機的 zip 或資料夾安裝。
    pub url: String,
    /// 空字串時不核對整個 zip，只逐檔核對 `component.json`。
    pub sha256: String,
    pub size: u64,
}

impl Lock {
    /// 發佈的檔名，例如 `anvill10n-component-1.0.0.zip`。
    pub fn file_name(&self) -> &str {
        self.url.rsplit('/').next().unwrap_or_default()
    }

    /// 可以用瀏覽器開啟的發佈頁（GitHub 的寫法）。
    pub fn page(&self) -> String {
        self.url.rsplit_once('/').map(|(folder, _)| folder.replace("/download/", "/tag/")).unwrap_or_default()
    }
}

/// 元件資料夾裡的 `component.json`。
#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub protocol: u32,
    pub entry: String,
    /// 相對路徑（用 `/`）→ SHA-256。
    pub files: BTreeMap<String, String>,
}

impl Manifest {
    /// 讀取並核對；錯誤是給人看的原因。
    fn parse(text: &[u8], lock: &Lock) -> Result<Self, String> {
        let manifest: Self = serde_json::from_slice(text).map_err(|e| format!("component.json 損壞（{e}）"))?;
        if (&manifest.name, &manifest.version, manifest.protocol) != (&lock.name, &lock.version, lock.protocol) {
            return Err(format!(
                "需要 {} {}（協定 {}），這一份是 {} {}（協定 {}）",
                lock.name, lock.version, lock.protocol, manifest.name, manifest.version, manifest.protocol
            ));
        }
        if let Some(name) = manifest.files.keys().find(|name| !is_inside(name)) {
            return Err(format!("檔案清單裡的「{name}」不能使用"));
        }
        if !manifest.files.contains_key(&manifest.entry) || manifest.entry.contains('/') {
            return Err(format!("啟動檔「{}」不在檔案清單裡", manifest.entry));
        }
        Ok(manifest)
    }
}

/// 用 `/` 分隔、一定在元件資料夾裡面的相對路徑。
fn is_inside(name: &str) -> bool {
    !name.contains(['\\', ':']) && name.split('/').all(|part| !["", ".", ".."].contains(&part))
}

/// 程式自己的資料夾：設定、元件、WebView2 資料都在裡面，移除時刪掉這一個就好。
#[derive(Debug, Clone)]
pub struct Home(PathBuf);

impl Home {
    pub fn locate() -> Self {
        Self(
            std::env::var_os(HOME_ENV).map(PathBuf::from).unwrap_or_else(|| {
                PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("AnvilKit")
            }),
        )
    }

    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self(path.into())
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn webview(&self) -> PathBuf {
        self.0.join("webview")
    }

    pub(crate) fn components(&self) -> PathBuf {
        self.0.join("components")
    }

    /// 這一種專案存放的資料夾。
    pub fn projects(&self, kind: Kind) -> PathBuf {
        match kind {
            Kind::Map => self.workspaces(),
            // 舊版不認得這個資料夾，所以不會把模組當成地圖。
            Kind::Mods => self.path().join("mods"),
        }
    }

    pub fn component(&self, lock: &Lock) -> PathBuf {
        self.components().join(&lock.name).join(&lock.version)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComponentError {
    NotInstalled,
    /// 裝了但不能用：`component.json` 損壞、缺啟動檔、版本或協定不合。
    Broken(String),
    /// 存放地圖或模組專案的資料夾不能用（例如隨身碟拔掉了）和原因。元件本身沒有問題，重新安裝也沒用。
    Folder(Kind, PathBuf, String),
}

impl ComponentError {
    /// 給 Agent 看的說明：不含本機的路徑，裡面有使用者的帳號名稱。
    pub fn without_path(&self) -> String {
        match self {
            Self::Folder(kind, ..) => {
                format!("找不到存放專案的資料夾。請使用者開啟 AnvilKit 的「{}」，裡面會說明怎麼處理。", kind.title())
            }
            _ => hide_user(&self.to_string()),
        }
    }
}

/// 把使用者資料夾的位置換成「…」。
pub fn hide_user(message: &str) -> String {
    let Some(home) = std::env::var("USERPROFILE").ok().filter(|home| !home.is_empty()) else { return message.into() };
    // Windows 的路徑不分大小寫；反斜線在引號裡會寫兩次。
    let hide = |text: String, home: &str| {
        let (lower, wanted) = (text.to_lowercase(), home.to_lowercase());
        // 轉成小寫後長度會變的字很少見，這時位置對不上，就不處理。
        if lower.len() != text.len() {
            return text;
        }
        let mut out = String::new();
        let mut from = 0;
        for (at, _) in lower.match_indices(&wanted) {
            out += &text[from..at];
            out += "…";
            from = at + wanted.len();
        }
        out + &text[from..]
    };
    hide(hide(message.into(), &home), &home.replace('\\', r"\\"))
}

impl fmt::Display for ComponentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotInstalled => write!(f, "請先在工具包裡安裝翻譯元件。"),
            Self::Broken(reason) => {
                write!(f, "翻譯元件不能啟動：{reason}。請再試一次；一直失敗時，請在工具包裡重新安裝。")
            }
            Self::Folder(Kind::Map, folder, reason) => write!(
                f,
                "找不到存放地圖的資料夾：{}（{reason}）。放在隨身碟或其他磁碟的話，請接上再試一次；也可以按「設定」換一個資料夾。",
                folder.display()
            ),
            // 模組專案固定放在 AnvilKit 的資料夾，不能換。
            Self::Folder(Kind::Mods, folder, reason) => write!(
                f,
                "不能使用存放模組專案的資料夾：{}（{reason}）。請確認它沒有被移走，磁碟也還有空間，再試一次。",
                folder.display()
            ),
        }
    }
}

impl std::error::Error for ComponentError {}

/// 元件處理哪一種專案。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Map,
    Mods,
}

impl Kind {
    /// `mcp <名稱>`、記錄檔 `<名稱>-ui.log`。
    pub fn name(self) -> &'static str {
        match self {
            Self::Map => "map",
            Self::Mods => "mods",
        }
    }

    /// 給人看的名稱。
    pub fn title(self) -> &'static str {
        match self {
            Self::Map => "地圖翻譯",
            Self::Mods => "模組翻譯",
        }
    }
}

/// 翻譯的一個階段；只做這一段時，離開就停。名稱和元件的 `stage` 相同（介面規格 3.1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Task {
    Names,
    Text,
}

impl Task {
    pub fn stage(self) -> &'static str {
        match self {
            Self::Names => "names",
            Self::Text => "text",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        [Self::Names, Self::Text].into_iter().find(|task| task.stage() == name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// 外殼使用。
    Ui,
    /// 使用者的 Agent 使用。
    Agent,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Ui => "ui",
            Self::Agent => "agent",
        }
    }
}

/// 找得到、可以啟動的元件。
#[derive(Debug, Clone)]
pub struct Installed {
    pub dir: PathBuf,
    pub manifest: Manifest,
}

impl Installed {
    pub fn find(home: &Home, lock: &Lock) -> Result<Self, ComponentError> {
        let dir = home.component(lock);
        if !dir.is_dir() {
            return Err(ComponentError::NotInstalled);
        }
        let text = std::fs::read(dir.join("component.json"))
            .map_err(|e| ComponentError::Broken(format!("讀不到 component.json（{e}）")))?;
        let manifest = Manifest::parse(&text, lock).map_err(ComponentError::Broken)?;
        // 內容在安裝時核對過；這裡只看檔案還在不在（例如被防毒軟體移走），不重算雜湊。
        if let Some(missing) = manifest.files.keys().find(|name| !dir.join(name).is_file()) {
            return Err(ComponentError::Broken(format!("缺少 {missing}")));
        }
        Ok(Self { dir, manifest })
    }

    /// 啟動指令（介面規格第 2 節）。stdio 由呼叫的一方設定。
    ///
    /// `fixed` 是固定的工作區；沒有時每次呼叫都看目前選的是哪一個。
    pub fn command(&self, kind: Kind, mode: Mode, workspaces: &Path, fixed: Option<&str>) -> Command {
        let mut command = Command::new(self.dir.join(&self.manifest.entry));
        command.args(["serve", "--mode", mode.name(), "--workspaces"]).arg(workspaces).current_dir(&self.dir);
        if kind != Kind::Map {
            command.args(["--kind", kind.name()]);
        }
        if let Some(name) = fixed {
            command.args(["--workspace", name]);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        command
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn user_folders_are_hidden() {
        let home = std::env::var("USERPROFILE").unwrap();
        let escaped = home.replace('\\', r"\\");
        let shown = hide_user(&format!("讀不到 {}\\地圖，也讀不到 '{escaped}\\\\b'。", home.to_uppercase()));
        assert_eq!(shown, r"讀不到 …\地圖，也讀不到 '…\\b'。");
        assert_eq!(hide_user("沒有路徑"), "沒有路徑");
    }

    fn lock() -> Lock {
        Lock {
            name: "demo".into(),
            version: "2.0.0".into(),
            protocol: 1,
            url: String::new(),
            sha256: String::new(),
            size: 0,
        }
    }

    fn install(home: &Home, manifest: serde_json::Value, entry: Option<&str>) {
        let dir = home.component(&lock());
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("component.json"), manifest.to_string()).unwrap();
        if let Some(entry) = entry {
            fs::write(dir.join(entry), b"x").unwrap();
        }
    }

    fn manifest(version: &str, protocol: u32, entry: &str) -> serde_json::Value {
        serde_json::json!({
            "name": "demo", "version": version, "protocol": protocol, "entry": entry, "files": {"demo.exe": "00"}
        })
    }

    #[test]
    fn embedded_lock_is_valid() {
        assert_eq!((LOCK.name.as_str(), LOCK.protocol), ("anvill10n", 1));
        // 和 dist/ 裡的 zip 是否相同，由 `npm run check:lock` 核對。
        assert!(LOCK.url.starts_with("https://") && LOCK.file_name().contains(&LOCK.version), "{}", LOCK.url);
        assert_eq!(
            LOCK.page(),
            format!("https://github.com/ALL-GGininder/AnvilL10n/releases/tag/component-v{}", LOCK.version)
        );
        assert!(LOCK.sha256.len() == 64 && LOCK.sha256.bytes().all(|b| b.is_ascii_hexdigit()) && LOCK.size > 0);
    }

    #[test]
    fn finds_a_complete_install() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        install(&home, manifest("2.0.0", 1, "demo.exe"), Some("demo.exe"));
        let found = Installed::find(&home, &lock()).unwrap();
        let args = |kind, fixed| {
            let command = found.command(kind, Mode::Agent, Path::new("W:/maps"), fixed);
            command.get_args().map(|a| a.to_str().unwrap().to_owned()).collect::<Vec<_>>()
        };
        assert_eq!(args(Kind::Map, None), ["serve", "--mode", "agent", "--workspaces", "W:/maps"]);
        assert_eq!(args(Kind::Map, Some("a-b"))[5..], ["--workspace", "a-b"]);
        assert_eq!(args(Kind::Mods, Some("a-b"))[5..], ["--kind", "mods", "--workspace", "a-b"]);
    }

    #[test]
    fn explains_why_it_cannot_start() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        assert_eq!(Installed::find(&home, &lock()).unwrap_err(), ComponentError::NotInstalled);

        let reason = |manifest, entry| {
            install(&home, manifest, entry);
            match Installed::find(&home, &lock()).unwrap_err() {
                ComponentError::Broken(reason) => reason,
                other => panic!("{other:?}"),
            }
        };
        assert!(reason(manifest("1.0.0", 1, "demo.exe"), None).contains("1.0.0"));
        assert!(reason(manifest("2.0.0", 9, "demo.exe"), None).contains("協定 9"));
        assert!(reason(manifest("2.0.0", 1, "demo.exe"), None).contains("缺少 demo.exe"));
        assert!(reason(manifest("2.0.0", 1, "../demo.exe"), None).contains("不在檔案清單裡"));
        let outside = serde_json::json!({
            "name": "demo", "version": "2.0.0", "protocol": 1, "entry": "demo.exe", "files": {"demo.exe": "", "../a": ""}
        });
        assert!(reason(outside, None).contains("「../a」不能使用"));
        assert!(reason(serde_json::json!("壞掉"), None).contains("損壞"));
    }
}
