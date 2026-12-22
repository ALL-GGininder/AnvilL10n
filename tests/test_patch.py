import json
from pathlib import Path

import pytest
from build_maps import IDS
from helpers import contents, edit_zip, git, translated_workspace

from anvill10n import records
from anvill10n.engines import FakeEngine
from anvill10n.patch import BATCHES, apply, sync_after_rollback
from anvill10n.translate import translate
from anvill10n.workspace import WorkspaceError, baseline_file, export, map_files, rollback

META = b'{"pack":{"pack_format":64,"description":"Pack"}}'
LANG = "map/resources.zip/assets/quest/lang/zh_tw.json"


def read(path: Path, name: str) -> str:
    return (path / name).read_bytes().decode("utf-8")


# ---------------------------------------------------------------- 只動該動的地方


@pytest.mark.parametrize("map_id", IDS)
def test_only_the_translated_fragments_change(map_id, tmp_path):
    path = translated_workspace(map_id, tmp_path)
    files = map_files(path)
    found = records.load(path)
    for batch in (1, 2):
        apply(path, batch)
    for file in {r.file for r in found if r.source_type != "lang" and r.span}:
        before, after = baseline_file(path, files[file]).decode(), read(path, files[file].relative_to(path))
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
    touched = set(apply(path, 1).files) | set(apply(path, 2).files)
    changed = set(git(path, "-c", "core.quotePath=false", "diff", "--name-only", "baseline", "--", "map").splitlines())
    assert changed == touched
    assert all(name.endswith((".mcfunction", ".mcmeta", "/zh_tw.json")) or "/data/" in name for name in changed)


def test_batches_are_separate_commits(tmp_path):
    path = translated_workspace("snbt_1_21_8", tmp_path)
    first, second = apply(path, 1), apply(path, 2)
    assert all(name.endswith(("zh_tw.json", "pack.mcmeta")) for name in first.files)
    assert all("/data/" in name and "datapacks/" in name for name in second.files)
    assert (first.patched, second.patched, first.failed, second.failed) == (7, 31, [], [])
    assert {r.status for r in records.load(path) if r.span} == {"patched", "skip", "manual", "unparsed", "logic_bound", "translated"}
    assert [line.split("，")[0] for line in git(path, "log", "--format=%s", "-2").splitlines()] == ["apply: 第 2 批", "apply: 第 1 批"]
    with pytest.raises(WorkspaceError):
        apply(path, 9)


def test_applying_again_changes_nothing(tmp_path):
    path = translated_workspace("snbt_1_21_8", tmp_path)
    apply(path, 1), apply(path, 2)
    commits, before = git(path, "rev-parse", "HEAD"), contents(path / "map")
    assert apply(path, 1).files == apply(path, 2).files == []
    assert (git(path, "rev-parse", "HEAD"), contents(path / "map")) == (commits, before)


def test_later_translations_are_added_to_the_same_file(tmp_path):
    path = translated_workspace("snbt_1_21_8", tmp_path)
    found = records.load(path)
    late = next(r for r in found if r.raw_text_joined == "Chapter One")
    late.status, late.translation = records.PENDING, None
    records.save(path, found)
    apply(path, 2)
    intro = "map/datapacks/quest.zip/data/quest/function/intro.mcfunction"
    assert '"Chapter One"' in read(path, intro)
    translate(path, FakeEngine(), None)
    assert apply(path, 2).files == [intro]
    text = read(path, intro)
    assert "Chapter One" not in text and "The Lost Lantern" not in text


def test_fragments_keep_styles_events_and_line_endings(tmp_path):
    path = translated_workspace("snbt_1_21_8", tmp_path)
    found = records.load(path)
    for record in found:
        if record.raw_text_joined == "Click here to help her.":
            record.translation = "點<1>這裡</1>幫她。"
    records.save(path, found)
    apply(path, 2)
    line = read(path, "map/datapacks/quest.zip/data/quest/function/intro.mcfunction").split("\n")[5]
    assert '"點",{"text":"這裡","color":"green","click_event":{"action":"run_command","command":"trigger quest.step"}' in line
    notes = (path / "map/datapacks/extras/data/extras/function/notes.mcfunction").read_bytes()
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
    result = apply(path, 2)
    assert {r.raw_text_joined for r in result.failed} == {"The door opens", "Chapter One"}
    assert all((r.status, r.reason) == ("manual", "rebuild_failed") for r in result.failed)
    assert "run say The door opens" in read(path, "map/datapacks/quest.zip/data/quest/function/shop.mcfunction")


