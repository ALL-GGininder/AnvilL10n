"""內容很怪、或中途被打斷的地圖：不能整張失敗，也不能只改一邊。"""

import json
import os
import struct
import time
import zipfile
import zlib
from pathlib import Path

import pytest
from build_maps import region_bytes, save_level, zip_folder

from anvill10n.build.rebuild import build
from anvill10n.common.errors import WorkspaceError
from anvill10n.common.files import temporary_folders
from anvill10n.extract import extract
from anvill10n.extract.content import looks_like_text
from anvill10n.extract.syntax import open_value
from anvill10n.textcomp.markup import visible_text
from anvill10n.translate import table
from anvill10n.translate.progress import Progress
from anvill10n.workspace import build_lock, export, records, scan
from anvill10n.workspace.layout import EXPORTING

FORMATS = {"1.21.4": (4189, 61), "1.21.8": (4440, 81)}


def make(folder: Path, lines=(), version="1.21.8", files=None, chunks=None) -> Path:
    """自編的小地圖；lines 是一個函式的內容。"""
    data_version, pack_format = FORMATS[version]
    world = folder / "My World"
    world.mkdir(parents=True)
    save_level(world / "level.dat", "Test Map", data_version, version)
    pack = {"pack": {"pack_format": pack_format, "description": "Test pack words"}}
    content = {
        "datapacks/p/pack.mcmeta": json.dumps(pack).encode(),
        "datapacks/p/data/t/function/a.mcfunction": "\n".join(lines).encode() + b"\n",
        **(files or {}),
    }
    if chunks:
        content["region/r.0.0.mca"] = region_bytes({number: zlib.compress(data) for number, data in chunks.items()})
    for name, data in content.items():
        (world / name).parent.mkdir(parents=True, exist_ok=True)
        (world / name).write_bytes(data)
    return world


def imported(folder: Path, source: Path, **options) -> Path:
    return scan(source, folder / "ws", "demo", prepare=extract, **options).path


def translate(path: Path, text: str) -> None:
    progress = Progress(path)
    for entry in list(progress.entries()):
        if entry.main.status == records.PENDING:
            progress.decide(entry.main, text)
    progress.lock_terms()
    progress.save()


def field(kind: int, name: str, body: bytes) -> bytes:
    return bytes([kind]) + struct.pack(">H", len(name)) + name.encode() + body


def string(name: str, value: bytes) -> bytes:
    return field(8, name, struct.pack(">H", len(value)) + value)


def chunk(*fields: bytes) -> bytes:
    return b"\x0a\0\0" + field(3, "DataVersion", struct.pack(">i", 4440)) + b"".join(fields) + b"\0"


def chest(*more: bytes) -> bytes:
    body = string("id", b"minecraft:chest") + string("CustomName", b"Old Supply Box") + b"".join(more)
    return chunk(field(9, "block_entities", b"\x0a" + struct.pack(">i", 1) + body + b"\0"))


# ---------------------------------------------------------------- 機關兩邊要一致


@pytest.mark.parametrize(
    ("version", "lines"),
    [
        ("1.21.8", ['give @p emerald[custom_name={translate:"gem"}]', 'give @p diamond[custom_name="gem"]',
                    'execute if items entity @p weapon *[custom_name={translate:"gem"}] run kill @s']),
        ("1.21.8", ['summon pig ~ ~ ~ {CustomName:{translate:"TNT"}}', 'summon cow ~ ~ ~ {CustomName:"TNT"}', "kill @e[type=pig,name=TNT]"]),
        ("1.21.4", ["summon pig ~ ~ ~ {CustomName:'{\"translate\":\"TNT\"}'}", "summon cow ~ ~ ~ {CustomName:'\"TNT\"'}", "kill @e[type=pig,name=TNT]"]),
        ("1.21.8", ['summon pig ~ ~ ~ {CustomName:"Up\\\\Down Pig"}', 'kill @e[type=pig,name="Up\\\\Down Pig"]']),
    ],
)  # fmt: skip
def test_names_that_cannot_change_on_both_sides_stay_english(tmp_path, version, lines):
    path = imported(tmp_path, make(tmp_path, lines, version))
    translate(path, "寶石")
    result = build(path)
    assert len(result.kept_english) == 1
    assert list((path / "built").rglob("a.mcfunction")) == []


