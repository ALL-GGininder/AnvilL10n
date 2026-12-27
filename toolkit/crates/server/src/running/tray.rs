//! 工作列右下角的圖示，以及登出、關機時先存檔（計畫 4.2 的第 4、5 點）。
//!
//! 圖示要有一個視窗收訊息。關機的通知也送到這個視窗；存檔時顯示一個「正在存檔」的小視窗，
//! 並請 Windows 等待。強制關機時（使用者按「仍要關機」）Windows 最多等 5 秒，不管怎麼回答都一樣；
//! 而且要先用 [`crate::process::leave_first`]，否則 Java 會更早就被結束。實際關機的結果在 P6-J1。

use std::ffi::c_void;
use std::io;
use std::mem::zeroed;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle, sleep};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{COLOR_WINDOW, UpdateWindow};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Shutdown::{ShutdownBlockReasonCreate, ShutdownBlockReasonDestroy};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, DispatchMessageW,
    GWLP_USERDATA, GetCursorPos, GetMessageW, GetSystemMetrics, GetWindowLongPtrW, IDI_APPLICATION, LoadIconW,
    MF_STRING, MSG, PM_REMOVE, PeekMessageW, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SM_CXSCREEN, SM_CYSCREEN, SW_SHOWNOACTIVATE, SetForegroundWindow, SetWindowLongPtrW, SetWindowTextW, ShowWindow, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WM_APP, WM_CLOSE, WM_DESTROY, WM_ENDSESSION,
    WM_LBUTTONDBLCLK, WM_QUERYENDSESSION, WM_RBUTTONUP, WNDCLASSW, WS_CAPTION, WS_CHILD, WS_EX_TOPMOST, WS_VISIBLE,
};

/// 視窗的類別名稱；標題是伺服器的編號，測試靠這兩個找到它。關機時標題換成伺服器的名稱。
pub const CLASS: &str = "AnvilKitServerKeeper";
/// 圖示送來的滑鼠訊息、換掉說明文字、結束。
const FROM_ICON: u32 = WM_APP + 1;
const REFRESH: u32 = WM_APP + 2;
const QUIT: u32 = WM_APP + 3;
/// 選單的兩個項目；測試也可以直接送出。
pub const CHOOSE: u32 = WM_APP + 4;
pub const OPEN: usize = 1;
pub const STOP: usize = 2;
/// 關機時先等這麼久；還沒存完才請 Windows 等待。
const QUICK: Duration = Duration::from_secs(3);
/// 主程式圖示的資源編號（`tauri-build` 放的）。
const ICON: usize = 32_512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Open,
    Stop,
    /// Windows 要登出或關機。
    Leaving,
}

struct Shared {
    /// 伺服器的名稱；關機時 Windows 會列出來。
    name: String,
    /// 還沒啟動完成；要等它啟動完才能停止。
    starting: AtomicBool,
    /// 滑鼠移到圖示上的說明。
    tip: Mutex<String>,
    /// 伺服器已經關好了。
    done: AtomicBool,
    /// 工作列重新啟動時的訊息編號；圖示要再放一次。
    taskbar: AtomicU32,
    tell: Box<dyn Fn(Choice) + Send + Sync>,
}

pub struct Tray {
    window: isize,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

impl Tray {
    pub fn show(id: &str, name: &str, tip: &str, tell: impl Fn(Choice) + Send + Sync + 'static) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            name: name.into(),
            starting: AtomicBool::new(true),
            tip: Mutex::new(tip.into()),
            done: AtomicBool::new(false),
            taskbar: AtomicU32::new(0),
            tell: Box::new(tell),
        });
        let (ready, made) = channel();
        let (mine, id) = (shared.clone(), id.to_owned());
        // 視窗的訊息只送給建立它的執行緒。
        let thread = thread::spawn(move || match create(&id, &mine) {
            Ok(window) => {
                let _ = ready.send(Ok(window as isize));
                pump();
            }
            Err(e) => _ = ready.send(Err(e)),
        });
        let window = made.recv().map_err(io::Error::other)??;
        Ok(Self { window, shared, thread: Some(thread) })
    }

    pub fn set_tip(&self, tip: &str) {
        if let Ok(mut now) = self.shared.tip.lock() {
            *now = tip.into();
        }
        self.post(REFRESH);
    }

    pub fn set_starting(&self, starting: bool) {
        self.shared.starting.store(starting, SeqCst);
    }

    fn post(&self, message: u32) {
        // SAFETY: 只是放進那個執行緒的佇列；視窗不在時會失敗，沒有別的影響。
        unsafe { PostMessageW(self.window as HWND, message, 0, 0) };
    }
}

