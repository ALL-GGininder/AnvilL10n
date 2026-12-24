import json
import re
from pathlib import Path

import pytest
from build_maps import IDS
from helpers import built, contents, edit_zip, product, translated_workspace

from anvill10n import records
from anvill10n.build import build as rebuild
from anvill10n.common.errors import WorkspaceError
from anvill10n.common.files import remove_tree
from anvill10n.engines import FakeEngine
from anvill10n.patch import DOES_NOT_FIT
from anvill10n.translate import translate
from anvill10n.workspace import export, map_files, read_original

META = b'{"pack":{"pack_format":64,"description":"Pack"}}'
LANG = "map/resources.zip/assets/quest/lang/zh_tw.json"


def read(path: Path, name: str) -> str:
    return built(path, name).read_bytes().decode("utf-8")


# ---------------------------------------------------------------- 只動該動的地方


@pytest.mark.parametrize("map_id", IDS)
def test_only_the_translated_fragments_change(map_id, tmp_path):
    path = translated_workspace(map_id, tmp_path)
    files = map_files(path)
    found = records.load(path)
    rebuild(path, [1, 2])
    for file in {r.file for r in found if r.source_type != "lang" and r.span}:
        before, after = read_original(path, files[file]).decode(), read(path, files[file])
        spans = sorted({tuple(r.span) for r in found if r.file == file and r.status == "translated"})
        position = 0
        for index, (start, end) in enumerate(spans):  # 片段之間的內容要一字不差，依序出現
            gap = before[position:start]
            assert after.startswith(gap)
            after = after[len(gap) :]
            tail = before[end : spans[index + 1][0] if index + 1 < len(spans) else None]
            after = after[after.index(tail) if tail else len(after) :]
            position = end
        assert after == before[position:]


@pytest.mark.parametrize("map_id", IDS)
def test_everything_else_in_the_map_is_untouched(map_id, tmp_path):
    path = translated_workspace(map_id, tmp_path)
    result = rebuild(path, [1, 2])
    [source] = (tmp_path / "source").iterdir()
    before, after = dict(contents(source)), dict(contents(export(path)))
    unpacked = {name for name, _ in product(path)} - {"build.json"}
    assert {name for name in unpacked if (path / "built" / name).is_file()} == set(result.files)
    changed = {name for name in after if before.get(name) != after[name]}
    assert changed == {re.sub(r"^map/|(?<=\.zip)/.*", "", name) for name in result.files}
    assert all(name.endswith((".mcfunction", ".mcmeta", "/zh_tw.json")) or "/data/" in name for name in result.files)


def test_batches_are_chosen_each_time(tmp_path):
    """每次都從原圖重建，只包含選擇的批次；沒選的恢復原文。"""
    path = translated_workspace("snbt_1_21_8", tmp_path)
    first = rebuild(path, [1])
    assert all(name.endswith(("zh_tw.json", "pack.mcmeta")) for name in first.files)
    second = rebuild(path, [2])
    assert all("/data/" in name and "datapacks/" in name for name in second.files)
    assert (first.written, second.written, first.failed, second.failed) == (7, 31, [], [])
    both = rebuild(path, [2, 1])
    assert set(both.files) == {*first.files, *second.files} and both.written == 38
    assert {r.status for r in records.load(path) if r.span} == {"translated", "skip", "manual", "unparsed", "logic_bound"}
    with pytest.raises(WorkspaceError, match="沒有第 9 批"):
        rebuild(path, [9])


def test_building_again_gives_the_same_files(tmp_path):
    path = translated_workspace("snbt_1_21_8", tmp_path)
    rebuild(path)
    before = product(path)
    remove_tree(path / "built")
    rebuild(path)
    assert product(path) == before


def test_later_translations_are_added_to_the_same_file(tmp_path):
    path = translated_workspace("snbt_1_21_8", tmp_path)
    found = records.load(path)
    late = next(r for r in found if r.raw_text_joined == "Chapter One")
    late.status, late.translation = records.PENDING, None
    records.save(path, found)
    rebuild(path, [2])
    intro = "map/datapacks/quest.zip/data/quest/function/intro.mcfunction"
    assert '"Chapter One"' in read(path, intro)
    translate(path, FakeEngine(), None)
    rebuild(path, [2])
    text = read(path, intro)
    assert "Chapter One" not in text and "The Lost Lantern" not in text


