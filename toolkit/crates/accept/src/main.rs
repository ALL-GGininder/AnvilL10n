//! 工具包的〔機〕驗收：`cargo run -p accept -- <里程碑> [選項]`。
//!
//! 量測對象是已經建置好的 release 版（先執行 `npm run pack`）。每一項印出通過與否和數字，
//! 有任何一項失敗時，結束代碼是 1。

mod cdp;
mod fake;
mod proc;
mod t0;

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // 這個執行檔也扮演假元件：T0 把自己複製成 anvill10n-component.exe。
    if args.first().is_some_and(|a| a == "serve") {
        return fake::serve(&args);
    }
    let option = |name: &str| args.iter().position(|a| a == name).and_then(|at| args.get(at + 1)).map(PathBuf::from);
    let exe = option("--exe")
        .unwrap_or_else(|| PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../dist/AnvilKit/anvilkit.exe")));
    let mut report = Report::default();
    match args.first().map(String::as_str) {
        Some("T0") => t0::run(&exe, args.iter().any(|a| a == "--claude"), &mut report),
        _ => {
            eprintln!("用法：cargo run -p accept -- T0 [--exe <anvilkit.exe>] [--claude]");
            return ExitCode::from(2);
        }
    }
    println!("\n{} 項通過，{} 項失敗", report.passed, report.failed);
    if report.failed == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

pub type Outcome = Result<String, Box<dyn std::error::Error>>;

/// 逐項印出結果，全部跑完才統計。
#[derive(Default)]
pub struct Report {
    passed: u32,
    failed: u32,
}

impl Report {
    pub fn check(&mut self, name: &str, run: impl FnOnce() -> Outcome) {
        match run() {
            Ok(detail) => {
                self.passed += 1;
                println!("通過  {name}：{detail}");
            }
            Err(e) => {
                self.failed += 1;
                println!("失敗  {name}：{e}");
            }
        }
    }
}

/// 條件不成立就結束這一項。
#[macro_export]
macro_rules! ensure {
    ($condition:expr, $($message:tt)+) => {
        if !$condition {
            return Err(format!($($message)+).into());
        }
    };
}
