//! 工具包的〔機〕驗收：`cargo run -p accept -- <里程碑> [選項]`。
//!
//! 量測對象是已經建置好的 release 版（先執行 `npm run pack`）。每一項印出通過與否和數字，
//! 有任何一項失敗時，結束代碼是 1。

mod cdp;
mod data;
mod fake;
mod proc;
mod s1;
mod server;
mod t0;
mod t1;
mod t3;
mod t4;

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // 這個執行檔也扮演假元件：T0 把自己複製成 anvill10n-component.exe。
    if args.first().is_some_and(|a| a == "serve") {
        return fake::serve(&args);
    }
    // T3 的假 Agent 也是它，參數和 `claude -p` 相同。
    if args.first().is_some_and(|a| a == "-p") {
        return t3::fake_agent(&args);
    }
    // 伺服器的保管程序也是它，和 `anvilkit.exe server run <編號>` 相同。
    if let ["keep", id] = args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        return server::keep(id).map_or(ExitCode::FAILURE, |()| ExitCode::SUCCESS);
    }
    let option = |name: &str| args.iter().position(|a| a == name).and_then(|at| args.get(at + 1)).map(PathBuf::from);
    let exe = option("--exe")
        .unwrap_or_else(|| PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../dist/AnvilKit/anvilkit.exe")));
    let mut report = Report::default();
    match args.first().map(String::as_str) {
        Some("S1") => s1::run(&exe, &mut report),
        Some("T0") => t0::run(&exe, args.iter().any(|a| a == "--claude"), &mut report),
        Some("T1") => t1::run(&args, &mut report),
        Some("T3") => t3::run(&args, &exe, &mut report),
        Some("T4") => t4::run(&args, &mut report),
        Some("data") => data::run(&args, &mut report),
        Some("server") => server::run(&args, &mut report),
        _ => {
            eprintln!("用法：");
            eprintln!("  cargo run -p accept -- T0 [--exe <anvilkit.exe>] [--claude]");
            eprintln!("  cargo run -p accept -- S1 [--exe <anvilkit.exe>]");
            eprintln!(
                "  cargo run -p accept -- T1 --server --servers <資料夾> --java21 <java> --java25 <java> [--game <.minecraft>] [--run <資料夾>] [--only <版本,…>]"
            );
            eprintln!("  cargo run -p accept -- T4 --server …（同 T1）");
            eprintln!(
                "  cargo run -p accept -- T3 [--exe <anvilkit.exe>] [--claude [--model <模型>]] [--server …（同 T1）]"
            );
            eprintln!(
                "  cargo run -p accept -- data --servers <資料夾> --java21 <java> --java25 <java> [--mcmeta <資料夾>]"
            );
            eprintln!(
                "  cargo run -p accept -- server --run <有 eula.txt 的資料夾> [--core fabric|paper] [--only <版本,…>] [--rounds <次數>] [--servers <資料夾>]"
            );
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