def test_literal_keys_still_change_together(tmp_path):
    lines = ['give @p emerald[custom_name={translate:"Gem"}]', 'execute if items entity @p weapon *[custom_name={translate:"Gem"}] run kill @s']
    path = imported(tmp_path, make(tmp_path, lines))
    translate(path, "寶石")
    assert build(path).kept_english == []
    [file] = (path / "built").rglob("a.mcfunction")
    assert file.read_text(encoding="utf-8").count('{translate:"寶石"}') == 2


# ---------------------------------------------------------------- 半個表情符號


def test_half_an_emoji_does_not_stop_the_map(tmp_path):
    lines = [r'give @p stone[custom_name="Key \ud83d half"]', r'execute if items entity @p weapon *[custom_name="Other \ud83d"] run kill @s']
    lock = field(10, "lock", field(10, "components", string("minecraft:custom_name", b"Key \xed\xa0\xbd") + b"\0") + b"\0")
    path = imported(tmp_path, make(tmp_path, lines, chunks={0: chest(lock)}))
    translate(path, "鑰匙")
    assert Progress(path).stage() == "done"
    assert build(path).report.new_issues == []
    for name in ("l10n/graph.json", "l10n/glossary.json"):
        (path / name).read_text(encoding="utf-8")


# ---------------------------------------------------------------- 型別不對的 NBT


@pytest.mark.parametrize(
    "bad",
    [
        chunk(field(7, "block_entities", struct.pack(">i", 1) + b"a")),
        chunk(field(8, "entities", struct.pack(">H", 1) + b"a")),
        chest(field(3, "Pos", struct.pack(">i", 5))),
        chest(field(8, "Pos", struct.pack(">H", 1) + b"a")),
    ],
)
def test_wrong_types_only_skip_that_place(tmp_path, bad):
    path = imported(tmp_path, make(tmp_path, chunks={0: bad, 1: chest()}))
    names = [record for record in records.load(path) if record.raw_text_joined == "Old Supply Box"]
    assert names and names[-1].status == records.PENDING


@pytest.mark.parametrize("key", ["Objectives", "Teams", "PlayerScores", "DisplaySlots"])
def test_wrong_types_in_the_scoreboard(tmp_path, key):
    import gzip

    data = b"\x0a\0\0" + field(10, "data", field(3, key, struct.pack(">i", 5)) + b"\0") + b"\0"
    path = imported(tmp_path, make(tmp_path, ["say hello there friend"], files={"data/scoreboard.dat": gzip.compress(data)}))
    assert any(record.raw_text_joined == "hello there friend" for record in records.load(path))


# ---------------------------------------------------------------- 檔名與速度


def test_wrong_file_names_in_a_zip_are_explained(tmp_path):
    archive = tmp_path / "map.zip"
    zip_folder(make(tmp_path, ["say hello there you"], files={"é.txt": b"x"}), archive)
    archive.write_bytes(archive.read_bytes().replace("é.txt".encode(), b"\xff\xfe.txt"))
    with pytest.raises(WorkspaceError, match="檔名的編碼不正確"):
        imported(tmp_path, archive)


def test_a_resource_pack_with_wrong_names_is_kept_as_it_is(tmp_path):
    archive = tmp_path / "pack.zip"
    with zipfile.ZipFile(archive, "w") as file:
        file.writestr("pack.mcmeta", json.dumps({"pack": {"pack_format": 64, "description": "Pack words"}}))
        file.writestr("é.txt", "x")
    broken = archive.read_bytes().replace("é.txt".encode(), b"\xff\xfe.txt")
    path = imported(tmp_path, make(tmp_path, ["say hello there you"], files={"resources.zip": broken}))
    translate(path, "你好")
    build(path)
    assert (export(path, tmp_path / "out") / "resources.zip").read_bytes() == broken


