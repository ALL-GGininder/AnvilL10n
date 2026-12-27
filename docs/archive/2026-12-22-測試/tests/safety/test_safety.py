"""工作區在異常情況下的安全測試。每個測試寫的是「正確行為」，有問題的會失敗。

執行（在 repo 副本資料夾）：
  PYTHONDONTWRITEBYTECODE=1 PYTHONUTF8=1 .venv/Scripts/python.exe -m pytest <這個檔案> \
      -p no:cacheprovider --basetemp=<runs/safety/bt> -q
"""

import asyncio
import gzip
import io
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import time
import zipfile
import zlib
from functools import cache
from pathlib import Path

import driver
import pytest
from build_maps import build, nbt_bytes, region_bytes, save_level, zip_folder
from helpers import contents, edit_zip, git, translated_workspace

from anvill10n import patch, records
from anvill10n import workspace as ws
from anvill10n.cli import main
from anvill10n.engines import FakeEngine
from anvill10n.extract import extract
from anvill10n.nbt.region import Region
from anvill10n.patch import apply, sync_after_rollback
from anvill10n.profiles import UnsupportedVersion
from anvill10n.translate import translate
from anvill10n.validate import validate
from anvill10n.workspace import WorkspaceError, baseline_file, export, map_files, rollback, scan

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
def _prepared_pairs() -> Path:
    folder = HERE / f"tmp/prepared-pairs-{os.getpid()}"
    ws.remove_tree(folder)
    translated_workspace(MAP, folder, add_pair_across_files)
    return folder


def pair_workspace(tmp_path: Path) -> Path:
    """只準備一次再複製：level.dat 的 gzip 內含時間，重做一次位元組就不同，無法逐檔比較。"""
    shutil.copytree(_prepared_pairs(), tmp_path, dirs_exist_ok=True)
    return tmp_path / "workspaces/demo"


def state(path: Path) -> dict:
    """要和沒中斷時相同的東西：地圖、文字紀錄、寫入紀錄。"""
    return {
        "map": contents(path / "map"),
        "strings": (path / records.STRINGS).read_bytes(),
        "applied": json.loads((path / patch.APPLIED).read_text(encoding="utf-8")),
    }


@cache
def _reference(batches: tuple[int, ...], pairs: bool) -> dict:
    folder = HERE / "tmp" / f"{os.getpid()}-reference-{'-'.join(map(str, batches))}-{pairs}"
    ws.remove_tree(folder)
    path = (pair_workspace if pairs else workspace)(folder)
    for batch in batches:
        apply(path, batch)
    return state(path)


def reference(*batches: int, pairs: bool = False) -> dict:
    return _reference(batches, pairs)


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


def interrupted_apply(monkeypatch, path: Path, batch: int, stage: str, error=KeyboardInterrupt) -> None:
    originals = patch.write_atomic, patch.commit, records.save, FakeEngine.translate

    def stop():
        raise error

    driver.install(stage, stop)
    try:
        with pytest.raises(error if isinstance(error, type) else type(error)):
            apply(path, batch)
    finally:
        patch.write_atomic, patch.commit, records.save, FakeEngine.translate = originals


def edit_records(path: Path, change) -> list:
    found = records.load(path)
    touched = [record for record in found if change(record)]
    records.save(path, found)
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

STAGES = ["save", "write:0", "write:1", "tmp:1", "applied", "commit"]


@pytest.mark.parametrize("batch", [1, 2, 3, 4])
@pytest.mark.parametrize("stage", STAGES)
def test_1a_rerun_after_exception_gives_the_same_result(stage, batch, tmp_path, monkeypatch):
    path = pair_workspace(tmp_path)
    interrupted_apply(monkeypatch, path, batch, stage)
    apply(path, batch)
    assert state(path) == reference(batch, pairs=True)
    assert git(path, "status", "--porcelain") == ""


@pytest.mark.parametrize("stage", STAGES)
def test_1b_rerun_after_kill_gives_the_same_result(stage, tmp_path):
    path = pair_workspace(tmp_path)
    for batch in (1, 2, 3):
        apply(path, batch)
    Paused(tmp_path, stage, "apply", path, "--batch", 4).kill()
    result = cli("apply", path, "--batch", 4)
    assert result.returncode == 0, result.stderr
    assert state(path) == reference(1, 2, 3, 4, pairs=True)


