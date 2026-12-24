"""模組翻譯的成品：一個資源包，只放翻好的鍵。

模組自己附的繁中、社群資源包有的、還沒翻的都不放，也不放英文原文；遊戲會逐鍵合併。
同樣的譯文做兩次，內容逐位元組相同。
"""

import json
import os
import zipfile
from collections.abc import Iterable
from dataclasses import dataclass
from pathlib import Path

from anvill10n.common.errors import WorkspaceError, explained
from anvill10n.profiles import Release
from anvill10n.textcomp.markup import visible_text
from anvill10n.workspace import records
from anvill10n.workspace.records import MOD_KINDS, Record

NEW_FORMAT = 4554  # 1.21.9 起，pack.mcmeta 改用 min_format 與 max_format
README = "說明.txt"
_TIME = (1980, 1, 1, 0, 0, 0)  # zip 能寫的最早時間；固定下來，內容才會每次相同


@dataclass(frozen=True)
class Packed:
    path: Path
    mods: int
    entries: int
    untranslated: int


def pack_meta(release: Release) -> dict:
    """遊戲會判定相容的寫法（docs/spikes.md，P4-U5.0）。

    1.21.9 起不能再寫 supported_formats，也不能只寫 pack_format，否則會說不相容。
    """
    major = release.resource_format[0]
    pack = {"pack_format": major, "description": "模組的繁體中文翻譯（AnvilKit）"}
    if release.data_version >= NEW_FORMAT:
        pack |= {"min_format": major, "max_format": major}
    return {"pack": pack}


def contents(found: Iterable[Record], release: Release, name: str, names: dict[str, str]) -> tuple[dict[str, bytes], int]:
    """資源包裡的檔案，以及放了幾筆。names 是命名空間 → 模組名稱。"""
    languages: dict[str, dict[str, str]] = {}
    count = 0
    for record in found:
        if record.kind in MOD_KINDS and record.status == records.TRANSLATED:
            count += 1
            for space in record.anchor["spaces"]:
                languages.setdefault(space, {})[record.anchor["key"]] = visible_text(record.translation)
    lines = [
        f"{name}：模組的繁體中文翻譯", "",
        f"遊戲版本：Minecraft Java 版 {release.name}", f"共 {len(languages)} 個模組、{count} 筆文字", "",
        "怎麼用：放進遊戲的 resourcepacks 資料夾，在「選項 → 資源包」啟用，語言選「繁體中文（台灣）」。",
        "沒有翻譯的文字會顯示英文；模組自己附的繁體中文不受影響。", "",
        "公開分享之前，請先看每個模組的授權，或取得作者同意。", "",
        *(f"{names.get(space, space)}（{space}）：{len(texts)} 筆" for space, texts in sorted(languages.items())), "",
    ]  # fmt: skip
    files = {
        "pack.mcmeta": json.dumps(pack_meta(release), ensure_ascii=False, indent=2).encode() + b"\n",
        README: "\r\n".join(lines).encode("utf-8-sig"),
    }
    for space, texts in sorted(languages.items()):
        # 遊戲讀 JSON 時，半個表情符號要寫成 \uXXXX
        files[f"assets/{space}/lang/zh_tw.json"] = records.json_file(dict(sorted(texts.items())))
    return files, count


def write_pack(target: Path, files: dict[str, bytes], *, replace: bool) -> None:
    """先寫在旁邊再換上去；換不上去時，原來的檔案不變。"""
    if not target.is_absolute() or target.suffix.lower() != ".zip":
        raise WorkspaceError(f"資源包的位置要是完整路徑，檔名結尾是 .zip：{target}")
    if target.exists() and (not replace or not target.is_file()):
        raise WorkspaceError(f"這個位置已經有東西，請換一個檔名：{target}")
    if not target.parent.is_dir():
        raise WorkspaceError(f"找不到資料夾：{target.parent}")
    draft = target.with_name(f"{target.name}.{os.getpid()}.tmp")
    try:
        with explained("資源包沒有寫入，原來的檔案沒有改變。遊戲正在使用它的話，請先在遊戲裡停用再試一次"):
            with zipfile.ZipFile(draft, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
                for name, data in files.items():
                    info = zipfile.ZipInfo(name, _TIME)
                    info.compress_type, info.external_attr, info.create_system = zipfile.ZIP_DEFLATED, 0o644 << 16, 0
                    archive.writestr(info, data)
            os.replace(draft, target)
    finally:
        draft.unlink(missing_ok=True)


def build_pack(found: Iterable[Record], release: Release, name: str, names: dict[str, str], target: Path, *, replace: bool = False) -> Packed:
    found = list(found)
    files, count = contents(found, release, name, names)
    if count == 0:
        raise WorkspaceError("還沒有翻好的文字，所以沒有建立資源包。請先翻譯幾筆再試")
    write_pack(target, files, replace=replace)
    waiting = sum(record.kind in MOD_KINDS and record.status == records.PENDING for record in found)
    return Packed(target, len(files) - 2, count, waiting)
