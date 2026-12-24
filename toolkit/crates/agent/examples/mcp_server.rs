//! 測試用的主程式：只有 `mcp map`。用 `ANVILKIT_LOCK` 指定假元件。

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let ["mcp", "map", options @ ..] = args.as_slice() else { panic!("參數不對：{args:?}") };
    anvilkit_mcp::run_map(options).unwrap();
}
