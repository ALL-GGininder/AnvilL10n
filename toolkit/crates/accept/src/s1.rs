//! S1〔機〕：本機遊戲的材質都讀得到；要公開的檔案裡沒有官方材質與字型。
//!
//! 畫面的逐像素比對與捲動速度在 `npm run test:pixels`、`npm run test:app`。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anvilkit_core::game::Game;
use anvilkit_theme::{Image, Theme};
use sha1::{Digest, Sha1};

use crate::{Report, ensure};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
const FONTS: [&str; 2] = ["minecraft/font/unifont.zip", "minecraft/font/unifont_jp.zip"];

pub fn run(exe: &Path, report: &mut Report) {
    let game = match Game::locate(None) {
        Ok(game) => game,
        Err(e) => return report.check("本機遊戲", || Err(e.into())),
    };
    let versions: Vec<String> = game.versions().into_iter().filter(|v| v.release).map(|v| v.id).collect();
    let builtin = Theme::builtin();

    for version in &versions {
        report.check(&format!("{version} 的材質"), || {
            let theme = Theme::vanilla(&game, version.clone(), game.jar(version)?);
            ensure!(theme.info.missing.is_empty(), "讀不到，改用內建的：{:?}", theme.info.missing);
            Ok(format!("{} 張材質與字型都讀得到", theme.sprites.len()))
        });
        report.check(&format!("{version} 的繁中語言檔"), || {
            let lang = game.lang(version, "zh_tw")?;
            let used: BTreeSet<char> =
                lang.values().flat_map(|text| text.chars()).filter(|c| !c.is_control()).collect();
            // 少數非中文的符號由系統字型補上，不會是方框；中文字一個都不能少。
            let lost: Vec<char> = used.iter().copied().filter(|&c| !builtin.covers(c)).collect();
            let han = lost.iter().filter(|&&c| ('\u{3000}'..='\u{9FFF}').contains(&c)).count();
            ensure!(han == 0, "內建字型缺中文字：{lost:?}");
            Ok(format!("用到 {} 種字，內建字型缺 {} 種（{lost:?}）", used.len(), lost.len()))
        });
    }

    let mut official = Official::default();
    report.check("官方材質清單", || {
        for version in &versions {
            official.read(&game, version)?;
        }
        ensure!(official.images.len() > 1000, "只讀到 {} 張，清單不完整", official.images.len());
        Ok(format!("{} 張不同的圖（單一顏色的不算）、{} 個字型檔", official.images.len(), official.fonts.len()))
    });

    report.check("內建材質都是自製的", || {
        for (name, image, _) in &builtin.sprites {
            if let Some(same) = official.find(image) {
                return Err(format!("內建的 {name} 和官方的 {same} 完全相同").into());
            }
        }
        Ok(format!("{} 張都和官方材質不同", builtin.sprites.len()))
    });

    let toolkit = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let folder = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    report.check("執行檔與下載包", || {
        ensure!(exe.is_file(), "找不到 {}。請先執行 npm run pack", exe.display());
        let license = fs::read_to_string(folder.join("licenses/Unifont-OFL.txt"))?;
        ensure!(license.contains("SIL OPEN FONT LICENSE") && license.contains("Copyright (C)"), "字型授權檔不完整");
        let packages = fs::read_to_string(folder.join("licenses/Packages.txt"))?;
        for name in ["tauri", "option-ext", "webview2-com-sys", "@tauri-apps/api"] {
            ensure!(packages.contains(&format!("\n{name} ")), "授權清單少了 {name}");
        }
        let own = fs::read_to_string(folder.join("licenses/AnvilKit.txt"))?;
        ensure!(own.contains("GNU AFFERO GENERAL PUBLIC LICENSE"), "AnvilKit 自己的授權檔不對");
        for name in ["MinGW-w64.txt", "WebView2Loader.txt", "Rust-std.html"] {
            ensure!(folder.join("licenses").join(name).is_file(), "licenses 少了 {name}");
        }
        official.scan(&files_in(&folder)?)
    });
    // 介面檔案壓縮後才放進執行檔，所以另外檢查壓縮前的。
    report.check("介面檔案", || official.scan(&files_in(&toolkit.join("ui/dist"))?));
    report.check("repo 裡的檔案", || {
        let repo = toolkit.join("..");
        let list =
            Command::new("git").args(["ls-files", "-z", "-co", "--exclude-standard"]).current_dir(&repo).output()?;
        ensure!(list.status.success(), "git ls-files 失敗");
        let names = String::from_utf8(list.stdout)?;
        let files: Vec<PathBuf> =
            names.split('\0').filter(|n| !n.is_empty()).map(|n| repo.join(n)).filter(|p| p.is_file()).collect();
        ensure!(files.len() > 50, "只列出 {} 個檔案", files.len());
        official.scan(&files)
    });
}

/// 官方的圖與字型。
#[derive(Default)]
struct Official {
    images: BTreeMap<[u8; 20], String>,
    fonts: BTreeMap<[u8; 20], String>,
}

