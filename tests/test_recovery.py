"""同時執行、中途中斷、改回原文，以及人工修改：譯文不能遺失，地圖不能只改一半。"""

import struct

import pytest
from build_maps import nbt_bytes, region_bytes
from helpers import contents, git, translated_workspace

from anvill10n import patch, records
from anvill10n.cli import main
from anvill10n.engines import FakeEngine
from anvill10n.extract import extract
from anvill10n.patch import BATCHES, apply, sync_after_rollback
from anvill10n.translate import translate
from anvill10n.validate import validate
from anvill10n.workspace import WorkspaceError, export, lock, rollback, unfinished

FUNCTIONS = "map/datapacks/quest.zip/data/quest/function"
TALK = f"{FUNCTIONS}/talk/1.mcfunction"


@pytest.fixture
def workspace(tmp_path):
    return translated_workspace("snbt_1_21_8", tmp_path)


def edit(path, change) -> list[records.Record]:
    """change 修改紀錄並回傳真；回傳改過的紀錄。"""
    found = records.load(path)
    changed = [record for record in found if change(record)]
    records.save(path, found)
    return changed


# ---------------------------------------------------------------- 同時執行


@pytest.mark.parametrize("command", [["apply", "--batch", "2"], ["translate", "--engine", "fake"], ["export"], ["extract"]])
def test_only_one_command_at_a_time(command, workspace, capsys):
    before = contents(workspace / "map"), records.load(workspace)
    name, *options = command
    with lock(workspace):
        assert main([name, str(workspace), *options]) == 1
    assert "另一個指令正在使用" in capsys.readouterr().err
    assert (contents(workspace / "map"), records.load(workspace)) == before
    assert main(["apply", str(workspace), "--batch", "2"]) == 0  # 用完就解除
    assert git(workspace, "status", "--porcelain") == ""


def test_edits_made_while_waiting_for_the_model_are_kept(workspace):
    edit(workspace, lambda r: r.status == "translated" and (setattr(r, "status", "pending"), setattr(r, "translation", None)))

    class Slow(FakeEngine):
        def translate(self, batches):
            def by_hand(record):
                if record.raw_text_joined == "Chapter One":
                    record.status, record.translation = "translated", "人工譯文"

            edit(workspace, by_hand)
            return super().translate(batches)

    translate(workspace, Slow(), None)
    found = {r.raw_text_joined: r for r in records.load(workspace)}
    assert found["Chapter One"].translation == "人工譯文"
    assert not [r for r in found.values() if r.status == "pending"]


# ---------------------------------------------------------------- 中途中斷


def interrupted_apply(path, batch, monkeypatch, after: int) -> None:
    """寫了 after 個檔案後中斷。"""
    original, count = patch.write_atomic, iter(range(after))

    def write(target, data):
        if next(count, None) is None:
            raise KeyboardInterrupt
        original(target, data)

    with monkeypatch.context() as context, pytest.raises(KeyboardInterrupt):
        context.setattr(patch, "write_atomic", write)
        apply(path, batch)


@pytest.mark.parametrize("after", [0, 1, 3])
def test_a_half_written_map_is_not_exported(after, workspace, tmp_path, monkeypatch):
    interrupted_apply(workspace, 2, monkeypatch, after)
    with pytest.raises(WorkspaceError, match="重新執行 apply --batch 2"):
        export(workspace)
    assert [issue.kind for issue in validate(workspace).new_issues].count("unfinished") == 1
    apply(workspace, 3)  # 先做別的批次也沒關係，但第 2 批還是要補完
    assert list(unfinished(workspace)) == ["apply --batch 2"]
    edit(workspace, lambda r: r.raw_text_joined == "Chapter One" and (setattr(r, "translation", "第一章"), True))
    apply(workspace, 2)
    assert "第一章" in (workspace / FUNCTIONS / "intro.mcfunction").read_text(encoding="utf-8")
    assert validate(workspace).new_issues == [] and export(workspace).exists()


def test_rollback_after_an_interruption(workspace, tmp_path, monkeypatch):
    interrupted_apply(workspace, 2, monkeypatch, 1)
    rollback(workspace)
    sync_after_rollback(workspace)
    [source] = (tmp_path / "source").iterdir()
    assert contents(export(workspace)) == contents(source)
    assert "patched" not in {r.status for r in records.load(workspace)}


# ---------------------------------------------------------------- 改回原文


