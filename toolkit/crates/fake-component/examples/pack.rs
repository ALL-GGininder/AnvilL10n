//! 把假元件寫成可以安裝的資料夾或 zip，給介面測試用：`pack <資料夾或 .zip> <版本> [選項=JSON]…`。

use std::path::Path;

use fake_component::Package;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [folder, version, options @ ..] = args.as_slice() else {
        eprintln!("用法：pack <資料夾或 .zip> <版本> [選項=JSON]…");
        std::process::exit(2);
    };
    let mut package = Package::new(version, 1);
    for option in options {
        let (name, value) = option.split_once('=').expect("選項要寫成 名稱=JSON");
        package = package.option(name, serde_json::from_str(value).expect("值要是 JSON"));
    }
    if folder.ends_with(".zip") {
        package.write_zip(Path::new(folder), "anvill10n/");
    } else {
        package.write_folder(Path::new(folder));
    }
}