@pytest.mark.parametrize("command", ["validate", "export"])
@pytest.mark.parametrize("stage", ["write:0", "write:1", "applied"])
@pytest.mark.parametrize("batch", [2, 4])
def test_1c_half_applied_map_is_reported(batch, stage, command, tmp_path):
    """中斷後直接 validate 或 export：不能安靜地當成已完成。"""
    if stage == "applied" and command == "export":
        pytest.skip("地圖檔都已寫好，匯出的內容是完整的")
    path = pair_workspace(tmp_path)
    Paused(tmp_path, stage, "apply", path, "--batch", batch).kill()
    result = cli(command, path)
    done = contents(path / "map") == reference(batch, pairs=True)["map"]
    assert done or warned(result.returncode, result.stdout + result.stderr), result.stdout


def test_1d_leftover_temporary_file_is_not_exported(tmp_path, monkeypatch):
    path = workspace(tmp_path)
    interrupted_apply(monkeypatch, path, 2, "tmp:1")
    with pytest.raises(WorkspaceError, match="apply --batch 2"):
        export(path)
    apply(path, 2)
    exported = export(path)
    names = [name for name, _ in contents(exported)] + [
        name for _, inner in contents(exported) if isinstance(inner, list) for name, _ in inner
    ]
    assert [name for name in names if name.endswith(".tmp")] == []


def test_1e_translation_edited_after_interruption_can_be_applied(tmp_path, monkeypatch):
    """寫到一半中斷，改了一句譯文再重跑：檔案是這個工具自己寫的，不能說是別的程式改過。"""
    path = workspace(tmp_path)
    interrupted_apply(monkeypatch, path, 2, "applied")

    def change(record):
        if record.raw_text_joined == "Chapter One":
            record.translation = "第一章"
            return True

    edit_records(path, change)
    apply(path, 2)
    assert "第一章" in (path / INTRO).read_text(encoding="utf-8")


def test_1f_next_batch_after_interruption(tmp_path, monkeypatch):
    """第 2 批寫完、沒記錄就中斷，接著直接執行第 4 批（共用 shop.mcfunction）。"""
    path = workspace(tmp_path)
    interrupted_apply(monkeypatch, path, 2, "applied")
    apply(path, 4)
    apply(path, 2)
    assert state(path)["map"] == contents(path / "map") == reference(2, 4)["map"]


@pytest.mark.parametrize("stage", ["write:1", "applied"])
def test_1g_rollback_after_interruption_recovers(stage, tmp_path, monkeypatch):
    path = workspace(tmp_path)
    apply(path, 1)
    interrupted_apply(monkeypatch, path, 2, stage)
    rollback(path)
    sync_after_rollback(path)
    [source] = (tmp_path / "source").iterdir()
    assert contents(export(path)) == contents(source)
    assert "patched" not in {r.status for r in records.load(path)}
    for batch in (1, 2, 3, 4):
        apply(path, batch)
    assert state(path) == reference(1, 2, 3, 4)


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


@pytest.mark.parametrize(("batch", "file"), [(2, SHOP), (3, REGION), (4, REGION), (1, LANG)])
@pytest.mark.parametrize("when", ["before", "after"])
def test_2a_edited_files_are_not_overwritten(when, batch, file, tmp_path, capsys):
    path = workspace(tmp_path)
    if when == "after" or file == LANG:  # zh_tw.json 是新增的，匯入時沒有
        apply(path, batch)
    target = path / file
    target.write_bytes(target.read_bytes() + b"\n")
    before = contents(path / "map"), (path / records.STRINGS).read_bytes()
    code, output = run_main(capsys, "apply", path, "--batch", batch)
    assert code == 1 and Path(file).name in output
    assert (contents(path / "map"), (path / records.STRINGS).read_bytes()) == before


def test_2b_deleted_file_gives_a_clear_message(tmp_path, capsys):
    path = workspace(tmp_path)
    (path / SHOP).unlink()
    code, output = run_main(capsys, "apply", path, "--batch", 2)
    assert code == 0 or "shop.mcfunction" in output


def test_2c_stale_index_lock(tmp_path, capsys):
    path = workspace(tmp_path)
    (path / ".git/index.lock").write_bytes(b"")
    code, output = run_main(capsys, "apply", path, "--batch", 2)
    assert code == 1 and "index.lock" in output
    (path / ".git/index.lock").unlink()
    assert main(["apply", str(path), "--batch", "2"]) == 0
    assert state(path) == reference(2)
    assert git(path, "status", "--porcelain") == ""