def test_fragments_keep_styles_events_and_line_endings(tmp_path):
    path = translated_workspace("snbt_1_21_8", tmp_path)
    found = records.load(path)
    for record in found:
        if record.raw_text_joined == "Click here to help her.":
            record.translation = "點<1>這裡</1>幫她。"
    records.save(path, found)
    rebuild(path, [2])
    line = read(path, "map/datapacks/quest.zip/data/quest/function/intro.mcfunction").split("\n")[5]
    assert '"點",{"text":"這裡","color":"green","click_event":{"action":"run_command","command":"trigger quest.step"}' in line
    notes = built(path, "map/datapacks/extras/data/extras/function/notes.mcfunction").read_bytes()
    assert notes.count(b"\r\n") == notes.count(b"\n") == 3


def test_a_result_that_cannot_be_parsed_keeps_the_original(tmp_path):
    path = translated_workspace("snbt_1_21_8", tmp_path)
    found = records.load(path)
    for record in found:
        if record.raw_text_joined == "The door opens":
            record.translation = "門\n開了"  # say 不能換行
        if record.raw_text_joined == "Chapter One":
            record.translation = "多餘的 <9/>"
    records.save(path, found)
    result = rebuild(path, [2])
    assert {r.raw_text_joined for r in records.load(path) if r.uid in result.failed} == {"The door opens", "Chapter One"}
    found = {r.uid: r for r in records.load(path)}
    assert all((found[uid].status, found[uid].reason) == ("manual", "rebuild_failed") for uid in result.failed)
    assert {(item["name"], item["reason"]) for item in result.kept_english} >= {
        ("The door opens", DOES_NOT_FIT), ("Chapter One", DOES_NOT_FIT),
    }  # fmt: skip
    assert "run say The door opens" in read(path, "map/datapacks/quest.zip/data/quest/function/shop.mcfunction")


# ---------------------------------------------------------------- 語言檔


def test_new_language_file_has_every_key(tmp_path):
    path = translated_workspace("snbt_1_21_8", tmp_path)
    rebuild(path, [1])
    data = built(path, LANG).read_bytes()
    assert not data.startswith(b"\xef\xbb\xbf") and data.endswith(b"}\n")
    chinese = json.loads(data)
    assert list(chinese) == ["quest.hint", "quest.reward", "quest.count", "quest.version"]
    assert chinese["quest.version"] == "1.0"  # 不用翻譯的也要寫入，才不會變成原版的文字
    assert "%1$s" in chinese["quest.count"] and "Follow" not in chinese["quest.hint"]
    assert built(path, "map/resources.zip/assets/minecraft/lang/zh_tw.json").is_file()


@pytest.mark.parametrize(
    ("existing", "expected"),
    [
        ('{\r\n    "b" : "原有的"\r\n}\r\n', '{\r\n    "b" : "原有的",\r\n  "a": "新增"\r\n}\r\n'),
        ("{}", '{\n  "a": "新增",\n  "b": "新增"\n}'),
        ('{"b":"乙","x":{"y":1},"a":"甲"}', None),
    ],
)
def test_existing_language_file_only_gains_missing_keys(existing, expected, tmp_path):
    files = {
        "pack.mcmeta": META,
        "assets/quest/lang/en_us.json": b'{"a": "One", "b": "Two"}',
        "assets/quest/lang/zh_tw.json": existing.encode(),
    }
    path = translated_workspace("snbt_1_21_8", tmp_path, lambda world: edit_zip(world / "resources.zip", files))
    found = records.load(path)
    for record in found:
        if record.source_type == "lang" and record.translation:
            record.translation = "新增"
    records.save(path, found)
    rebuild(path, [1])
    assert read(path, LANG) == (expected or existing)


def test_broken_existing_language_file_is_reported(tmp_path):
    files = {
        "pack.mcmeta": META,
        "assets/quest/lang/en_us.json": b'{"a": "One"}',
        "assets/quest/lang/zh_tw.json": b'{"b": ',
    }
    path = translated_workspace("snbt_1_21_8", tmp_path, lambda world: edit_zip(world / "resources.zip", files))
    result = rebuild(path, [1])  # 這個語言檔保留英文，其他照常產生
    assert [item["name"] for item in result.kept_english if "zh_tw.json 格式錯誤" in item["reason"]] == ["One"]
    assert built(path, LANG).read_bytes() == files["assets/quest/lang/zh_tw.json"]
    assert "map/datapacks/extras/pack.mcmeta" in result.files
    assert not [issue for issue in result.report.new_issues if "zh_tw" in issue.file]
