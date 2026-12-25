"""找出資料包與資源包，以及在這個遊戲版本實際有作用的檔案。"""

import re
from collections.abc import Mapping
from dataclasses import dataclass, field

from anvill10n.extract.jsonfile import Node, parse
from anvill10n.profiles import Profile, Release
from anvill10n.textcomp import ComponentError
from anvill10n.textcomp.model import Raw

ANY_MINOR = 1 << 30
OVERLAY_FORMAT = 18  # 1.20.2 起才支援 overlay


@dataclass
class Pack:
    prefix: str  # 邏輯路徑的開頭，以 / 結尾
    is_data: bool
    files: dict[str, str] = field(default_factory=dict)  # 套用 overlay 後的路徑 → 邏輯路徑
    ignored: list[str] = field(default_factory=list)  # 其他版本專用、或被 overlay 蓋掉的檔案


def find_packs(texts: Mapping[str, object], profile: Profile, release: Release, read) -> list[Pack]:
    """texts 的鍵是地圖中所有檔案的邏輯路徑；read 讀取其中一個檔案的文字。"""
    prefixes = {}
    for name in texts:
        if match := re.match(r"(datapacks/[^/]+/)pack\.mcmeta$", name):
            prefixes[match[1]] = True
        elif match := re.match(r"(@packs/[^/]+/)pack\.mcmeta$", name):
            prefixes[match[1]] = False
        elif name.lower() == f"{profile.resource_pack}/pack.mcmeta" and name.endswith("/pack.mcmeta"):
            prefixes[name.removesuffix("pack.mcmeta")] = False  # Windows 上大小寫不同，遊戲一樣找得到

    packs = []
    for prefix, is_data in sorted(prefixes.items()):
        pack = Pack(prefix, is_data)
        try:
            meta = parse(read(f"{prefix}pack.mcmeta").removeprefix("\ufeff"))
        except (ComponentError, UnicodeDecodeError):
            meta = None  # 內容錯誤由抽取 pack.mcmeta 時記錄
        version = release.data_format if is_data else release.resource_format
        overlays = _overlays(meta, version) if meta and release.data_format[0] >= OVERLAY_FORMAT else {}
        roots = ["", *(f"{name}/" for name, active in overlays.items() if active)]
        inside = [name.removeprefix(prefix) for name in texts if name.startswith(prefix)]
        for root in roots:  # 後面的 overlay 優先
            for name in inside:
                if name.startswith(root):
                    pack.files[name.removeprefix(root)] = prefix + name
        active = set(pack.files.values())
        folders = tuple(f"{name}/" for name in overlays)
        for name in list(pack.files):  # overlay 資料夾本身不是內容
            if folders and name.startswith(folders):
                del pack.files[name]
        effective = set(pack.files.values())
        pack.ignored = sorted((active | {prefix + name for name in inside}) - effective)
        packs.append(pack)
    return packs


def _overlays(meta: Node, version: tuple[int, int]) -> dict[str, bool]:
    """overlay 的資料夾名稱 → 是否適用於這個版本，依套用順序排列。"""
    entries = meta.get("overlays", "entries")
    found = {}
    for entry in entries.value if entries and isinstance(entries.value, list) else []:
        directory = entry.get("directory")
        if directory is None or not isinstance(directory.value, str):
            continue
        low, high = _formats(entry.plain())
        found[directory.value] = low <= version <= high
    return found


def _formats(entry: dict) -> tuple[tuple[int, int], tuple[int, int]]:
    never = (1, 0), (0, 0)
    if "min_format" in entry or "max_format" in entry:
        low, high = _version(entry.get("min_format"), 0), _version(entry.get("max_format"), ANY_MINOR)
        return (low, high) if low and high else never
    formats = entry.get("formats")
    if isinstance(formats, dict):
        formats = [formats.get("min_inclusive"), formats.get("max_inclusive")]
    elif not isinstance(formats, list):
        formats = [formats, formats]
    if len(formats) != 2:
        return never
    low, high = _version(formats[0], 0), _version(formats[1], ANY_MINOR)
    return (low, high) if low and high else never


def _version(value, minor: int) -> tuple[int, int] | None:
    numbers = value if isinstance(value, list) else [value]
    if not 1 <= len(numbers) <= 2:
        return None
    if not all(isinstance(number, Raw) and number.text.isdigit() for number in numbers):
        return None
    major, *rest = (int(number.text) for number in numbers)
    return major, rest[0] if rest else minor
