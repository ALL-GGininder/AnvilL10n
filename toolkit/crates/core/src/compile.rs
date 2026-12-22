//! 中介格式 → 指令。由 T1 實作。

use crate::data;
use crate::item::{BuildOptions, Built, FieldError, Item};

pub(crate) fn compile(_item: &Item, version: &str, _opts: &BuildOptions) -> Result<Built, Vec<FieldError>> {
    if data::version_info(version).is_none() {
        return Err(vec![FieldError { field: "version".into(), message: unsupported(version) }]);
    }
    Err(vec![FieldError {
        field: String::new(), message: "這個版本還不能產生指令（尚未實作）。".into()
    }])
}

/// 版本不支援時的說明，附上支援的版本。
pub(crate) fn unsupported(version: &str) -> String {
    let supported: Vec<_> = data::VERSIONS.iter().map(|v| v.version).collect();
    format!("不支援版本「{version}」。請改用：{}。", supported.join("、"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_version_lists_the_supported_ones() {
        let errors = compile(&Item::default(), "1.12.2", &BuildOptions::default()).unwrap_err();
        assert_eq!(errors[0].field, "version");
        assert!(errors[0].message.contains("1.20.5") && errors[0].message.contains("26.4.1"));
    }
}