# ---------------------------------------------------------------- 不覆蓋別人的修改


def test_files_edited_elsewhere_stop_everything(tmp_path):
    path = translated_workspace("snbt_1_21_8", tmp_path)
    apply(path, 1)
    edited = path / "map/datapacks/quest.zip/data/quest/function/shop.mcfunction"
    edited.write_text("say edited by hand")
    before = contents(path / "map")
    with pytest.raises(WorkspaceError, match="shop.mcfunction"):
        apply(path, 2)
    assert contents(path / "map") == before


def test_an_interrupted_apply_can_be_repeated(tmp_path, monkeypatch):
    path = translated_workspace("snbt_1_21_8", tmp_path)
    from anvill10n import patch

    original, written = patch.write_atomic, []

    def stop_halfway(target, data):
        if len(written) == 3:
            raise KeyboardInterrupt
        written.append(target)
        original(target, data)

    monkeypatch.setattr(patch, "write_atomic", stop_halfway)
    with pytest.raises(KeyboardInterrupt):
        apply(path, 2)
    monkeypatch.undo()
    assert apply(path, 2).patched == 31


# ---------------------------------------------------------------- 語言檔


def test_new_language_file_has_every_key(tmp_path):
    path = translated_workspace("snbt_1_21_8", tmp_path)
    apply(path, 1)
    data = (path / LANG).read_bytes()
    assert not data.startswith(b"\xef\xbb\xbf") and data.endswith(b"}\n")
    chinese = json.loads(data)
    assert list(chinese) == ["quest.hint", "quest.reward", "quest.count", "quest.version"]
    assert chinese["quest.version"] == "1.0"  # 不用翻譯的也要寫入，才不會變成原版的文字
    assert "%1$s" in chinese["quest.count"] and "Follow" not in chinese["quest.hint"]
    assert (path / "map/resources.zip/assets/minecraft/lang/zh_tw.json").is_file()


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
    apply(path, 1)
    assert read(path, LANG) == (expected or existing)


def test_broken_existing_language_file_is_reported(tmp_path):
    files = {
        "pack.mcmeta": META,
        "assets/quest/lang/en_us.json": b'{"a": "One"}',
        "assets/quest/lang/zh_tw.json": b'{"b": ',
    }
    path = translated_workspace("snbt_1_21_8", tmp_path, lambda world: edit_zip(world / "resources.zip", files))
    with pytest.raises(WorkspaceError, match="zh_tw.json 格式錯誤"):
        apply(path, 1)


# ---------------------------------------------------------------- 還原


@pytest.mark.parametrize("map_id", IDS)
def test_rollback_gives_back_the_original_map(map_id, tmp_path):
    path = translated_workspace(map_id, tmp_path)
    for batch in BATCHES:
        apply(path, batch)
    rollback(path)
    sync_after_rollback(path)
    [source] = (tmp_path / "source").iterdir()
    assert contents(export(path)) == contents(source)
    assert "patched" not in {r.status for r in records.load(path)}
    for batch in BATCHES:  # 還原後可以重新寫入
        apply(path, batch)
    assert "translated" not in {r.status for r in records.load(path)}


def test_rollback_to_the_first_batch(tmp_path):
    path = translated_workspace("snbt_1_21_8", tmp_path)
    apply(path, 1)
    first = git(path, "rev-parse", "HEAD")
    apply(path, 2)
    rollback(path, first)
    sync_after_rollback(path)
    states = {r.source_type: r.status for r in records.load(path) if r.translation}
    assert states.pop("lang") == states.pop("pack_mcmeta") == "patched"
    assert {"mcfunction", "advancement", "loot_table", "region"} <= set(states)
    assert set(states.values()) == {"translated"}
