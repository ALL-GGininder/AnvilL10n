//! 幾個測試共用的東西。每個測試只用到一部分。
#![allow(dead_code)]

use std::io::{Cursor, Write};

use zip::ZipWriter;
use zip::write::SimpleFileOptions;

pub fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in files {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// 假的 `server.jar`：只有我們會讀的兩個檔案。
pub fn jar(version: &str, lang: &str) -> Vec<u8> {
    let world = if version.starts_with("26.") { 4_786 } else { 4_671 };
    let about = format!(
        r#"{{"id":"{version}","world_version":{world},"java_component":"java-runtime-delta","java_version":21}}"#
    );
    zip(&[("version.json", about.as_bytes()), ("assets/minecraft/lang/en_us.json", lang.as_bytes())])
}

/// 最小的 `level.dat`：只有世界版本。
pub fn level(version: i32) -> Vec<u8> {
    level_with(version, &[])
}

/// 再加上種子，和一共玩了幾刻。
pub fn played_level(seed: i64, ticks: i64) -> Vec<u8> {
    let long = |key: &str, value: i64| [&[4][..], &nbt_name(key), &value.to_be_bytes()].concat();
    level_with(4_671, &[long("RandomSeed", seed), long("Time", ticks)].concat())
}

fn nbt_name(text: &str) -> Vec<u8> {
    [&(text.len() as u16).to_be_bytes()[..], text.as_bytes()].concat()
}

fn level_with(version: i32, more: &[u8]) -> Vec<u8> {
    let version = [&[3][..], &nbt_name("DataVersion"), &version.to_be_bytes()].concat();
    [&[10, 0, 0, 10][..], &nbt_name("Data"), &version, more, &[0, 0]].concat()
}
