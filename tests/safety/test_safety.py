"""工作區在異常情況下的安全測試。每個測試寫的是「正確行為」。

還沒修的列在 expected_failures.py，修好後要從那裡刪掉（strict，修好了沒刪會失敗）。
"""

import asyncio
import atexit
import gzip
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import zipfile
import zlib
from functools import cache
from pathlib import Path

import driver
import pytest
from agents import agent, fake, run, select, ui
from build_maps import build, nbt_bytes, region_bytes, save_level, zip_folder
from helpers import built, contents, edit, product, put_product, translated_workspace

from anvill10n import workspace as ws
from anvill10n.build import not_built, patch, restore, snapshots, validate
from anvill10n.build import build as rebuild
from anvill10n.cli import main
from anvill10n.common.errors import WorkspaceError
from anvill10n.common.files import long_path, remove_tree
from anvill10n.extract import extract
from anvill10n.nbt.region import Region
from anvill10n.translate import glossary, translate
from anvill10n.translate.engines import FakeEngine
from anvill10n.translate.glossary import Term
from anvill10n.workspace import export, records, scan, sources
from anvill10n.workspace.layout import OLD, ORIGINAL
from anvill10n.workspace.records import NAME_KINDS

HERE = Path(__file__).resolve().parent
MAP = "snbt_1_21_8"
REGION = "map/region/r.0.-1.mca"
SHOP = "map/datapacks/quest.zip/data/quest/function/shop.mcfunction"
INTRO = "map/datapacks/quest.zip/data/quest/function/intro.mcfunction"
LANG = "map/resources.zip/assets/quest/lang/zh_tw.json"


# ================================================================ 共用


def add_pair_across_files(world: Path) -> None:
    """讓「Silver Coin」同時出現在 region 與函式：第 4 批要兩個檔案一起改，機關才不會壞。"""
    path = world / "datapacks/extras/data/extras/function/gate.mcfunction"
    path.write_bytes(b'execute if items entity @p weapon *[custom_name="Silver Coin"] run say Gate opened\n')


def workspace(tmp_path: Path) -> Path:
    return translated_workspace(MAP, tmp_path)


@cache
def _shared_folder() -> Path:
    """這個程序共用的暫存資料夾，結束時刪除。"""
    folder = Path(tempfile.mkdtemp(prefix="anvill10n-"))
    atexit.register(remove_tree, folder)
    return folder


@cache
def _prepared_pairs() -> Path:
    folder = _shared_folder() / "prepared-pairs"
    translated_workspace(MAP, folder, add_pair_across_files)
    return folder


def pair_workspace(tmp_path: Path) -> Path:
    """只準備一次再複製：level.dat 的 gzip 內含時間，重做一次位元組就不同，無法逐檔比較。"""
    shutil.copytree(_prepared_pairs(), tmp_path, dirs_exist_ok=True)
    return tmp_path / "workspaces/demo"


def state(path: Path) -> dict:
    """要和沒中斷時相同的東西：成品與文字紀錄。"""
    return {"product": product(path), "strings": (path / records.STRINGS).read_bytes()}


@cache
def _reference(batches: tuple[int, ...], pairs: bool) -> dict:
    folder = _shared_folder() / f"reference-{'-'.join(map(str, batches))}-{pairs}"
    path = (pair_workspace if pairs else workspace)(folder)
    rebuild(path, batches)
    return state(path)


def reference(*batches: int, pairs: bool = False) -> dict:
    return _reference(batches, pairs)


def leftovers(path: Path) -> list[str]:
    """中斷後不該留下的暫存。"""
    return [item.name for item in path.iterdir() if item.name.startswith(".tmp-") or item.name in (ws.NEW, OLD, ws.RESTORING)]


def cli(*arguments) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, "-X", "utf8", "-m", "anvill10n", *map(str, arguments)],
        cwd=HERE, capture_output=True, encoding="utf-8", timeout=120,
    )  # fmt: skip


class Paused:
    """在另一個程序執行 CLI，停在指定的階段。"""

    def __init__(self, folder: Path, stage: str, *arguments) -> None:
        self.marker, self.go = folder / f"marker-{time.time_ns()}", folder / f"go-{time.time_ns()}"
        self.process = subprocess.Popen(
            [sys.executable, "-X", "utf8", HERE / "driver.py", stage, self.marker, self.go, *map(str, arguments)],
            cwd=HERE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding="utf-8",
        )  # fmt: skip
        deadline = time.monotonic() + 60
        while not self.marker.exists():
            assert self.process.poll() is None, self.process.communicate()[0]
            assert time.monotonic() < deadline
            time.sleep(0.02)

    def kill(self) -> None:
        self.process.kill()  # Windows 上是 TerminateProcess：不會執行任何清理
        self.process.communicate()

    def resume(self) -> tuple[int, str]:
        self.go.write_text("go")
        output = self.process.communicate(timeout=60)[0]
        return self.process.returncode, output


def interrupted(stage: str, action, error=KeyboardInterrupt) -> None:
    """執行 action，到了 stage 就丟出例外。"""

    def stop():
        raise error

    with driver.installed(stage, stop), pytest.raises((KeyboardInterrupt, WorkspaceError)):
        action()


def edit_records(path: Path, change) -> list:
    touched = edit(path, change)
    assert touched
    return touched


def warned(code: int, output: str) -> bool:
    return code != 0 or re.search("警告|注意|未完成|不完整|中斷|還沒寫入|不一致", output) is not None


def run_main(capsys, *arguments) -> tuple[int, str]:
    capsys.readouterr()
    code = main([str(argument) for argument in arguments])
    captured = capsys.readouterr()
    return code, captured.out + captured.err


# ================================================================ 1 中斷

STAGES = ["capture", "write:0", "write:1", "write:5", "check", "ready", "swap"]


@pytest.mark.parametrize("batches", [(1,), (2, 4), (1, 2, 3, 4)], ids=str)
@pytest.mark.parametrize("stage", STAGES)
def test_1a_rerun_after_exception_gives_the_same_result(stage, batches, tmp_path):
    path = pair_workspace(tmp_path)
    interrupted(stage, lambda: rebuild(path, batches))
    assert product(path) == []  # 還沒有成品，也不能出現半成品
    rebuild(path, batches)
    assert state(path) == reference(*batches, pairs=True)
    assert leftovers(path) == []


@pytest.mark.parametrize("stage", STAGES)
def test_1b_a_killed_build_leaves_the_old_product(stage, tmp_path):
    """強制結束：舊的成品不變，下次啟動清掉暫存，再按一次就會完成。"""
    path = pair_workspace(tmp_path)
    rebuild(path, [1, 2, 3])
    old = state(path)
    Paused(tmp_path, stage, "build", path).kill()
    ws.tidy(path)
    assert state(path) == old
    assert leftovers(path) in ([], [ws.NEW])
    result = cli("build", path)
    assert result.returncode == 0, result.stderr
    assert state(path) == reference(1, 2, 3, 4, pairs=True)
    assert leftovers(path) == []


@pytest.mark.parametrize("command", ["validate", "export"])
@pytest.mark.parametrize("stage", ["write:1", "ready", "swap"])
def test_1c_other_commands_after_a_kill_use_the_old_product(stage, command, tmp_path):
    path = pair_workspace(tmp_path)
    rebuild(path, [2])
    complete = contents(export(path, tmp_path / "complete"))
    Paused(tmp_path, stage, "build", path).kill()
    result = cli(command, path)
    assert result.returncode == 0, result.stdout + result.stderr
    assert product(path) == reference(2, pairs=True)["product"]
    if command == "export":
        [exported] = (path / "out").iterdir()
        assert contents(exported) == complete


def test_1d_the_ui_server_cleans_up_when_it_starts(tmp_path):
    path = workspace(tmp_path)
    rebuild(path, [1])
    old = product(path)
    Paused(tmp_path, "check", "build", path).kill()
    assert [name for name in leftovers(path) if name.startswith(".tmp-")]
    command = [sys.executable, "-X", "utf8", "-m", "anvill10n", "serve", "--mode", "ui", "--workspaces", path.parent]
    subprocess.run(command, stdin=subprocess.DEVNULL, capture_output=True, timeout=60, cwd=HERE)
    assert leftovers(path) == [] and product(path) == old