@pytest.mark.parametrize("status", ["skip", "pending"])
def test_removed_translations_leave_the_map(status, workspace):
    """檔案裡唯一的譯文拿掉之後，也要重新產生。"""
    original = (workspace / TALK).read_bytes()
    apply(workspace, 2)
    assert (workspace / TALK).read_bytes() != original
    assert edit(workspace, lambda r: f"map/{r.file}" == TALK and (setattr(r, "status", status), setattr(r, "translation", None)))
    assert apply(workspace, 2).files == [TALK]
    assert (workspace / TALK).read_bytes() == original


@pytest.mark.parametrize("change", ["skip", "different"])
def test_both_sides_of_a_mechanism_go_back_together(change, workspace):
    """拿掉其中一筆，或同名的兩筆改成不同的譯名：顯示與比對都要回到原文。"""
    shop = workspace / FUNCTIONS / "shop.mcfunction"
    for batch in BATCHES:
        apply(workspace, batch)
    assert "Old Key" not in shop.read_text(encoding="utf-8")

    def remove(record):
        if record.raw_text_joined == "Old Key" and record.source_type == "mcfunction":
            if change == "skip":
                record.status, record.translation = "skip", None
            else:
                record.translation = "另一把鑰匙"
            return True

    assert edit(workspace, remove)
    for batch in BATCHES:
        apply(workspace, batch)
    text = shop.read_text(encoding="utf-8")
    kept = "Old Key" if change == "skip" or text.count("Old Key") else "另一把鑰匙"
    assert text.count(kept) == 2
    assert not [issue for issue in validate(workspace).new_issues if issue.kind == "pair"]


def large_chunk(world) -> None:
    """超過 1 MB 的區塊，內容在另外的 c.0.-32.mcc。"""
    size = 1_100_000
    raw = nbt_bytes('{DataVersion:4440,block_entities:[{id:"minecraft:chest",x:1,y:1,z:-500,CustomName:"Huge Vault"}],pad:[B;1b]}')
    start = raw.index(b"\x07\x00\x03pad") + 6
    raw = raw[:start] + struct.pack(">i", size) + bytes(size) + raw[start + 5 :]
    (world / "region/r.0.-1.mca").write_bytes(region_bytes({0: b""}, 3 | 128))  # 3 是不壓縮，128 是另外存放
    (world / "region/c.0.-32.mcc").write_bytes(raw)


def test_large_chunks_are_rebuilt_from_the_original(tmp_path):
    path = translated_workspace("snbt_1_21_8", tmp_path, large_chunk)
    large = path / "map/region/c.0.-32.mcc"
    original = large.read_bytes()
    apply(path, 3)
    translated = large.read_bytes()
    assert b"Huge Vault" not in translated
    assert (apply(path, 3).files, large.read_bytes()) == ([], translated)
    assert edit(path, lambda r: r.raw_text_joined == "Huge Vault" and (setattr(r, "status", "skip"), setattr(r, "translation", None)))
    assert apply(path, 3).files == ["map/region/c.0.-32.mcc"]
    assert large.read_bytes() == original


# ---------------------------------------------------------------- 人工決定


def test_extracting_again_keeps_decisions_made_by_hand(workspace):
    def decide(record):
        if record.raw_text_joined == "Chapter One":
            record.status, record.translation = "skip", None
            return True
        if record.raw_text_joined == "=== 100% ===":  # 程式認為沒有文字，使用者不同意
            assert record.status == "skip"
            record.status, record.translation = "translated", "＝＝＝ 100% ＝＝＝"
            return True

    decided = {r.uid: (r.status, r.translation) for r in edit(workspace, decide)}
    assert len(decided) == 2
    extract(workspace)
    after = {r.uid: (r.status, r.translation) for r in records.load(workspace)}
    assert {uid: after[uid] for uid in decided} == decided


# ---------------------------------------------------------------- 同名物品


def test_one_item_with_two_names_is_reported(workspace):
    apply(workspace, 2)
    report = validate(workspace)
    assert report.new_issues == []  # 只寫入部分批次不算錯誤，但要提醒
    assert "第 3 批還沒寫入" in " ".join(report.notices)
    for batch in BATCHES:
        apply(workspace, batch)
    report = validate(workspace)
    assert (report.new_issues, report.notices) == ([], [])

    def rename(record):
        if record.raw_text_joined == "Rusty Sword" and record.source_type == "mcfunction":
            record.translation = "生鏽的劍"
            return True

    assert edit(workspace, rename)
    apply(workspace, 2)
    [issue] = validate(workspace).new_issues
    assert issue.kind == "name" and "Rusty Sword" in issue.message and "生鏽的劍" in issue.message
