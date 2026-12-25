//! 主程式。沒有參數時開啟介面；`mcp items`、`mcp map`、`mcp mods` 是給 Agent 用的 stdio 伺服器（介面規格第 5 節）。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod closing;
mod commands;
#[cfg(test)]
mod fake_game;
mod gui;
mod mcasset;
mod theme;

use std::process::ExitCode;

use anvilkit_component::Kind;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        [] => {
            return match gui::run() {
                Ok(()) => ExitCode::SUCCESS,
                Err(message) => {
                    gui::alert(&message);
                    ExitCode::FAILURE
                }
            };
        }
        ["mcp", "items"] => anvilkit_mcp::run_items(),
        ["mcp", "map", ref options @ ..] => anvilkit_mcp::run_translator(Kind::Map, options),
        ["mcp", "mods", ref options @ ..] => anvilkit_mcp::run_translator(Kind::Mods, options),
        // 在背景管理一個伺服器，由視窗啟動。原因寫在伺服器的事件裡，這裡沒有人看得到。
        ["server", "run", id] => {
            let done = anvilkit_server::keeper::run(&anvilkit_component::Home::locate(), id, true);
            return if done.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE };
        }
        // 把備份上傳到 Google，做完就結束。沒有放好的原因也寫在事件裡。
        ["server", "upload", id] => {
            let done = anvilkit_server::uploader::run(&anvilkit_component::Home::locate(), id, true);
            return if done.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE };
        }
        // 把檔案拖到圖示上，或用「開啟檔案」選了這個程式。
        [path, ..] if path != "mcp" => {
            gui::alert(&format!(
                "AnvilKit 不能這樣開啟檔案：\n{path}\n\n請直接開啟 anvilkit.exe。要翻譯地圖時，按「地圖翻譯」，再選壓縮檔或世界資料夾。"
            ));
            return ExitCode::from(2);
        }
        _ => {
            eprintln!("用法：anvilkit.exe [mcp items | mcp map | mcp mods]。沒有參數時開啟介面。");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("AnvilKit 停止了：{e}");
            ExitCode::FAILURE
        }
    }
}