def test_1e_translation_edited_after_interruption_is_used(tmp_path):
    """新的成品做好、還沒換上就中斷，之後又改了一句：不能換上過時的那一份。"""
    path = workspace(tmp_path)
    interrupted("ready", lambda: rebuild(path))
    assert leftovers(path) == [ws.NEW]

    def change(record):
        if record.raw_text_joined == "Chapter One":
            record.translation = "第一章"
            return True

    edit_records(path, change)
    rebuild(path)
    assert "第一章" in built(path, INTRO).read_text(encoding="utf-8")


def test_1h_killed_translate_keeps_finished_rounds(tmp_path):
    path = workspace(tmp_path)
    before = (path / records.STRINGS).read_bytes()
    edit_records(path, lambda r: r.status == "translated" and _reset(r))
    Paused(tmp_path, "engine", "translate", path, "--engine", "fake").kill()
    assert cli("translate", path, "--engine", "fake").returncode == 0
    assert (path / records.STRINGS).read_bytes() == before


def _reset(record) -> bool:
    record.status, record.reason, record.translation = records.PENDING, None, None
    return True


# ================================================================ 2 手動修改與寫入失敗


@pytest.mark.parametrize("file", [SHOP, REGION, LANG])
def test_2a_a_product_changed_by_another_program(file, tmp_path, capsys):
    """成品被改過：validate 要指出來，重新產生就會恢復。"""
    path = workspace(tmp_path)
    rebuild(path)
    before, target = product(path), built(path, file)
    target.write_bytes(target.read_bytes() + b"\n")
    code, output = run_main(capsys, "validate", path)
    assert code == 1 and Path(file).name in output and "請重新產生" in output
    rebuild(path)
    assert product(path) == before


@pytest.mark.parametrize("command", ["build", "restore", "extract"])
@pytest.mark.parametrize("damage", ["edited", "deleted"])
def test_2b_a_changed_original_stops_everything(damage, command, tmp_path, capsys):
    path = workspace(tmp_path)
    rebuild(path, [1])
    before = state(path)
    original = path / ORIGINAL / SHOP
    original.chmod(0o600)
    original.write_text("say edited by hand") if damage == "edited" else original.unlink()
    code, output = run_main(capsys, command, path, *(["0001"] if command == "restore" else []))
    assert code == 1 and "shop.mcfunction" in output and "重新匯入" in output
    assert state(path) == before and leftovers(path) == []


def test_2b_deleted_file_gives_a_clear_message(tmp_path, capsys):
    path = workspace(tmp_path)
    (path / ORIGINAL / SHOP).chmod(0o600)
    (path / ORIGINAL / SHOP).unlink()
    code, output = run_main(capsys, "build", path)
    assert code == 1 and "shop.mcfunction" in output


def test_2d_validate_result_is_shown_despite_index_lock(tmp_path, capsys):
    """工作區裡剛好有 Git 留下的鎖也沒關係：這個工具不使用 Git。"""
    path = workspace(tmp_path)
    (path / ".git").mkdir()
    (path / ".git/index.lock").write_bytes(b"")
    assert run_main(capsys, "build", path)[0] == 0
    code, output = run_main(capsys, "validate", path)
    assert code == 0 and "新問題 0 個" in output
    assert [item.name for item in (path / ".git").iterdir()] == ["index.lock"]


def test_2e_disk_full_gives_a_clear_message(tmp_path, capsys):
    path = workspace(tmp_path)
    rebuild(path, [1])
    before = state(path)

    def full():
        raise OSError(28, "No space left on device")

    with driver.installed("write:2", full):
        code, output = run_main(capsys, "build", path)
    assert code == 1 and "磁碟空間不足" in output and "沒有變動" in output
    assert state(path) == before and leftovers(path) == []
    rebuild(path)
    assert state(path) == reference(1, 2, 3, 4)


def test_2e_disk_full_while_saving_the_snapshot(tmp_path, capsys):
    path = workspace(tmp_path)
    rebuild(path, [1])
    edit_records(path, lambda r: r.raw_text_joined == "Chapter One" and (setattr(r, "translation", "第二版"), True))
    before = state(path)

    def full():
        raise OSError(28, "No space left on device")

    with driver.installed("snapshot", full):
        code, output = run_main(capsys, "build", path)
    assert code == 1 and "磁碟空間不足" in output and "請清出空間" in output and "沒有變動" in output
    assert state(path) == before and leftovers(path) == []
    rebuild(path)
    assert "第二版" in built(path, INTRO).read_text(encoding="utf-8")


@pytest.mark.parametrize("command", ["build", "restore"])
def test_2f_low_disk_space_is_noticed_before_anything_is_written(command, tmp_path, monkeypatch, capsys):
    path = workspace(tmp_path)
    rebuild(path, [1])
    before, taken = state(path), snapshots.list_all(path)
    usage = type("Usage", (), {"free": ws.verify_original(path) * 2 - 1})
    monkeypatch.setattr(shutil, "disk_usage", lambda _path: usage)
    code, output = run_main(capsys, command, path, *(["0001"] if command == "restore" else []))
    assert code == 1 and "磁碟空間不足" in output and "請清出空間" in output
    assert (state(path), snapshots.list_all(path)) == (before, taken)


@pytest.mark.skipif(os.name != "nt", reason="只有 Windows 會鎖住開啟中的檔案")
def test_2g_file_open_in_another_program(tmp_path):
    """成品正被別的程式開著：舊的不變、保留新的，關閉後再按一次就換上。"""
    path = workspace(tmp_path)
    rebuild(path, [2])
    before = state(path)
    with built(path, SHOP).open("rb"):
        result = cli("build", path)
        assert state(path) == before
    assert result.returncode == 1 and "Traceback" not in result.stderr
    assert "請關閉遊戲" in result.stderr and "已經做好並保留" in result.stderr
    assert leftovers(path) == [ws.NEW]
    with driver.installed("write:0", lambda: pytest.fail("已經做好的不必重做")):
        rebuild(path)
    assert state(path) == reference(1, 2, 3, 4) and leftovers(path) == []


def test_2h_map_file_named_like_our_temporary_file(tmp_path):
    """地圖本來就有 xxx.tmp 時，寫入 xxx 不能把它蓋掉。"""

    def change(world):
        (world / "level.dat.tmp").write_bytes(b"belongs to the map")

    path = translated_workspace(MAP, tmp_path, change)
    rebuild(path)
    exported = export(path)
    assert (exported / "level.dat").read_bytes() != (path / "original/map/level.dat").read_bytes()
    assert (exported / "level.dat.tmp").read_bytes() == b"belongs to the map"


@pytest.mark.parametrize("damage", ["syntax", "bom", "blank_line"])
def test_2i_strings_edited_by_hand(damage, tmp_path, capsys):
    """說明文件請使用者直接編輯 strings.jsonl；改壞時要說清楚，記事本加的 BOM 與空行要能接受。"""
    path = workspace(tmp_path)
    file = path / records.STRINGS
    data = file.read_bytes()
    lines = data.split(b"\n")
    if damage == "syntax":
        lines[4] = lines[4][:-1]
        file.write_bytes(b"\n".join(lines))
    elif damage == "bom":
        file.write_bytes(b"\xef\xbb\xbf" + data)
    else:
        file.write_bytes(data + b"\n")
    try:
        code, output = run_main(capsys, "build", path)
    except json.JSONDecodeError as error:
        pytest.fail(f"未處理的例外：{error}")
    assert code == 0 or "strings.jsonl" in output


# ================================================================ 3 併發


def waiting_texts(path: Path) -> list:
    """把第 3 批改回待翻。"""
    return edit_records(path, lambda r: patch.batch_of(r) == 3 and r.kind not in NAME_KINDS and r.status == "translated" and _reset(r))


