//! 標準答案：`tests/golden/cases.json` 的每個物品在 21 個版本的輸出，存在 `answers.json`。
//!
//! 這份答案還沒有用伺服器驗證，目前的依據是 `scripts/check_mcdoc.py`（逐版核對欄位寫法）。
//! 之後可以把 `argument` 交給 `item replace block`、把 `stack_snbt` 寫進箱子，讀回後和 `item` 比對。
//!
//! 有意改變輸出時，設定環境變數 `ANVILKIT_BLESS=1` 重新產生，再執行一次 `check_mcdoc.py`。

use std::path::PathBuf;

use anvilkit_core::data::VERSIONS;
use anvilkit_core::{BuildOptions, Item, build_item, parse_item};
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
struct Case {
    name: String,
    item: Item,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Answer {
    name: String,
    outputs: Vec<Output>,
}

/// 輸出相同的版本合在一起。
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Output {
    versions: Vec<String>,
    argument: String,
    stack_snbt: String,
    /// `欄位 代碼`。
    warnings: Vec<String>,
}

fn path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden").join(name)
}

fn cases() -> Vec<Case> {
    serde_json::from_str(&std::fs::read_to_string(path("cases.json")).unwrap()).unwrap()
}

fn answer(case: &Case) -> Answer {
    let mut outputs: Vec<Output> = Vec::new();
    for info in &VERSIONS {
        let built = build_item(&case.item, info.version, &BuildOptions::default())
            .unwrap_or_else(|e| panic!("{} {}：{e:#?}", case.name, info.version));
        let warnings = built.warnings.iter().map(|w| format!("{} {}", w.field, w.code).trim_start().to_owned());
        let output = Output {
            versions: vec![info.version.into()],
            argument: built.argument,
            stack_snbt: built.stack_snbt,
            warnings: warnings.collect(),
        };
        let same = |o: &&mut Output| {
            (&o.argument, &o.stack_snbt, &o.warnings) == (&output.argument, &output.stack_snbt, &output.warnings)
        };
        match outputs.iter_mut().find(same) {
            Some(known) => known.versions.extend(output.versions),
            None => outputs.push(output),
        }
    }
    Answer { name: case.name.clone(), outputs }
}

#[test]
fn outputs_match_the_stored_answers() {
    let actual: Vec<Answer> = cases().iter().map(answer).collect();
    let file = path("answers.json");
    if std::env::var_os("ANVILKIT_BLESS").is_some() {
        std::fs::write(&file, serde_json::to_string_pretty(&actual).unwrap() + "\n").unwrap();
    }
    let expected: Vec<Answer> = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(actual.len(), expected.len());
    for (actual, expected) in actual.iter().zip(&expected) {
        assert_eq!(actual, expected, "{}", expected.name);
    }
}

/// 每個答案讀回來再編譯，結果都相同。
#[test]
fn stored_answers_round_trip() {
    let answers: Vec<Answer> = serde_json::from_str(&std::fs::read_to_string(path("answers.json")).unwrap()).unwrap();
    for answer in &answers {
        for output in &answer.outputs {
            for version in &output.versions {
                for source in [&output.argument, &output.stack_snbt] {
                    let parsed = parse_item(source, version).unwrap_or_else(|e| panic!("{version} {source}：{e:#?}"));
                    let built = build_item(&parsed.item, version, &BuildOptions::default()).unwrap();
                    assert_eq!(built.argument, output.argument, "{version} {}", answer.name);
                }
            }
        }
    }
}
