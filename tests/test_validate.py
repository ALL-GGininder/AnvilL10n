import json
from pathlib import Path

import pytest
from build_maps import IDS
from helpers import built, edit_zip, translated_workspace

from anvill10n.build import REPORT, validate
from anvill10n.build import build as rebuild
from anvill10n.cli import main
from anvill10n.workspace import records

QUEST = "map/datapacks/quest.zip/data/quest"
LANG = "map/resources.zip/assets/quest/lang/zh_tw.json"
META = b'{"pack":{"pack_format":64,"description":"Pack"}}'


@pytest.fixture
def workspace(tmp_path):
    path = translated_workspace("snbt_1_21_8", tmp_path)
    rebuild(path)
    return path


def found(path: Path) -> list[tuple]:
    """成品被改過之後找到的問題，不含「被其他程式改過」這一項。"""
    issues = validate(path).new_issues
    assert [i.kind for i in issues if i.kind in ("edited", "missing")] == ["edited"]
    return [
        (i.kind, i.file.removeprefix("datapacks/quest.zip/data/quest/"), i.line) for i in issues if i.kind != "edited"
    ]


@pytest.mark.parametrize("map_id", IDS)
def test_translated_maps_pass(map_id, tmp_path):
    path = translated_workspace(map_id, tmp_path)
    rebuild(path)
    report = validate(path)
    assert report.new_issues == []
    assert all(item["status"] and item["reason"] for item in report.untranslated)  # 每筆都有原因
    assert json.loads((path / REPORT).read_text(encoding="utf-8"))["issues"] == [i.__dict__ for i in report.issues]


def test_problems_of_the_original_map_are_marked(workspace):
    [issue] = validate(workspace).issues
    assert (issue.kind, issue.file, issue.line, issue.existing) == (
        "command", "datapacks/extras/data/extras/function/broken.mcfunction", 2, True,
    )  # fmt: skip


@pytest.mark.parametrize(
    ("file", "change", "expected"),
    [
        ("function/intro.mcfunction", lambda t: "\ufeff" + t, [("bom", 1), ("command", 1)][:1]),
        ("function/intro.mcfunction", lambda t: t.replace("title @a subtitle", "titel @a subtitle"), [("command", 3)]),
        ("advancement/first_light.json", lambda t: t.replace('",\n    "desc', '"\n    "desc'), [("json", 5)]),
        ("loot_table/chest.json", lambda t: "\ufeff" + t, [("bom", 1)]),
        ("function/shop.mcfunction", lambda t: t.encode("utf-16").decode("latin-1"), None),
    ],
)
def test_injected_errors_are_located(file, change, expected, workspace):
    target = built(workspace, f"{QUEST}/{file}")
    target.write_bytes(change(target.read_bytes().decode()).encode("latin-1" if expected is None else "utf-8"))
    problems = [(kind, line) for kind, name, line in found(workspace) if name == file]
    assert problems == (expected or [("encoding", 1)])


def test_missing_keys_and_wrong_arguments(workspace):
    chinese = json.loads(built(workspace, LANG).read_text(encoding="utf-8"))
    del chinese["quest.hint"]
    chinese["quest.reward"] = "收到 %s"
    built(workspace, LANG).write_text(json.dumps(chinese), encoding="utf-8")
    file = "resources.zip/assets/quest/lang/en_us.json"
    assert found(workspace) == [("missing_key", file, 2), ("arguments", file, 3)]


def test_copied_originals_are_not_new_problems(tmp_path):
    """原文自己就混用 %s 和 %1$s：沒翻時照抄，不能擋住整張地圖。"""
    files = {
        "pack.mcmeta": META,
        "assets/quest/lang/en_us.json": b'{"a": "Hello there traveler", "b": "%s of %1$s items"}',
    }
    path = translated_workspace("snbt_1_21_8", tmp_path, lambda world: edit_zip(world / "resources.zip", files))
    rebuild(path, [1, 2])
    target = next((path / "built").rglob("zh_tw.json"))
    chinese = json.loads(target.read_text(encoding="utf-8"))
    target.write_text(json.dumps({**chinese, "b": "%s of %1$s items"}), encoding="utf-8")
    assert not [i for i in validate(path).new_issues if i.kind == "arguments"]


def test_broken_new_language_file(workspace):
    built(workspace, LANG).write_bytes(b'\xef\xbb\xbf{\n"a": "b"\n"c": 1}')
    assert found(workspace) == [
        ("bom", "resources.zip/assets/quest/lang/zh_tw.json", 1),
        ("json", "resources.zip/assets/quest/lang/zh_tw.json", 3),
    ]


def test_deleted_files_are_reported(workspace):
    built(workspace, f"{QUEST}/function/load.mcfunction").unlink()
    assert ("missing", f"{QUEST}/function/load.mcfunction") in [(i.kind, i.file) for i in validate(workspace).new_issues]


def test_errors_already_in_an_edited_file_are_not_blamed_on_us(tmp_path):
    """broken.mcfunction 有改寫過的行，也有原本就壞掉的行。"""
    files = {
        "pack.mcmeta": META,
        "assets/quest/lang/en_us.json": b'{"a": "Give %s", "b": "Two"}',
        "assets/quest/lang/zh_tw.json": '{"a": "給"}'.encode(),
    }
    path = translated_workspace("snbt_1_21_8", tmp_path, lambda world: edit_zip(world / "resources.zip", files))
    rebuild(path, [1, 2])
    issues = validate(path).issues
    assert {(i.kind, i.existing) for i in issues} == {("command", True), ("arguments", True)}


def test_exit_code(workspace, capsys):
    assert main(["validate", str(workspace)]) == 0
    assert "新問題 0 個，原圖就有的問題 1 個" in capsys.readouterr().out
    built(workspace, f"{QUEST}/function/load.mcfunction").write_text("nonsense")
    assert main(["validate", str(workspace)]) == 1
    captured = capsys.readouterr()
    assert "load.mcfunction:1：指令無法解析：nonsense" in captured.out and "沒有通過" in captured.err


def test_untranslated_texts_are_listed(workspace):
    report = validate(workspace)
    texts = {item["text"]: (item["status"], item["reason"]) for item in report.untranslated}
    assert texts["Welcome back, $(name)!"] == (records.MANUAL, "macro")
    assert texts["1.0"] == (records.SKIP, "no_letters")
    assert texts["Town Guard"] == (records.LOGIC_BOUND, "selector_name")
    assert report.counts == {"logic_bound": 1, "manual": 1, "skip": 5, "unparsed": 1, "written": 66}