@pytest.mark.parametrize("stage", ["write:1", "check", "ready"])
def test_3a_translating_while_building(stage, tmp_path):
    """重建只在複製輸入時鎖住譯文：同時可以繼續翻譯，翻好的不會遺失，也不會混進這次的成品。"""
    path = workspace(tmp_path)
    late = waiting_texts(path)
    paused = Paused(tmp_path, stage, "build", path)
    other = cli("translate", path, "--engine", "fake")
    code, output = paused.resume()
    assert (other.returncode, code) == (0, 0), other.stderr + output
    translated = {r.uid for r in records.load(path) if r.translation}
    assert {r.uid for r in late} <= translated
    assert not {r.uid for r in late} & set(ws.read_build(path)["written"])
    rebuild(path)
    assert state(path) == reference(1, 2, 3, 4)


def test_3b_building_while_a_command_translates(tmp_path):
    """translate 等模型回覆時執行 build：要嘛拒絕，要嘛譯文與成品都正確。"""
    path = workspace(tmp_path)
    waiting_texts(path)
    paused = Paused(tmp_path, "engine", "translate", path, "--engine", "fake")
    result = cli("build", path)
    assert paused.resume()[0] == 0
    assert result.returncode == 1 and "另一個指令正在使用" in result.stderr
    rebuild(path)
    assert state(path) == reference(1, 2, 3, 4)


@pytest.mark.parametrize("command", ["export", "validate", "build"])
def test_3d_only_one_program_uses_the_product(command, tmp_path):
    path = pair_workspace(tmp_path)
    rebuild(path, [2])
    paused = Paused(tmp_path, "write:1", "build", path)
    result = cli(command, path)
    assert result.returncode == 1 and "另一個指令正在使用" in result.stderr
    assert not (path / "out").exists()
    assert paused.resume()[0] == 0
    assert state(path) == reference(1, 2, 3, 4, pairs=True)


def test_3f_two_translates_at_once(tmp_path):
    """第一個在等模型時，第二個用 --limit 先翻了幾筆又被使用者手動改過；不能被蓋回去。"""
    path = workspace(tmp_path)
    edit_records(path, lambda r: r.status == "translated" and _reset(r))
    paused = Paused(tmp_path, "engine", "translate", path, "--engine", "fake")

    def by_hand(record):
        if record.raw_text_joined == "Chapter One":
            record.status, record.translation = records.TRANSLATED, "人工譯文"
            return True

    edit_records(path, by_hand)
    code, output = paused.resume()
    [record] = [r for r in records.load(path) if r.raw_text_joined == "Chapter One"]
    assert code or record.translation == "人工譯文"


def test_3g_mcp_and_command_line(tmp_path):
    """AI 助理透過 MCP 提交譯文的同時，使用者在命令列執行 build。"""
    path = workspace(tmp_path)
    assert main(["glossary", str(path), "--lock"]) == 0  # 名稱都確認過，Agent 才會拿到對話
    late = waiting_texts(path)
    paused = Paused(tmp_path, "capture", "build", path)

    async def submit(call):
        waiting = asyncio.create_task(call("next_batch", max_items=100))
        await asyncio.sleep(0.5)
        assert not waiting.done()  # 命令列正在使用，要等它完成
        assert paused.resume()[0] == 0
        batch = await waiting
        assert batch["items"]
        items = [fake(item) for item in batch["items"]]
        return (await call("submit_translations", batch=batch["batch"], translations=items))["accepted"]

    accepted = run(submit, agent(path.parent, "demo"))
    found = {r.uid: r for r in records.load(path)}
    assert accepted and all(found[uid].translation for uid in accepted)
    assert {r.uid for r in late} >= set(accepted)
    assert ws.read_build(path)["written"] and not set(accepted) & set(ws.read_build(path)["written"])


# ================================================================ 4 順序與批次


@pytest.mark.parametrize("order", [(4, 2, 1, 3), (4, 3, 2, 1), (1, 2, 3, 4, 1, 2, 3, 4)], ids=str)
def test_4a_order_does_not_matter(order, tmp_path):
    path = pair_workspace(tmp_path)
    result = rebuild(path, order)
    assert result.failed == [] and result.report.new_issues == []
    assert state(path) == reference(1, 2, 3, 4, pairs=True)


def test_4b_only_batch_4(tmp_path):
    path = pair_workspace(tmp_path)
    result = rebuild(path, [4])
    assert result.failed == [] and result.report.new_issues == []
    text = built(path, SHOP).read_text(encoding="utf-8")
    assert "Rusty Sword" in text and "Blacksmith" not in text


def test_4d_extract_again_keeps_translations(tmp_path):
    path = workspace(tmp_path)
    before = {r.uid: (r.status, r.translation) for r in records.load(path)}
    rebuild(path)
    extract(path)  # 讀的是原圖，不受成品影響
    assert {r.uid: (r.status, r.translation) for r in records.load(path)} == before
    rebuild(path)
    assert state(path) == reference(1, 2, 3, 4)


@pytest.mark.parametrize("text", ["=== 100% ===", "Chapter One"])
def test_4e_extract_again_keeps_manual_decisions(text, tmp_path):
    """使用者依說明文件把 skip 改成 translated 並填入譯文，或把不想翻的改成 skip；重新抽取後不能不見。"""
    path = workspace(tmp_path)

    def change(record):
        if record.raw_text_joined == text:
            if record.status == records.SKIP:
                record.status, record.translation = records.TRANSLATED, "=== 百分之百 ==="
            else:
                record.status, record.translation = records.SKIP, None
            return True

    [record] = edit_records(path, change)
    extract(path)
    [after] = [r for r in records.load(path) if r.uid == record.uid]
    assert (after.status, after.translation) == (record.status, record.translation)


def test_4f_edited_translation_replaces_the_old_one(tmp_path):
    path = workspace(tmp_path)
    rebuild(path)
    old = {}

    def change(record):
        if record.raw_text_joined in ("Chapter One", "Supply Box", "Follow the smoke to the north.", "The gate opens"):
            old[record.raw_text_joined] = record.translation
            record.translation = "新的譯文"
            return True

    touched = edit_records(path, change)
    assert len(touched) == 4
    rebuild(path)
    assert validate(path).new_issues == []
    assert old["Chapter One"] not in built(path, INTRO).read_text(encoding="utf-8")
    assert old["Follow the smoke to the north."] not in built(path, LANG).read_text(encoding="utf-8")
    chunks = b"".join(data for _, data in Region(built(path, REGION).read_bytes(), "r.0.-1.mca", None).chunks())
    assert old["Supply Box"].encode() not in chunks and old["The gate opens"].encode() not in chunks
    assert chunks.count("新的譯文".encode()) == 2


REVERTS = {
    "one_of_many": (2, INTRO, lambda r: r.raw_text_joined == "Chapter One"),
    "only_one_in_file": (
        2, "map/datapacks/quest.zip/data/quest/function/talk/1.mcfunction",
        lambda r: r.file.endswith("talk/1.mcfunction"),
    ),
    "pack_mcmeta": (1, "map/datapacks/extras/pack.mcmeta", lambda r: r.file == "datapacks/extras/pack.mcmeta"),
    "whole_lang_file": (1, LANG, lambda r: r.file == "resources.zip/assets/quest/lang/en_us.json"),
    "level_name": (3, "map/level.dat", lambda r: r.kind == "level_name"),
    "sign_in_region": (3, REGION, lambda r: r.raw_text_joined.startswith("Silent Archive")),
}  # fmt: skip


@pytest.mark.parametrize("status", ["skip", "pending"])
@pytest.mark.parametrize("case", REVERTS)
def test_4g_reverted_record_goes_back_to_the_original_text(case, status, tmp_path):
    """已寫入後把一筆改回 skip／pending 再產生：地圖要還原成原文，和從來沒寫過一樣。"""
    batch, file, chosen = REVERTS[case]

    def change(record):
        if chosen(record) and record.translation:
            record.status, record.translation = status, None
            return True

    never = workspace(tmp_path / "never")
    edit_records(never, change)
    rebuild(never, [batch])
    path = workspace(tmp_path / "used")
    rebuild(path, [batch])
    edit_records(path, change)
    result = rebuild(path, [batch])
    if case == "whole_lang_file":  # 沒有 zh_tw.json，或每個鍵都是原文，效果相同
        chinese = json.loads(built(path, file).read_bytes()) if built(path, file).exists() else {}
        english = json.loads(built(path, file.replace("zh_tw", "en_us")).read_bytes())
        assert all(english[key] == value for key, value in chinese.items()), result
        return
    assert built(path, file).read_bytes() == built(never, file).read_bytes(), result.files