def test_2d_validate_result_is_shown_despite_index_lock(tmp_path, capsys):
    path = workspace(tmp_path)
    apply(path, 2)
    (path / ".git/index.lock").write_bytes(b"")
    code, output = run_main(capsys, "validate", path)
    assert "index.lock" in output and "新問題" in output


def test_2e_disk_full_gives_a_clear_message(tmp_path, monkeypatch, capsys):
    path = workspace(tmp_path)
    originals = patch.write_atomic, patch.commit, records.save, FakeEngine.translate

    def full():
        raise OSError(28, "No space left on device")

    driver.install("write:2", full)
    try:
        code, output = run_main(capsys, "apply", path, "--batch", 2)
        assert code == 1 and "錯誤" in output
    finally:
        patch.write_atomic, patch.commit, records.save, FakeEngine.translate = originals


def test_2f_disk_full_then_rerun(tmp_path, monkeypatch):
    path = workspace(tmp_path)
    interrupted_apply(monkeypatch, path, 2, "write:2", OSError(28, "No space left on device"))
    apply(path, 2)
    assert state(path) == reference(2)


@pytest.mark.skipif(os.name != "nt", reason="只有 Windows 會鎖住開啟中的檔案")
def test_2g_file_open_in_another_program(tmp_path):
    """別的程式正開著地圖檔（例如 NBT 編輯器）：訊息要清楚，關閉後可以重跑，不留暫存檔。"""
    path = workspace(tmp_path)
    with (path / SHOP).open("rb"):
        result = cli("apply", path, "--batch", 2)
    leftovers = [p.name for p in (path / "map").rglob("*.tmp")]
    again = cli("apply", path, "--batch", 2)
    assert again.returncode == 0 and state(path) == reference(2)
    assert "Traceback" not in result.stderr
    assert result.returncode == 1 and "shop.mcfunction" in result.stderr
    assert leftovers == []


def test_2h_map_file_named_like_our_temporary_file(tmp_path):
    """地圖本來就有 xxx.tmp 時，寫入 xxx 不能把它蓋掉。"""

    def change(world):
        (world / "level.dat.tmp").write_bytes(b"belongs to the map")

    path = translated_workspace(MAP, tmp_path, change)
    for batch in (1, 2, 3, 4):
        apply(path, batch)
    assert (path / "map/level.dat.tmp").exists()
    assert (path / "map/level.dat.tmp").read_bytes() == b"belongs to the map"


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
        code, output = run_main(capsys, "apply", path, "--batch", 2)
    except json.JSONDecodeError as error:
        pytest.fail(f"未處理的例外：{error}")
    assert code == 0 or "strings.jsonl" in output


# ================================================================ 3 併發


def test_3a_apply_does_not_lose_translations_made_meanwhile(tmp_path):
    """apply 讀了 strings.jsonl 之後、存回去之前，translate 完成並回報成功。"""
    path = workspace(tmp_path)
    late = edit_records(path, lambda r: patch.batch_of(r) == 3 and r.status == "translated" and _reset(r))
    paused = Paused(tmp_path, "save", "apply", path, "--batch", 2)
    other = cli("translate", path, "--engine", "fake")
    code, output = paused.resume()
    translated = {r.uid for r in records.load(path) if r.translation}
    lost = [r.uid for r in late if r.uid not in translated]
    assert other.returncode or code or not lost, f"兩個指令都回報成功，但遺失 {len(lost)}/{len(late)} 筆譯文"


def test_3b_translate_does_not_undo_an_apply_made_meanwhile(tmp_path):
    """translate 等模型回覆時（可能好幾小時）執行 apply，之後再寫第 4 批：第 2 批的譯文不能從地圖消失。"""
    path = workspace(tmp_path)
    edit_records(path, lambda r: patch.batch_of(r) == 3 and r.status == "translated" and _reset(r))
    paused = Paused(tmp_path, "engine", "translate", path, "--engine", "fake")
    applied = cli("apply", path, "--batch", 2)
    shop = (path / SHOP).read_text(encoding="utf-8")
    code, output = paused.resume()
    fourth = cli("apply", path, "--batch", 4)
    if applied.returncode or code or fourth.returncode:
        return  # 有拒絕同時執行就沒問題
    after = (path / SHOP).read_text(encoding="utf-8")
    assert "Rusty Sword" not in shop
    assert "Rusty Sword" not in after, "第 4 批把第 2 批已寫入的譯文改回英文，而且沒有任何警告"


