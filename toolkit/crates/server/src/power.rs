//! 不讓電腦睡眠（計畫 6.10）。螢幕照樣會關。
//!
//! 擋不住的情形：闔上筆電、按電源鍵、自己選睡眠；新型的筆電用電池時，過了睡眠時間 5 分鐘後會失效。

use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::System::Power::{PowerClearRequest, PowerCreateRequest, PowerRequestSystemRequired, PowerSetRequest};
use windows_sys::Win32::System::SystemServices::POWER_REQUEST_CONTEXT_VERSION;
use windows_sys::Win32::System::Threading::{POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0};

use crate::folder::Awake;
use crate::message::State;

/// 測試與開發用：不真的要求，只把「on」「off」寫進這個檔案。發佈版沒有。
#[cfg(debug_assertions)]
pub const POWER_ENV: &str = "ANVILKIT_SERVER_POWER";

/// 現在要不要讓電腦醒著。
pub fn wanted(awake: Awake, state: State, players: usize) -> bool {
    match awake {
        Awake::Off => false,
        Awake::Players => state == State::Running && players > 0,
        // 關閉中要等世界存完。
        Awake::Running => matches!(state, State::Starting | State::Running | State::Stopping),
    }
}

/// 對 Windows 的要求。放掉或程序不見時，Windows 會自己取消。
#[derive(Default)]
pub struct Power {
    request: Option<OwnedHandle>,
    on: bool,
}

impl Power {
    /// 改成要或不要；沒有改變就不做事。做不到也不影響伺服器。
    pub fn set(&mut self, on: bool) {
        if on == self.on {
            return;
        }
        self.on = on;
        #[cfg(debug_assertions)]
        if let Some(path) = std::env::var_os(POWER_ENV) {
            use std::io::Write;
            let file = std::fs::OpenOptions::new().create(true).append(true).open(path);
            let _ = file.and_then(|mut file| writeln!(file, "{}", if on { "on" } else { "off" }));
            return;
        }
        if on {
            self.request = ask().ok();
        } else if let Some(request) = self.request.take() {
            // SAFETY: handle 還開著，由 `OwnedHandle` 關閉。
            unsafe { PowerClearRequest(request.as_raw_handle(), PowerRequestSystemRequired) };
        }
    }
}

fn ask() -> io::Result<OwnedHandle> {
    // `powercfg /requests` 會顯示這段原因。
    let mut reason: Vec<u16> = "Minecraft 伺服器正在執行（AnvilKit）".encode_utf16().chain([0]).collect();
    let context = REASON_CONTEXT {
        Version: POWER_REQUEST_CONTEXT_VERSION,
        Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
        Reason: REASON_CONTEXT_0 { SimpleReasonString: reason.as_mut_ptr() },
    };
    // SAFETY: 字串以 0 結尾，活得比呼叫久；handle 由 `OwnedHandle` 關閉。
    unsafe {
        let request = PowerCreateRequest(&context);
        if request.is_null() || request == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let request = OwnedHandle::from_raw_handle(request);
        if PowerSetRequest(request.as_raw_handle(), PowerRequestSystemRequired) == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_right_moments() {
        use State::{Running, Starting, Stopping, Waiting};
        for state in [Starting, Running, Stopping, Waiting] {
            assert!(!wanted(Awake::Off, state, 5));
            assert_eq!(wanted(Awake::Players, state, 1), state == Running);
            assert!(!wanted(Awake::Players, state, 0));
            assert_eq!(wanted(Awake::Running, state, 0), state != Waiting);
        }
    }

    /// Windows 真的收下這個要求，也收得回來。
    #[test]
    fn windows_accepts_the_request() {
        let request = ask().unwrap();
        // SAFETY: handle 還開著。
        assert_ne!(unsafe { PowerClearRequest(request.as_raw_handle(), PowerRequestSystemRequired) }, 0);
    }
}
