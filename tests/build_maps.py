"""把 fixtures/maps 的來源檔組成完整的世界存檔。"""

import json
import shutil
import zipfile
from pathlib import Path

import nbtlib
from nbtlib import Byte, Compound, Int, List, String

FIXTURES = Path(__file__).parent / "fixtures"
IDS = ["legacy_1_19_3", "json_1_21_4", "snbt_1_21_8", "modern_26_1"]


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
    for path in info["empty"]:
        _write(world / path, b"")
    _write(world / "session.lock", "☃".encode())
    (world / "generated").mkdir()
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