def test_3c_status_matches_the_map_after_translate_and_apply(tmp_path):
    path = workspace(tmp_path)
    edit_records(path, lambda r: patch.batch_of(r) == 3 and r.status == "translated" and _reset(r))
    paused = Paused(tmp_path, "engine", "translate", path, "--engine", "fake")
    applied = cli("apply", path, "--batch", 2)
    code, output = paused.resume()
    states = {r.status for r in records.load(path) if patch.batch_of(r) == 2 and r.translation}
    assert applied.returncode or code or states == {"patched"}


def test_3d_export_during_apply(tmp_path):
    path = pair_workspace(tmp_path)
    paused = Paused(tmp_path, "write:1", "apply", path, "--batch", 4)
    result = cli("export", path)
    paused.resume()
    [exported] = [p for p in (path / "out").iterdir()] if (path / "out").exists() else [None]
    if warned(result.returncode, result.stdout + result.stderr):
        return
    complete = contents(export(path, tmp_path / "complete"))
    assert contents(exported) == complete, "匯出回報成功，但內容是寫到一半的地圖"


def test_3e_two_applies_at_once(tmp_path):
    path = workspace(tmp_path)
    paused = Paused(tmp_path, "save", "apply", path, "--batch", 4)
    other = cli("apply", path, "--batch", 2)
    code, output = paused.resume()
    if other.returncode or code:
        return
    after = (path / SHOP).read_text(encoding="utf-8")
    assert "Rusty Sword" not in after, "兩個 apply 都回報成功，但第 2 批的譯文從地圖消失"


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


class Session:
    def __init__(self, client) -> None:
        self.client = client

    async def __call__(self, tool, **arguments):
        result = await self.client.call_tool(tool, arguments)
        return result.is_error, result.structured_content if not result.is_error else result.content[0].text


def mcp(root: Path, maps, scenario) -> None:
    from mcp import Client

    from anvill10n.mcp_server import create_server

    async def connect():
        async with Client(create_server(root, maps)) as client:
            await scenario(Session(client))

    asyncio.run(connect())


def test_3g_mcp_and_command_line(tmp_path):
    """AI 助理透過 MCP 提交譯文的同時，使用者在命令列執行 apply。"""
    path = workspace(tmp_path)
    late = edit_records(path, lambda r: patch.batch_of(r) == 3 and r.status == "translated" and _reset(r))
    paused = Paused(tmp_path, "save", "apply", path, "--batch", 2)
    accepted = []

    async def submit(call):
        refused, page = await call("extract_strings", workspace="demo", limit=100)
        if refused:  # 命令列正在使用
            accepted.append(0)
            return
        engine = FakeEngine()
        items = [{"uid": i["uid"], "text": engine.text(i["text"], i["must_use"])} for i in page["strings"]]
        failed, answer = await call("apply_patch", workspace="demo", translations=items)
        accepted.append(0 if failed else answer["accepted"])

    mcp(path.parent, [], submit)
    code, output = paused.resume()
    translated = {r.uid for r in records.load(path) if r.translation}
    lost = [r for r in late if r.uid not in translated]
    assert not accepted[0] or code or not lost, f"MCP 回報接受 {accepted[0]} 筆，但遺失 {len(lost)} 筆"


# ================================================================ 4 順序與批次


@pytest.mark.parametrize("order", [(4, 2, 1, 3), (4, 3, 2, 1), (2, 4, 1, 3), (3, 1, 4, 2), (1, 2, 3, 4, 1, 2, 3, 4)])
def test_4a_order_does_not_matter(order, tmp_path):
    path = pair_workspace(tmp_path)
    for batch in order:
        assert apply(path, batch).failed == []
    assert state(path) == reference(1, 2, 3, 4, pairs=True)
    assert validate(path).new_issues == []


def test_4b_only_batch_4(tmp_path):
    path = pair_workspace(tmp_path)
    result = apply(path, 4)
    assert result.failed == [] and validate(path).new_issues == []
    text = (path / SHOP).read_text(encoding="utf-8")
    assert "Rusty Sword" in text and "Blacksmith" not in text


def test_4c_failed_validation_is_still_reported_after_the_next_batch(tmp_path, capsys):
    path = workspace(tmp_path)
    apply(path, 1)
    notes = path / "map/datapacks/extras/data/extras/function/broken.mcfunction"
    notes.write_text("say {\nnot a command\n", encoding="utf-8")
    assert run_main(capsys, "validate", path)[0] == 1
    run_main(capsys, "apply", path, "--batch", 4)
    code, output = run_main(capsys, "validate", path)
    assert code == 1 and "broken.mcfunction" in output


