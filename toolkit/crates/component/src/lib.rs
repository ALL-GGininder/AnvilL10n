//! 外部元件（地圖翻譯）的位置、核對與啟動方式（介面規格第 2、4 節）。
//!
//! 目前只有「找到已安裝的元件，組出啟動指令」。安裝、雜湊核對、清理由 J1 在這個 crate 補上。

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use serde::Deserialize;

/// 測試與開發用：換掉 `%LOCALAPPDATA%\AnvilKit`。
pub const HOME_ENV: &str = "ANVILKIT_HOME";

/// 主程式固定要用的元件版本（計畫 3.2）。
pub static LOCK: LazyLock<Lock> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../component.lock.json")).expect("component.lock.json 格式錯誤")
});

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lock {
    pub name: String,
    pub version: String,
    pub protocol: u32,
    /// 發佈前是空字串（J4 寫入）。
    pub url: String,
    pub sha256: String,
    pub size: u64,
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

    /// 預設的工作區資料夾。使用者可以另選，那個設定由 J1 加入。
    pub fn workspaces(&self) -> PathBuf {
        self.0.join("workspaces")
    }

    pub fn component(&self, lock: &Lock) -> PathBuf {
        self.0.join("components").join(&lock.name).join(&lock.version)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComponentError {
    NotInstalled,
    /// 裝了但不能用：`component.json` 損壞、缺啟動檔、版本或協定不合。
    Broken(String),
}

impl fmt::Display for ComponentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotInstalled => write!(f, "請先在工具包裡安裝地圖翻譯。"),
            Self::Broken(reason) => write!(f, "地圖翻譯不能啟動：{reason}。請在工具包裡重新安裝。"),
        }
    }
}

impl std::error::Error for ComponentError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// 外殼使用。
    Ui,
    /// 使用者的 Agent 使用。
    Agent,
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
        let broken = |reason: String| ComponentError::Broken(reason);
        let text =
            std::fs::read(dir.join("component.json")).map_err(|e| broken(format!("讀不到 component.json（{e}）")))?;
        let manifest: Manifest =
            serde_json::from_slice(&text).map_err(|e| broken(format!("component.json 損壞（{e}）")))?;
        if (&manifest.name, &manifest.version, manifest.protocol) != (&lock.name, &lock.version, lock.protocol) {
            return Err(broken(format!(
                "需要 {} {}（協定 {}），裝的是 {} {}（協定 {}）",
                lock.name, lock.version, lock.protocol, manifest.name, manifest.version, manifest.protocol
            )));
        }
        // 啟動檔必須是清單裡的檔案，避免 component.json 指到資料夾外面。
        if !manifest.files.contains_key(&manifest.entry) || manifest.entry.contains(['/', '\\', ':']) {
            return Err(broken(format!("啟動檔「{}」不在檔案清單裡", manifest.entry)));
        }
        if !dir.join(&manifest.entry).is_file() {
            return Err(broken(format!("缺少 {}", manifest.entry)));
        }
        Ok(Self { dir, manifest })
    }

    /// 啟動指令（介面規格第 2 節）。stdio 由呼叫的一方設定。
    pub fn command(&self, mode: Mode, workspaces: &Path) -> Command {
        let mut command = Command::new(self.dir.join(&self.manifest.entry));
        let mode = match mode {
            Mode::Ui => "ui",
            Mode::Agent => "agent",
        };
        command.args(["serve", "--mode", mode, "--workspaces"]).arg(workspaces).current_dir(&self.dir);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // 主程式沒有主控台，不加這個旗標會跳出黑色視窗。
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        command
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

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
    }

    #[test]
    fn finds_a_complete_install() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        install(&home, manifest("2.0.0", 1, "demo.exe"), Some("demo.exe"));
        let found = Installed::find(&home, &lock()).unwrap();
        let command = found.command(Mode::Agent, Path::new("W:/maps"));
        let args: Vec<_> = command.get_args().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(args, ["serve", "--mode", "agent", "--workspaces", "W:/maps"]);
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
        assert!(reason(serde_json::json!("壞掉"), None).contains("損壞"));
    }
}