def test_long_punctuation_is_read_quickly():
    started = time.perf_counter()
    assert not looks_like_text("a" + "-" * 60_000 + "1 b")
    marked = open_value("component", "\\\\" * 60_000 + "<1> words", "snbt").units()[0].markup
    assert visible_text(marked) == "\\\\" * 60_000 + "<1> words"
    assert time.perf_counter() - started < 1
    for text, shown in (("well-known fact's", True), ("'Hello,' (world)--", True), ("a-1 b-2", False), ("x y", False), ("Don’t stop!", True)):
        assert looks_like_text(text) is shown


# ---------------------------------------------------------------- 損壞的計數器


@pytest.mark.parametrize("damaged", [b"", b"\0", b"abc"])
def test_a_damaged_counter_is_replaced(tmp_path, damaged):
    path = imported(tmp_path, make(tmp_path, ["say hello there friend"]))
    (path / records.REVISION).write_bytes(damaged)
    before = records.revision(path)
    assert before == records.revision(path) > 0
    translate(path, "你好")
    assert records.revision(path) > before


# ---------------------------------------------------------------- 匯出


def test_map_and_pack_with_the_same_name_are_both_exported(tmp_path):
    source, pack = tmp_path / "a/Quest.zip", tmp_path / "b/Quest.zip"
    for place in (source, pack):
        place.parent.mkdir()
    zip_folder(make(tmp_path, ["say hello there you"]), source)
    with zipfile.ZipFile(pack, "w") as file:
        file.writestr("pack.mcmeta", json.dumps({"pack": {"pack_format": 64, "description": "Pack words"}}))
    path = imported(tmp_path, source, resource_packs=[pack])
    translate(path, "你好")
    build(path)
    out = tmp_path / "out/Quest.zip"
    export(path, out)
    assert sorted(item.name for item in out.parent.iterdir()) == ["Quest-資源包.zip", "Quest.zip"]
    with zipfile.ZipFile(out) as file:
        assert any(name.endswith("level.dat") for name in file.namelist())


@pytest.fixture
def ready(tmp_path) -> Path:
    path = imported(tmp_path, make(tmp_path, ["say hello there you"]))
    translate(path, "你好")
    build(path)
    (tmp_path / "desk").mkdir()
    return path


def test_closing_during_an_export_leaves_nothing(ready, tmp_path):
    with pytest.raises(WorkspaceError, match="沒有匯出"):
        export(ready, tmp_path / "desk/map", cancelled=lambda: True)
    assert list((tmp_path / "desk").iterdir()) == [] and not (ready / EXPORTING).exists()


def test_leftovers_of_a_killed_export_are_removed_next_time(ready, tmp_path):
    left, mine = tmp_path / "desk/.tmp-0123456789ab", tmp_path / "desk/mine"
    for folder in (left, mine):
        folder.mkdir()
        (folder / "file").write_bytes(b"x")
    # 記錄被改成別的資料夾時不能刪
    for folder, stays in ((mine, True), (left, False)):
        (ready / EXPORTING).write_text(json.dumps({"folder": str(folder)}), encoding="utf-8")
        with build_lock(ready):
            pass
        assert folder.exists() is stays and not (ready / EXPORTING).exists()
    export(ready, tmp_path / "desk/map")
    assert sorted(item.name for item in (tmp_path / "desk").iterdir()) == ["map", "mine"]


def test_tables_that_cannot_be_written_say_why(ready, tmp_path, monkeypatch):
    file = tmp_path / "desk/a.xlsx"
    file.write_bytes(b"x")
    file.chmod(0o444)
    try:
        with pytest.raises(WorkspaceError, match="唯讀"):
            table.export_table(Progress(ready), file)
    finally:
        file.chmod(0o666)

    def refuse(*_):
        raise PermissionError(13, "Permission denied", os.fspath(file))

    monkeypatch.setattr(table, "write_atomic", refuse)
    with pytest.raises(WorkspaceError, match="不能寫入這個資料夾"):
        table.export_table(Progress(ready), file)


def test_temporary_folders_are_recognised_by_name(tmp_path):
    for name in (".tmp-0123456789ab", ".tmp-xyz", "tmp-0123456789ab"):
        (tmp_path / name).mkdir()
    assert [path.name for path in temporary_folders(tmp_path)] == [".tmp-0123456789ab"]
