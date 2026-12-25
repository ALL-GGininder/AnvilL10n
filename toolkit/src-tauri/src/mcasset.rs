//! 自訂協定 `mcasset`：把使用者遊戲 jar 裡的檔案交給介面，不寫到磁碟，也不轉成 base64。
//!
//! 網址是 `http://mcasset.localhost/<版本>/<jar 裡的路徑>`（WebView2 的寫法），例如
//! `http://mcasset.localhost/latest/assets/minecraft/textures/item/apple.png`。
//! `latest` 是已安裝的最新正式版。只提供 `assets/` 底下的檔案；沒有時回 404，由介面改用內建材質。
//! `/theme/…` 是介面自己的材質與字型，見 `theme.rs`。

use std::sync::Mutex;

use anvilkit_core::game::{Game, GameError, Jar};
use tauri::http::{Request, Response, StatusCode, header};
use tauri::{Manager, Runtime, UriSchemeContext, UriSchemeResponder};

use crate::theme::{self, Themes};

pub const SCHEME: &str = "mcasset";

/// 留著上一次開啟的 jar，連續讀取同一個版本時不必重開。
#[derive(Default)]
pub struct Assets(Mutex<Option<Open>>);

struct Open {
    requested: String,
    jar: Jar,
    /// 要的是 `latest` 時，開啟當時裝了哪些版本；指定版本的不會變，所以是空的。
    installed: Vec<String>,
}

impl Assets {
    /// 換了遊戲資料夾，下次重新開啟。
    pub fn forget(&self) {
        *self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    }

    /// `path` 是 `<版本>/<jar 裡的路徑>`。
    pub fn read(&self, path: &str) -> Result<Vec<u8>, GameError> {
        let missing = || GameError::NoFile(path.into());
        let (version, name) = path.trim_start_matches('/').split_once('/').ok_or_else(missing)?;
        if !name.starts_with("assets/") {
            return Err(missing());
        }
        self.read_from(theme::game, version, name)
    }

    fn read_from(
        &self,
        game: impl Fn() -> Result<Game, GameError>,
        version: &str,
        name: &str,
    ) -> Result<Vec<u8>, GameError> {
        let installed = if version == "latest" { game()?.installed() } else { Vec::new() };
        // 前一次讀取當掉時，內容可以直接丟掉重開。
        let mut open = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if open.as_ref().is_none_or(|o| o.requested != version || o.installed != installed) {
            *open = None;
            let game = game()?;
            let jar = if version == "latest" {
                let latest = game.latest_release().ok_or_else(|| GameError::NoVersion("任何正式版".into()))?;
                game.jar(&latest.id)?
            } else {
                game.jar(version)?
            };
            *open = Some(Open { requested: version.into(), jar, installed });
        }
        open.as_mut().expect("上面剛開啟").jar.read(name)
    }
}

pub fn handle<R: Runtime>(context: UriSchemeContext<'_, R>, request: Request<Vec<u8>>, responder: UriSchemeResponder) {
    let app = context.app_handle().clone();
    // 讀 jar 不能擋住視窗的執行緒。
    tauri::async_runtime::spawn_blocking(move || {
        let path = request.uri().path();
        let found = match path.strip_prefix("/theme/") {
            Some(name) => app.state::<Themes>().read(name).ok_or_else(|| GameError::NoFile(path.into())),
            None => app.state::<Assets>().read(path),
        };
        let (status, kind, body) = match found {
            Ok(bytes) => (StatusCode::OK, content_type(path), bytes),
            Err(e) => (StatusCode::NOT_FOUND, "text/plain; charset=utf-8", e.to_string().into_bytes()),
        };
        let response = Response::builder()
            .status(status)
            .header(header::CONTENT_TYPE, kind)
            // 圖片要當 WebGL 貼圖就必須允許跨來源；這個協定只有自己的視窗連得到。
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            // 使用者可能更新遊戲或換資料夾，不能用上一次的。
            .header(header::CACHE_CONTROL, "no-store")
            .body(body)
            .expect("固定的標頭");
        responder.respond(response);
    });
}

fn content_type(path: &str) -> &'static str {
    match path.rsplit_once('.').map(|(_, extension)| extension) {
        Some("png") => "image/png",
        Some("json" | "mcmeta") => "application/json",
        Some("css") => "text/css; charset=utf-8",
        Some("ttf") => "font/ttf",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use crate::fake_game::{TEXTURE, install};

    use super::*;

    #[test]
    fn latest_follows_a_newly_installed_version() {
        let dir = tempfile::tempdir().unwrap();
        install(dir.path(), "1.21.4", "2024-12-03", "蘋果");
        let assets = Assets::default();
        let read = |version| {
            let found = assets.read_from(|| Game::open(dir.path()), version, TEXTURE).unwrap();
            String::from_utf8(found).unwrap()
        };
        assert_eq!([read("latest"), read("latest")], ["1.21.4", "1.21.4"]);
        install(dir.path(), "26.1", "2026-03-24", "蘋果");
        assert_eq!([read("latest"), read("1.21.4"), read("latest")], ["26.1", "1.21.4", "26.1"]);
    }
}