impl Drop for Tray {
    /// 伺服器關好了：拿掉圖示，正在等的關機也可以繼續。
    fn drop(&mut self) {
        self.shared.done.store(true, SeqCst);
        self.post(QUIT);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn create(id: &str, shared: &Arc<Shared>) -> io::Result<HWND> {
    let (class, title, taskbar) = (wide(CLASS), wide(id), wide("TaskbarCreated"));
    // SAFETY: 字串都以 0 結尾，建立完成之前都在。同一個類別再註冊一次只會失敗，沒有關係。
    unsafe {
        let module = GetModuleHandleW(null());
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(handle),
            hInstance: module,
            // 關機的畫面會顯示這個圖示。
            hIcon: LoadIconW(module, ICON as *const u16),
            hbrBackground: (COLOR_WINDOW + 1) as usize as *mut c_void,
            lpszClassName: class.as_ptr(),
            ..zeroed()
        });
        let (width, height) = (360, 120);
        let (x, y) = ((GetSystemMetrics(SM_CXSCREEN) - width) / 2, (GetSystemMetrics(SM_CYSCREEN) - height) / 2);
        // 平常看不到。不能用「只收訊息」的視窗，那種收不到關機的通知。
        let window = CreateWindowExW(
            WS_EX_TOPMOST,
            class.as_ptr(),
            title.as_ptr(),
            WS_CAPTION,
            x,
            y,
            width,
            height,
            null_mut(),
            null_mut(),
            module,
            null(),
        );
        if window.is_null() {
            return Err(io::Error::last_os_error());
        }
        shared.taskbar.store(RegisterWindowMessageW(taskbar.as_ptr()), SeqCst);
        // 視窗一直用到執行緒結束；`WM_DESTROY` 時收回。
        SetWindowLongPtrW(window, GWLP_USERDATA, Arc::into_raw(shared.clone()) as isize);
        icon(window, shared, NIM_ADD);
        Ok(window)
    }
}

/// 放上、更新或拿掉圖示。放不上去時（例如沒有工作列）伺服器照樣執行。
fn icon(window: HWND, shared: &Shared, what: u32) {
    // SAFETY: 全部是 0 的結構是有效的初值；字串照陣列的長度截斷，最後留一個 0。
    unsafe {
        let mut data: NOTIFYICONDATAW = zeroed();
        data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = window;
        data.uID = 1;
        data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        data.uCallbackMessage = FROM_ICON;
        data.hIcon = LoadIconW(GetModuleHandleW(null()), ICON as *const u16);
        if data.hIcon.is_null() {
            data.hIcon = LoadIconW(null_mut(), IDI_APPLICATION);
        }
        let tip = shared.tip.lock().map(|tip| tip.clone()).unwrap_or_default();
        let room = data.szTip.len() - 1;
        for (to, from) in data.szTip.iter_mut().zip(tip.encode_utf16().take(room)) {
            *to = from;
        }
        Shell_NotifyIconW(what, &data);
    }
}

