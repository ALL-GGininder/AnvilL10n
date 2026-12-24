"""設定檔 anvill10n.toml，在執行指令的資料夾裡；沒有也能用，全部使用預設值。"""

import tomllib
from pathlib import Path

from anvill10n.common.errors import WorkspaceError

CONFIG = "anvill10n.toml"


def load_settings(section: str) -> dict:
    """設定檔裡的一節；沒有設定檔或沒有這一節時是空的。"""
    path = Path(CONFIG)
    if not path.is_file():
        return {}
    try:
        return tomllib.loads(path.read_text(encoding="utf-8-sig")).get(section, {})
    except (tomllib.TOMLDecodeError, UnicodeDecodeError) as error:
        raise WorkspaceError(f"設定檔 {CONFIG} 的格式不正確，請修正後再試：{error}") from error
