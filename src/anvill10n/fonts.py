"""判斷字型裡有沒有需要的字。"""

import json
import re
import zipfile
from collections.abc import Callable, Mapping
from functools import cache

from anvill10n.common.game import minecraft_dir
from anvill10n.profiles import RELEASES

_COMPLETE = {"default", "uniform", "include/unifont", "include/default"}  # 原版字型，內含或會接上 unifont
_SAMPLE = "的一是不了人我在有他"


@cache
def unifont() -> frozenset[int] | None:
    """遊戲內建中文字型（unifont）收錄的字；本機沒有遊戲時回傳 None。"""
    game = minecraft_dir()
    for release in reversed(RELEASES):
        try:
            manifest = json.loads((game / f"versions/{release.name}/{release.name}.json").read_text("utf-8"))
            index = json.loads((game / f"assets/indexes/{manifest['assetIndex']['id']}.json").read_text("utf-8"))
            digest = index["objects"]["minecraft/font/unifont.zip"]["hash"]
            with zipfile.ZipFile(game / "assets/objects" / digest[:2] / digest) as pack:
                [name] = [name for name in pack.namelist() if name.endswith(".hex")]
                lines = pack.read(name).decode("ascii").split()
            return frozenset(int(line.partition(":")[0], 16) for line in lines)
        except (OSError, KeyError, ValueError, zipfile.BadZipFile):
            continue
    return None


def missing_characters(text: str) -> str:
    """預設字型顯示不出來的字，會變成方塊。"""
    known = unifont()
    wanted = {character for character in text if ord(character) > 0x7F}
    if known is None:
        return "".join(sorted(character for character in wanted if ord(character) > 0xFFFF))
    return "".join(sorted(character for character in wanted if ord(character) not in known))


def has_chinese(font: str, files: Mapping[str, object], read: Callable[[str], str], depth: int = 0) -> bool | None:
    """自訂字型能不能顯示中文；無法判斷（例如 TTF 字型）時回傳 None。

    files 是資源包中有作用的檔案，鍵是 assets/quest/font/icons.json 這樣的路徑。
    """
    namespace, _, name = font.rpartition(":")
    namespace = namespace or "minecraft"
    if namespace == "minecraft" and name in _COMPLETE:
        return True
    path = f"assets/{namespace}/font/{name}.json"
    if path not in files or depth > 8:
        return False
    try:
        providers = json.loads(read(path).removeprefix("\ufeff"), strict=False)["providers"]
    except (ValueError, KeyError, TypeError):
        return False
    result: bool | None = False
    for provider in providers if isinstance(providers, list) else []:
        kind = provider.get("type", "").removeprefix("minecraft:") if isinstance(provider, dict) else ""
        if kind == "reference":
            inner = has_chinese(str(provider.get("id", "")), files, read, depth + 1)
        elif kind == "bitmap":
            characters = "".join(map(str, provider.get("chars", [])))
            inner = sum(character in characters for character in _SAMPLE) >= len(_SAMPLE) // 2
        else:
            inner = {"unihex": True, "ttf": None}.get(kind, False)
        if inner:
            return True
        if inner is None:
            result = None
    return result


def is_readable(text: str) -> bool:
    """自訂字型的文字看起來是不是真的英文；單一字母或符號多半是圖示。"""
    return re.search(r"[A-Za-z]{2,}", text) is not None
