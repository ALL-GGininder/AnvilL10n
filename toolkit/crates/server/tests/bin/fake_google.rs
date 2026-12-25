//! 真視窗測試用的假 Google。先印出網址；之後從標準輸入收「欄位 內容」，每一行回答目前雲端裡有哪些 zip。

#[path = "../common/google.rs"]
mod google;

use std::io::BufRead;
use std::time::Duration;

fn main() {
    let site = google::FakeGoogle::open();
    println!("{}", site.url);
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        match line.split_once(' ') {
            Some(("slow", ms)) => site.state().slow = Duration::from_millis(ms.parse().expect("要是數字")),
            Some(("login", how)) => site.state().login = if how == "deny" { "deny" } else { "" },
            _ => {}
        }
        println!("{}", serde_json::to_string(&site.zips()).expect("寫得出 JSON"));
    }
}
