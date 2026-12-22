"""組出最小的 1.21.8 測試地圖、跑完整流程，並用 nbtlib（不用受測程式）讀回匯出的結果。

所有文字都是自編的。
"""

import gzip
import os
import io
import json
import re
import sys
import zipfile
import zlib
from pathlib import Path

sys.dont_write_bytecode = True
REPO = Path(os.environ["ANVILL10N_REPO"])  # repo 的資料夾
sys.path.insert(0, str(REPO / "tests"))

import nbtlib  # noqa: E402
from build_maps import nbt_bytes, region_bytes, save_level  # noqa: E402
from nbtlib import Compound, Int, List, String  # noqa: E402

from anvill10n import records  # noqa: E402
from anvill10n.cli import main  # noqa: E402
from anvill10n.validate import REPORT  # noqa: E402

DATA_VERSION, VERSION = 4440, "1.21.8"
PACK_META = {4440: ("1.21.8", 81, 64), 3218: ("1.19.3", 10, 12), 3700: ("1.20.4", 26, 22), 4189: ("1.21.4", 61, 46)}


def build(
    parent: Path,
    *,
    blocks: list[str] = (),
    entities: list[str] = (),
    data: dict[str, object] | None = None,
    zipped: dict[str, object] | None = None,
    assets: dict[str, object] | None = None,
    nbt: dict[str, str] | None = None,
    version: int = DATA_VERSION,
) -> Path:
    """blocks、entities 是 SNBT；data 是資料包 gap 的內容、zipped 是壓縮的資料包 gapzip、assets 是資源包。

    值是 str（文字檔）、dict/list（JSON），或 bytes。nbt 是世界資料夾裡的 .dat（SNBT）。
    """
    name, data_format, resource_format = PACK_META[version]
    world = parent / "Gap Map"
    world.mkdir(parents=True)
    save_level(world / "level.dat", "Gap", version, name)
    dv = f"DataVersion:{version}"
    nbtlib.File({"": Compound({"data": Compound(), "DataVersion": Int(version)})}, gzipped=True)
    files: dict[str, bytes] = {"data/scoreboard.dat": pack_nbt(f"{{{dv},data:{{}}}}")}
    chunk = f"{{{dv},xPos:0,zPos:0,Status:\"minecraft:full\",sections:[],block_entities:[{','.join(blocks)}]}}"
    files["region/r.0.0.mca"] = region_bytes({0: zlib.compress(nbt_bytes(chunk))})
    chunk = f"{{{dv},Position:[I;0,0],Entities:[{','.join(entities)}]}}"
    files["entities/r.0.0.mca"] = region_bytes({0: zlib.compress(nbt_bytes(chunk))})
    for path, snbt in (nbt or {}).items():
        files[path] = pack_nbt(snbt)
    meta = {"pack": {"pack_format": data_format, "description": ""}}
    for path, value in {"pack.mcmeta": meta, **(data or {})}.items():
        files[f"datapacks/gap/{path}"] = encode(value)
    if zipped:
        files["datapacks/gapzip.zip"] = make_zip({"pack.mcmeta": meta, **zipped})
    if assets:
        meta = {"pack": {"pack_format": resource_format, "description": ""}}
        files["resources.zip"] = make_zip({"pack.mcmeta": meta, **assets})
    for path, content in files.items():
        (world / path).parent.mkdir(parents=True, exist_ok=True)
        (world / path).write_bytes(content)
    return world


def pack_nbt(snbt: str) -> bytes:
    return gzip.compress(nbt_bytes(snbt), mtime=0)


def encode(value) -> bytes:
    if isinstance(value, bytes):
        return value
    return (value if isinstance(value, str) else json.dumps(value, ensure_ascii=False, indent=1)).encode()


def make_zip(files: dict[str, object]) -> bytes:
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as pack:
        for name, value in files.items():
            pack.writestr(name, encode(value))
    return buffer.getvalue()


# ---------------------------------------------------------------- 流程


class Run:
    """一張地圖的完整流程；每一步都用命令列入口。"""

    def __init__(self, folder: Path, **content) -> None:
        self.folder = folder
        self.world = build(folder / "source", **content)
        self.workspace = folder / "ws/demo"
        assert main(["scan", str(self.world), "--name", "demo", "--workspaces", str(folder / "ws")]) == 0
        assert main(["extract", str(self.workspace)]) == 0
        self.extracted = records.load(self.workspace)

    def translate(self) -> "Run":
        assert main(["translate", str(self.workspace), "--engine", "fake"]) == 0
        return self

    def apply(self, *batches: int) -> "Run":
        for batch in batches or (1, 2, 3, 4):
            assert main(["apply", str(self.workspace), "--batch", str(batch)]) == 0
        return self

    def validate(self) -> int:
        """回傳結束代碼；報告在 report。"""
        code = main(["validate", str(self.workspace)])
        self.report = json.loads((self.workspace / REPORT).read_text(encoding="utf-8"))
        self.new_issues = [issue for issue in self.report["issues"] if not issue["existing"]]
        self.new_issues += self.report.get("notices", [])
        return code

    def export(self) -> dict[str, object]:
        """匯出後讀回：檔名 → 文字，或 NBT 轉成的 Python 值（region 是區塊的清單）。"""
        import shutil

        out = self.folder / "out"
        shutil.rmtree(out, ignore_errors=True)
        assert main(["export", str(self.workspace), "--out", str(out)]) == 0
        root = next(p.parent for p in out.rglob("level.dat")) if out.is_dir() else out
        return read_world(root)

    def records(self) -> list:
        return records.load(self.workspace)

    def complete(self) -> "Run":
        self.translate().apply()
        self.exit_code = self.validate()
        self.final = self.export()
        return self


