"""同時執行、改回原文，以及人工修改：譯文不能遺失，地圖不能只改一半。"""

import json
import struct

import pytest
from build_maps import nbt_bytes, region_bytes
from helpers import built, edit, product, translated_workspace

from anvill10n import records
from anvill10n.build import build as rebuild
from anvill10n.cli import main
from anvill10n.engines import FakeEngine
from anvill10n.extract import extract
from anvill10n.patch import NAME_IS_MIXED
from anvill10n.translate import translate
from anvill10n.validate import validate
from anvill10n.workspace import build_lock, lock

FUNCTIONS = "map/datapacks/quest.zip/data/quest/function"
TALK = f"{FUNCTIONS}/talk/1.mcfunction"


@pytest.fixture
def workspace(tmp_path):
    return translated_workspace("snbt_1_21_8", tmp_path)


# ---------------------------------------------------------------- 同時執行


@pytest.mark.parametrize("command", [["build"], ["translate", "--engine", "fake"], ["extract"], ["restore", "0001"]])
def test_only_one_command_at_a_time(command, workspace, capsys):
    rebuild(workspace, [1])
    before = product(workspace), records.load(workspace)
    name, *options = command
    with lock(workspace):
        assert main([name, str(workspace), *options]) == 1
    assert "另一個指令正在使用" in capsys.readouterr().err
    assert (product(workspace), records.load(workspace)) == before
    assert main(["build", str(workspace)]) == 0  # 用完就解除


@pytest.mark.parametrize("command", [["build"], ["export"], ["validate"], ["restore", "0001"]])
def test_only_one_command_uses_the_product_at_a_time(command, workspace, capsys):
    rebuild(workspace, [1])
    before = product(workspace)
    name, *options = command
    with build_lock(workspace):
        assert main([name, str(workspace), *options]) == 1
        assert "另一個指令正在使用" in capsys.readouterr().err
        assert main(["translate", str(workspace), "--engine", "fake"]) == 0  # 重建時不擋住翻譯
    assert product(workspace) == before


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


# ---------------------------------------------------------------- 改回原文


@pytest.mark.parametrize("status", ["skip", "pending"])
def test_removed_translations_leave_the_map(status, workspace):
    """檔案裡唯一的譯文拿掉之後，也要重新產生。"""
    original = built(workspace, TALK).read_bytes()
    rebuild(workspace, [2])
    assert built(workspace, TALK).read_bytes() != original
    assert edit(workspace, lambda r: f"map/{r.file}" == TALK and (setattr(r, "status", status), setattr(r, "translation", None)))
    assert TALK not in rebuild(workspace, [2]).files
    assert built(workspace, TALK).read_bytes() == original


@pytest.mark.parametrize("change", ["skip", "different"])
def test_both_sides_of_a_mechanism_go_back_together(change, workspace):
    """拿掉譯文，或手動換一個譯名：顯示與比對都要一起變。"""
    shop = f"{FUNCTIONS}/shop.mcfunction"
    rebuild(workspace)
    assert "Old Key" not in built(workspace, shop).read_text(encoding="utf-8")

    def remove(record):
        if record.raw_text_joined == "Old Key" and record.source_type == "mcfunction":
            if change == "skip":
                record.status, record.translation = "skip", None
            else:
                record.translation = "另一把鑰匙"
            return True

    assert edit(workspace, remove)
    rebuild(workspace)
    text = built(workspace, shop).read_text(encoding="utf-8")
    assert text.count("Old Key" if change == "skip" else "另一把鑰匙") == 2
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
    large = "map/region/c.0.-32.mcc"
    original = built(path, large).read_bytes()
    assert rebuild(path, [3]).failed == []
    translated = built(path, large).read_bytes()
    assert b"Huge Vault" not in translated
    rebuild(path, [3])
    assert built(path, large).read_bytes() == translated
    assert edit(path, lambda r: r.raw_text_joined == "Huge Vault" and (setattr(r, "status", "skip"), setattr(r, "translation", None)))
    assert large not in rebuild(path, [3]).files
    assert built(path, large).read_bytes() == original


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
    rebuild(workspace, [2])
    report = validate(workspace)
    assert report.new_issues == []  # 只寫入部分批次不算錯誤，但要提醒
    assert "第 3 批還沒寫入" in " ".join(report.notices)
    rebuild(workspace)
    report = validate(workspace)
    assert (report.new_issues, report.notices) == ([], [])

    def rename(record):
        if record.raw_text_joined == "Rusty Sword" and record.source_type == "mcfunction":
            record.translation = "生鏽的劍"
            return True

    assert edit(workspace, rename)  # 只改了其中一處，又還沒確認哪個才對：整組保留英文
    result = rebuild(workspace)
    assert {"name": "Rusty Sword", "reason": NAME_IS_MIXED} in result.kept_english
    assert result.report.new_issues == []
    assert "Rusty Sword" in built(workspace, f"{FUNCTIONS}/shop.mcfunction").read_text(encoding="utf-8")


def test_validate_notices_mixed_names(workspace):
    """成品裡同一個物品名稱有兩種寫法時要指出來。"""
    rebuild(workspace)
    info = json.loads((workspace / "built/build.json").read_text(encoding="utf-8"))
    uid = next(r.uid for r in records.load(workspace) if r.raw_text_joined == "Rusty Sword" and r.source_type == "mcfunction")
    info["written"][uid] = "生鏽的劍"
    (workspace / "built/build.json").write_text(json.dumps(info), encoding="utf-8")
    [issue] = [issue for issue in validate(workspace).new_issues if issue.kind == "name"]
    assert "Rusty Sword" in issue.message and "生鏽的劍" in issue.message