def test_4h_reverted_pair_goes_back_everywhere(tmp_path):
    """成對改寫的名稱改回 skip：顯示與比對兩邊都要回到原文。"""
    path = pair_workspace(tmp_path)
    rebuild(path)

    def change(record):
        if record.risk == "LOGIC_BOUND" and record.translation:
            record.status, record.translation = records.SKIP, None
            return True

    edit_records(path, change)
    rebuild(path, [4])
    chunks = b"".join(data for _, data in Region(built(path, REGION).read_bytes(), "r.0.-1.mca", None).chunks())
    gate = built(path, "map/datapacks/extras/data/extras/function/gate.mcfunction").read_text(encoding="utf-8")
    shop = built(path, SHOP).read_text(encoding="utf-8")
    issues = [issue.message for issue in validate(path).new_issues]
    assert chunks.count(b"Silver Coin") == 2
    assert '"Silver Coin"' in gate, f"函式還在比對中文名稱，但物品已經改回英文；validate 的新問題：{issues}"
    assert shop.count("Blacksmith") == 2


def test_4j_pair_with_different_translations_stays_consistent(tmp_path):
    """已寫入後，把同名的兩個物品改成不同的譯名：整組要一起保留英文，兩邊仍要一致。"""

    def change_world(world):
        add_pair_across_files(world)
        give = world / "datapacks/extras/data/extras/function/reward.mcfunction"
        give.write_bytes(b'give @p gold_nugget[custom_name="Silver Coin"]\n')

    path = translated_workspace(MAP, tmp_path, change_world)
    rebuild(path)

    def change(record):
        if record.raw_text_joined == "Silver Coin" and record.source_type == "region":
            record.translation = "銀幣"
            return True

    edit_records(path, change)
    result = rebuild(path, [4])
    chunks = b"".join(data for _, data in Region(built(path, REGION).read_bytes(), "r.0.-1.mca", None).chunks())
    folder = "map/datapacks/extras/data/extras/function"
    places = {
        "箱子裡的物品": chunks.count(b"Silver Coin") == 2,
        "函式的比對條件": "Silver Coin" in built(path, f"{folder}/gate.mcfunction").read_text(encoding="utf-8"),
        "函式給的物品": "Silver Coin" in built(path, f"{folder}/reward.mcfunction").read_text(encoding="utf-8"),
    }
    issues = [issue.message for issue in validate(path).new_issues]
    assert set(places.values()) == {True} and issues == [], f"是原文嗎：{places}；validate 的新問題：{issues}"
    assert {"name": "Silver Coin", "reason": patch.NAME_IS_MIXED} in result.kept_english


# ================================================================ 5 還原


def restored(tmp_path: Path, keep: int) -> tuple[Path, dict]:
    """依序多選一批，產生四次，再還原到只有前 keep 批的那一次。"""
    path = workspace(tmp_path)
    before = {}
    for last in range(1, 5):
        result = rebuild(path, range(1, last + 1))
        before[result.snapshot] = state(path)
    name = sorted(before)[keep - 1]
    restore(path, name)
    return path, before[name]


@pytest.mark.parametrize("keep", [1, 2, 3])
def test_5a_statuses_match_the_map(keep, tmp_path):
    path, before = restored(tmp_path, keep)
    assert state(path) == before == reference(*range(1, keep + 1))
    assert not_built(path) > 0


@pytest.mark.parametrize("keep", [1, 2, 3])
def test_5b_remaining_batches_can_be_applied(keep, tmp_path):
    path, _ = restored(tmp_path, keep)
    rebuild(path)
    assert state(path) == reference(1, 2, 3, 4)


def test_5c_rollback_to_an_older_translation(tmp_path):
    """還原到改譯文之前的狀態，再還原一次能回到改過之後。"""
    path = workspace(tmp_path)
    first = rebuild(path, [2])

    def change(record):
        if record.raw_text_joined == "Chapter One":
            record.translation = "第二版"
            return True

    edit_records(path, change)
    rebuild(path, [2])
    later = state(path)
    restore(path, first.snapshot)
    assert "第二版" not in built(path, INTRO).read_text(encoding="utf-8")
    assert "第二版" not in {r.translation for r in records.load(path)}
    restore(path, snapshots.list_all(path)[0].id)
    assert "第二版" in built(path, INTRO).read_text(encoding="utf-8")
    assert state(path) == later


@pytest.mark.parametrize("keep", [1, 3])
def test_5d_export_after_restore(keep, tmp_path):
    path, _ = restored(tmp_path, keep)
    assert validate(path).new_issues == []
    never = workspace(tmp_path / "never")
    rebuild(never, range(1, keep + 1))
    assert contents(export(path)) == contents(export(never))


@pytest.mark.parametrize("stage", ["replace", "half", "write:1", "ready", "swap"])
def test_5f_a_killed_restore_is_finished_later(stage, tmp_path):
    """還原到一半被強制結束：譯文不能新舊混在一起，再執行任何指令就會做完。"""
    path = workspace(tmp_path)
    first = rebuild(path, [2])
    old = state(path)
    edit_records(path, lambda r: r.raw_text_joined == "Chapter One" and (setattr(r, "translation", "第二版"), True))
    glossary.save(path, [Term("Lantern", "燈籠", True)])
    rebuild(path)
    product_before = product(path)
    Paused(tmp_path, stage, "restore", path, first.snapshot).kill()
    ws.tidy(path)
    assert product(path) == product_before
    with ws.lock(path):
        assert (path / records.STRINGS).read_bytes() == old["strings"]
        assert (path / glossary.GLOSSARY).exists() is False or glossary.load(path) != [Term("Lantern", "燈籠", True)]
    assert main(["build", str(path)]) == 0  # 沒有另外選批次，沿用快照當時的
    assert state(path) == old and leftovers(path) == []
    assert ws.read_build(path)["batches"] == [2]
    rebuild(path)
    assert ws.read_build(path)["batches"] == [1, 2, 3, 4]  # 還原做完之後，預設又是全部


@pytest.mark.skipif(os.name != "nt", reason="只有 Windows 會鎖住開啟中的檔案")
def test_5g_building_again_finishes_a_restore_blocked_by_the_game(tmp_path, capsys):
    """還原時舊的成品被占用：照訊息關閉後再按一次產生，要得到快照當時的成品。"""
    path = workspace(tmp_path)
    first = rebuild(path, [2])
    old = state(path)
    rebuild(path)
    with built(path, SHOP).open("rb"):
        code, output = run_main(capsys, "restore", path, first.snapshot)
    assert code == 1 and "再按一次產生" in output
    assert run_main(capsys, "build", path)[0] == 0
    assert state(path) == old


def test_5h_disk_full_while_restoring(tmp_path, capsys):
    """還原到一半磁碟滿：說明原因與下一步，仍能列出快照；清出空間後接著做完。"""
    path = workspace(tmp_path)
    first = rebuild(path, [2])
    old = state(path)
    edit_records(path, lambda r: r.raw_text_joined == "Chapter One" and (setattr(r, "translation", "第二版"), True))
    rebuild(path)
    complete = product(path)

    def full():
        raise OSError(28, "No space left on device")

    for command in (["restore", path, first.snapshot], ["build", path], ["translate", path, "--engine", "fake"]):
        with driver.installed("strings", full):
            code, output = run_main(capsys, *command)
        assert code == 1 and "磁碟空間不足" in output and "請清出空間" in output and "還原還沒做完" in output
        assert product(path) == complete
    with driver.installed("strings", full):
        code, output = run_main(capsys, "snapshots", path)
    assert code == 0 and first.snapshot in output
    assert run_main(capsys, "build", path)[0] == 0
    assert state(path) == old


