"""解析 JSON 格式的文字元件（1.21.4 以前的指令與 NBT，以及所有版本的 JSON 檔）。"""

import json

from anvill10n.textcomp.model import ComponentError, Raw


def loads(text: str):
    try:
        # strict=False：遊戲接受字串裡直接出現的換行與定位字元
        return json.loads(text, strict=False, parse_int=Raw, parse_float=Raw, parse_constant=_refuse)
    except (json.JSONDecodeError, RecursionError) as error:
        raise ComponentError(f"JSON 格式錯誤：{error}") from error


def _refuse(name: str):
    raise ComponentError(f"JSON 不允許 {name}")
