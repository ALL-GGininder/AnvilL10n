//! 視窗和保管程序之間的訊息，一行一個 JSON（計畫 4.3）。
//!
//! 保管程序可能是舊版的 AnvilKit 開的。協定不同時只能看狀態和停止，
//! 所以 `state`、`stop` 和 [`Status`] 的格式以後都不能改，只能增加欄位。

use serde::{Deserialize, Serialize};

use crate::console::Level;
use crate::packs;
use crate::players::Act;

pub const PROTOCOL: u32 = 1;

/// 保管程序知道的狀態。「停止」「失去控制」和「在外面開啟」由視窗判斷，那時沒有保管程序。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    #[default]
    Starting,
    Running,
    Stopping,
    /// 當掉了，正在等下一次重開。
    Waiting,
    /// 以後的版本才有的狀態。
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub state: State,
    /// 這個狀態從什麼時候開始（1970 年起的秒數）。
    pub since: u64,
    /// 關閉太久了，可以強制結束。
    #[serde(default)]
    pub stuck: bool,
    #[serde(default)]
    pub players: Vec<String>,
    /// 正在備份，做到百分之幾。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saving: Option<u8>,
    /// 備份後沒有確認自動存檔已經恢復；要持續警告。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub autosave_off: bool,
    /// 使用者或別的工具自己停下了自動存檔（`save-off`），還沒有打開。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
    /// 有幾份備份還沒放到雲端。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub not_in_cloud: usize,
    /// 正在把備份放上雲端。伺服器結束後還在放時，狀態是「關閉中」，再停止一次就不等了。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sending: bool,
    /// 玩家的清單改過幾次；變了就重讀。
    #[serde(default, skip_serializing_if = "is_none")]
    pub lists: u64,
    /// 這次執行記下了幾次死亡；變了就重讀。
    #[serde(default, skip_serializing_if = "is_none")]
    pub deaths: u64,
    /// 等待重開時：什麼時候會重開（1970 年起的秒數）。
    #[serde(default, skip_serializing_if = "is_none")]
    pub again: u64,
    /// 關閉中，但是要求停止時還沒啟動完；啟動完才會真的開始關閉。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub starting: bool,
}

fn is_none(number: &u64) -> bool {
    *number == 0
}

fn is_zero(number: &usize) -> bool {
    *number == 0
}

/// 主控台的一行。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shown {
    /// 從 1 開始，一直增加。
    pub number: u64,
    /// 拆不開的行沒有等級，例如錯誤訊息的第二行以後。
    pub level: Option<Level>,
    pub text: String,
}

/// 視窗送出的。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Ask {
    /// 第一則一定是這個。`run` 和 `after` 是上次收到哪一次執行的第幾行。
    Hello {
        protocol: u32,
        app: String,
        #[serde(default)]
        run: u64,
        #[serde(default)]
        after: u64,
    },
    State { id: u64 },
    Stop { id: u64 },
    Command { id: u64, text: String },
    /// 馬上備份一次（手動）。開始了就回答；做好了沒有看狀態和事件。
    Backup { id: u64 },
    CancelBackup { id: u64 },
    /// 白名單、OP、封鎖和踢出。伺服器回覆之後才回答。
    Player { id: u64, act: Act },
    /// 問啟用了哪些資料包；用 `Tell::Packs` 回答，全部的視窗都會收到。
    Packs { id: u64 },
    Pack { id: u64, act: packs::Act },
    /// 送出物品產生器做好的指令。`version` 是它的遊戲版本；`to` 是 `None` 時給全部的人。
    Deliver { id: u64, command: String, version: String, to: Option<String> },
    /// 等待重開時，不等了，現在就重開。不要重開是 `stop`。
    Restart { id: u64 },
    /// 強制結束 Java。`sure` 是使用者確認過了。
    Kill { id: u64, sure: bool },
}

/// 保管程序送出的。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Tell {
    /// `run` 每次啟動都不同；主控台的編號只在同一次裡有意義。
    Hello { protocol: u32, app: String, run: u64 },
    State(Status),
    Lines { lines: Vec<Shown> },
    /// 啟用中的資料包，前面的先載入。
    Packs { enabled: Vec<String> },
    /// `error` 是沒有做到的原因。
    Answer { id: u64, #[serde(default)] error: Option<String> },
}

pub fn encode(message: &impl Serialize) -> String {
    let mut text = serde_json::to_string(message).unwrap_or_default();
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 舊版的保管程序和新版的視窗都要看得懂。這裡的文字不能改。
    #[test]
    fn state_and_stop_never_change() {
        assert_eq!(encode(&Ask::Stop { id: 3 }), "{\"do\":\"stop\",\"id\":3}\n");
        assert_eq!(encode(&Ask::State { id: 4 }), "{\"do\":\"state\",\"id\":4}\n");
        let status = Status { state: State::Running, since: 5, players: vec!["Alex".into()], ..Status::default() };
        let text = r#"{"is":"state","state":"running","since":5,"stuck":false,"players":["Alex"]}"#;
        assert_eq!(encode(&Tell::State(status.clone())).trim_end(), text);
        assert_eq!(serde_json::from_str::<Tell>(text).unwrap(), Tell::State(status));
        // 以後增加的欄位和狀態。
        let newer = r#"{"is":"state","state":"napping","since":5,"mood":"good"}"#;
        let Tell::State(status) = serde_json::from_str(newer).unwrap() else { panic!() };
        assert_eq!(status.state, State::Unknown);
    }
}
