use std::path::Path;
use std::{env, fs};

fn main() {
    // 介面還沒建置時先放一頁說明，讓 `cargo test --workspace` 不必先跑 npm。
    let page = Path::new("../ui/dist/index.html");
    if !page.exists() {
        fs::create_dir_all("../ui/dist").expect("不能建立 ui/dist");
        fs::write(page, "<!doctype html><meta charset=utf-8><p>介面還沒建置，請先執行 npm run build:ui。")
            .expect("不能寫入 ui/dist/index.html");
    }

    println!("cargo:rerun-if-changed=app.manifest");
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        drop_default_manifest();
    }
    let windows = tauri_build::WindowsAttributes::new().app_manifest(include_str!("app.manifest"));
    tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(windows)).expect("tauri 建置失敗");
}

/// MinGW 會自動連結自己的 `default-manifest.o`，和我們的 manifest 編號相同，執行檔裡就會有兩份。
/// 用一個空的目的檔（只有 COFF 檔頭，沒有任何區段）代替它；`-B` 的資料夾比內建的先找。
fn drop_default_manifest() {
    let dir = env::var("OUT_DIR").expect("cargo 會設定 OUT_DIR");
    let mut header = [0u8; 20];
    header[..2].copy_from_slice(&0x8664u16.to_le_bytes());
    fs::write(Path::new(&dir).join("default-manifest.o"), header).expect("不能寫入 OUT_DIR");
    println!("cargo:rustc-link-arg-bins=-B{dir}");
    println!("cargo:rustc-link-arg-tests=-B{dir}");
}
