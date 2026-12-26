//! 測試用的保管程序，和 `anvilkit.exe server run <編號>` 相同。多了 `tray` 時才放工作列的圖示。

use std::time::Duration;

use anvilkit_component::Home;
use anvilkit_server::folder::Servers;
use anvilkit_server::link;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // 從圖示選「開啟 AnvilKit」時沒有參數。
    let Some(id) = args.first() else { return };
    // 扮演視窗：啟動保管程序之後就結束。
    if let [only, id] = &args[..]
        && only == "window"
    {
        let home = Home::locate();
        let folder = Servers::new(&home).folder(id).expect("編號不對");
        let exe = std::env::current_exe().expect("找不到自己");
        // 等 Job 準備好才開始，見測試。
        let _ = std::io::stdin().read_line(&mut String::new());
        let limit = std::env::var("ANVILKIT_TEST_START_MS").ok().and_then(|limit| limit.parse().ok()).unwrap_or(10_000);
        if let Err(reason) = link::start(&home, &folder, &exe, &[], Duration::from_millis(limit)) {
            eprintln!("{reason}");
            std::process::exit(1);
        }
        println!("ok");
        std::thread::sleep(Duration::from_secs(60));
        return;
    }
    let tray = args.get(1).is_some_and(|arg| arg == "tray");
    if let Err(reason) = anvilkit_server::keeper::run(&Home::locate(), id, tray) {
        eprintln!("{reason}");
        std::process::exit(1);
    }
}