def test_5i_another_snapshot_can_be_used_when_a_restore_cannot_be_finished(tmp_path, capsys):
    path = workspace(tmp_path)
    first = rebuild(path, [2])
    second = rebuild(path)
    old = state(path)
    edit_records(path, lambda r: r.raw_text_joined == "Chapter One" and (setattr(r, "translation", "第二版"), True))
    third = rebuild(path)
    edit_records(path, lambda r: r.raw_text_joined == "Chapter One" and (setattr(r, "translation", "第三版"), True))
    interrupted("replace", lambda: restore(path, third.snapshot))
    file = path / "snapshots/data" / f"{snapshots.get(path, third.snapshot).files[records.STRINGS]}.gz"
    file.write_bytes(b"x")
    code, output = run_main(capsys, "build", path)
    assert code == 1 and "請選另一份" in output
    assert run_main(capsys, "restore", path, second.snapshot)[0] == 0
    assert state(path) == old and leftovers(path) == []
    assert first.snapshot in [item.id for item in snapshots.list_all(path)]


# ================================================================ 6 特殊或惡意的輸入


def make_zip(path: Path, files: dict[str, bytes], level: str | None = "World/level.dat") -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as file:
        if level is not None:
            save_level(path.parent / "level.tmp", "Test", 4440, "1.21.8")
            file.write(path.parent / "level.tmp", level)
            (path.parent / "level.tmp").unlink()
        for name, data in files.items():
            info = zipfile.ZipInfo("x")
            info.filename = name
            info.compress_type = zipfile.ZIP_DEFLATED
            file.writestr(info, data)
    return path


def whole_flow(source: Path, workspaces: Path) -> Path:
    """匯入到寫入四批，中間不能有未預期的例外。"""
    path = scan(source, workspaces, "demo").path
    extract(path)
    translate(path, FakeEngine(), None)
    assert rebuild(path).report.new_issues == []
    return path


def written(path: Path) -> list[str]:
    """寫進成品的原文。"""
    uids = ws.read_build(path)["written"]
    return [r.raw_text_joined for r in records.load(path) if r.uid in uids]


UNSAFE = ["../evil.txt", "World/../../evil.txt", "/evil.txt", "C:/evil.txt", "C:evil.txt", "..\\evil.txt",
          "\\\\?\\C:\\evil.txt", "World/..\\..\\evil.txt"]  # fmt: skip


@pytest.mark.parametrize("name", UNSAFE)
def test_6a_paths_that_escape_are_refused(name, tmp_path):
    source = make_zip(tmp_path / "map.zip", {name: b"evil"})
    with pytest.raises(WorkspaceError, match="不安全"):
        scan(source, tmp_path / "workspaces")
    assert list((tmp_path / "workspaces").iterdir() if (tmp_path / "workspaces").exists() else []) == []


@pytest.mark.parametrize("form", ["drive", "root"])
def test_6b_server_copy_stays_in_its_folder(form, tmp_path):
    """「世界資料夾/C:/…」去掉開頭後變成絕對路徑：validate --server 用的 export_world 不能寫到外面。"""
    outside = tmp_path / "outside"
    outside.mkdir()
    target = (outside / "evil.txt").as_posix()
    name = f"World/{target}" if form == "drive" else f"World/{target[2:]}"  # 例如 World//Users/…
    source = make_zip(tmp_path / "map.zip", {name: b"evil"})
    try:
        path = scan(source, tmp_path / "workspaces").path
    except WorkspaceError:
        return
    assert contents(export(path)) == contents(source)
    try:
        ws.export_world(path, tmp_path / "server-world")
    except WorkspaceError:
        pass
    assert list(outside.iterdir()) == [], "寫到工作資料夾以外的絕對路徑"


AWKWARD = {
    "World/CON": b"1",
    "World/aux.txt": b"2",
    "World/data/nul.dat": b"3",
    "World/trailing ": b"4",
    "World/dot.": b"5",
    "World/Case.txt": b"6",
    "World/case.TXT": b"7",
    "World/a:b": b"8",
    "World/what?.png": b"9",
    "World/" + "long/" * 60 + "x.txt": b"10",
    "outside/README.txt": b"11",
}


def test_6c_awkward_names_survive_the_whole_flow(tmp_path):
    source = make_zip(tmp_path / "map.zip", AWKWARD)
    path = whole_flow(source, tmp_path / "workspaces")
    before = dict(contents(source))
    after = dict(contents(export(path)))
    assert {n for n in before if before[n] != after.get(n)} <= {"World/level.dat"}
    assert set(before) == set(after)


@pytest.mark.parametrize("name", [n for n in AWKWARD if n.startswith("World/")], ids=lambda n: n[6:20])
def test_6d_server_copy_with_awkward_names(name, tmp_path):
    """validate --server 把 zip 地圖寫成資料夾時，遇到放不下的檔名不能中斷。"""
    path = scan(make_zip(tmp_path / "map.zip", {name: b"x"}), tmp_path / "workspaces", "demo").path
    try:
        ws.export_world(path, tmp_path / "server-world")
    except OSError as error:
        pytest.fail(f"{type(error).__name__}: {error}")
    assert (tmp_path / "server-world/level.dat").exists()


@pytest.mark.skipif(os.name != "nt", reason="比對 Windows 的大小寫規則")
def test_6e_names_windows_treats_as_equal():
    """程式用 casefold 判斷檔名是否重複，Windows 用自己的大寫表。
    Windows 認為相同的字元，casefold 也必須相同，否則後寫入的檔案會蓋掉前一個。"""
    import ctypes

    upper = ctypes.WinDLL("ntdll").RtlUpcaseUnicodeChar
    upper.restype, upper.argtypes = ctypes.c_wchar, [ctypes.c_wchar]
    groups: dict[str, set[str]] = {}
    for code in [*range(0x20, 0xD800), *range(0xE000, 0x10000)]:
        groups.setdefault(upper(chr(code)), set()).add(chr(code).casefold())
    assert {key: values for key, values in groups.items() if len(values) > 1} == {}


def test_6f_symbolic_link_entry_stays_a_plain_file(tmp_path):
    source = make_zip(tmp_path / "map.zip", {})
    with zipfile.ZipFile(source, "a") as file:
        info = zipfile.ZipInfo("World/link")
        info.create_system, info.external_attr = 3, 0o120777 << 16
        file.writestr(info, "../../../outside")
    path = scan(source, tmp_path / "workspaces").path
    assert not built(path, "map/link").is_symlink() and built(path, "map/link").read_bytes() == b"../../../outside"
    exported = export(path)
    assert contents(exported) == contents(source)
    with zipfile.ZipFile(exported) as file:
        assert file.getinfo("World/link").external_attr == 0o120777 << 16


@pytest.mark.parametrize("nested", [False, True], ids=["map", "pack"])
def test_6g_encrypted_zip(nested, tmp_path):
    pack = make_zip(tmp_path / "pack.zip", {"pack.mcmeta": b"{}"}, level=None)
    source = pack if not nested else None
    if nested:
        data = bytearray(pack.read_bytes())
        data[data.index(b"PK\x01\x02") + 8] |= 1
        source = make_zip(tmp_path / "map.zip", {"World/datapacks/pack.zip": bytes(data)})
        result = scan(source, tmp_path / "workspaces")
        assert "密碼" in result.warnings[0]
        with zipfile.ZipFile(export(result.path)) as exported:
            assert exported.read("World/datapacks/pack.zip") == bytes(data)
        return
    source = make_zip(tmp_path / "map.zip", {})
    data = bytearray(source.read_bytes())
    data[data.index(b"PK\x01\x02") + 8] |= 1
    source.write_bytes(data)
    with pytest.raises(WorkspaceError, match="密碼"):
        scan(source, tmp_path / "workspaces")


@pytest.mark.parametrize("nested", [False, True], ids=["map", "pack"])
def test_6h_zip_bomb(nested, tmp_path, monkeypatch):
    """宣告的大小超過上限時拒絕；上限調小，只用 20 MB 測。"""
    monkeypatch.setattr(sources, "MAX_BYTES", 5_000_000)
    files = {"World/zeros": bytes(20_000_000)}
    if nested:
        files = {"World/resources.zip": make_zip(tmp_path / "pack.zip", files, level=None).read_bytes()}
    source = make_zip(tmp_path / "map.zip", files)
    assert source.stat().st_size < 100_000
    with pytest.raises(WorkspaceError, match="拒絕匯入"):
        scan(source, tmp_path / "workspaces")
    assert list((tmp_path / "workspaces").iterdir()) == []


