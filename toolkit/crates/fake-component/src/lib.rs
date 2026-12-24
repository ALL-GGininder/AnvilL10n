//! 測試用的假元件：找到執行檔，並包成可以安裝的資料夾或 zip。
//!
//! 執行檔本身在 `main.rs`。旁邊的 `fake.json` 決定要怎麼出錯，見 [`Package::option`]。

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;

pub const ENTRY: &str = "anvill10n-component.exe";

/// 假元件的執行檔。先讓 cargo 建置，所以單獨測試一個 crate 時也不會用到舊的。
pub fn exe() -> &'static Path {
    static EXE: OnceLock<PathBuf> = OnceLock::new();
    EXE.get_or_init(|| {
        // 測試程式在 <target>/<debug|release> 底下的某一層。
        let test = std::env::current_exe().expect("測試的路徑");
        let profile =
            test.ancestors().find(|p| p.ends_with("debug") || p.ends_with("release")).expect("target/<profile>");
        let mut cargo = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
        cargo.args(["build", "--quiet", "-p", "fake-component", "--target-dir"]).arg(profile.parent().unwrap());
        if profile.ends_with("release") {
            cargo.arg("--release");
        }
        assert!(cargo.current_dir(env!("CARGO_MANIFEST_DIR")).status().unwrap().success(), "假元件建置失敗");
        profile.join("fake-component.exe")
    })
}

pub fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// 一份元件。改 `files` 或 `manifest` 可以做出各種壞掉的安裝檔。
pub struct Package {
    pub manifest: Value,
    /// 不含 `component.json`。
    pub files: BTreeMap<String, Vec<u8>>,
}

impl Package {
    /// 可以執行的假元件。
    pub fn new(version: &str, protocol: u32) -> Self {
        Self::with_entry(version, protocol, fs::read(exe()).expect("讀取假元件"))
    }

    /// 只測安裝、不必執行時用，不用先建置。
    pub fn inert(version: &str, protocol: u32) -> Self {
        Self::with_entry(version, protocol, b"not a program".to_vec())
    }

    fn with_entry(version: &str, protocol: u32, exe: Vec<u8>) -> Self {
        let files = BTreeMap::from([
            (ENTRY.to_owned(), exe),
            ("fake.json".to_owned(), b"{}".to_vec()),
            ("_internal/資料/說明.txt".to_owned(), "自編的內容".as_bytes().to_vec()),
            ("_internal/big.bin".to_owned(), (0..300_000u32).map(|i| ((i * 31) >> 3) as u8).collect()),
        ]);
        let mut package = Self {
            manifest: json!({"name": "anvill10n", "version": version, "protocol": protocol, "entry": ENTRY}),
            files,
        };
        package.seal();
        package.option("protocol", json!(protocol)).option("version", json!(version))
    }

    /// 設定假元件的行為：
    ///
    /// | 名稱 | 效果 |
    /// |---|---|
    /// | `version`、`protocol` | `component_info` 回報的數字 |
    /// | `crash_on_start` | 把這段文字寫到 stderr 後結束，代碼 3 |
    /// | `crash_on_tool` | 呼叫這個工具時當掉，代碼 3 |
    /// | `crash_in_job` | 背景工作做完這一步（例如「寫入譯文」）時當掉，代碼 3 |
    /// | `silent` | 啟動後不回應 |
    /// | `ignore_close` | stdin 關閉後不結束 |
    /// | `texts` | 每張匯入的地圖有幾筆文字（預設 6） |
    /// | `styles` | `"ready"` 或 `"missing"`：匯入的地圖多一個有兩種樣式的名稱；`missing` 時還沒有顏色資料 |
    /// | `job_ms` | 背景工作每一步停多久（預設 150 毫秒） |
    /// | `confirm_before_batch` | 每次取批之前，使用者剛好把名稱全部翻好並確認 |
    /// | `block_restore` | 還原時換好譯文就失敗，像成品被遊戲占用 |
    /// | `mods_version` | 模組所在的整合包寫的遊戲版本；沒有時要使用者自己選 |
    /// | `outdated` | 模組改變了，還沒重新讀取 |
    /// | `exec` | 改為執行這個指令（陣列），用來接真的 `python -m anvill10n` |
    pub fn option(mut self, name: &str, value: Value) -> Self {
        let mut options: Map<String, Value> = serde_json::from_slice(&self.files["fake.json"]).unwrap();
        options.insert(name.into(), value);
        self.files.insert("fake.json".into(), Value::from(options).to_string().into_bytes());
        self.seal();
        self
    }

    /// 依目前的檔案重新算雜湊。
    pub fn seal(&mut self) {
        self.manifest["files"] =
            self.files.iter().map(|(name, bytes)| (name.clone(), Value::from(sha256(bytes)))).collect();
    }

    pub fn write_folder(&self, dir: &Path) {
        for (name, bytes) in &self.files {
            let path = dir.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        fs::write(dir.join("component.json"), self.manifest.to_string()).unwrap();
    }

    /// `prefix` 是 zip 裡最上層的資料夾，例如 `"anvill10n/"`；沒有時是空字串。
    pub fn write_zip(&self, path: &Path, prefix: &str) {
        let manifest = self.manifest.to_string().into_bytes();
        let entries =
            self.files.iter().map(|(name, bytes)| (name.as_str(), bytes)).chain([("component.json", &manifest)]);
        write_zip(path, entries.map(|(name, bytes)| (format!("{prefix}{name}"), bytes.as_slice())));
    }
}

pub fn write_zip<'a>(path: &Path, entries: impl IntoIterator<Item = (String, &'a [u8])>) {
    let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
    for (name, bytes) in entries {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
}