fn pump() {
    // SAFETY: 一般的訊息迴圈；`message` 是這裡的變數。
    unsafe {
        let mut message: MSG = zeroed();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

unsafe extern "system" fn handle(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: 不是空的時候，就是 `create` 放的指標，到 `WM_DESTROY` 才收回。
    let shared = unsafe {
        let shared = GetWindowLongPtrW(window, GWLP_USERDATA) as *const Shared;
        if shared.is_null() {
            return DefWindowProcW(window, message, wparam, lparam);
        }
        &*shared
    };
    match message {
        FROM_ICON => match lparam as u32 {
            WM_LBUTTONDBLCLK => (shared.tell)(Choice::Open),
            WM_RBUTTONUP => choose(shared, menu(window)),
            _ => {}
        },
        CHOOSE => choose(shared, wparam),
        REFRESH => icon(window, shared, NIM_MODIFY),
        // SAFETY: 視窗屬於這個執行緒。
        QUIT => _ = unsafe { DestroyWindow(window) },
        // 別的程式請這個程序關閉。照系統的處理會刪掉視窗，之後關機就不會先存檔，伺服器卻還在執行。
        WM_CLOSE => (shared.tell)(Choice::Stop),
        WM_QUERYENDSESSION => return LRESULT::from(leaving(window, shared, Some(QUICK))),
        // 已經決定要結束了：能等多久就等多久。
        WM_ENDSESSION if wparam != 0 => _ = leaving(window, shared, None),
        WM_ENDSESSION => {}
        WM_DESTROY => {
            icon(window, shared, NIM_DELETE);
            // SAFETY: 還給 `Arc`，之後不再使用 `shared`。
            unsafe {
                SetWindowLongPtrW(window, GWLP_USERDATA, 0);
                drop(Arc::from_raw(shared as *const Shared));
                PostQuitMessage(0);
            }
        }
        _ if message == shared.taskbar.load(SeqCst) && message != 0 => icon(window, shared, NIM_ADD),
        // SAFETY: 其他訊息照系統的處理。
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    0
}

fn choose(shared: &Shared, choice: usize) {
    match choice {
        OPEN => (shared.tell)(Choice::Open),
        STOP => (shared.tell)(Choice::Stop),
        _ => {}
    }
}

/// 顯示選單，傳回選了哪一項；0 是沒有選。
fn menu(window: HWND) -> usize {
    let (open, stop) = (wide("開啟 AnvilKit"), wide("停止伺服器"));
    // SAFETY: 字串以 0 結尾；選單用完就刪除。
    unsafe {
        let menu = CreatePopupMenu();
        AppendMenuW(menu, MF_STRING, OPEN, open.as_ptr());
        AppendMenuW(menu, MF_STRING, STOP, stop.as_ptr());
        let mut at: POINT = zeroed();
        GetCursorPos(&mut at);
        // 不先拿到焦點的話，按別的地方時選單不會關掉。
        SetForegroundWindow(window);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
        let chosen = TrackPopupMenu(menu, flags, at.x, at.y, 0, window, null());
        DestroyMenu(menu);
        chosen as usize
    }
}

/// 登出或關機：先叫伺服器存檔。`limit` 之內做完就傳回可以關機；沒做完就請 Windows 等待，
/// 這個程序做完會自己結束，關機就會繼續。
fn leaving(window: HWND, shared: &Shared, limit: Option<Duration>) -> bool {
    (shared.tell)(Choice::Leaving);
    let (reason, text) = if shared.starting.load(SeqCst) {
        ("Minecraft 伺服器還在啟動，啟動完才能關閉", "還在啟動，啟動完就會關閉…")
    } else {
        ("Minecraft 伺服器正在存檔", "正在存檔，請稍候…")
    };
    let (reason, text, class, name) = (wide(reason), wide(text), wide("STATIC"), wide(&shared.name));
    // SAFETY: 字串以 0 結尾；視窗屬於這個執行緒。
    unsafe {
        // Windows 列的是視窗的標題。平常的標題是編號，使用者看不出是哪一個。
        SetWindowTextW(window, name.as_ptr());
        ShutdownBlockReasonCreate(window, reason.as_ptr());
        let style = WS_CHILD | WS_VISIBLE;
        let none = null_mut();
        CreateWindowExW(0, class.as_ptr(), text.as_ptr(), style, 24, 24, 300, 40, window, none, null_mut(), null());
        ShowWindow(window, SW_SHOWNOACTIVATE);
        UpdateWindow(window);
    }
    let start = Instant::now();
    while !shared.done.load(SeqCst) {
        if limit.is_some_and(|limit| start.elapsed() > limit) {
            return false;
        }
        // SAFETY: 一般的訊息迴圈。`QUIT` 留在佇列裡，等這裡回去之後才處理。
        unsafe {
            let mut message: MSG = zeroed();
            while PeekMessageW(&mut message, null_mut(), 0, REFRESH, PM_REMOVE) != 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        sleep(Duration::from_millis(10));
    }
    // SAFETY: 視窗屬於這個執行緒。
    unsafe { ShutdownBlockReasonDestroy(window) };
    true
}
