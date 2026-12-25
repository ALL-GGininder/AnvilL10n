//! 連結 Google 帳號、上傳備份（P6-U7）。做法在 `anvilkit-server` 的 `google.rs` 和 `uploader.rs`。

use anvilkit_component::Home;
use anvilkit_server::folder::{Folder, Servers};
use anvilkit_server::google::{self, Account, Google, LOGIN, PERMISSIONS, Trouble};
use anvilkit_server::uploader;
use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use super::hosting::work;
use super::server::{Refusal, Reply, configured};

/// 說明 AnvilKit 怎麼使用 Google 帳號的網頁。
const PRIVACY: &str = "https://all-ggininder.github.io/AnvilL10n/privacy.html";

/// 這一版能不能直接上傳到 Google；能的話，現在連結的是誰。
#[derive(Serialize)]
pub struct Linked {
    account: Option<Account>,
}

pub fn linked(home: &Home) -> Option<Linked> {
    Google::provided().map(|google| Linked { account: google::account(home, &google) })
}

impl From<Trouble> for Refusal {
    fn from(trouble: Trouble) -> Self {
        match trouble {
            Trouble::Cancelled => Self::Cancelled,
            other => Self::Failed(format!("{other}。")),
        }
    }
}

fn google() -> Reply<Google> {
    Google::provided().ok_or_else(|| "這一版沒有直接上傳到 Google 的功能。".into())
}

/// 開始把還沒放上去的上傳；沒有要上傳的就什麼都不做。
pub fn upload(folder: &Folder) -> Reply<()> {
    let done = std::env::current_exe().and_then(|exe| uploader::start(folder, &exe));
    done.map_err(|e| format!("不能開始上傳（{e}）。"))
}

/// 用瀏覽器登入，等到使用者同意為止。`server_cancel` 取消。
#[tauri::command]
pub async fn google_link(app: AppHandle) -> Result<(), Refusal> {
    work(app, |app, cancel| {
        let (home, google) = (app.state::<Home>(), google().map_err(Refusal::Failed)?);
        google::link(&home, &google, &|url| google.browse(url), cancel, LOGIN)?;
        // 沒有連結時留在本機的，現在接著上傳。
        for folder in Servers::new(&home).list() {
            let _ = upload(&folder);
        }
        Ok(())
    })
    .await
}

/// 傳回 `false`：這台電腦的已經刪掉，但沒有向 Google 撤銷成功。
#[tauri::command(async)]
pub fn google_unlink(home: State<'_, Home>) -> Reply<bool> {
    let google = google()?;
    for folder in Servers::new(&home).list() {
        uploader::halt(&folder);
    }
    google::unlink(&home, &google).map_err(|e| format!("沒有刪掉這台電腦的授權（{e}）。"))
}

#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GooglePage {
    /// 使用者的 Google 帳號裡，連結了哪些程式。
    Permissions,
    Privacy,
}

/// 網址是固定的，介面不能指定別的。
#[tauri::command(async)]
pub fn google_show(page: GooglePage) -> Reply<()> {
    let page = match page {
        GooglePage::Permissions => PERMISSIONS,
        GooglePage::Privacy => PRIVACY,
    };
    google::browse(page).map_err(|e| format!("不能開啟瀏覽器（{e}）。網址是 {page}"))
}

/// 現在就上傳還沒放上去的，或停下來（下次接著傳）。
#[tauri::command(async)]
pub fn server_upload(id: String, on: bool, home: State<'_, Home>) -> Reply<()> {
    let (folder, _) = configured(&home, &id)?;
    if on {
        return upload(&folder);
    }
    if uploader::halt(&folder) { Ok(()) } else { Err("上傳還沒有停下來，請等一下再試。".into()) }
}
