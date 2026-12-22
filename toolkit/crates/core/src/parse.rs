//! 指令 → 中介格式。由 T3 實作。

use crate::compile::unsupported;
use crate::data;
use crate::item::{ParseError, Parsed};

pub(crate) fn parse(_command: &str, version: &str) -> Result<Parsed, ParseError> {
    let message = match data::version_info(version) {
        None => unsupported(version),
        Some(_) => "還不能匯入指令（尚未實作）。".into(),
    };
    Err(ParseError { position: None, message })
}