def test_6i_zip_that_lies_about_its_size(tmp_path):
    """目錄宣告 10 位元組、實際 20 MB：不能寫出超過宣告的量，也不能留下半成品。"""
    source = make_zip(tmp_path / "map.zip", {"World/zeros": bytes(20_000_000)})
    data = source.read_bytes().replace(struct.pack("<I", 20_000_000), struct.pack("<I", 10))
    source.write_bytes(data)
    with pytest.raises(WorkspaceError, match="無法讀取"):
        scan(source, tmp_path / "workspaces")
    assert list((tmp_path / "workspaces").iterdir()) == []


def nested_nbt(depth: int) -> bytes:
    return b"\x0a\x00\x00" + b"\x0a\x00\x01a" * depth + b"\x00" * (depth + 1)


LEVELS = {
    "empty": b"",
    "random": bytes(range(256)) * 8,
    "truncated": None,
    "garbage_inside": gzip.compress(b"not nbt at all"),
    "no_data": gzip.compress(b"\x0a\x00\x00\x00"),
    "text_version": gzip.compress(nbt_bytes('{Data:{DataVersion:"4440"}}')),
    "huge_length": gzip.compress(b"\x0a\x00\x00\x07\x00\x01a\x7f\xff\xff\xff"),
    "deep": gzip.compress(nested_nbt(5000)),
}


@pytest.mark.parametrize("case", LEVELS)
def test_6j_damaged_level_dat(case, tmp_path, capsys):
    data = LEVELS[case]
    if data is None:
        save_level(tmp_path / "level.dat", "Test", 4440, "1.21.8")
        data = (tmp_path / "level.dat").read_bytes()[:-30]
    source = make_zip(tmp_path / "map.zip", {"World/level.dat": data}, level=None)
    code, output = run_main(capsys, "scan", source, "--workspaces", tmp_path / "workspaces")
    assert code == 1 and "level.dat" in output
    assert not (tmp_path / "workspaces").exists() or list((tmp_path / "workspaces").iterdir()) == []


CHUNK = "{{DataVersion:4440,xPos:{x},zPos:0,block_entities:[{{id:\"minecraft:chest\",x:1,y:1,z:1,CustomName:\"{name}\"{more}}}]}}"


def chunk(name: str, more: str = "", x: int = 0) -> bytes:
    return zlib.compress(nbt_bytes(CHUNK.format(name=name, more=more, x=x)))


def region_world(tmp_path: Path, region: bytes, name: str = "r.0.0.mca", extra: dict | None = None) -> Path:
    files = {f"World/region/{name}": region, **(extra or {})}
    return make_zip(tmp_path / "map.zip", files)


def two_chunks() -> bytes:
    return region_bytes({0: chunk("Alpha Box"), 1: chunk("Beta Box", x=1)})


REGIONS = {
    "empty": lambda: b"",
    "short_header": lambda: two_chunks()[:5000],
    "cut_in_second_chunk": lambda: two_chunks()[: 3 * 4096 + 20],
    "length_past_the_end": lambda: two_chunks()[: 3 * 4096] + b"\x7f\xff\xff\xff" + two_chunks()[3 * 4096 + 4 :],
    "negative_length": lambda: two_chunks()[: 3 * 4096] + b"\xff\xff\xff\xff" + two_chunks()[3 * 4096 + 4 :],
    "zero_length": lambda: two_chunks()[: 3 * 4096] + b"\x00\x00\x00\x00" + two_chunks()[3 * 4096 + 4 :],
    "location_in_header": lambda: b"\x00\x00\x00\x00" + b"\x00\x00\x01\x01" + two_chunks()[8:],
    "garbage_chunk": lambda: two_chunks()[: 3 * 4096 + 5] + b"\xaa" * 40 + two_chunks()[3 * 4096 + 45 :],
}


@pytest.mark.parametrize("case", REGIONS)
def test_6k_damaged_region_is_kept_and_the_rest_translated(case, tmp_path):
    data = REGIONS[case]()
    path = whole_flow(region_world(tmp_path, data), tmp_path / "workspaces")
    after = built(path, "map/region/r.0.0.mca").read_bytes()
    if case in ("empty", "short_header"):
        assert after == data
        return
    names = written(path)
    assert "Alpha Box" in names or case == "location_in_header" 
    assert any(r.reason == "damaged_chunk" for r in records.load(path)) 
    assert after[3 * 4096 : 4 * 4096] == data[3 * 4096 : 4 * 4096], "損壞的區塊要原樣保留"


@pytest.mark.parametrize("second", ["乙箱", None], ids=["both", "first_only"])
def test_6l_overlapping_sectors(second, tmp_path):
    """第一個區塊宣告 2 個扇區但只用到 1 個，第二個區塊就放在後面那一個；遊戲兩個都讀得到。
    譯文變長時不能把第二個區塊蓋掉。"""
    import random

    noise = random.Random(1)
    pad = f',pad:[B;{",".join(str(noise.randrange(-128, 128)) + "b" for _ in range(3890))}]'
    lines = "".join(noise.choice("abcdefghijklmnopqrstuvwxyz") for _ in range(20))
    first = chunk("Alpha " + lines, pad)
    size = len(first) + 5
    assert 4096 - 60 < size <= 4096, size
    data = bytearray(region_bytes({0: first, 1: chunk("Beta Box", x=1)}))
    data[3] = 2
    path = scan(region_world(tmp_path, bytes(data)), tmp_path / "workspaces", "demo").path
    extract(path)

    def change(record):
        if record.raw_text_joined.startswith("Alpha"):
            record.status, record.translation = "translated", "這個箱子的名稱翻譯之後變得比原文長很多很多" * 6
        elif record.raw_text_joined == "Beta Box" and second:
            record.status, record.translation = "translated", second
        else:
            return False
        return True

    edit_records(path, change)
    rebuild(path, [3])
    print("validate 的新問題：", [issue.message for issue in validate(path).new_issues])
    region = Region(built(path, "map/region/r.0.0.mca").read_bytes(), "r.0.0.mca", None)
    after = dict(region.chunks())
    assert region.problems == [], "其中一個區塊被另一個蓋掉了"
    assert (second or "Beta Box").encode() in after[1]


def external_world(world: Path) -> None:
    """第 0 個區塊超過 1 MB，內容在另外的 c.0.-32.mcc。"""
    text = '{{DataVersion:4440,xPos:0,zPos:-32,block_entities:[{}],pad:[B;{}]}}'.format(
        '{id:"minecraft:chest",x:1,y:1,z:-500,CustomName:"Huge Vault"},'
        '{id:"minecraft:command_block",x:2,y:1,z:-500,Command:"tellraw @a \\"The vault opens\\""}',
        ",".join(["1b"] * 1000),
    )
    raw = nbt_bytes(text)
    marker = raw.index(b"\x07\x00\x03pad") + 6
    raw = raw[:marker] + struct.pack(">i", 1_100_000) + bytes(1_100_000) + raw[marker + 4 + 1000 :]
    data = bytearray(region_bytes({0: b""}, 3 | 128))
    (world / "region/r.0.-1.mca").write_bytes(data)
    (world / "region/c.0.-32.mcc").write_bytes(raw)


def test_6m_external_chunk_built_twice(tmp_path):
    """重複產生的結果要相同；內容放在 .mcc 的區塊也一樣。"""
    path = translated_workspace(MAP, tmp_path, external_world)
    first = rebuild(path, [3])
    assert first.failed == []
    assert "map/region/c.0.-32.mcc" in first.files
    before = product(path)
    remove_tree(path / ws.BUILT)
    assert rebuild(path, [3]).failed == []
    assert product(path) == before


