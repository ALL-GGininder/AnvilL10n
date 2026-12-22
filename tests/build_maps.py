"""把 fixtures/maps 的來源檔組成完整的世界存檔。"""

import gzip
import io
import json
import shutil
import struct
import zipfile
import zlib
from pathlib import Path

import nbtlib
from nbtlib import Byte, Compound, Int, List, String

FIXTURES = Path(__file__).parent / "fixtures"
NEWLINE = "\u2424"
IDS = ["legacy_1_17_1", "legacy_1_19_3", "json_1_21_4", "snbt_1_21_8", "modern_26_1"]


def description(map_id: str) -> dict:
    return json.loads((FIXTURES / "maps" / map_id / "map.json").read_text(encoding="utf-8"))


def expected(map_id: str) -> list[dict]:
    return json.loads((FIXTURES / "expected" / f"{map_id}.json").read_text(encoding="utf-8"))


def build(map_id: str, parent: Path) -> Path:
    """在 parent 裡建立世界資料夾並回傳它的位置。"""
    info = description(map_id)
    world = parent / info["folder"]
    world.mkdir(parents=True)
    _copy(FIXTURES / "maps" / map_id / "world", world)
    save_level(world / "level.dat", info["level_name"], info["data_version"], info["version"])
    _save(world / info["scoreboard"], {"data": Compound(), "DataVersion": Int(info["data_version"])})
    _write(world / info["region"], bytes(8192))  # 沒有任何區塊的 region 檔
    content = FIXTURES / "maps" / map_id / "world.json"
    for path, value in json.loads(content.read_text(encoding="utf-8")).items():
        if path.endswith(".mca"):
            chunks = {int(index): zlib.compress(nbt_bytes("\n".join(snbt))) for index, snbt in value.items()}
            _write(world / path, region_bytes(chunks))
        else:
            _write(world / path, gzip.compress(nbt_bytes("\n".join(value)), mtime=0))
    for path in info["empty"]:
        _write(world / path, b"")
    _write(world / "session.lock", "☃".encode())
    (world / "stats").mkdir()  # 空資料夾也要能原樣匯出
    return world


def zip_folder(folder: Path, out: Path, prefix: str = "") -> Path:
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as file:
        for path in sorted(folder.rglob("*")):
            name = prefix + path.relative_to(folder).as_posix()
            file.write(path, name + "/" if path.is_dir() else name)
    return out


def save_level(path: Path, name: str, data_version: int | None, version: str = "") -> None:
    data = Compound(
        LevelName=String(name),
        Version=Compound(Id=Int(data_version or 0), Name=String(version), Snapshot=Byte(0)),
        DataPacks=Compound(Enabled=List[String](["vanilla", "file/quest.zip"]), Disabled=List[String]([])),
    )
    if data_version is not None:
        data["DataVersion"] = Int(data_version)
    _save(path, {"Data": data})


def nbt_bytes(snbt: str) -> bytes:
    """SNBT → NBT；使用 nbtlib，不使用要測試的程式。"""
    buffer = io.BytesIO()
    tag = nbtlib.parse_nbt(snbt.replace("\\n", NEWLINE))  # nbtlib 不認得 \\n
    nbtlib.File({"": _with_newlines(tag)}).write(buffer)
    return buffer.getvalue()


def _with_newlines(tag):
    if isinstance(tag, String):
        return String(tag.replace(NEWLINE, "\n"))
    if isinstance(tag, Compound):
        return Compound({key: _with_newlines(value) for key, value in tag.items()})
    return type(tag)(map(_with_newlines, tag)) if isinstance(tag, List) else tag


def region_bytes(chunks: dict[int, bytes], compression: int = 2) -> bytes:
    """組成 region 檔；chunks 是區塊編號 → 已壓縮的內容。"""
    locations, body = bytearray(8192), b""
    for index, packed in chunks.items():
        record = struct.pack(">IB", len(packed) + 1, compression) + packed
        sectors = -(-len(record) // 4096)
        locations[index * 4 : index * 4 + 4] = (2 + len(body) // 4096 << 8 | sectors).to_bytes(4, "big")
        body += record + bytes(sectors * 4096 - len(record))
    return bytes(locations) + body


def _save(path: Path, content: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    nbtlib.File({"": Compound(content)}, gzipped=True).save(path)


def _write(path: Path, data: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)


def _copy(source: Path, target: Path) -> None:
    for path in source.iterdir():
        if path.is_dir() and path.suffix == ".zip":
            target.mkdir(parents=True, exist_ok=True)
            zip_folder(path, target / path.name)
        elif path.is_dir():
            _copy(path, target / path.name)
        else:
            target.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(path, target / path.name)