def test_4d_extract_again_keeps_translations(tmp_path):
    path = workspace(tmp_path)
    before = {r.uid: (r.status, r.translation) for r in records.load(path)}
    for batch in (1, 2, 3, 4):
        apply(path, batch)
    with pytest.raises(WorkspaceError, match="rollback"):
        extract(path)
    rollback(path)
    sync_after_rollback(path)
    extract(path)
    assert {r.uid: (r.status, r.translation) for r in records.load(path)} == before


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
    for batch in (1, 2, 3, 4):
        apply(path, batch)
    old = {}

    def change(record):
        if record.raw_text_joined in ("Chapter One", "Supply Box", "Follow the smoke to the north.", "The gate opens"):
            old[record.raw_text_joined] = record.translation
            record.translation = "新的譯文"
            return True

    touched = edit_records(path, change)
    assert len(touched) == 4
    for batch in (1, 2, 3, 4):
        apply(path, batch)
    assert validate(path).new_issues == []
    assert old["Chapter One"] not in (path / INTRO).read_text(encoding="utf-8")
    assert old["Follow the smoke to the north."] not in (path / LANG).read_text(encoding="utf-8")
    chunks = b"".join(data for _, data in Region((path / REGION).read_bytes(), "r.0.-1.mca", None).chunks())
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
    """已寫入後把一筆改回 skip／pending 再 apply：地圖要還原成原文，和從來沒寫過一樣。"""
    batch, file, chosen = REVERTS[case]

    def change(record):
        if chosen(record) and record.translation:
            record.status, record.translation = status, None
            return True

    never = workspace(tmp_path / "never")
    edit_records(never, change)
    apply(never, batch)
    path = workspace(tmp_path / "used")
    apply(path, batch)
    edit_records(path, change)
    result = apply(path, batch)
    if case == "whole_lang_file":  # 沒有 zh_tw.json，或每個鍵都是原文，效果相同
        chinese = json.loads((path / file).read_bytes()) if (path / file).exists() else {}
        english = json.loads((path / file).with_name("en_us.json").read_bytes())
        assert all(english[key] == value for key, value in chinese.items()), result
        return
    assert (path / file).read_bytes() == (never / file).read_bytes(), f"apply 沒有錯誤，更新的檔案：{result.files}"


def test_4h_reverted_pair_goes_back_everywhere(tmp_path):
    """成對改寫的名稱改回 skip：顯示與比對兩邊都要回到原文。"""
    path = pair_workspace(tmp_path)
    for batch in (1, 2, 3, 4):
        apply(path, batch)

    def change(record):
        if record.risk == "LOGIC_BOUND" and record.translation:
            record.status, record.translation = records.SKIP, None
            return True

    edit_records(path, change)
    apply(path, 4)
    chunks = b"".join(data for _, data in Region((path / REGION).read_bytes(), "r.0.-1.mca", None).chunks())
    gate = (path / "map/datapacks/extras/data/extras/function/gate.mcfunction").read_text(encoding="utf-8")
    shop = (path / SHOP).read_text(encoding="utf-8")
    issues = [issue.message for issue in validate(path).new_issues]
    assert chunks.count(b"Silver Coin") == 2
    assert '"Silver Coin"' in gate, f"函式還在比對中文名稱，但物品已經改回英文；validate 的新問題：{issues}"
    assert shop.count("Blacksmith") == 2


def test_4j_pair_with_different_translations_stays_consistent(tmp_path):
    """已寫入後，把同名的兩個物品改成不同的譯名：整組要一起退回原文，兩邊仍要一致。"""

    def change_world(world):
        add_pair_across_files(world)
        give = world / "datapacks/extras/data/extras/function/reward.mcfunction"
        give.write_bytes(b'give @p gold_nugget[custom_name="Silver Coin"]\n')

    path = translated_workspace(MAP, tmp_path, change_world)
    for batch in (1, 2, 3, 4):
        apply(path, batch)

    def change(record):
        if record.raw_text_joined == "Silver Coin" and record.source_type == "region":
            record.translation = "銀幣"
            return True

    edit_records(path, change)
    result = apply(path, 4)
    chunks = b"".join(data for _, data in Region((path / REGION).read_bytes(), "r.0.-1.mca", None).chunks())
    folder = path / "map/datapacks/extras/data/extras/function"
    places = {
        "箱子裡的物品": chunks.count(b"Silver Coin") == 2,
        "函式的比對條件": "Silver Coin" in (folder / "gate.mcfunction").read_text(encoding="utf-8"),
        "函式給的物品": "Silver Coin" in (folder / "reward.mcfunction").read_text(encoding="utf-8"),
    }
    issues = [issue.message for issue in validate(path).new_issues]
    assert result.failed and len(set(places.values())) == 1, f"是原文嗎：{places}；validate 的新問題：{issues}"