impl Official {
    fn read(&mut self, game: &Game, version: &str) -> Result<(), Box<dyn std::error::Error>> {
        let mut jar = game.jar(version)?;
        let names: Vec<String> = jar.names().filter(|n| n.ends_with(".png")).collect();
        for name in names {
            if let Some(key) = Image::decode(&jar.read(&name)?).and_then(|image| fingerprint(&image)) {
                self.images.entry(key).or_insert(name);
            }
        }
        for name in FONTS {
            if let Ok(bytes) = game.asset(version, name) {
                self.fonts.insert(Sha1::digest(&bytes).into(), name.into());
            }
        }
        Ok(())
    }

    fn find(&self, image: &Image) -> Option<&String> {
        self.images.get(&fingerprint(image)?)
    }

    /// 找出每個檔案裡（包含嵌在執行檔、圖示檔和 data: 網址裡）的 PNG，逐張比對。
    fn scan(&self, files: &[PathBuf]) -> crate::Outcome {
        let mut count = 0;
        for path in files {
            let bytes = fs::read(path)?;
            if let Some(font) = self.fonts.get(&<[u8; 20]>::from(Sha1::digest(&bytes))) {
                return Err(format!("{} 就是官方的 {font}", path.display()).into());
            }
            let inline = inline_images(&bytes);
            for part in std::iter::once(&bytes).chain(&inline) {
                for at in positions(part, PNG) {
                    let Some(image) = Image::decode(&part[at..]) else { continue };
                    count += 1;
                    if let Some(name) = self.find(&image) {
                        return Err(format!("{} 裡有官方的 {name}", path.display()).into());
                    }
                }
            }
        }
        Ok(format!("{} 個檔案、{count} 張圖，沒有官方材質或字型", files.len()))
    }
}

/// 解碼後的內容。透明的點不看顏色；整張同一個顏色的不算（計畫 S1）。
fn fingerprint(image: &Image) -> Option<[u8; 20]> {
    let pixels: Vec<[u8; 4]> = image.pixels.iter().map(|&p| if p[3] == 0 { [0; 4] } else { p }).collect();
    if pixels.iter().all(|p| *p == pixels[0]) {
        return None;
    }
    let mut hash = Sha1::new();
    hash.update(image.width.to_le_bytes());
    hash.update(pixels.concat());
    Some(hash.finalize().into())
}

fn positions<'a>(bytes: &'a [u8], wanted: &'a [u8]) -> impl Iterator<Item = usize> + 'a {
    bytes.windows(wanted.len()).enumerate().filter(move |(_, part)| *part == wanted).map(|(at, _)| at)
}

/// 文字檔裡 `data:image/png;base64,` 後面的圖。
fn inline_images(bytes: &[u8]) -> Vec<Vec<u8>> {
    const HEAD: &[u8] = b"data:image/png;base64,";
    positions(bytes, HEAD)
        .map(|at| {
            let (mut out, mut buffer, mut bits) = (Vec::new(), 0u32, 0);
            for &c in &bytes[at + HEAD.len()..] {
                let value = match c {
                    b'A'..=b'Z' => c - b'A',
                    b'a'..=b'z' => c - b'a' + 26,
                    b'0'..=b'9' => c - b'0' + 52,
                    b'+' => 62,
                    b'/' => 63,
                    _ => break,
                };
                buffer = buffer << 6 | u32::from(value);
                bits += 6;
                if bits >= 8 {
                    bits -= 8;
                    out.push((buffer >> bits) as u8);
                }
            }
            out
        })
        .collect()
}

fn files_in(folder: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.is_dir() { found.extend(files_in(&path)?) } else { found.push(path) }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 檢查本身要抓得到：把一張「官方」圖藏進不同的檔案。
    #[test]
    fn finds_a_hidden_official_image() {
        let mut image = Image::new(4, 4, [10, 20, 30, 255]);
        image.set(1, 1, [200, 0, 0, 255]);
        let mut official = Official::default();
        official.images.insert(fingerprint(&image).unwrap(), "button.png".into());
        let dir = tempfile::tempdir().unwrap();
        let png = image.encode();

        let exe = dir.path().join("a.exe");
        fs::write(&exe, [b"MZ....".as_slice(), &png, b"tail"].concat()).unwrap();
        assert!(official.scan(&[exe]).is_err());

        let page = dir.path().join("a.css");
        fs::write(&page, format!("url(data:image/png;base64,{})", base64(&png))).unwrap();
        assert!(official.scan(&[page]).is_err());

        image.set(2, 2, [0, 0, 200, 255]);
        let other = dir.path().join("b.png");
        fs::write(&other, image.encode()).unwrap();
        assert!(official.scan(&[other]).unwrap().contains("1 張圖"));
        assert!(fingerprint(&Image::new(8, 8, [1, 2, 3, 255])).is_none());
    }

    fn base64(bytes: &[u8]) -> String {
        const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let bits: String = bytes.iter().map(|b| format!("{b:08b}")).collect();
        bits.as_bytes()
            .chunks(6)
            .map(|c| {
                let part = format!("{:0<6}", std::str::from_utf8(c).unwrap());
                char::from(LETTERS[usize::from_str_radix(&part, 2).unwrap()])
            })
            .collect()
    }
}
