//! 關閉視窗之前，先問網頁有沒有打到一半、還沒存檔的字（`ui/src/tools/shared/unsaved.ts`）。
//!
//! 也處理別的程式（`taskkill`、安裝程式）送來的關閉要求，見 [`Relay`]；以及登出和關機，見 [`session`]。

use std::mem::zeroed;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering::SeqCst};
use std::time::{Duration, Instant};

use tauri::{Manager, State, WebviewWindow, Window};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, TRUE, WPARAM};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EnumThreadWindows, GetClassNameW, MSG, PM_REMOVE, PeekMessageW, PostMessageW, TranslateMessage,
    WM_CLOSE, WM_ENDSESSION, WM_QUERYENDSESSION,
};
use windows_sys::core::BOOL;

/// 視窗程式庫（tao）的輔助視窗的類別名稱。
const HELPER: &str = "Tao Thread Event Target";

/// 網頁多久沒有回答就直接關閉；畫面當掉時也要關得掉。
const PATIENCE: Duration = Duration::from_secs(2);

/// 登出或關機時最多等網頁存檔多久。Windows 給每個程式 5 秒，還要留時間結束 Claude 和元件。
const LAST_CHANCE: Duration = Duration::from_millis(1500);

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
/// `taskkill` 就把「請關閉」送給它，結果它被刪掉，主視窗卻還開著，之後關了視窗，程式也不會結束。
/// 所以把送給它的關閉改送給主視窗。
struct Relay {
    /// 主視窗；還沒建好時是 0。
    main: AtomicIsize,
    /// 主視窗還沒建好就要求關閉。
    early: AtomicBool,
}

static RELAY: Relay = Relay::new();

/// 開始看著輔助視窗。建立主視窗要等 WebView2，中間就可能收到關閉要求，所以要更早呼叫，
/// 而且要在建立視窗的執行緒；找不到輔助視窗時什麼都不做。
pub fn watch() {
    RELAY.attach();
}

/// 主視窗建好了。
pub fn ready(window: &WebviewWindow) {
    let Ok(main) = window.hwnd() else { return };
    RELAY.ready(main.0);
    // 只有一個主視窗，用到程式結束為止，所以不必收回。
    let page = Box::into_raw(Box::new(window.clone()));
    // SAFETY: 視窗屬於目前的執行緒，`page` 一直都在。
    unsafe { SetWindowSubclass(main.0, Some(session), 1, page as usize) };
}

impl Relay {
    const fn new() -> Self {
        Self { main: AtomicIsize::new(0), early: AtomicBool::new(false) }
    }

    fn attach(&'static self) {
        // SAFETY: `self` 一直都在，`attach` 只當成位址帶著。
        unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(attach), self as *const Self as LPARAM) };
    }

    fn ready(&self, main: HWND) {
        self.main.store(main as isize, SeqCst);
        if self.early.swap(false, SeqCst) {
            self.close();
        }
    }

    fn close(&self) {
        match self.main.load(SeqCst) {
            0 => self.early.store(true, SeqCst),
            // SAFETY: 只是把訊息放進主視窗的佇列；主視窗不在時會失敗，沒有別的影響。
            main => _ = unsafe { PostMessageW(main as HWND, WM_CLOSE, 0, 0) },
        }
    }
}

unsafe extern "system" fn attach(window: HWND, relay: LPARAM) -> BOOL {
    let mut name = [0u16; 64];
    // SAFETY: 長度照緩衝區給；`window` 是系統剛列出來的。
    let length = unsafe { GetClassNameW(window, name.as_mut_ptr(), name.len() as i32) };
    if String::from_utf16_lossy(&name[..length.max(0) as usize]) == HELPER {
        // SAFETY: 視窗屬於目前的執行緒，`redirect` 一直都在。
        unsafe { SetWindowSubclass(window, Some(redirect), 1, relay as usize) };
    }
    TRUE
}

unsafe extern "system" fn redirect(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    relay: usize,
) -> LRESULT {
    if message == WM_CLOSE {
        // SAFETY: 是 `Relay::attach` 給的，一直都在。
        unsafe { &*(relay as *const Relay) }.close();
        return 0;
    }
    // SAFETY: 其他訊息照原來的處理。
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

/// 登出或關機時，Windows 先問可不可以，再說要結束；視窗程式庫收到後面那個就直接結束程式，不會問網頁。
/// 所以一問就先叫網頁存檔，要結束時再等它一下。
unsafe extern "system" fn session(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    page: usize,
) -> LRESULT {
    if message == WM_QUERYENDSESSION || (message == WM_ENDSESSION && wparam != 0) {
        // SAFETY: 是 `ready` 給的，一直都在。
        let page = unsafe { &*(page as *const WebviewWindow) };
        let closing = page.state::<Closing>();
        if message == WM_ENDSESSION {
            wait(&closing);
        } else if page.eval("dispatchEvent(new Event('appending'))").is_ok() {
            closing.asked.fetch_add(1, SeqCst);
        }
    }
    // SAFETY: 照原來的處理。
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

/// 等網頁說存好了。網頁的回答也要由這個執行緒處理，所以要繼續收訊息。
fn wait(closing: &Closing) {
    let until = Instant::now() + LAST_CHANCE;
    while closing.answered.load(SeqCst) < closing.asked.load(SeqCst) && Instant::now() < until {
        // SAFETY: 一般的訊息迴圈；`message` 是這裡的變數。
        unsafe {
            let mut message: MSG = zeroed();
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, IsWindow, RegisterClassW, SendMessageW, WM_NULL, WNDCLASSW,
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

    /// 這個視窗收到幾個關閉要求。
    fn requests(window: HWND) -> usize {
        // SAFETY: 視窗是這個執行緒建立的。
        let next = || unsafe { PeekMessageW(&mut zeroed(), window, WM_CLOSE, WM_CLOSE, PM_REMOVE) != 0 };
        std::iter::from_fn(|| next().then_some(())).count()
    }

    #[test]
    fn a_request_sent_to_the_helper_closes_the_main_window() {
        static RELAY: Relay = Relay::new();
        let [main, helper, other] = [window("AnvilKit test main"), window(HELPER), window("AnvilKit test other")];
        assert!(!main.is_null() && !helper.is_null() && !other.is_null());
        RELAY.attach();
        // SAFETY: 三個視窗都是這個執行緒剛建立的。
        unsafe {
            // 主視窗還沒建好：記下來，建好之後只送一次。
            SendMessageW(helper, WM_NULL, 0, 0);
            SendMessageW(helper, WM_CLOSE, 0, 0);
            SendMessageW(helper, WM_CLOSE, 0, 0);
            assert_eq!(requests(main), 0);
            RELAY.ready(main);
            assert_eq!(requests(main), 1);

            SendMessageW(helper, WM_CLOSE, 0, 0);
            assert_eq!(requests(main), 1);
            assert_ne!(IsWindow(helper), 0, "輔助視窗不能被刪掉");
            // 別的視窗照原來的處理。
            SendMessageW(other, WM_CLOSE, 0, 0);
            assert_eq!(IsWindow(other), 0);
            DestroyWindow(helper);
            DestroyWindow(main);
        }
    }

    #[test]
    fn waiting_for_the_page_ends_when_it_answers_or_after_a_while() {
        let closing = Closing::default();
        let start = Instant::now();
        wait(&closing);
        assert!(start.elapsed() < LAST_CHANCE / 2, "沒有要等的就不等");
        closing.asked.store(1, SeqCst);
        wait(&closing);
        assert!(start.elapsed() >= LAST_CHANCE);
    }
}