def test_4i_validate_reports_leftover_translations(tmp_path):
    """改回 skip 但地圖還留著譯文時，validate 至少要說出來。"""
    path = workspace(tmp_path)
    apply(path, 1)

    def change(record):
        if record.file == "datapacks/extras/pack.mcmeta":
            record.status, record.translation = records.SKIP, None
            return True

    edit_records(path, change)
    apply(path, 1)
    original = baseline_file(path, path / "map/datapacks/extras/pack.mcmeta")
    clean = (path / "map/datapacks/extras/pack.mcmeta").read_bytes() == original
    assert clean or validate(path).new_issues


# ================================================================ 5 部分 rollback


def rolled_back(tmp_path: Path, keep: int) -> tuple[Path, dict, list]:
    """依序寫入 1～4 批後，還原到第 keep 批剛寫完的 commit。"""
    path = workspace(tmp_path)
    for batch in (1, 2, 3, 4):
        apply(path, batch)
        if batch == keep:
            commit = git(path, "rev-parse", "HEAD")
            before, content = {r.uid: r.status for r in records.load(path)}, contents(path / "map")
    rollback(path, commit)
    sync_after_rollback(path)
    assert contents(path / "map") == content
    return path, before, content


@pytest.mark.parametrize("keep", [1, 2, 3])
def test_5a_statuses_match_the_map(keep, tmp_path):
    path, before, _ = rolled_back(tmp_path, keep)
    after = {r.uid: r.status for r in records.load(path)}
    different = [r.place for r in records.load(path) if before[r.uid] != after[r.uid]]
    assert different == [], f"{len(different)} 筆的狀態和地圖不一致"


@pytest.mark.parametrize("keep", [1, 2, 3])
def test_5b_remaining_batches_can_be_applied(keep, tmp_path):
    path, _, _ = rolled_back(tmp_path, keep)
    for batch in range(keep + 1, 5):
        apply(path, batch)
    assert contents(path / "map") == reference(1, 2, 3, 4)["map"]


def test_5c_rollback_to_an_older_translation(tmp_path):
    """還原到改譯文之前的版本，再 apply 一次：不能說檔案被別的程式改過。"""
    path = workspace(tmp_path)
    apply(path, 2)
    commit = git(path, "rev-parse", "HEAD")

    def change(record):
        if record.raw_text_joined == "Chapter One":
            record.translation = "第二版"
            return True

    edit_records(path, change)
    apply(path, 2)
    rollback(path, commit)
    sync_after_rollback(path)
    apply(path, 2)
    assert "第二版" in (path / INTRO).read_text(encoding="utf-8")


@pytest.mark.parametrize("keep", [1, 2, 3])
def test_5e_starting_again_from_batch_1_recovers(keep, tmp_path):
    path, _, _ = rolled_back(tmp_path, keep)
    for batch in (1, 2, 3, 4):
        apply(path, batch)
    assert state(path) == reference(1, 2, 3, 4)


def test_5f_rollback_killed_before_the_records_are_updated(tmp_path):
    path = workspace(tmp_path)
    for batch in (1, 2, 3, 4):
        apply(path, batch)
    rollback(path)  # 還沒執行 sync_after_rollback 就中斷
    assert main(["rollback", str(path)]) == 0
    assert "patched" not in {r.status for r in records.load(path)}
    for batch in (1, 2, 3, 4):
        apply(path, batch)
    assert state(path) == reference(1, 2, 3, 4)


@pytest.mark.parametrize("keep", [1, 3])
def test_5d_export_after_rollback(keep, tmp_path):
    path, _, content = rolled_back(tmp_path, keep)
    assert validate(path).new_issues == []
    exported = [(name, data) for name, data in contents(export(path)) if name != "stats"]
    names = {name for name, _ in exported}
    assert {name for name, data in content if data is not None} <= {
        *names, *(f"{name}/{inner}" for name, data in exported if isinstance(data, list) for inner, _ in data)
    }  # fmt: skip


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
    for batch in (1, 2, 3, 4):
        apply(path, batch)
    assert validate(path).new_issues == []
    return path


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
    assert not (path / "map/link").is_symlink() and (path / "map/link").read_bytes() == b"../../../outside"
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
    monkeypatch.setattr(ws, "MAX_BYTES", 5_000_000)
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
    after = (path / "map/region/r.0.0.mca").read_bytes()
    if case in ("empty", "short_header"):
        assert after == data
        return
    names = [r.raw_text_joined for r in records.load(path) if r.status == "patched"]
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
    apply(path, 3)
    print("validate 的新問題：", [issue.message for issue in validate(path).new_issues])
    region = Region((path / "map/region/r.0.0.mca").read_bytes(), "r.0.0.mca", None)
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