def test_6n_external_chunk_with_the_next_batch(tmp_path):
    path = translated_workspace(MAP, tmp_path, external_world)
    assert rebuild(path, [3, 4]).failed == []
    content = built(path, "map/region/c.0.-32.mcc").read_bytes()
    assert b"Huge Vault" not in content and b"The vault opens" not in content


def pair_in_external_chunk(world: Path) -> None:
    """機關比對的物品放在 .mcc 的箱子裡，比對條件在函式裡。"""
    external_world(world)
    add_pair_across_files(world)
    gate = world / "datapacks/extras/data/extras/function/gate.mcfunction"  # 同一個檔案還有另一組名稱
    gate.write_bytes(
        gate.read_bytes()
        + b'summon villager ~ ~ ~ {CustomName:"Toll Keeper"}\n'
        + b'execute if entity @e[type=villager,name="Toll Keeper"] run say Toll paid\n'
    )
    path = world / "region/c.0.-32.mcc"
    old = nbt_bytes('{x:{id:"minecraft:chest",x:1,y:1,z:-500,CustomName:"Huge Vault"}}')[7:-1]
    new = nbt_bytes(
        '{x:{id:"minecraft:chest",x:1,y:1,z:-500,CustomName:"Huge Vault",Items:[{Slot:0b,id:"minecraft:gold_nugget",'
        'count:1,components:{"minecraft:custom_name":"Silver Coin"}}]}}'
    )[7:-1]
    raw = path.read_bytes()
    assert raw.count(old) == 1
    path.write_bytes(raw.replace(old, new))


@pytest.mark.parametrize("order", [(4,), (3, 4), (1, 2, 3, 4)], ids=str)
def test_6u_pair_in_an_external_chunk_stays_consistent(order, tmp_path):
    """箱子裡的物品名稱與函式的比對條件，不論選了哪幾批都要一致，否則機關會壞掉。"""
    path = translated_workspace(MAP, tmp_path, pair_in_external_chunk)
    rebuild(path, order)
    [name] = {r.translation for r in records.load(path) if r.raw_text_joined == "Silver Coin"}
    gate = built(path, "map/datapacks/extras/data/extras/function/gate.mcfunction").read_text(encoding="utf-8")
    item = built(path, "map/region/c.0.-32.mcc").read_bytes()
    in_gate, in_item = "Silver Coin" not in gate, b"Silver Coin" not in item
    issues = [issue.message for issue in validate(path).new_issues]
    assert in_gate == in_item, f"函式已翻譯：{in_gate}，物品已翻譯：{in_item}；validate 的新問題：{issues}"


@pytest.mark.parametrize("depth", [400, 600, 5000])
def test_6p_deep_nbt(depth, tmp_path):
    deep = zlib.compress(b"\x0a\x00\x00" + b"\x09\x00\x0eblock_entities" + b"\x0a\x00\x00\x00\x01"
                         + b"\x0a\x00\x01a" * depth + b"\x00" * (depth + 1) + b"\x00")  # fmt: skip
    data = region_bytes({0: chunk("Alpha Box"), 1: deep})
    path = whole_flow(region_world(tmp_path, data), tmp_path / "workspaces")
    after = built(path, "map/region/r.0.0.mca").read_bytes()
    assert after[3 * 4096 :] == data[3 * 4096 :]
    assert "Alpha Box" in written(path)


def _deep_text(form: str, depth: int) -> dict[str, bytes]:
    pack = b'{"pack":{"pack_format":81,"description":"Pack"}}'
    base = "World/datapacks/deep/"
    if form == "snbt_function":
        text = 'tellraw @a {"text":"Outer","extra":' + "[" * depth + '"Inner"' + "]" * depth + "}\nsay Hello there\n"
        return {f"{base}pack.mcmeta": pack, f"{base}data/deep/function/a.mcfunction": text.encode()}
    if form == "json_file":
        text = '{"a":' + "[" * depth + "]" * depth + "}"
        return {f"{base}pack.mcmeta": pack, f"{base}data/deep/loot_table/a.json": text.encode(),
                f"{base}data/deep/function/a.mcfunction": b"say Hello there\n"}  # fmt: skip
    return {f"{base}pack.mcmeta": b'{"pack":{"pack_format":81,"description":' + b"[" * depth + b'"x"' + b"]" * depth + b"}}",
            f"{base}data/deep/function/a.mcfunction": b"say Hello there\n"}  # fmt: skip


@pytest.mark.parametrize("depth", [200, 5000])
@pytest.mark.parametrize("form", ["snbt_function", "json_file", "pack_mcmeta"])
def test_6q_deep_text_does_not_stop_everything(form, depth, tmp_path):
    source = make_zip(tmp_path / "map.zip", _deep_text(form, depth))
    path = whole_flow(source, tmp_path / "workspaces")
    assert "Hello there" in written(path)


def test_6r_several_worlds(tmp_path):
    save_level(tmp_path / "level.dat", "Test", 4440, "1.21.8")
    level = (tmp_path / "level.dat").read_bytes()
    source = make_zip(tmp_path / "map.zip", {"A/level.dat": level, "B/level.dat": level}, level=None)
    with pytest.raises(WorkspaceError, match="2 個世界"):
        scan(source, tmp_path / "workspaces")


def with_git_files(world: Path) -> None:
    (world / ".git").mkdir()
    (world / ".git/config").write_bytes(b"[core]\n\tbare = true\n")
    (world / ".git/HEAD").write_bytes(b"ref: refs/heads/x\n")
    (world / ".gitignore").write_bytes(b"*\n!nothing\n")
    (world / ".gitattributes").write_bytes(
        b"* text eol=lf ident filter=lfs working-tree-encoding=UTF-16\n*.mcfunction export-ignore\n*.txt export-subst\n"
    )
    (world / "note.txt").write_bytes(b"version $Format:%H$ $Id$\r\n")
    extras = world / "datapacks/extras"
    (extras / ".gitignore").write_bytes(b"data/\n")
    (extras / ".gitattributes").write_bytes(b"* -diff merge=ours\n")


def test_6s_git_files_in_the_map_do_not_matter(tmp_path):
    path = translated_workspace(MAP, tmp_path, with_git_files)
    [source] = (tmp_path / "source").iterdir()
    assert contents(export(path)) == contents(source)
    shutil.rmtree(path / "out")
    rebuild(path)
    before, after = dict(contents(source)), dict(contents(export(path)))
    assert {n for n in before if n.startswith(".git") and before[n] != after[n]} == set()


def test_6t_server_baseline_ignores_gitattributes(tmp_path):
    """validate --server 的原圖不能受地圖裡的 export-ignore、export-subst 影響。"""
    path = translated_workspace(MAP, tmp_path, with_git_files)
    [source] = (tmp_path / "source").iterdir()
    ws.export_world(path, tmp_path / "original", original=True)
    before, after = dict(contents(source)), dict(contents(tmp_path / "original"))
    before.pop("resources.zip")
    missing, changed = set(before) - set(after), {n for n in before if n in after and before[n] != after[n]}
    assert (missing, changed) == (set(), set())


# ================================================================ 7 匯出


@pytest.mark.parametrize("form", ["folder", "zip"])
def test_7a_existing_output_is_not_overwritten(form, tmp_path, capsys):
    world = build(MAP, tmp_path / "source")
    source = world if form == "folder" else zip_folder(world, tmp_path / "map.zip")
    path = scan(source, tmp_path / "workspaces", "demo").path
    first = export(path)
    before = contents(first)
    for extra in ([], ["--out", first], ["--out", source], ["--out", path / "original"]):
        code, output = run_main(capsys, "export", path, *extra)
        assert code == 1 and "已經有東西" in output
    assert contents(first) == before
    assert [p.name for p in first.parent.iterdir()] == [first.name]


def russian(tmp_path: Path) -> Path:
    """檔名用 cp866、沒有 UTF-8 標示的 zip，像俄文 Windows 內建壓縮產生的。"""
    source = make_zip(tmp_path / "map.zip", {"XXXXX/YYYYY.txt": b"text"}, level="XXXXX/level.dat")
    data = source.read_bytes().replace(b"XXXXX", "Карта".encode("cp866")).replace(b"YYYYY", "Ключи".encode("cp866"))
    source.write_bytes(data)
    return source