# ---------------------------------------------------------------- 讀回結果


def read_world(root: Path) -> dict[str, object]:
    result = {}
    for path in sorted(root.rglob("*")):
        if path.is_file():
            _read(path.relative_to(root).as_posix(), path.read_bytes(), result)
    return result


def _read(name: str, content: bytes, result: dict) -> None:
    if name.endswith(".zip"):
        with zipfile.ZipFile(io.BytesIO(content)) as pack:
            for inner in pack.namelist():
                _read(f"{name}/{inner}", pack.read(inner), result)
    elif name.endswith(".mca"):
        result[name] = [_nbt(chunk) for chunk in _chunks(content)]
    elif name.endswith((".dat", ".nbt")):
        result[name] = _nbt(gzip.decompress(content))
    else:
        result[name] = content.decode("utf-8", "replace")


def _nbt(content: bytes):
    root = nbtlib.File.parse(io.BytesIO(content))
    return plain(root[""] if set(root) == {""} else root)


def plain(tag):
    if isinstance(tag, dict):
        return {str(key): plain(value) for key, value in tag.items()}
    if isinstance(tag, String):
        return str(tag)
    if isinstance(tag, List) or type(tag).__name__.endswith("Array"):
        return [plain(value) for value in tag]
    return tag.unpack() if hasattr(tag, "unpack") else tag


def _chunks(content: bytes):
    for index in range(1024):
        start = int.from_bytes(content[index * 4 : index * 4 + 3], "big") * 4096
        if start:
            size = int.from_bytes(content[start : start + 4], "big")
            yield zlib.decompress(content[start + 5 : start + 4 + size])


def dump(value) -> str:
    """整個檔案的內容，方便搜尋文字。"""
    return value if isinstance(value, str) else json.dumps(value, ensure_ascii=False, default=str)


def values(value, *names: str):
    """所有名稱為 names 的欄位值（忽略 minecraft: 開頭）。"""
    if isinstance(value, dict):
        for key, child in value.items():
            if key.removeprefix("minecraft:") in names:
                yield child
            yield from values(child, *names)
    elif isinstance(value, list):
        for child in value:
            yield from values(child, *names)


def command_value(command: str, name: str):
    """指令裡 name=… 或 name:… 的 SNBT 值。清單可以混合字串與物件，nbtlib 讀不了，所以自己解析。"""
    start = re.search(rf"\b{name}\"?\s*[=:]\s*", command).end()
    return _snbt(command, start)[0]


def _snbt(text: str, position: int):
    def skip(index):
        while text[index : index + 1].isspace():
            index += 1
        return index

    position = skip(position)
    first = text[position]
    if first in "\"'":
        result, index = "", position + 1
        while text[index] != first:
            index += text[index] == "\\"
            result += text[index]
            index += 1
        return result, index + 1
    if first in "[{":
        closing, items, index = {"[": "]", "{": "}"}[first], [], skip(position + 1)
        while text[index] != closing:
            key = None
            if first == "{":
                key, index = _snbt(text, index)
                index = skip(index)
                assert text[index] == ":"
                index += 1
            value, index = _snbt(text, index)
            items.append((key, value))
            index = skip(index)
            if text[index] == ",":
                index = skip(index + 1)
        return (dict(items) if first == "{" else [value for _, value in items]), index + 1
    word = re.compile(r"[\w.+\-]+").match(text, position)
    constants = {"true": 1, "false": 0, "1b": 1, "0b": 0}
    return constants.get(word[0], word[0]), word.end()


def same_in_game(component):
    """把文字元件化成標準形式：遊戲裡相等的元件，標準形式也相等。

    純字串等於 {text:…}；清單等於「第一個元素，其餘是它的 extra」；0b／false、1b／true 相同。
    """
    if isinstance(component, dict) and set(component) == {""}:
        component = component[""]  # NBT 的清單混合不同類型時，每一項多包一層 {"":…}
    if isinstance(component, str):
        return {"text": component}
    if isinstance(component, list):
        first, *rest = map(same_in_game, component)
        return {**first, "extra": [*first.get("extra", []), *rest]} if rest else first
    result = {}
    for key, value in component.items():
        if key == "extra":
            result[key] = [same_in_game(child) for child in value]
        elif key in ("italic", "bold", "underlined", "strikethrough", "obfuscated"):
            result[key] = bool(value)
        else:
            result[key] = value
    return result