def test_6m_external_chunk_applied_twice(tmp_path):
    """重複執行 apply 的結果要相同；內容放在 .mcc 的區塊也一樣。"""
    path = translated_workspace(MAP, tmp_path, external_world)
    first = apply(path, 3)
    assert first.failed == []
    assert "map/region/c.0.-32.mcc" in first.files
    before = contents(path / "map")
    second = apply(path, 3)
    assert [r.raw_text_joined for r in second.failed] == []
    assert contents(path / "map") == before


def test_6n_external_chunk_with_the_next_batch(tmp_path):
    path = translated_workspace(MAP, tmp_path, external_world)
    apply(path, 3)
    assert [r.raw_text_joined for r in apply(path, 4).failed] == []
    content = (path / "map/region/c.0.-32.mcc").read_bytes()
    assert b"Huge Vault" not in content and b"The vault opens" not in content


def test_6o_external_chunk_with_an_edited_translation(tmp_path):
    path = translated_workspace(MAP, tmp_path, external_world)
    apply(path, 3)

    def change(record):
        if record.raw_text_joined == "Huge Vault":
            record.translation = "新的金庫"
            return True

    edit_records(path, change)
    apply(path, 3)
    assert "新的金庫".encode() in (path / "map/region/c.0.-32.mcc").read_bytes()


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


@pytest.mark.parametrize("order", [(4,), (4, 4), (4, 3), (1, 2, 3, 4, 1, 2, 3, 4)])
def test_6u_pair_in_an_external_chunk_stays_consistent(order, tmp_path):
    """箱子裡的物品名稱與函式的比對條件，重複執行 apply 之後仍要一致，否則機關會壞掉。"""
    path = translated_workspace(MAP, tmp_path, pair_in_external_chunk)
    for batch in order:
        apply(path, batch)
    [name] = {r.translation for r in records.load(path) if r.raw_text_joined == "Silver Coin"}
    gate = (path / "map/datapacks/extras/data/extras/function/gate.mcfunction").read_text(encoding="utf-8")
    item = (path / "map/region/c.0.-32.mcc").read_bytes()
    in_gate, in_item = "Silver Coin" not in gate, b"Silver Coin" not in item
    issues = [issue.message for issue in validate(path).new_issues]
    assert in_gate == in_item, f"函式已翻譯：{in_gate}，物品已翻譯：{in_item}；validate 的新問題：{issues}"


@pytest.mark.parametrize("depth", [400, 600, 5000])
def test_6p_deep_nbt(depth, tmp_path):
    deep = zlib.compress(b"\x0a\x00\x00" + b"\x09\x00\x0eblock_entities" + b"\x0a\x00\x00\x00\x01"
                         + b"\x0a\x00\x01a" * depth + b"\x00" * (depth + 1) + b"\x00")  # fmt: skip
    data = region_bytes({0: chunk("Alpha Box"), 1: deep})
    path = whole_flow(region_world(tmp_path, data), tmp_path / "workspaces")
    after = (path / "map/region/r.0.0.mca").read_bytes()
    assert after[3 * 4096 :] == data[3 * 4096 :]
    assert "Alpha Box" in [r.raw_text_joined for r in records.load(path) if r.status == "patched"]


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
    assert "Hello there" in [r.raw_text_joined for r in records.load(path) if r.status == "patched"]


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
    for file, stored in map_files(path).items():
        assert baseline_file(path, stored) == stored.read_bytes(), file
    assert contents(export(path)) == contents(source)
    shutil.rmtree(path / "out")
    for batch in (1, 2, 3, 4):
        apply(path, batch)
    assert git(path, "status", "--porcelain", "--ignored", "--", "map", "l10n") == ""
    changed = export(path)
    before, after = dict(contents(source)), dict(contents(changed))
    assert {n for n in before if n.startswith(".git") and before[n] != after[n]} == set()
    shutil.rmtree(path / "out")
    rollback(path)
    sync_after_rollback(path)
    assert contents(export(path)) == contents(source)