def raw_names(path: Path) -> list[tuple[bytes, int]]:
    """中央目錄裡檔名的原始位元組與 UTF-8 旗標。"""
    data, names, position = path.read_bytes(), [], 0
    while (position := data.find(b"PK\x01\x02", position)) >= 0:
        flags, length = struct.unpack_from("<H", data, position + 8)[0], struct.unpack_from("<H", data, position + 28)[0]
        names.append((data[position + 46 : position + 46 + length], flags & 0x800))
        position += 46
    return names


def test_7b_names_without_the_utf8_flag_keep_their_bytes(tmp_path):
    source = russian(tmp_path)
    exported = export(whole_flow(source, tmp_path / "workspaces"))
    assert raw_names(exported) == raw_names(source)


def test_7c_files_added_later_land_in_the_same_folder(tmp_path):
    """世界資料夾名稱沒有 UTF-8 標示時，新增的檔案（例如 .mcc）要用相同的位元組，解壓後才會在同一個資料夾。"""
    source = russian(tmp_path)
    path = scan(source, tmp_path / "workspaces").path
    put_product(path, {"map/region/c.0.0.mcc": b"new"})
    names = raw_names(export(path))
    assert {name.split(b"/")[0] for name, _ in names} == {"Карта".encode("cp866")}


def test_7d_unicode_names(tmp_path):
    files = {"World/地圖說明.txt": b"1", "World/datapacks/é ñ.txt": b"2", "World/😀.txt": b"3", "World/e\u0301.txt": b"4",
             "World/\u00e9.txt": b"5"}  # fmt: skip
    source = make_zip(tmp_path / "失落的燈籠 v1.zip", files)
    exported = export(scan(source, tmp_path / "workspaces").path)
    assert exported.name == source.name and contents(exported) == contents(source)
    assert raw_names(exported) == raw_names(source)


def test_7e_long_names_in_a_folder_map(tmp_path):
    """原本的位置較短、放得下；工作區的路徑較長時，匯入與匯出要成功，或給清楚的訊息。"""
    short = Path(tempfile.gettempdir()) / f"s{os.getpid()}"
    save_level(short / "level.dat", "Test", 4440, "1.21.8")
    folder = short / ("d" * 60)
    folder.mkdir()
    name = "n" * (255 - len(str(folder.resolve())) - 6) + ".txt"
    (folder / name).write_bytes(b"x")
    try:
        path = scan(short, tmp_path / "workspaces-with-a-longer-name", "demo").path
        try:
            assert contents(export(path)) == contents(short)
        except WorkspaceError:
            pass
        except OSError as error:
            pytest.fail(f"未處理的例外：{type(error).__name__}: {str(error)[:120]}")
    finally:
        shutil.rmtree(short)


def test_7g_a_killed_export_with_long_names_does_not_block_the_next_one(tmp_path):
    """匯出到一半被強制結束，暫存裡有超過 260 字的路徑：之後的指令要能清掉它。"""
    source = Path(tempfile.mkdtemp(prefix="n"))
    try:
        save_level(source / "level.dat", "Test", 4440, "1.21.8")
        folder = source / ("d" * 60)
        folder.mkdir()
        (folder / ("n" * (250 - len(str(folder.resolve())) - 5) + ".txt")).write_bytes(b"x")
        path = scan(source, tmp_path / "workspaces-with-a-longer-name", "demo").path
    finally:
        remove_tree(source)
    assert cli("extract", path).returncode == 0
    assert cli("build", path).returncode == 0
    Paused(tmp_path, "exported", "export", path).kill()
    [left] = (path / "out").iterdir()
    assert left.name.startswith(".tmp-")
    assert max(len(str(item)) for item in long_path(left).rglob("*")) > 264
    for command in ("build", "validate", "export"):
        result = cli(command, path)
        assert result.returncode == 0, result.stderr
    assert not left.exists()


@pytest.mark.parametrize("damage", ["original", "edited", "deleted", "added", "build_json"])
def test_7h_a_changed_original_or_product_is_not_exported(damage, tmp_path, capsys):
    """原圖或成品被別的程式動過時不匯出，也不能悄悄改用英文原檔。"""
    path = workspace(tmp_path)
    rebuild(path)
    target = built(path, SHOP)
    if damage == "original":
        target = path / ORIGINAL / SHOP
        target.chmod(0o600)
    if damage == "deleted":
        target.unlink()
    elif damage == "added":
        target.with_name("extra.mcfunction").write_text("say hi")
    elif damage == "build_json":
        (path / ws.BUILT / ws.BUILD).write_text("{")
    else:
        target.write_text("say tampered")
    code, output = run_main(capsys, "export", path)
    assert code == 1 and ("重新匯入" if damage == "original" else "重新產生") in output
    assert not (path / "out").exists() or not list((path / "out").iterdir())
    if damage != "original":
        assert run_main(capsys, "build", path)[0] == 0
        assert run_main(capsys, "export", path)[0] == 0


def test_7f_untranslated_text_is_mentioned_on_export(tmp_path):
    """有譯文還沒寫入（例如漏跑第 4 批）時，匯出要提醒。"""
    path = workspace(tmp_path)
    rebuild(path, [1, 2, 3])
    result = cli("export", path)
    assert warned(result.returncode, result.stdout + result.stderr), result.stdout


# ================================================================ 8 MCP 的路徑限制


def junction(link: Path, target: Path) -> None:
    subprocess.run(["cmd", "/c", "mklink", "/J", str(link), str(target)], check=True, capture_output=True)


def test_8a_agent_cannot_import_maps(tmp_path):
    outside = build("json_1_21_4", tmp_path / "private")
    root = tmp_path / "workspaces"
    root.mkdir()

    async def scenario(call):
        for tool in ("import_map", "scan_map", "export", "build"):
            assert (await call.client.call_tool(tool, {"path": str(outside)})).is_error

    run(scenario, agent(root))
    assert list(root.iterdir()) == []


@pytest.mark.skipif(os.name != "nt", reason="junction")
def test_8b_junction_inside_the_map(tmp_path):
    world = build(MAP, tmp_path / "maps")
    (tmp_path / "private").mkdir()
    (tmp_path / "private/secret.txt").write_text("secret")
    junction(world / "datapacks/linked", tmp_path / "private")

    async def scenario(call):
        status = await call.job("import_map", path=str(world))
        assert status["state"] == "failed" and "連結" in status["error"]

    (tmp_path / "workspaces").mkdir()
    run(scenario, ui(tmp_path / "workspaces"))
    assert list(tmp_path.glob("workspaces/**/secret.txt")) == []


@pytest.mark.skipif(os.name != "nt", reason="junction")
def test_8c_workspace_that_is_a_junction(tmp_path):
    """workspaces 裡的捷徑指到外面的工作區：MCP 不能透過它改到外面。"""
    outside = workspace(tmp_path / "private")
    root = tmp_path / "workspaces"
    root.mkdir()
    junction(root / "link", outside)
    select(root, "link")
    before = contents(outside)

    async def scenario(person, selected, fixed):
        assert "找不到工作區" in await person.error("select_workspace", name="link")
        assert (await person("list_workspaces"))["workspaces"] == []
        for call in (person, selected, fixed):
            assert "請先在工具包裡選一張地圖" in await call.error("next_batch")
        assert "請先在工具包裡選一張地圖" in await person.error("build")

    run(scenario, ui(root), agent(root), agent(root, "link"))
    assert contents(outside) == before


def test_8d_workspace_names(tmp_path):
    path = workspace(tmp_path)
    names = ("..", "../demo", "demo/../demo", str(path), "demo\\..", "demo ", "demo.", "demo::$DATA", "nul", "CON", "demo\n", "")

    async def scenario(call):
        for name in names:
            answer = await call.error("select_workspace", name=name)
            assert "工作區名稱不正確" in answer or "找不到工作區" in answer, (name, answer)
            select(path.parent, name)
            assert "請先在工具包裡選一張地圖" in await call.error("next_batch"), name

    before = contents(path)
    run(scenario, ui(path.parent))
    assert contents(path) == before
