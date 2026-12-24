//! 關閉視窗之前，先問網頁有沒有打到一半、還沒存檔的字（`ui/src/tools/shared/unsaved.ts`）。

use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::time::Duration;

use tauri::{Manager, State, WebviewWindow, Window};

/// 網頁多久沒有回答就直接關閉；畫面當掉時也要關得掉。
const PATIENCE: Duration = Duration::from_secs(2);

/// 問過幾次，回答到第幾次。
#[derive(Default)]
pub struct Closing {
    asked: AtomicU64,
    answered: AtomicU64,
}

/// 去問網頁；問不到就回傳 `false`，照常關閉。
pub fn ask(window: &Window) -> bool {
    let Some(page) = window.app_handle().get_webview_window(window.label()) else { return false };
    let turn = window.state::<Closing>().asked.fetch_add(1, SeqCst) + 1;
    if page.eval("dispatchEvent(new Event('appclosing'))").is_err() {
        return false;
    }
    std::thread::spawn(move || {
        std::thread::sleep(PATIENCE);
        if page.state::<Closing>().answered.load(SeqCst) < turn {
            let _ = page.destroy();
        }
    });
    true
}

/// 網頁的回答：`close` 是可以關了；否則是正在處理，先留著。
#[tauri::command]
pub fn answer_close(window: WebviewWindow, closing: State<'_, Closing>, close: bool) -> Result<(), String> {
    closing.answered.store(closing.asked.load(SeqCst), SeqCst);
    if close { window.destroy().map_err(|error| error.to_string()) } else { Ok(()) }
}