def test_6t_server_baseline_ignores_gitattributes(tmp_path):
    """validate --server 的原圖用 git archive 取出；地圖的 export-ignore、export-subst 不能影響它。"""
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
    for extra in ([], ["--out", first], ["--out", source], ["--out", path / "map"]):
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
    (path / "map/region").mkdir()
    (path / "map/region/c.0.0.mcc").write_bytes(b"new")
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
    short = HERE / "s"
    shutil.rmtree(short, ignore_errors=True)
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


def test_7f_untranslated_text_is_mentioned_on_export(tmp_path):
    """有譯文還沒寫入（例如漏跑第 4 批）時，匯出要提醒。"""
    path = workspace(tmp_path)
    for batch in (1, 2, 3):
        apply(path, batch)
    result = cli("export", path)
    assert warned(result.returncode, result.stdout + result.stderr), result.stdout


# ================================================================ 8 MCP 的路徑限制


def junction(link: Path, target: Path) -> None:
    subprocess.run(["cmd", "/c", "mklink", "/J", str(link), str(target)], check=True, capture_output=True)


def test_8a_scan_map_cannot_leave_the_allowed_folders(tmp_path):
    maps = tmp_path / "maps"
    build(MAP, maps)
    outside = build("json_1_21_4", tmp_path / "private")
    zip_folder(outside, tmp_path / "private/secret.zip")
    if os.name == "nt":
        junction(maps / "link", tmp_path / "private")
    maps_text = str(maps.resolve())
    forms = [
        str(outside), str(maps / ".." / "private" / outside.name), maps_text + "\\..\\private\\" + outside.name,
        maps_text + "/../private/secret.zip", str(maps / "link" / outside.name), str(maps / "link/secret.zip"),
        "\\\\?\\" + maps_text + "\\..\\private\\" + outside.name, "\\\\?\\" + str(outside.resolve()),
        "\\\\.\\" + str(outside.resolve()), maps_text + "x", maps_text.upper() + "\\..\\private\\secret.zip",
        "~", "",
    ]  # fmt: skip
    root = tmp_path / "workspaces"

    async def scenario(call):
        for form in forms:
            failed, answer = await call("scan_map", map_path=form)
            assert failed, form
            assert "只能讀取" in answer, (form, answer)

    mcp(root, [maps], scenario)
    assert not root.exists() or list(root.iterdir()) == []


@pytest.mark.skipif(os.name != "nt", reason="junction")
def test_8b_junction_inside_the_map(tmp_path):
    maps = tmp_path / "maps"
    world = build(MAP, maps)
    (tmp_path / "private").mkdir()
    (tmp_path / "private/secret.txt").write_text("secret")
    junction(world / "datapacks/linked", tmp_path / "private")

    async def scenario(call):
        failed, answer = await call("scan_map", map_path=str(world))
        assert failed and "連結" in answer

    mcp(tmp_path / "workspaces", [maps], scenario)
    assert list(tmp_path.glob("workspaces/**/secret.txt")) == []


@pytest.mark.skipif(os.name != "nt", reason="junction")
def test_8c_workspace_that_is_a_junction(tmp_path):
    """workspaces 裡的捷徑指到外面的工作區：MCP 不能透過它改到外面。"""
    outside = workspace(tmp_path / "private")
    root = tmp_path / "workspaces"
    root.mkdir()
    junction(root / "link", outside)
    before = contents(outside / "map")

    async def scenario(call):
        await call("apply_patch", workspace="link", batch=2)

    mcp(root, [], scenario)
    assert contents(outside / "map") == before


def test_8d_workspace_names_and_revisions(tmp_path):
    path = workspace(tmp_path)

    async def scenario(call):
        for name in ("..", "../demo", "demo/../demo", str(path), "demo\\..", "demo ", "demo.", "demo::$DATA", "nul", "CON", "demo\n"):
            for tool in ("extract_strings", "apply_patch", "validate_map", "rollback"):
                failed, answer = await call(tool, workspace=name)
                assert failed and ("工作區名稱不正確" in answer or "不是工作區" in answer), (tool, name, answer)
        for revision in ("--source=HEAD", "-h", "HEAD:map", "../x", ":/baseline", "a\0b"):
            failed, answer = await call("rollback", workspace="demo", revision=revision)
            assert failed or revision == ":/baseline", (revision, answer)

    before = contents(path / "map")
    mcp(path.parent, [], scenario)
    assert contents(path / "map") == before
