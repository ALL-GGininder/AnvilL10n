//! 測試用的主程式：只有 `mcp map`、`mcp mods`。用 `ANVILKIT_LOCK` 指定假元件。

use anvilkit_component::Kind;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let ["mcp", kind, options @ ..] = args.as_slice() else { panic!("參數不對：{args:?}") };
    let kind = if *kind == "mods" { Kind::Mods } else { Kind::Map };
    anvilkit_mcp::run_translator(kind, options).unwrap();
}
