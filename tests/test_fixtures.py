"""檢查手寫的測試地圖與 expected 沒有寫錯。不使用抽取器。"""

import json
import re

import pytest
from beet import Function
from build_maps import FIXTURES, IDS, description, expected
from mecha import DiagnosticError, Mecha

STATUSES = {"pending", "skip", "manual", "unparsed", "logic_bound"}
DISPLAY = re.compile(r"\b(tellraw|title @\S+ (title|subtitle|actionbar)|say|bossbar (add|set \S+ name))\b")


def source(map_id: str, file: str) -> str:
    return (FIXTURES / "maps" / map_id / "world" / file).read_bytes().decode("utf-8")


def commands(text: str) -> dict[int, str]:
    """行號 → 指令；續行合併到第一行。"""
    found, start = {}, None
    for number, line in enumerate(text.splitlines(), 1):
        if start is None:
            start, found[number] = number, line
        else:
            found[start] += "\n" + line
        if not line.endswith("\\"):
            start = None
    return {number: line for number, line in found.items() if line and not line.startswith("#")}


@pytest.mark.parametrize("map_id", IDS)
def test_expected_matches_the_source(map_id):
    for record in expected(map_id):
        assert record["status"] in STATUSES, record
        assert ("reason" in record) == (record["status"] != "pending"), record
        assert record["since"] in ("M3", "M8", "M10", "M11", "M15"), record
        if "at" in record:
            assert record["at"] and "line" not in record, record
            continue
        text = source(map_id, record["file"])
        line = text.splitlines()[record["line"] - 1]
        if record["file"].endswith(".mcfunction"):
            line = commands(text)[record["line"]]
        line = re.sub(r"\\u([0-9a-f]{4})", lambda match: chr(int(match[1], 16)), line)
        for word in re.findall(r"\w+", re.sub(r"\{\w+\}", " ", record["text"])):
            assert word in line, (record, word)
        if record["kind"] == "lang":
            assert json.loads(text)[record["key"]] == record["text"]


@pytest.mark.parametrize("map_id", IDS)
def test_every_visible_string_is_listed(map_id):
    listed = {(record["file"], record.get("line")) for record in expected(map_id)}
    keys = {(record["file"], record.get("key")) for record in expected(map_id)}
    world = FIXTURES / "maps" / map_id / "world"
    for path in (path for path in world.rglob("*") if path.is_file()):
        file = path.relative_to(world).as_posix()
        text = source(map_id, file)
        if path.suffix == ".mcfunction":
            for number, line in commands(text).items():
                if DISPLAY.search(line):
                    assert (file, number) in listed, (file, number, line)
        elif "/lang/" in file:
            assert {(file, key) for key in json.loads(text)} <= keys
        elif path.name == "pack.mcmeta":
            assert file in {name for name, _ in listed}


@pytest.mark.parametrize("map_id", IDS)
def test_commands_are_valid_for_the_version(map_id):
    unparsed = {(r["file"], r.get("line")) for r in expected(map_id) if r["status"] == "unparsed"}
    mecha = Mecha(version=description(map_id)["version"])
    world = FIXTURES / "maps" / map_id / "world"
    for path in world.rglob("*.mcfunction"):
        file = path.relative_to(world).as_posix()
        for number, line in commands(source(map_id, file)).items():
            if (file, number) in unparsed:
                with pytest.raises(DiagnosticError):
                    mecha.parse(Function(line))
            else:
                mecha.parse(Function(line))
