//! 關閉視窗之前，先問網頁有沒有打到一半、還沒存檔的字（`ui/src/tools/shared/unsaved.ts`）。
//!
//! 也處理別的程式（`taskkill`、安裝程式）送來的關閉要求，見 [`forward`]。

use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::time::Duration;

use tauri::{Manager, State, WebviewWindow, Window};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, TRUE, WPARAM};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{EnumThreadWindows, GetClassNameW, PostMessageW, WM_CLOSE};
use windows_sys::core::BOOL;

/// 視窗程式庫（tao）的輔助視窗的類別名稱。
const HELPER: &str = "Tao Thread Event Target";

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

/// 視窗程式庫另外有一個輔助視窗：什麼都沒畫，Windows 卻當成看得到的。主視窗縮小時它排在前面，
/// `taskkill` 就把「請關閉」送給它，結果它被刪掉，主視窗卻還開著。
/// 所以把送給它的關閉改送給主視窗。要在建立視窗的執行緒呼叫；找不到輔助視窗時什麼都不做。
pub fn forward(window: &WebviewWindow) {
    if let Ok(main) = window.hwnd() {
        forward_to(main.0);
    }
}

fn forward_to(main: HWND) {
    // SAFETY: 兩個視窗都屬於目前的執行緒；`main` 只當成數字帶著，主視窗不在時 `PostMessageW` 會失敗，沒有別的影響。
    unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(attach), main as LPARAM) };
}

unsafe extern "system" fn attach(window: HWND, main: LPARAM) -> BOOL {
    let mut name = [0u16; 64];
    // SAFETY: 長度照緩衝區給；`window` 是系統剛列出來的。
    let length = unsafe { GetClassNameW(window, name.as_mut_ptr(), name.len() as i32) };
    if String::from_utf16_lossy(&name[..length.max(0) as usize]) == HELPER {
        // SAFETY: 視窗屬於目前的執行緒，`redirect` 一直都在。
        unsafe { SetWindowSubclass(window, Some(redirect), 1, main as usize) };
    }
    TRUE
}

unsafe extern "system" fn redirect(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    main: usize,
) -> LRESULT {
    if message == WM_CLOSE {
        // SAFETY: 只是把訊息放進主視窗的佇列。
        unsafe { PostMessageW(main as HWND, WM_CLOSE, 0, 0) };
        return 0;
    }
    // SAFETY: 其他訊息照原來的處理。
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use std::mem::zeroed;
    use std::ptr::null_mut;

    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, IsWindow, MSG, PM_REMOVE, PeekMessageW, RegisterClassW,
        SendMessageW, WM_NULL, WNDCLASSW,
    };

    use super::*;

    fn window(class: &str) -> HWND {
        let class: Vec<u16> = class.encode_utf16().chain([0]).collect();
        // SAFETY: 名稱以 0 結尾，建立完成之前都在。同一個名稱再註冊一次只會失敗，沒有關係。
        unsafe {
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(DefWindowProcW), lpszClassName: class.as_ptr(), ..zeroed() });
            CreateWindowExW(0, class.as_ptr(), null_mut(), 0, 0, 0, 0, 0, null_mut(), null_mut(), null_mut(), null_mut())
        }
    }

    #[test]
    fn a_request_sent_to_the_helper_closes_the_main_window() {
        let [main, helper, other] = [window("AnvilKit test main"), window(HELPER), window("AnvilKit test other")];
        assert!(!main.is_null() && !helper.is_null() && !other.is_null());
        forward_to(main);
        // SAFETY: 三個視窗都是這個執行緒剛建立的。
        unsafe {
            SendMessageW(helper, WM_NULL, 0, 0);
            SendMessageW(helper, WM_CLOSE, 0, 0);
            assert_ne!(IsWindow(helper), 0, "輔助視窗不能被刪掉");
            let mut message: MSG = zeroed();
            assert_ne!(PeekMessageW(&mut message, main, WM_CLOSE, WM_CLOSE, PM_REMOVE), 0);
            assert_eq!(PeekMessageW(&mut message, main, WM_CLOSE, WM_CLOSE, PM_REMOVE), 0, "只送一次");
            // 別的視窗照原來的處理。
            SendMessageW(other, WM_CLOSE, 0, 0);
            assert_eq!(IsWindow(other), 0);
            DestroyWindow(helper);
            DestroyWindow(main);
        }
    }
}
