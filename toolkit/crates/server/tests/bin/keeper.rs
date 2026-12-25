//! 測試用的保管程序，和 `anvilkit.exe server run <編號>` 相同。

fn main() {
    let id = std::env::args().nth(1).unwrap_or_default();
    if let Err(reason) = anvilkit_server::keeper::run(&anvilkit_component::Home::locate(), &id) {
        eprintln!("{reason}");
        std::process::exit(1);
    }
}
