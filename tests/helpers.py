"""測試共用的工具。"""

import atexit
import hashlib
import io
import json
import shutil
import tempfile
import zipfile
from functools import cache
from pathlib import Path

import pytest
from build_maps import build

from anvill10n.common.files import long_path
from anvill10n.common.game import MinecraftNotFound
from anvill10n.extract import extract
from anvill10n.server import process as server
from anvill10n.translate import translate
from anvill10n.translate.engines import FakeEngine
from anvill10n.workspace import BUILD, BUILT, locate, read_build, records, scan


def contents(source: Path | bytes) -> list[tuple]:
    """列出每個檔案的名稱與 SHA-256；zip 依序比對內容成員，包括裡面的 zip。"""
    if isinstance(source, Path) and source.is_dir():
        source = long_path(source)  # 工作區裡的路徑可能超過 Windows 的 260 字
        paths = sorted(source.rglob("*"))
        items = [(p.relative_to(source).as_posix(), None if p.is_dir() else p.read_bytes()) for p in paths]
    else:
        with zipfile.ZipFile(io.BytesIO(source) if isinstance(source, bytes) else source) as file:
            items = [(info.filename, file.read(info)) for info in file.infolist()]
    result = []
    for name, data in items:
        if data and name.endswith(".zip") and zipfile.is_zipfile(io.BytesIO(data)):
            result.append((name, contents(data)))
        else:
            result.append((name, None if data is None else hashlib.sha256(data).hexdigest()))
    return result


def built(workspace: Path, stored: str) -> Path:
    """成品裡的檔案（map/…）；沒有改到的檔案是原圖那一份。"""
    return locate(workspace, stored, workspace / BUILT)


def product(workspace: Path) -> list[tuple]:
    """成品和原圖不同的檔案，以及說明；用來比較兩次的成品是否逐檔相同。"""
    return contents(workspace / BUILT) if (workspace / BUILT).exists() else []


def put_product(workspace: Path, files: dict[str, bytes]) -> None:
    """直接放入成品（存放的位置 → 內容）與它的說明，不經過 build。"""
    for stored, data in files.items():
        path = workspace / BUILT / stored
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
    info = {**read_build(workspace), "files": {stored: records.sha256(data) for stored, data in files.items()}}
    (workspace / BUILT / BUILD).write_text(json.dumps(info), encoding="utf-8")


def edit(workspace: Path, change) -> list[records.Record]:
    """像使用者直接編輯 strings.jsonl：change 修改紀錄並回傳真；回傳改過的紀錄。"""
    found = records.load(workspace)
    changed = [record for record in found if change(record)]
    records.save(workspace, found)
    return changed


def translated_workspace(map_id: str, tmp_path: Path, change=None) -> Path:
    """匯入、抽取並用假的引擎翻譯；change 可以先修改測試地圖。

    沒有修改的地圖只做一次，之後用複製的。
    """
    if change is None:
        shutil.copytree(_prepared(map_id), tmp_path, dirs_exist_ok=True)
        return tmp_path / "workspaces/demo"
    return _translate(map_id, tmp_path, change)


@cache
def _prepared(map_id: str) -> Path:
    folder = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
    atexit.register(folder.cleanup)
    _translate(map_id, Path(folder.name), lambda world: None)
    return Path(folder.name)


def _translate(map_id: str, folder: Path, change) -> Path:
    world = build(map_id, folder / "source")
    change(world)
    path = scan(world, folder / "workspaces", "demo").path
    extract(path)
    translate(path, FakeEngine(), None)
    return path


def edit_zip(path: Path, files: dict[str, bytes]) -> None:
    """重建 zip，只放指定的檔案。"""
    with zipfile.ZipFile(path, "w") as pack:
        for name, data in files.items():
            pack.writestr(name, data)


# ---------------------------------------------------------------- 真正的伺服器（標記 server 的測試）

VERSION_OF = {"legacy_1_17_1": "1.17.1", "legacy_1_19_3": "1.19.3", "json_1_21_4": "1.21.4", "snbt_1_21_8": "1.21.8"}
USER_EULA = Path(__file__).resolve().parent.parent / "server/eula.txt"


def use_real_server(monkeypatch, version: str) -> None:
    """使用者沒有同意 EULA，或沒有安裝這個版本時略過測試。"""
    monkeypatch.setattr(server, "EULA", USER_EULA)
    try:
        server.require_eula()
        server.server_command(version)
    except (server.EulaNotAccepted, MinecraftNotFound) as error:
        pytest.skip(str(error))


def generate_world(tmp_path: Path, map_id: str, commands: list[str] = (), properties: dict | None = None) -> Path:
    """讓伺服器產生新的世界並執行指令，再放進測試地圖的資料包。"""
    folder = tmp_path / "generate"
    folder.mkdir()
    with server.Server(folder, VERSION_OF[map_id], properties=properties) as running:
        if commands:
            running.ask("forceload add 0 0 15 15", "force loaded")
            for command in commands:
                running.send(command)
            running.ask("save-all flush", "Saved the game", 60)
    errors = [entry.text for entry in running.entries if entry.level == "ERROR" and "eula" not in entry.text]
    assert not errors, errors
    source = build(map_id, tmp_path / "source")
    world = tmp_path / "Real Map"
    shutil.copytree(folder / "world", world, ignore=shutil.ignore_patterns("session.lock"))
    shutil.copytree(source / "datapacks", world / "datapacks", dirs_exist_ok=True)
    return world
