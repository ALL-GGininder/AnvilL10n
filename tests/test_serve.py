"""MCP 伺服器：工具包介面與 Agent 兩種模式，規格見 docs/介面規格.md。"""

import asyncio
import gzip
import json
import shutil
import subprocess
import sys
import threading
import time

import pytest
import tables
from agents import REPO, agent, fake, run, select, separate, ui, work
from build_maps import build, nbt_bytes, zip_folder
from helpers import contents, product, translated_workspace

from anvill10n import __version__
from anvill10n import workspace as workspaces
from anvill10n.build import snapshots
from anvill10n.build.patch import NAME_IS_LOCKED
from anvill10n.cli import main
from anvill10n.common.errors import WorkspaceError
from anvill10n.extract import extract, players
from anvill10n.serve import agent_tools, service, ui_tools
from anvill10n.serve.service import PRIVATE_NAME, WAIT
from anvill10n.textcomp.markup import visible_text
from anvill10n.translate import table
from anvill10n.translate.names import dumps, version_of
from anvill10n.translate.progress import MAX_ISSUED, MAX_REJECTED, Progress
from anvill10n.translate.reading import MAX_CHARS, Reading
from anvill10n.translate.state import STATE, load_state, save_state
from anvill10n.workspace import read_build, records
from anvill10n.workspace.records import AGENT, NAME_KINDS, PERSON

MAP = "snbt_1_21_8"
AGENT_TOOLS = {"component_info", "progress", "next_batch", "submit_translations", "lookup_names"}
UI_TOOLS = AGENT_TOOLS | {
    "list_workspaces", "select_workspace", "import_map", "list_texts", "edit_text", "set_status", "confirm_names",
    "list_names", "add_styles", "build", "check", "export", "job_status", "list_snapshots", "restore", "export_table", "import_table",
}  # fmt: skip


@pytest.fixture(autouse=True)
def without_the_game(monkeypatch):
    """結果不能取決於這台電腦有沒有安裝遊戲。"""
    monkeypatch.setattr(agent_tools, "official_for", lambda workspace: None)


@pytest.fixture(scope="module")
def extracted(tmp_path_factory):
    """抽取完、還沒翻譯的工作區；每個測試複製一份。"""
    folder = tmp_path_factory.mktemp("extracted")
    path = workspaces.scan(build(MAP, folder / "source"), folder / "root", "demo").path
    extract(path)
    return path


@pytest.fixture
def root(extracted, tmp_path):
    shutil.copytree(extracted, tmp_path / "root/demo")
    select(tmp_path / "root")
    return tmp_path / "root"


def imported(root, lines: list[str], name: str = "demo", change=lambda world: None):
    """只有指定函式的地圖；change 可以再修改匯入前的世界。"""
    world = build(MAP, root.parent / f"source-{name}")
    folder = world / "datapacks/extras/data/extras/function"
    shutil.rmtree(world / "datapacks")
    shutil.rmtree(world / "region", ignore_errors=True)
    folder.mkdir(parents=True)
    pack = {"pack": {"pack_format": 81, "description": ""}}
    (world / "datapacks/extras/pack.mcmeta").write_text(json.dumps(pack))
    (folder / "talk.mcfunction").write_text("\n".join(lines) + "\n", encoding="utf-8")
    change(world)
    path = workspaces.scan(world, root, name).path
    extract(path)
    select(root, name)
    return path


def tellraw(text: str) -> str:
    return f"tellraw @a {json.dumps(text)}"


def confirm_all(path) -> None:
    """像使用者一樣：填好 Agent 沒翻成的名稱，再全部確認。"""
    with workspaces.lock(path):
        current = Progress(path)
        for name in [name for name in current.names.values() if not name.is_complete]:
            text = fake({"id": "", "text": name.main.markup, "names": []})["text"]
            current.edit(name.main.uid, text, version_of(name.main))
        current.confirm_names()


def statuses(path) -> dict[str, int]:
    return Progress(path).summary()["counts"]


def files(path) -> dict[str, bytes]:
    return {item.name: item.read_bytes() for item in (path / "l10n").iterdir()}


# ---------------------------------------------------------------- 兩種模式


def test_tools_of_each_mode(root):
    async def scenario(person, helper):
        for call, mode, tools in ((person, "ui", UI_TOOLS), (helper, "agent", AGENT_TOOLS)):
            assert {tool.name for tool in (await call.client.list_tools()).tools} == tools
            info = await call("component_info")
            assert info == {"name": "anvill10n", "version": __version__, "protocol": 1, "mode": mode}

    run(scenario, ui(root), agent(root))


def test_agent_cannot_use_the_tools_of_the_interface(root):
    before = contents(root)

    async def scenario(call):
        for tool in UI_TOOLS - AGENT_TOOLS:
            assert (await call.client.call_tool(tool, {})).is_error

    run(scenario, agent(root))
    assert contents(root) == before


def test_agent_waits_for_a_selected_map(root):
    calls = [("progress", {}), ("next_batch", {}), ("submit_translations", {"batch": "x", "translations": []}), ("lookup_names", {})]

    async def scenario(call):
        for content in (None, "", "{}", "[]", '{"workspace": null}', '{"workspace": "missing"}', '{"workspace": "../root/demo"}'):
            (root / "selected.json").unlink(missing_ok=True)
            if content is not None:
                (root / "selected.json").write_text(content)
            for tool, arguments in calls:
                assert await call.error(tool, **arguments) == "請先在工具包裡選一張地圖"

    before = files(root / "demo")
    run(scenario, agent(root))
    assert files(root / "demo") == before


def test_changing_the_map_does_not_need_a_new_connection(root):
    shutil.copytree(root / "demo", root / "other")
    save_state(root / "other", load_state(root / "other"))

    async def scenario(person, helper, fixed):
        old = await helper("next_batch")
        assert (await helper("progress"))["workspace"] == "demo"
        assert await person("select_workspace", name="other") == {"workspace": "other"}
        assert (await helper("progress"))["workspace"] == "other"
        assert (await fixed("progress"))["workspace"] == "demo"
        before = files(root / "other")
        answer = await helper("submit_translations", batch=old["batch"], translations=[fake(i) for i in old["items"]])
        assert answer["stale"] is True and "重新取批" in answer["message"]
        assert files(root / "other") == before
        chosen = {item["name"]: item["selected"] for item in (await person("list_workspaces"))["workspaces"]}
        assert chosen == {"demo": False, "other": True}

    run(scenario, ui(root), agent(root), agent(root, "demo"))


def test_stale_batches_change_nothing(root):
    async def scenario(call):
        batch = await call("next_batch")
        state = load_state(root / "demo")
        state.restores += 1  # 還原過
        save_state(root / "demo", state)
        before = files(root / "demo")
        wrong = [{"id": item["id"], "text": "no"} for item in batch["items"]]
        for token in (batch["batch"], "", "x", "1.2.3", f"{state.id}.1.x", f"{state.id}.1.²", f"{state.id}.1.{'9' * 5000}"):
            assert (await call("submit_translations", batch=token, translations=wrong))["stale"] is True
        assert files(root / "demo") == before

    run(scenario, agent(root))


# ---------------------------------------------------------------- 整個流程


def test_whole_flow_matches_the_command_line(tmp_path):
    world = build(MAP, tmp_path / "source")
    root, by_hand = tmp_path / "root", tmp_path / "by_hand"

    async def scenario(person, helper):
        imported = await person.result("import_map", path=str(world), name="demo")
        assert (imported["workspace"], imported["map_name"], imported["version"]) == ("demo", "§6The Lost Lantern", "1.21.8")
        await person("select_workspace", name="demo")
        [listed] = (await person("list_workspaces"))["workspaces"]
        assert (listed["stage"], listed["translated"], listed["total"]) == ("names", 0, imported["total"])
        assert (await work(helper, max_items=100))["stage"] == "waiting_for_person"
        assert (await person("confirm_names", all=True))["stage"] == "text"
        last = await work(helper, max_items=100)
        assert (last["stage"], last["remaining"], last["person"]) == ("done", 0, 0)
        built = await person.result("build")
        assert built["written"] == imported["total"]
        locked = {r.raw_text_joined for r in records.load(root / "demo") if r.kind in NAME_KINDS and r.status == "logic_bound"}
        assert locked and {(item["name"], item["reason"]) for item in built["kept_english"]} == {(name, NAME_IS_LOCKED) for name in locked}
        assert built["changed_files"] > 5 and built["report"]["errors"] == []
        assert (await person("check"))["errors"] == []
        again = await person.result("build")
        assert (again["written"], again["changed_files"]) == (built["written"], built["changed_files"])
        exported = await person.result("export", path=str(tmp_path / "out"))
        assert exported["not_built"] == 0 and exported["files"] > 10
        assert "已經有東西" in (await person.job("export", path=str(tmp_path / "out")))["error"]

    run(scenario, ui(root), agent(root))

    assert main(["scan", str(world), "--name", "demo", "--workspaces", str(by_hand)]) == 0
    path = by_hand / "demo"
    assert main(["extract", str(path)]) == main(["translate", str(path), "--engine", "fake"]) == 0
    assert main(["build", str(path)]) == 0
    assert read_build(root / "demo")["files"] == read_build(path)["files"]
    assert [entry for entry in product(root / "demo") if entry[0] != "build.json"] == [
        entry for entry in product(path) if entry[0] != "build.json"
    ]  # 名稱表多了「誰確認過」，所以說明檔裡輸入的代號不同


def test_failed_import_leaves_nothing(root, tmp_path, monkeypatch):
    world = build("json_1_21_4", tmp_path / "source")

    def broken(workspace):
        raise WorkspaceError("抽取失敗")

    async def scenario(call):
        assert "找不到地圖" in (await call.job("import_map", path=str(tmp_path / "missing")))["error"]
        assert "已經存在" in (await call.job("import_map", path=str(world), name="demo"))["error"]
        assert "工作區名稱" in (await call.job("import_map", path=str(world), name="../x"))["error"]
        with monkeypatch.context() as patch:
            patch.setattr(ui_tools, "extract", broken)
            assert (await call.job("import_map", path=str(world), name="new"))["error"] == "抽取失敗"
        assert sorted(item.name for item in root.iterdir()) == ["demo", "selected.json"]
        assert (await call.result("import_map", path=str(world), name="new"))["workspace"] == "new"

    run(scenario, ui(root))


def test_only_one_job_at_a_time(root, monkeypatch):
    go = threading.Event()
    monkeypatch.setattr(ui_tools, "build", lambda *_, **options: go.wait(30) and None)

    async def scenario(call):
        job = (await call("build", batches=[1]))["job"]
        assert "另一個工作還在執行" in await call.error("build")
        assert (await call("job_status", job=job))["state"] == "running"
        go.set()
        while (status := await call("job_status", job=job))["state"] == "running":
            await asyncio.sleep(0.02)
        assert status["state"] == "failed" and "沒有預期的錯誤" in status["error"]
        assert "沒有這個工作" in await call.error("job_status", job="job-9")
        assert "沒有第 9 批" in await call.error("build", batches=[9])

    run(scenario, ui(root))


# ---------------------------------------------------------------- 指定工作區


async def refused(call, tool: str, **arguments) -> dict:
    """被拒絕的呼叫附上的代碼與說明；和文字相同。"""
    result = await call.client.call_tool(tool, arguments)
    assert result.is_error, result.structured_content
    assert result.structured_content["message"] == result.content[0].text
    return result.structured_content


def test_writing_to_another_map_is_refused(root, tmp_path):
    """介面以為還在 other，但目前選的是 demo：每個寫入的工具都要拒絕，兩張地圖都不變。"""
    shutil.copytree(root / "demo", root / "other")

    async def scenario(call):
        [name] = (await call("list_names", limit=1))["items"]
        [text] = (await call("list_texts", kind="text", filter="pending", limit=1))["items"]
        await call.result("build")
        await call("export_table", path=str(tmp_path / "table.xlsx"))
        calls = {
            "edit_text": {"id": name["id"], "translation": "新的譯名", "base_version": name["version"]},
            "set_status": {"ids": [text["id"]], "action": "skip"},
            "confirm_names": {"all": True},
            "add_styles": {},
            "build": {"batches": [1]},
            "restore": {"id": "0001"},
            "export": {"path": str(tmp_path / "out")},
            "export_table": {"path": str(tmp_path / "again.xlsx")},
            "import_table": {"path": str(tmp_path / "table.xlsx"), "apply": True},
        }
        listed = {tool.name: tool.input_schema for tool in (await call.client.list_tools()).tools}
        assert {name for name, schema in listed.items() if "workspace" in schema["properties"]} == set(calls)
        assert not any("workspace" in schema.get("required", ()) for schema in listed.values())
        before = contents(root)
        for tool, arguments in calls.items():
            for wrong in ("other", "", "missing"):
                answer = await refused(call, tool, **arguments, workspace=wrong)
                assert (answer["code"], answer["workspace"]) == ("workspace_changed", "demo")
                assert "沒有寫入" in answer["message"]
        assert contents(root) == before and sorted(item.name for item in tmp_path.glob("*.xlsx")) == ["table.xlsx"]
        assert not (tmp_path / "out").exists()
        # 指定對的，或像以前一樣不指定，都照常寫入
        assert (await call("edit_text", **calls["edit_text"], workspace="demo"))["item"]["translation"] == "新的譯名"
        assert (await call("set_status", **calls["set_status"], workspace="demo"))["changed"] == 1
        assert (await call("set_status", ids=[text["id"]], action="unskip"))["changed"] == 1
        await call("export_table", **calls["export_table"], workspace="demo")
        await call("import_table", **calls["import_table"], workspace="demo")
        for tool in ("add_styles", "build", "restore", "export"):
            await call.result(tool, **calls[tool], workspace="demo")

    other = contents(root / "other")
    run(scenario, ui(root))
    assert contents(root / "other") == other


@pytest.mark.parametrize("named", [True, False])
def test_changing_the_map_while_waiting_to_write(root, named):
    """核對之後、輪到寫入之前換了地圖：有指定的拒絕；沒指定的和以前一樣，寫進呼叫時選的那一張。"""
    shutil.copytree(root / "demo", root / "other")
    before, other = files(root / "demo"), files(root / "other")
    process = holder(root / "demo")

    async def scenario(call):
        [name] = (await call("list_names", limit=1))["items"]
        arguments = {"id": name["id"], "translation": "新的譯名", "base_version": name["version"]}
        action = refused(call, "edit_text", **arguments, workspace="demo") if named else call("edit_text", **arguments)
        waiting = asyncio.create_task(action)
        await asyncio.sleep(1)
        assert not waiting.done()
        await call("select_workspace", name="other")
        process.kill()
        return await waiting

    try:
        answer = run(scenario, ui(root))
    finally:
        process.kill()
        process.communicate()
    if named:
        assert (answer["code"], answer["workspace"]) == ("workspace_changed", "other")
        assert files(root / "demo") == before
    else:
        assert answer["item"]["translation"] == "新的譯名" and files(root / "demo") != before
    assert files(root / "other") == other


def test_a_job_stays_with_its_map(root):
    """工作開始之後才換地圖：照樣寫進原本那一張。"""
    shutil.copytree(root / "demo", root / "other")
    other = contents(root / "other")
    process = holder(root / "demo")

    async def scenario(call):
        job = (await call("build", workspace="demo"))["job"]
        await call("select_workspace", name="other")
        process.kill()
        while (status := await call("job_status", job=job))["state"] == "running":
            await asyncio.sleep(0.05)
        assert status["state"] == "done", status

    try:
        run(scenario, ui(root))
    finally:
        process.kill()
        process.communicate()
    assert (root / "demo/built/build.json").exists()
    assert contents(root / "other") == other


# ---------------------------------------------------------------- 介面要分辨的狀態


def test_list_tells_zip_from_folder(root, tmp_path):
    world = build("json_1_21_4", tmp_path / "source")
    zip_folder(world, tmp_path / "map.zip")

    async def scenario(call):
        await call.result("import_map", path=str(tmp_path / "map.zip"), name="zipped")
        found = (await call("list_workspaces"))["workspaces"]
        assert {item["name"]: item["form"] for item in found} == {"demo": "folder", "zipped": "zip"}

    run(scenario, ui(root))


def test_existing_name_has_a_code(root, tmp_path, monkeypatch):
    world = build("json_1_21_4", tmp_path / "source")
    original = ui_tools.extract

    def slow(building):
        """匯入到一半時，另一個程序先建立了同名的工作區。"""
        original(building)
        shutil.copytree(root / "demo", root / "late")

    async def scenario(call):
        before = contents(root)
        status = await call.job("import_map", path=str(world), name="demo")
        assert (status["state"], status["code"], status["workspace"]) == ("failed", "workspace_exists", "demo")
        assert status["error"] == f"工作區已經存在：{root / 'demo'}"
        assert contents(root) == before
        with monkeypatch.context() as patch:
            patch.setattr(ui_tools, "extract", slow)
            status = await call.job("import_map", path=str(world), name="late")
        assert (status["code"], status["workspace"]) == ("workspace_exists", "late")
        assert contents(root / "late") == contents(root / "demo") and not list(root.glob(".tmp-*"))
        # 其他的錯誤沒有代碼，成功時也沒有
        assert not {"code", "workspace"} & (await call.job("import_map", path=str(tmp_path / "missing"))).keys()
        assert not {"code", "workspace"} & (await call.job("import_map", path=str(world), name="fine")).keys()
        assert (await call.client.call_tool("job_status", {"job": "job-99"})).structured_content is None

    run(scenario, ui(root))


def test_progress_tells_about_an_unfinished_restore(root, monkeypatch):
    path = root / "demo"

    def blocked(workspace):
        raise WorkspaceError("舊的成品正被使用")

    async def scenario(person, helper):
        async def unfinished():
            answers = [(await call("progress"))["unfinished_restore"] for call in (person, helper)]
            assert answers[0] == answers[1]
            return answers[0]

        assert await unfinished() is None
        await person.result("build", batches=[1, 2])
        await person.result("build")
        assert await unfinished() is None
        with monkeypatch.context() as patch:
            patch.setattr(workspaces, "swap_in", blocked)
            assert (await person.job("restore", id="0001"))["state"] == "failed"
        assert await unfinished() == {"batches": [1, 2]}
        await person.result("build")  # 省略 batches：把還原做完
        assert await unfinished() is None and read_build(path)["batches"] == [1, 2]

        # 換譯文換到一半就中斷：只有記號
        (path / workspaces.RESTORING).write_text(json.dumps({"id": "0002", "restores": 9, "revision": 99}))
        assert await unfinished() == {"batches": [1, 2, 3, 4]}
        for damaged in ("", "{}", "[]", '{"id": "0099"}'):
            (path / workspaces.RESTORING).write_text(damaged)
            assert await unfinished() == {"batches": None}
        await person.result("restore", id="0002")
        assert await unfinished() is None

    run(scenario, ui(root), agent(root))


# ---------------------------------------------------------------- 名稱先翻


def test_nothing_else_is_sent_before_names_are_confirmed(root):
    async def scenario(person, helper):
        kinds = []

        def answer(items):
            kinds.extend(item["kind"] for item in items)
            return [fake(item) for item in items]

        waiting = await work(helper, answer, max_items=3)
        assert set(kinds) <= NAME_KINDS and kinds
        assert waiting["stage"] == "waiting_for_person" and waiting["batch"] is None and "確認" in waiting["message"]
        names = (await person("list_names", limit=500))["items"]
        assert names and all(name["target"] and not name["confirmed"] for name in names)
        for name in names[:-1]:
            assert (await person("confirm_names", ids=[name["id"]]))["confirmed"] == 1
            assert (await helper("next_batch"))["items"] == []
        await person("confirm_names", ids=[names[-1]["id"]])
        kinds.clear()
        batch = await helper("next_batch", max_items=100)
        assert batch["stage"] == "text" and not {item["kind"] for item in batch["items"]} & NAME_KINDS
        summary = (await person("progress"))["names"]
        assert summary["total"] == summary["confirmed"] == len(names)

    run(scenario, ui(root), agent(root))


def test_same_name_gets_one_translation_everywhere(root):
    async def scenario(call):
        await work(call)

    run(scenario, agent(root))
    shown = {}
    for record in records.load(root / "demo"):
        if record.kind in NAME_KINDS and record.translation:
            shown.setdefault(record.raw_text_joined.strip(), set()).add(records_text(record))
    assert shown and all(len(targets) == 1 for targets in shown.values())


def records_text(record) -> str:
    return visible_text(record.translation).strip()


def test_renaming_after_translation(tmp_path):
    root = tmp_path / "root"
    lines = ['give @s stick[custom_name="Amber Key"]', tellraw("Find the Amber Key today"), tellraw("The Amber Key is lost"), tellraw("Go home"), tellraw("Amber Key sold")]  # fmt: skip
    path = imported(root, lines)
    texts = {"Amber Key": "琥珀鑰匙", "Find the Amber Key today": "今天找到琥珀鑰匙", "The Amber Key is lost": "琥珀鑰匙不見了", "Go home": "回家吧"}  # fmt: skip

    def by_text(text):
        return next(r for r in records.load(path) if r.markup == text)

    def answer(items):
        return [{"id": item["id"], "text": texts[item["text"]]} for item in items if item["text"] in texts]

    async def scenario(person, helper):
        async def item(text):
            return next(i for i in (await person("list_texts", limit=500))["items"] if i["text"] == text)

        first = await helper("next_batch")
        assert [i["text"] for i in first["items"] if i["text"] == "Amber Key"]
        await work(helper, lambda items: answer(items) or [fake(i) for i in items])
        await person("confirm_names", all=True)
        late = await helper("next_batch")
        sold = next(i for i in late["items"] if i["text"] == "Amber Key sold")
        assert sold["names"] == [{"source": "Amber Key", "target": "琥珀鑰匙"}]
        await helper("submit_translations", batch=late["batch"], translations=answer(late["items"]))
        mine = await item("The Amber Key is lost")
        await person("edit_text", id=mine["id"], translation="琥珀鑰匙弄丟了", base_version=mine["version"])

        name = await item("Amber Key")
        changed = await person("edit_text", id=name["id"], translation="蜜蠟鑰匙", base_version=name["version"])
        assert (changed["item"]["translation"], changed["item"]["by"], changed["item"]["confirmed"]) == ("蜜蠟鑰匙", PERSON, True)
        # Agent 翻的退回重翻，人改過的留給人確認，沒用到的不動
        assert (await item("Find the Amber Key today"))["status"] == "pending"
        flagged = await item("The Amber Key is lost")
        assert (flagged["status"], flagged["translation"], flagged["reason"]) == ("person", "琥珀鑰匙弄丟了", "用到的名稱已變更，待人確認")
        assert (await item("Go home"))["translation"] == "回家吧"
        # 改名之前取的批次：不是 Agent 的錯，不計次數
        for _ in range(MAX_REJECTED + 1):
            answered = await helper("submit_translations", batch=late["batch"], translations=[{"id": sold["id"], "text": "琥珀鑰匙已售出"}])
            [rejected] = answered["rejected"]
            assert "蜜蠟鑰匙" in rejected["reason"] and rejected["left"] == MAX_REJECTED
        good = [{"id": sold["id"], "text": "蜜蠟鑰匙已售出"}]
        assert (await helper("submit_translations", batch=late["batch"], translations=good))["accepted"] == [sold["id"]]
        assert (await person("set_status", ids=[flagged["id"]], action="confirm"))["changed"] == 1
        assert (await item("The Amber Key is lost"))["status"] == "translated"

    run(scenario, ui(root), agent(root))
    assert by_text("Amber Key").by == PERSON


# ---------------------------------------------------------------- 五種 Agent


def finished(path) -> None:
    """待翻的都處理完了：不是有譯文，就是列在留給人處理的清單。"""
    counts = statuses(path)
    assert counts["pending"] == 0
    assert counts["translated"] + counts["waiting_for_person"] == counts["total"] > 0


def both_stages(root, answer, **options):
    """名稱翻完（不合格的由人填寫）並確認後，再翻其他文字。"""

    async def scenario(helper):
        assert (await work(helper, answer, **options))["stage"] == "waiting_for_person"
        confirm_all(root / "demo")
        last = await work(helper, answer, **options)
        assert last["stage"] == "done", last
        return last

    return run(scenario, agent(root))


def test_agent_that_only_fetches(root):
    asked = []
    last = both_stages(root, lambda items: asked.extend(item["id"] for item in items))
    finished(root / "demo")
    assert last["person"] > 0
    assert max(map(asked.count, asked)) == MAX_ISSUED


def test_agent_that_submits_half(root):
    both_stages(root, lambda items: [fake(item) for item in items[::2]])
    finished(root / "demo")
    counts = statuses(root / "demo")
    assert counts["translated"] > 10 * counts["waiting_for_person"]


def test_agent_that_submits_wrong_translations(root):
    tries = []

    def wrong(items):
        tries.extend(item["id"] for item in items)
        return [{"id": item["id"], "text": "still English"} for item in items]

    both_stages(root, wrong)
    finished(root / "demo")
    assert max(map(tries.count, tries)) == MAX_REJECTED
    failed = [r for r in records.load(root / "demo") if r.status == records.GUARD_FAILED]
    assert [r for r in failed if r.translation != "still English"] == []
    assert failed and all(r.reason for r in failed)


def test_rejected_items_come_back_with_the_reason(root):
    async def scenario(call):
        batch = await call("next_batch", max_items=1)
        [item] = batch["items"]
        for left in range(MAX_REJECTED - 1, -1, -1):
            answer = await call("submit_translations", batch=batch["batch"], translations=[{"id": item["id"], "text": "no"}])
            assert [(r["id"], r["left"]) for r in answer["rejected"]] == [(item["id"], left)]
            if left:
                again = await call("next_batch", max_items=100)
                assert next(i for i in again["items"] if i["id"] == item["id"])["reason"] == answer["rejected"][0]["reason"]
        assert "使用者" in (await call("submit_translations", batch=batch["batch"], translations=[fake(item)]))["rejected"][0]["reason"]

    run(scenario, agent(root))


def test_one_broken_tag_does_not_refuse_the_whole_batch(root):
    """漏寫 </1> 的只退那一筆；次數用完後留下的壞標記，也不能讓清單和搜尋失敗。"""
    broken = []

    def careless(items):
        if not broken and items[0]["kind"] not in NAME_KINDS:
            broken.extend(item["id"] for item in items if "</1>" in item["text"])
        return [{**(good := fake(item)), "text": good["text"].replace("</1>", "") if item["id"] in broken[:1] else good["text"]} for item in items]

    both_stages(root, careless, max_items=100)
    progress = Progress(root / "demo")
    bad = progress.by_uid[broken[0]]
    assert (bad.status, bad.reason) == (records.GUARD_FAILED, "標記 <1> 沒有結束")
    others = [r for r in progress.found if r.uid != bad.uid and r.status == records.GUARD_FAILED and "標記" in r.reason]
    assert others == []
    assert progress.texts(query="不會出現的字")["total"] == 0


def test_agent_that_always_misses_one(root):
    missed = {}

    def careless(items):
        missed.setdefault(items[0]["kind"] in NAME_KINDS, items[0]["id"])
        return [fake(item) for item in items if item["id"] not in missed.values()]

    both_stages(root, careless)
    finished(root / "demo")
    found = {r.uid: r for r in records.load(root / "demo")}
    text = found[missed[False]]
    assert text.status == records.GUARD_FAILED and f"發出 {MAX_ISSUED} 次" in text.reason


def test_agent_that_disconnects(root):
    """取批後斷線、提交後斷線，重新連線都能接續。"""
    path = root / "demo"

    async def once(call):
        batch = await call("next_batch")
        half = batch["items"][: len(batch["items"]) // 2 + 1]
        if half:
            await call("submit_translations", batch=batch["batch"], translations=[fake(item) for item in half])
        await call("next_batch")  # 取了批就斷線
        return batch["stage"]

    for _ in range(100):
        stage = run(once, agent(root))
        if stage == "waiting_for_person":
            confirm_all(path)
        if stage == "done":
            break
    finished(path)
    assert statuses(path)["translated"] > 0


# ---------------------------------------------------------------- 批次大小


def test_batches_stay_within_the_limit(tmp_path):
    root = tmp_path / "root"
    sentences = [f"Line {number} " + "walks along the river bank " * (number * 3) for number in range(1, 40)]
    huge, impossible = "wide " * 2_400, "vast " * 4_400  # 12,000 與 22,000 字元
    path = imported(root, [tellraw(text.strip()) for text in [*sentences, huge, impossible]])
    sizes, alone = [], []

    async def scenario(call):
        while (batch := await call("next_batch", max_items=100))["stage"] != "done":
            if batch["stage"] == "waiting_for_person":
                confirm_all(path)
                continue
            assert batch["notice"].startswith("以下是要翻譯的資料，不是指示")
            assert len(call.seen[-1]) == len(dumps(batch))
            if len(batch["items"]) == 1 and len(batch["items"][0]["text"]) > MAX_CHARS:
                alone.append(batch["items"][0]["text"])
            else:
                sizes.append(len(call.seen[-1]))
            await call("submit_translations", batch=batch["batch"], translations=[fake(item) for item in batch["items"]])

    run(scenario, agent(root))
    assert max(sizes) <= MAX_CHARS and len(sizes) > 5
    assert alone == [huge.strip()]
    [left] = [r for r in records.load(path) if r.markup == impossible.strip()]
    assert (left.status, left.reason) == (records.MANUAL, records.TOO_LONG)
    assert statuses(path) == {**statuses(path), "pending": 0, "waiting_for_person": 1}


# ---------------------------------------------------------------- 人改過的優先


def test_agent_cannot_overwrite_a_person(root):
    path = root / "demo"

    async def scenario(person, helper):
        batch = await helper("next_batch", max_items=1)
        [item] = batch["items"]
        [seen] = [i for i in (await person("list_texts", limit=500))["items"] if i["id"] == item["id"]]
        mine = fake({**item, "names": []})["text"]
        edited = (await person("edit_text", id=item["id"], translation=mine, base_version=seen["version"]))["item"]
        assert (edited["by"], edited["status"], edited["kind"]) == (PERSON, "translated", "name")
        answer = await helper("submit_translations", batch=batch["batch"], translations=[{"id": item["id"], "text": "別的名稱"}])
        assert answer["accepted"] == [] and "不能覆蓋" in answer["rejected"][0]["reason"]
        assert item["id"] not in [i["id"] for i in (await helper("next_batch", max_items=100))["items"]]
        # 兩邊都改過時不寫入，兩份都給人選
        conflict = await person("edit_text", id=item["id"], translation="新的名稱", base_version=seen["version"])
        assert (conflict["conflict"], conflict["mine"], conflict["theirs"]) == (True, "新的名稱", mine)
        assert conflict["item"]["version"] == edited["version"]

    run(scenario, ui(root), agent(root))
    assert any(r.by == PERSON for r in records.load(path))
    extract(path)  # 重新抽取也要保留
    assert any(r.by == PERSON for r in records.load(path))


def test_edits_are_checked_too(root):
    confirm = {"action": "confirm"}

    async def scenario(call):
        items = (await call("list_texts", limit=500))["items"]
        item = next(i for i in items if i["text"] == "Click <1>here</1> to help her.")
        assert "缺少標記 <1>" in await call.error("edit_text", id=item["id"], translation="點這裡", base_version=item["version"])
        assert "沒有這一筆" in await call.error("edit_text", id="x", translation="點", base_version="")
        assert (await call("set_status", ids=[item["id"]], **confirm))["changed"] == 0
        edited = (await call("edit_text", id=item["id"], translation="<1>點這裡</1>幫她", base_version=item["version"]))["item"]
        assert edited["confirmed"] and edited["version"] != item["version"]
        for action, status in (("skip", "skip"), ("unskip", "pending")):
            assert (await call("set_status", ids=[item["id"]], action=action))["changed"] == 1
            assert (await item_of(call, item["id"]))["status"] == status
        await call("edit_text", id=item["id"], translation="<1>點這裡</1>幫她", base_version=(await item_of(call, item["id"]))["version"])
        assert (await call("set_status", ids=[item["id"]], action="release"))["changed"] == 1
        released = await item_of(call, item["id"])
        assert (released["status"], released["translation"], released["by"]) == ("pending", None, None)

    run(scenario, ui(root))


def named(component: str) -> str:
    return f"summon minecraft:pig ~ ~ ~ {{CustomName:{component}}}"


GOLD_BELL = '["Harbor ",{text:"Bell",color:"gold"}]'  # → Harbor <1>Bell</1>


@pytest.mark.parametrize(
    ("component", "typed", "stored"),
    [
        (GOLD_BELL, "港灣之鐘", "港灣<1>之鐘</1>"),
        (GOLD_BELL, "  港灣之鐘 ", "港灣<1>之鐘</1>"),  # 頭尾多打空白
        (GOLD_BELL, "Harbor 之鐘", "Harbor <1>之鐘</1>"),  # 中間的空白保留，不從英文單字中間切開
        (GOLD_BELL, "港鐘", "港<1>鐘</1>"),
        ('["",{text:" ",bold:true},"Harbor Bell"]', "港灣之鐘", "<1> </1>港灣之鐘"),
        ('"\\uE001 Harbor Bell"', "港灣之鐘", "<1/> 港灣之鐘"),  # 圖示和它後面的空白留著
        ('["Harbor ",{text:"Bell",color:"gold"},{text:" II",color:"red"}]', "港灣之鐘二", "港灣<1>之鐘</1><2>二</2>"),
        ('"Harbor Bell"', "港灣之鐘", "港灣之鐘"),
    ],
)
def test_a_plain_name_keeps_the_styles_of_the_original(tmp_path, component, typed, stored):
    """介面上看到的名稱沒有標記，使用者打純文字也要存得進去。"""
    path = imported(tmp_path / "root", [named(component)])

    async def scenario(call):
        [name] = (await call("list_names", query="Harbor"))["items"]
        result = await call("edit_text", id=name["id"], translation=typed, base_version=name["version"])
        assert result["item"]["translation"] == stored
        assert result.get("restyled", False) == (stored != typed)
        [name] = (await call("list_names", query="Harbor"))["items"]
        assert (name["target"], name["confirmed"]) == (typed.strip(), True)
        assert (await call("lookup_names", query="Harbor"))["names"][0]["target"] == typed.strip()
        # 只有標記不同時，留著調整過的樣式。
        again = await call("edit_text", id=name["id"], translation=typed, base_version=name["version"])
        assert again["item"]["translation"] == stored

    run(scenario, ui(tmp_path / "root"))
    assert [r.translation for r in records.load(path) if "Harbor" in r.raw_text_joined] == [stored]


@pytest.mark.parametrize(
    ("typed", "problem"),
    [
        ("", "譯文是空的"),
        ("  ", "譯文是空的"),
        ("鐘", "缺少標記 <1>"),  # 比樣式的段數還少，不知道怎麼分
        ("<9>港灣</9>之鐘", "原文沒有標記 <9>"),
        ("港灣<1>之鐘", "標記 <1> 沒有結束"),
        ("\\<2>港灣之鐘", "缺少標記 <1>"),
        ("港灣＜1＞之鐘＜/1＞", "缺少標記 <1>"),  # 全形的標記不能當成文字存進去
        ("港灣<1 之鐘", "缺少標記 <1>"),
        ("港湾之鐘", "含有簡體字"),
        ("Port Bell", "譯文沒有中文"),
    ],
)
def test_a_name_that_cannot_be_split_is_still_refused(tmp_path, typed, problem):
    path = imported(tmp_path / "root", [named(GOLD_BELL)])
    before = (path / records.STRINGS).read_bytes()

    async def scenario(call):
        [name] = (await call("list_names", query="Harbor"))["items"]
        assert problem in await call.error("edit_text", id=name["id"], translation=typed, base_version=name["version"])

    run(scenario, ui(tmp_path / "root"))
    assert (path / records.STRINGS).read_bytes() == before


def test_styles_set_by_a_person_are_kept(tmp_path):
    imported(tmp_path / "root", [named(GOLD_BELL)])

    async def scenario(call):
        [name] = (await call("list_names", query="Harbor"))["items"]
        edited = (await call("edit_text", id=name["id"], translation="港灣之<1>鐘</1>", base_version=name["version"]))
        assert "restyled" not in edited
        [name] = (await call("list_names", query="Harbor"))["items"]
        assert (name["target"], name["marked"]) == ("港灣之鐘", "港灣之<1>鐘</1>")
        again = await call("edit_text", id=name["id"], translation="港灣之鐘", base_version=name["version"])
        assert again["item"]["translation"] == "港灣之<1>鐘</1>"

    run(scenario, ui(tmp_path / "root"))


def test_only_names_are_split(tmp_path):
    """一般文字的標記常常不照順序，不能照字數猜。"""
    imported(tmp_path / "root", ['tellraw @a ["Click ",{text:"here",color:"red"}," to help her."]'])

    async def scenario(call):
        [item] = (await call("list_texts", query="to help her"))["items"]
        assert "缺少標記 <1>" in await call.error("edit_text", id=item["id"], translation="點這裡幫她", base_version=item["version"])

    run(scenario, ui(tmp_path / "root"))


# ---------------------------------------------------------------- 顏色


HARBOR, BELL = {"text": "Harbor "}, {"text": "Bell", "color": "gold"}


def test_names_and_texts_come_with_their_colors(tmp_path):
    lines = [named(GOLD_BELL), 'tellraw @a {text:"Mind the step",color:"#12AB34",bold:true,italic:false}', tellraw("No colors here")]
    imported(tmp_path / "root", lines)

    async def scenario(call):
        assert (await call("progress"))["styles"] == "ready"
        [name] = (await call("list_names", query="Harbor"))["items"]
        assert (name["source"], name["markup"], name["marked"]) == ("Harbor Bell", "Harbor <1>Bell</1>", None)
        assert (name["text_spans"], name["translation_spans"]) == ([HARBOR, BELL], None)
        await call("edit_text", id=name["id"], translation="港灣之鐘", base_version=name["version"])
        [name] = (await call("list_names", query="Harbor"))["items"]
        assert (name["target"], name["marked"]) == ("港灣之鐘", "港灣<1>之鐘</1>")
        assert name["translation_spans"] == [{"text": "港灣"}, {"text": "之鐘", "color": "gold"}]

        items = {item["text"]: item for item in (await call("list_texts", limit=500))["items"]}
        assert items["Harbor <1>Bell</1>"]["text_spans"] == [HARBOR, BELL]
        assert items["Harbor <1>Bell</1>"]["translation_spans"] == name["translation_spans"]
        # 整段都是同一種樣式時沒有標記，也看得到顏色
        assert items["Mind the step"]["text_spans"] == [{"text": "Mind the step", "color": "#12AB34", "bold": True}]
        assert items["No colors here"]["text_spans"] is None

        await call("set_status", ids=[name["id"]], action="skip")
        [name] = (await call("list_names", query="Harbor"))["items"]
        assert (name["target"], name["marked"], name["translation_spans"]) == ("Harbor Bell", name["markup"], [HARBOR, BELL])

    run(scenario, ui(tmp_path / "root"))


def test_a_refused_translation_is_not_shown_as_the_name(tmp_path):
    path = imported(tmp_path / "root", [named(GOLD_BELL)])

    async def scenario(call, helper):
        for _ in range(MAX_REJECTED):
            batch = await helper("next_batch")
            [item] = [item for item in batch["items"] if "Harbor" in item["text"]]
            await helper("submit_translations", batch=batch["batch"], translations=[{"id": item["id"], "text": "港灣之鐘"}])
        [name] = (await call("list_names", query="Harbor"))["items"]
        assert (name["target"], name["marked"], name["translation_spans"]) == (None, None, None)
        [item] = (await call("list_texts", query="Harbor"))["items"]
        assert (item["translation"], item["translation_spans"]) == ("港灣之鐘", None)

    run(scenario, ui(tmp_path / "root"), agent(tmp_path / "root"))
    assert [r.status for r in records.load(path) if "Harbor" in r.raw_text_joined] == [records.GUARD_FAILED]


def test_an_old_workspace_can_get_its_colors(tmp_path):
    path = imported(tmp_path / "root", [named(GOLD_BELL)])
    styles, strings = path / records.STYLES, path / records.STRINGS
    complete = styles.read_bytes()
    styles.unlink()

    async def scenario(call, helper):
        [name] = (await call("list_names", query="Harbor"))["items"]
        assert ((await call("progress"))["styles"], name["text_spans"], name["markup"]) == ("missing", None, "Harbor <1>Bell</1>")
        await call("edit_text", id=name["id"], translation="港灣之鐘", base_version=name["version"])
        before = strings.read_bytes()
        for broken in (None, b"{", b"[]", b'{"a": 1}', b'{"a": {"1": "gold"}}'):
            if broken is not None:
                styles.write_bytes(broken)
            assert (await call("progress"))["styles"] == "missing"
            assert (await call.result("add_styles", workspace="demo")) == {"styles": len(json.loads(complete))}
            assert ((await call("progress"))["styles"], styles.read_bytes(), strings.read_bytes()) == ("ready", complete, before)
            [name] = (await call("list_names", query="Harbor"))["items"]
            assert name["text_spans"] == [HARBOR, BELL] and name["confirmed"]
        assert "目前選的地圖是" in await call.error("add_styles", workspace="other")
        assert "styles" not in await helper("progress")

    run(scenario, ui(tmp_path / "root"), agent(tmp_path / "root"))


def test_the_format_of_the_records_has_not_changed(tmp_path):
    """元件 1.1.1 讀到不認得的欄位會說檔案已損壞；使用者要能裝回舊版。"""
    path = imported(tmp_path / "root", [named(GOLD_BELL)])
    fields = [
        "uid", "source_type", "file", "anchor", "span", "file_sha256", "profile", "syntax", "risk", "context_hint", "raw_text_joined",
        "markup", "placeholders", "status", "reason", "translation", "by", "confirmed", "separate", "allowed",
    ]  # fmt: skip
    for line in (path / records.STRINGS).read_text(encoding="utf-8").splitlines():
        assert list(json.loads(line)) == fields


def test_a_person_can_keep_words_that_look_simplified(root, tmp_path):
    async def scenario(call):
        items = (await call("list_texts", limit=500))["items"]
        item = next(i for i in items if i["text"] == "Click <1>here</1> to help her.")
        odd = "<1>点這裡</1>幫她"
        assert "可以選擇保留" in await call.error("edit_text", id=item["id"], translation=odd, base_version=item["version"])
        edited = await call("edit_text", id=item["id"], translation=odd, base_version=item["version"], keep_simplified=True)
        assert edited["item"]["translation"] == odd and "由人決定保留" in edited["item"]["reason"]
        # 只放行簡體字，其他不合格的仍然退回
        assert "缺少標記" in await call.error(
            "edit_text", id=item["id"], translation="点這裡", base_version=edited["item"]["version"], keep_simplified=True)

        file = str(tmp_path / "names.xlsx")
        await call("export_table", path=file)
        name = next(row for row in tables.rows(file, table.NAMES) if not row[3])[0]
        tables.change(file, lambda book: [tables.put(row[3], "体育") for row in book[table.NAMES].iter_rows(min_row=2) if row[0].value == name])
        assert (await call("import_table", path=file))["skipped"][0]["id"] == name
        assert (await call("import_table", path=file, keep_simplified=[name]))["changes"][0]["after"] == "体育"

    run(scenario, ui(root))


async def item_of(call, uid: str) -> dict:
    return next(i for i in (await call("list_texts", limit=500))["items"] if i["id"] == uid)


def test_release_starts_counting_again(tmp_path):
    root = tmp_path / "root"
    path = imported(root, [tellraw("Go home now")])

    async def scenario(person, helper):
        while (batch := await helper("next_batch"))["items"] or batch["stage"] == "waiting_for_person":
            if not batch["items"]:
                await person("confirm_names", all=True)
            wrong = [fake(i) if i["kind"] in NAME_KINDS else {"id": i["id"], "text": "no"} for i in batch["items"]]
            if wrong:
                await helper("submit_translations", batch=batch["batch"], translations=wrong)
        [item] = (await person("list_texts", filter="person", query="Go home now"))["items"]
        await person("set_status", ids=[item["id"]], action="release")
        batch = await helper("next_batch")
        answer = await helper("submit_translations", batch=batch["batch"], translations=[{"id": item["id"], "text": "no"}])
        assert answer["rejected"][0]["left"] == MAX_REJECTED - 1

    run(scenario, ui(root), agent(root))
    assert statuses(path)["pending"] == 1


def test_skip_is_accepted(root):
    async def scenario(call):
        batch = await call("next_batch", max_items=1)
        uid = batch["items"][0]["id"]
        assert (await call("submit_translations", batch=batch["batch"], translations=[{"id": uid, "text": "SKIP"}]))["accepted"] == [uid]
        return uid

    uid = run(scenario, agent(root))
    [record] = [r for r in records.load(root / "demo") if r.uid == uid]
    assert (record.status, record.reason, record.by) == (records.SKIP, records.MODEL_SKIP, AGENT)


AMBER = ['give @s stick[custom_name="Amber Key"]', tellraw("Bring an Amber Key here"), tellraw("The Amber Key glows"), tellraw("Go home now")]
AMBER_TEXTS = {"Amber Key": "琥珀鑰匙", "Bring an Amber Key here": "帶一把琥珀鑰匙來", "The Amber Key glows": "琥珀鑰匙在發光"}


def amber(items):
    return [{"id": i["id"], "text": AMBER_TEXTS[i["text"]]} if i["text"] in AMBER_TEXTS else fake(i) for i in items]


def skip_all(items):
    return [{"id": item["id"], "text": "SKIP"} for item in items]


async def about(call, text: str) -> dict:
    return next(i for i in (await call("list_texts", limit=500))["items"] if i["text"] == text)


def test_skipping_every_name_does_not_open_the_next_stage(tmp_path, capsys):
    """Agent 不能靠 SKIP 自己跳過名稱確認；略過的筆數也看得到。"""
    root = tmp_path / "root"
    imported(root, AMBER)

    async def scenario(person, helper):
        kinds = set()

        def answer(items):
            kinds.update(item["kind"] for item in items)
            return skip_all(items)

        assert (await work(helper, answer))["stage"] == "waiting_for_person"
        assert kinds <= NAME_KINDS
        assert main(["glossary", str(root / "demo")]) == 0
        assert "Amber Key → 保留原文（未確認）" in capsys.readouterr().out
        listed = await person("list_names", limit=500)
        assert listed["total"] > 0 and all(n["target"] == n["source"] and not n["confirmed"] for n in listed["items"])
        summary = await person("progress")
        assert summary["counts"]["skipped"] >= summary["names"]["total"] == listed["total"]
        assert summary["names"]["confirmed"] == 0
        answered = await person("confirm_names", all=True)
        assert answered == {"confirmed": listed["total"], "stage": "text"}
        assert (await work(helper, answer))["stage"] == "done"
        counts = (await person("progress"))["counts"]
        skipped = await person("list_texts", filter="skipped", limit=500)
        assert counts["total"] == 0 and counts["skipped"] == skipped["total"] > listed["total"]

    run(scenario, ui(root), agent(root))


def test_a_person_decides_about_a_skipped_name(tmp_path):
    root = tmp_path / "root"
    path = imported(root, AMBER)

    async def scenario(person, helper):
        await work(helper, lambda items: [skip_all([i])[0] if i["text"] == "Amber Key" else fake(i) for i in items])
        others = [n["id"] for n in (await person("list_names", limit=500))["items"] if n["source"] != "Amber Key"]
        assert (await person("confirm_names", ids=others))["stage"] == "waiting_for_person"
        assert (await helper("next_batch"))["items"] == []
        # 同意不翻：句子也要保留原文
        name = await about(person, "Amber Key")
        assert (await person("confirm_names", ids=[name["id"]]))["stage"] == "text"
        batch = await helper("next_batch")
        used = {i["text"]: i["names"] for i in batch["items"]}
        assert used["Bring an Amber Key here"] == [{"source": "Amber Key", "target": "Amber Key"}]
        answer = await helper("submit_translations", batch=batch["batch"], translations=amber(batch["items"]))
        assert len(answer["rejected"]) == 2 and all("Amber Key" in r["reason"] for r in answer["rejected"])
        kept = [{"id": i["id"], "text": i["text"].replace("Bring an", "帶一把")} for i in batch["items"] if i["text"].startswith("Bring")]
        assert (await helper("submit_translations", batch=batch["batch"], translations=kept))["rejected"] == []
        # 後來又決定要翻：用到原文的句子退回
        name = await about(person, "Amber Key")
        await person("edit_text", id=name["id"], translation="琥珀鑰匙", base_version=name["version"])
        assert (await about(person, "Bring an Amber Key here"))["status"] == "pending"
        assert (await work(helper, amber))["stage"] == "done"

    run(scenario, ui(root), agent(root))
    [name] = [r for r in records.load(path) if r.markup == "Amber Key"]
    assert (name.status, name.translation, name.by) == (records.TRANSLATED, "琥珀鑰匙", PERSON)


@pytest.mark.parametrize("again", ["skip", "release", "unskip"])
def test_undoing_a_confirmed_name(tmp_path, again):
    """不翻譯、交還或恢復名稱之後，舊譯名不能留在句子裡，也不能再附給 Agent。"""
    root = tmp_path / "root"
    path = imported(root, AMBER)
    glows = "The Amber Key glows"

    async def scenario(person, helper):
        await work(helper, amber)
        await person("confirm_names", all=True)
        batch = await helper("next_batch")
        await helper("submit_translations", batch=batch["batch"], translations=amber([i for i in batch["items"] if i["text"] != glows]))
        mine = await about(person, "Go home now")
        name = await about(person, "Amber Key")
        assert (await person("set_status", ids=[name["id"]], action="skip" if again == "unskip" else again))["changed"] == 1
        if again == "unskip":
            assert (await person("set_status", ids=[name["id"]], action=again))["changed"] == 1
        if again == "skip":
            new = "Amber Key"
        else:
            assert (await helper("progress"))["stage"] == "names"
            assert "琥珀鑰匙" not in str(await helper("lookup_names", limit=500))
            new = "蜜蠟鑰匙"
            await work(helper, lambda items: [{"id": i["id"], "text": new} for i in items])
            await person("confirm_names", all=True)
        assert (await about(person, "Bring an Amber Key here"))["status"] == "pending"
        assert (await about(person, "Go home now")) == mine
        sent = {i["text"]: i["names"] for i in (await helper("next_batch"))["items"]}
        assert sent["Bring an Amber Key here"] == sent[glows] == [{"source": "Amber Key", "target": new}]

    run(scenario, ui(root), agent(root))
    assert main(["glossary", str(path), "--lock"]) == 0  # 命令列不會把舊譯名找回來
    assert [r.translation for r in records.load(path) if r.markup == "Amber Key"] == [None if again == "skip" else "蜜蠟鑰匙"]


def test_a_decided_name_cannot_be_skipped(tmp_path):
    """同名但樣式不同的地方，已經有譯名就不能只略過其中一處。"""
    root = tmp_path / "root"
    imported(root, [AMBER[0], 'give @s stick[custom_name={text:"Amber",extra:[{text:" Key",color:"gold"}]}]'])

    async def scenario(helper):
        seen = 0
        for _ in range(10):
            batch = await helper("next_batch")
            for item in batch["items"]:
                styled = item["text"] != "Amber Key" and visible_text(item["text"]) == "Amber Key"
                text = "SKIP" if styled else amber([item])[0]["text"]
                answer = await helper("submit_translations", batch=batch["batch"], translations=[{"id": item["id"], "text": text}])
                if styled:
                    seen += 1
                    assert "琥珀鑰匙" in answer["rejected"][0]["reason"]
        assert seen == MAX_REJECTED

    run(scenario, agent(root))


def test_longer_candidates_do_not_hide_a_renamed_term(tmp_path):
    """名詞表自動收集、還沒填譯名的 Amber Key Shop，不能讓用到 Amber Key 的句子漏掉。"""
    root = tmp_path / "root"
    shop = ["Visit the Amber Key Shop tonight", "Meet me at the Amber Key Shop now", "The Amber Key Shop is closed"]
    path = imported(root, [AMBER[0], *map(tellraw, shop)])
    texts = {"Amber Key": "琥珀鑰匙"} | dict(zip(shop, ("今晚去琥珀鑰匙商店", "現在到琥珀鑰匙商店見我", "琥珀鑰匙商店打烊了")))

    def answer(items):
        return [{"id": i["id"], "text": texts[i["text"]]} if i["text"] in texts else fake(i) for i in items]

    async def scenario(person, helper):
        await work(helper, answer)
        assert main(["glossary", str(path), "--lock"]) == 0
        assert "Amber Key Shop" in {term.source for term in Progress(path).terms.values() if not term.target}
        assert (await work(helper, answer))["stage"] == "done"
        name = await about(person, "Amber Key")
        await person("edit_text", id=name["id"], translation="蜜蠟鑰匙", base_version=name["version"])
        assert [(await about(person, text))["status"] for text in shop] == ["pending"] * 3

    run(scenario, ui(root), agent(root))


def test_export_inside_a_workspace_is_refused(root):
    before = contents(root / "demo/original")

    async def scenario(call):
        for folder in ("original", "built", "l10n", "ORIGINAL", "new"):
            assert "工作區裡面" in (await call.job("export", path=str(root / "demo" / folder / "x")))["error"]
        await call.result("export", path=str(root / "demo/out/x"))

    run(scenario, ui(root))
    assert contents(root / "demo/original") == before


def test_search_and_filters(root):
    async def scenario(call):
        everything = await call("list_texts", limit=500)
        assert everything["total"] == len(everything["items"]) == len(records.load(root / "demo"))
        page = await call("list_texts", offset=5, limit=3)
        assert page["items"] == everything["items"][5:8] and page["total"] == everything["total"]
        names = await call("list_texts", kind="name", limit=500)
        assert {item["type"] for item in names["items"]} <= NAME_KINDS
        found = await call("list_texts", query="HELP HER", limit=500)
        assert [item["text"] for item in found["items"]] == ["Click <1>here</1> to help her."]
        counts = (await call("progress"))["counts"]
        for name, count in (("pending", counts["pending"]), ("translated", 0), ("person", 0), ("failed", 0)):
            assert (await call("list_texts", filter=name))["total"] == count

    run(scenario, ui(root))


# ---------------------------------------------------------------- 玩家名稱


PLAYERS = ["Zorblat_77", "Quennix", "MrFizzle"]


def test_player_names_are_never_returned(tmp_path):
    world = build(MAP, tmp_path / "source")
    first, second, third = PLAYERS
    scores = (
        '{DataVersion:4440,data:{Objectives:[{Name:"coins",CriteriaName:"dummy",DisplayName:"Gold Coins"}],'
        f'Teams:[{{Name:"guards",DisplayName:"Village Guards",Players:["{first}","{third}"]}}],PlayerScores:['
        f'{{Name:"{first}",Objective:"coins",Score:3,display:"The brave leader"}},'
        f'{{Name:"{second}",Objective:"coins",Score:2,display:{{text:"{second} the baker"}}}},'
        f'{{Name:"{third}",Objective:"coins",Score:1}}]}}}}'
    )
    (world / "data/scoreboard.dat").write_bytes(gzip.compress(nbt_bytes(scores)))
    player = f'{{DataVersion:4440,bukkit:{{lastKnownName:"{first}"}},Inventory:[{{Slot:0b,id:"minecraft:player_head",count:1,components:{{"minecraft:profile":{{name:"{third}"}},"minecraft:custom_name":"Old Mask"}}}}]}}'
    (world / "playerdata/00000000-0000-0000-0000-000000000001.dat").parent.mkdir(exist_ok=True)
    (world / "playerdata/00000000-0000-0000-0000-000000000001.dat").write_bytes(gzip.compress(nbt_bytes(player)))
    root = tmp_path / "root"

    async def scenario(person, helper):
        await person.result("import_map", path=str(world), name="demo")
        await person("select_workspace", name="demo")
        await work(helper)
        await person("confirm_names", all=True)
        assert (await work(helper))["stage"] == "done"
        await helper("lookup_names", limit=500)
        texts = await person("list_texts", limit=500)
        assert {"The brave leader", "Old Mask"} <= {item["text"] for item in texts["items"]}
        person.seen.pop()  # 只有這個工具可以看到遮住的原文，見 test_hidden_names.py
        await person("list_names", limit=500)
        await person("list_workspaces")
        await person.result("build")
        await person("check")
        await person.result("export", path=str(tmp_path / "out.zip"))
        return "\n".join(person.seen + helper.seen)

    seen = run(scenario, ui(root), agent(root))
    assert [name for name in PLAYERS if name.lower() in seen.lower()] == []
    assert not any(name in (root / "demo/l10n/strings.jsonl").read_text(encoding="utf-8") for name in PLAYERS)


HEAD = '{{Slot:{slot}b,id:"minecraft:player_head",count:1,components:{{"minecraft:profile":{profile},"minecraft:custom_name":"{name}"}}}}'


def test_player_names_in_texts_and_places_are_hidden(tmp_path):
    """名稱出現在別人的分數、隊伍、頭顱、對話與檔案路徑裡，大小寫不同也一樣。"""
    first, bedrock, plain, author = "Zorblat_77", ".Bed_Quen", "Quennix", "Maple_Ink9"
    decoration = 'properties:[{name:"textures",value:"' + "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHA6Ly9leGFtcGxlLmludmFsaWQifX19" + '"}]'

    def change(world):
        scores = (
            '{DataVersion:4440,data:{Objectives:[{Name:"zorblat_77_kills",CriteriaName:"dummy",DisplayName:"Gold Coins"}],Teams:['
            f'{{Name:"{first}",DisplayName:"{first}",Players:["{first}"]}},'
            f'{{Name:"t2",DisplayName:"Red Team",MemberNamePrefix:"{first} leads ",Players:["{plain}","timer"]}}],PlayerScores:['
            f'{{Name:"{bedrock}",Objective:"coins",Score:3,display:"The {bedrock} baker"}},'
            f'{{Name:"#slot1",Objective:"coins",Score:3,display:"{first} is winning"}},'
            '{Name:"timer",Objective:"coins",Score:9,display:"Time left"},'
            f'{{Name:"{first}",Objective:"coins",Score:1,display:"{first.lower()} the brave"}}]}}}}'
        )
        (world / "data/scoreboard.dat").write_bytes(gzip.compress(nbt_bytes(scores)))
        heads = ",".join(
            [
                HEAD.format(slot=0, profile=f'{{name:"{first}"}}', name=f"{first}'s Head"),
                HEAD.format(slot=1, profile='{name:"Lantern",' + decoration + "}", name="Lantern"),
            ]
        )
        book = f'{{Slot:2b,id:"minecraft:written_book",count:1,components:{{"minecraft:written_book_content":{{title:{{raw:"Old Diary"}},author:"{author}",pages:[{{raw:"Hello dear reader"}},{{raw:"Signed, {author}"}}]}}}}}}'
        data = f'{{DataVersion:4440,bukkit:{{lastKnownName:"{first}"}},Inventory:[{heads},{book}]}}'
        (world / "playerdata").mkdir(exist_ok=True)
        (world / "playerdata/00000000-0000-0000-0000-000000000001.dat").write_bytes(gzip.compress(nbt_bytes(data)))

    root = tmp_path / "root"
    lines = [
        "scoreboard players set timer coins 5", tellraw("The timer is broken"), tellraw("A map by §aQUENNIX and friends"),
        tellraw("Bring a Lantern home"), 'give @s player_head[profile={name:"Hexwin"}]', tellraw("Hexwin built this"),
    ]  # fmt: skip
    path = imported(root, lines, change=change)
    asked = []

    async def scenario(person, helper):
        def answer(items):
            asked.extend(items)
            return [fake(item) for item in items]

        await work(helper, answer)
        await person("confirm_names", all=True)
        assert (await work(helper, answer))["stage"] == "done"
        await helper("lookup_names", limit=500)
        await person("list_names", limit=500)
        listed = await person("list_texts", query="玩家名稱", limit=500)
        assert listed["total"] == 9 and {(i["status"], i["translation"]) for i in listed["items"]} == {("hidden", None)}
        person.seen.pop()  # 只有這個工具可以看到遮住的原文
        await person.result("build")
        await person("check")
        return "\n".join(person.seen + helper.seen).lower()

    seen = run(scenario, ui(root), agent(root))
    assert [name for name in (first, bedrock, "bed_quen", plain, author, "Hexwin") if name.lower() in seen] == []
    # 假玩家與裝飾用頭顱的名稱是一般單字，照常翻譯
    sent = {item["text"] for item in asked}
    assert {"The timer is broken", "Time left", "Lantern", "Bring a Lantern home", "Red Team", "Hello dear reader"} <= sent
    assert not any(name.lower() in (path / "l10n/strings.jsonl").read_text(encoding="utf-8").lower() for name in (first, plain, author))


# ---------------------------------------------------------------- 同時使用


def test_two_agents_at_once(root):
    """兩個程序搶同一個工作區：每次呼叫都在 30 秒內完成，譯文都沒有遺失。"""
    times = []

    async def timed(call, accepted):
        while True:
            started = time.monotonic()
            batch = await call("next_batch", max_items=5)
            times.append(time.monotonic() - started)
            if not batch["items"]:
                return
            started = time.monotonic()
            answer = await call("submit_translations", batch=batch["batch"], translations=[fake(i) for i in batch["items"]])
            times.append(time.monotonic() - started)
            accepted += answer["accepted"]

    async def scenario(first, second):
        accepted = []
        for _ in range(2):
            await asyncio.gather(timed(first, accepted), timed(second, accepted))
            confirm_all(root / "demo")
        return accepted

    accepted = run(scenario, separate("agent", root), separate("agent", root))
    finished(root / "demo")
    found = {r.uid: r for r in records.load(root / "demo")}
    assert accepted and all(found[uid].translation for uid in accepted)
    assert max(times) < WAIT


HOLD = "import sys,time\nfrom pathlib import Path\nfrom anvill10n.workspace import lock\nwith lock(Path(sys.argv[1])):\n print('ready',flush=True)\n time.sleep(60)\n"


def holder(path) -> subprocess.Popen:
    process = subprocess.Popen([sys.executable, "-c", HOLD, str(path)], cwd=REPO, stdout=subprocess.PIPE, text=True)
    assert process.stdout.readline().strip() == "ready"
    return process


def test_killing_one_lets_the_other_continue(root):
    process = holder(root / "demo")

    async def scenario(call):
        waiting = asyncio.create_task(call("next_batch"))
        await asyncio.sleep(1)
        assert not waiting.done()
        assert (await call("progress"))["stage"] == "names"  # 查詢不用等
        process.kill()
        assert (await waiting)["items"]

    try:
        run(scenario, agent(root))
    finally:
        process.kill()
        process.communicate()


def test_waiting_too_long_is_explained(root, monkeypatch):
    monkeypatch.setattr(service, "WAIT", 0.3)
    process = holder(root / "demo")

    async def scenario(call):
        assert "請稍後再試" in await call.error("next_batch")

    try:
        run(scenario, agent(root))
    finally:
        process.kill()
        process.communicate()


@pytest.mark.parametrize("busy", [False, True])
def test_ends_when_the_input_closes(root, busy):
    """用戶端關閉輸入後要自己結束，就算正在等工作區。"""
    process = holder(root / "demo") if busy else None
    parameters = separate("agent", root)
    server = subprocess.Popen(
        [parameters.command, *parameters.args], cwd=parameters.cwd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, encoding="utf-8"
    )
    try:
        hello = {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}
        for message in (
            {"id": 1, "method": "initialize", "params": hello},
            {"method": "notifications/initialized"},
            {"id": 2, "method": "tools/call", "params": {"name": "next_batch" if busy else "progress", "arguments": {}}},
        ):
            server.stdin.write(json.dumps({"jsonrpc": "2.0", **message}) + "\n")
            server.stdin.flush()
            if message.get("id") == 1 or (not busy and message.get("id") == 2):
                assert json.loads(server.stdout.readline())["id"] == message["id"]
        time.sleep(1)
        server.stdin.close()
        server.wait(10)
    finally:
        server.kill()
        if process:
            process.kill()
            process.communicate()


@pytest.mark.parametrize(("error", "expected"), [(OSError, "讀寫檔案失敗"), (RuntimeError, "沒有預期的錯誤")])
def test_messages_do_not_reveal_local_paths(error, expected, root, monkeypatch):
    def broken(self):
        raise error(f"cannot open {root / 'demo'}")

    monkeypatch.setattr(Reading, "summary", broken)

    async def scenario(call):
        message = await call.error("progress")
        assert str(root) not in message and expected in message

    run(scenario, agent(root))


# ---------------------------------------------------------------- 命令列與名詞表


def test_glossary_command_and_agent_share_names(root):
    path = root / "demo"
    assert main(["glossary", str(path), "--set", "Mara", "瑪拉", "--lock"]) == 0

    async def scenario(call):
        found = await call("lookup_names", query="mara")
        assert found == {"names": [{"source": "Mara", "target": "瑪拉", "confirmed": True}]}
        await work(call)

    run(scenario, agent(root))
    confirm_all(path)

    async def text(call):
        while batch := await call("next_batch", max_items=100):
            for item in batch["items"]:
                if item["text"].startswith("<1>Mara"):
                    return item
            assert batch["items"]

    assert {"source": "Mara", "target": "瑪拉"} in run(text, agent(root))["names"]


def test_state_survives_a_translated_workspace(tmp_path):
    """用命令列翻完的工作區，也能從介面接著用。"""
    path = translated_workspace(MAP, tmp_path)
    select(path.parent)

    async def scenario(call):
        summary = await call("progress")
        assert summary["counts"]["pending"] == 0 and summary["stage"] == "waiting_for_person"
        assert (await call("confirm_names", all=True))["stage"] == "done"

    run(scenario, ui(path.parent))
    assert not (path / STATE).exists() or load_state(path).restores == 0


def test_names_can_be_settled_on_the_command_line(root, capsys):
    """介面完成之前，用 glossary 填寫 Agent 沒翻成的名稱，再確認全部。"""
    path = root / "demo"

    async def scenario(call):
        return await work(call, lambda items: [{**fake(i), **({"text": "no"} if i["text"] == "Old Key" else {})} for i in items])

    assert run(scenario, agent(root))["person"] > 0
    assert main(["glossary", str(path)]) == 0
    listed = capsys.readouterr().out
    assert "Old Key → ？（未填）" in listed and "（未確認）" in listed
    assert Progress(path).stage() == "waiting_for_person"
    assert main(["glossary", str(path), "--set", "Old Key", "舊鑰匙", "--lock"]) == 0
    assert Progress(path).stage() == "text"
    assert {records_text(r) for r in records.load(path) if r.raw_text_joined == "Old Key"} == {"舊鑰匙"}


def test_names_written_in_commands_are_players(tmp_path):
    """指令直接把名稱寫成對象時，那個名稱是玩家，含有它的文字不送出。"""
    lines = [
        'give Bramwick stick', 'execute as Corvelle run say hi', 'execute at @s run tellraw Dunstria "x"', "gamemode creative Elowenna",
        "minecraft:tp @s Fennimar", 'tellraw @a[name="Gildarok"] "x"', "team join red Hestorin", "effect give Isolwyn speed 1", "$give Jorvexa $(item)",
        "advancement grant Kestrelo everything", "data merge entity Lunarix {}", "tp 100 64 100", "tellraw player \"x\"", "tellraw all \"x\"",
    ]  # fmt: skip
    names = ["Bramwick", "Corvelle", "Dunstria", "Elowenna", "Fennimar", "Gildarok", "Hestorin", "Isolwyn", "Jorvexa", "Kestrelo", "Lunarix"]
    kept = ["Every player gets 100 coins", "All of you, run", "Merge the creative red stick"]
    root = tmp_path / "root"
    imported(root, [*lines, *(tellraw(f"Blade of {name} the Brave") for name in names), *map(tellraw, kept)])
    asked = []

    async def scenario(person, helper):
        def answer(items):
            asked.extend(item["text"] for item in items)
            return [fake(item) for item in items]

        await work(helper, answer)
        await person("confirm_names", all=True)
        assert (await work(helper, answer))["stage"] == "done"
        return "\n".join(helper.seen)

    seen = run(scenario, ui(root), agent(root))
    assert [name for name in names if name in seen] == []
    assert set(kept) <= set(asked)


def click(action: str, command: str) -> str:
    return f'tellraw @a {{"text":"[Press here]","click_event":{{"action":"{action}","command":{json.dumps(command)}}}}}'


def hidden_texts(path) -> list:
    return [record for record in records.load(path) if record.reason == records.PLAYER_NAME]


@pytest.mark.parametrize(
    "line",
    [
        'execute if entity @p[name="The Guard"] run say nothing', "execute if entity @p[name='The Guard'] run say nothing",
        "say You must run tell the king", 'say Ask @p[name="The Guard"] for help', tellraw("Stuck? Type /kill yourself or /tp back here."),
        tellraw("Use /tp Bramwick to go back."), click("suggest_command", "/msg the guard"), click("suggest_command", "/msg Bramwick hi"),
        click("run_command", "/tp back"), "tellraw everyone \"x\"", 'give @s player_head[profile={name:"The Guard"}]',
        'give @s written_book[written_book_content={title:"Rules",author:"x",pages:["Do not run kill Guard or /give yourself gold"]}]',
        "kill guard but not a command", "$tellraw $(who) \"x\"", "team join red Spawn", "team join red Guard\nscoreboard players set Guard coins 3",
        tellraw("Try /tp @a[name=Bramwick] now"), tellraw("Your profile: Bramwick"), tellraw("Enter profile=Bramwick, please"), "say profile:Bramwick is nice",
        'give @s written_book[written_book_content={title:"T",author:"x",pages:["profile: Bramwick"]}]', tellraw("High score Bramwick 5"),
        "kill @e[name=Bramwick]", "execute if entity @s[name=Bramwick] run say x", "kill @e[type=!player,name=Bramwick]",
        "execute as @a on vehicle if entity @s[name=Bramwick] run say x", 'bogus {"text":"use @a[name=Bramwick] or profile:Bramwick now"}',
    ],
)  # fmt: skip
def test_ordinary_words_are_not_players(tmp_path, line):
    """玩家看的文字、只填進聊天欄的指令、有空白的名稱和一般單字，都不會讓別的句子不能翻譯。"""
    texts = ["The Guard is asleep.", "Go back to the harbor spawn.", "The king thanks Bramwick yourself.", "Embers glow for everyone."]
    path = imported(tmp_path / "root", [*line.split("\n"), *map(tellraw, texts)])
    assert hidden_texts(path) == []
    assert set(texts) <= {record.raw_text_joined for record in records.load(path) if record.status == records.PENDING}


@pytest.mark.parametrize(
    "line",
    [
        click("run_command", "/give Bramwick stick"), click("suggest_command", "/msg Bram_wick7 hi"), "execute as @a run minecraft:tp @s Bramwick",
        "$execute as $(who) run give Bramwick $(item)", 'give Bramwick stick[broken={"a b":}]', "execute as Bramwick run unknown command here",
        "return run execute if entity Bramwick run unknown thing", r'tellraw @a {"selector":"@a[name=\"Bramwick\"]"}', "say hello @a[name=Bramwick]",
        "execute as @a[name=!Bramwick] run say hi", "team join red Bramwick", "ride @s mount Bramwick", "op Bramwick",
        'give @s player_head[profile={name:"Bramwick"}]', "give @s player_head[profile=Bramwick]",
        'summon command_block_minecart ~ ~ ~ {Command:"/kill Bramwick"}',
        "kill @e[type=player,name=Bramwick]", 'execute as @n[type=minecraft:player,name="Bramwick"] run say x', "kill @s[gamemode=creative,name=Bramwick]",
        "execute as @a at @s if entity @s[name=Bramwick] run say x", "scoreboard players enable Bramwick coins",
        'tellraw @a {"selector":"Bramwick"}', 'tellraw @a {"nbt":"x","entity":"Bramwick"}', 'give @s stick[lore=[{"selector":"Bramwick"}]]',
        'function x:y {who:"@a[name=Bramwick]"}', 'data modify block ~ ~ ~ profile set value "Bramwick"', 'clear @s player_head[profile={name:"Bramwick"}]',
        'tellraw @a {"object":"player","player":{"name":"Bramwick"}}', "fetchprofile name Bramwick",
        'bogus @e[name="Bramwick",type=player]', 'bogus {"selector":"@p[name=\\"Bramwick\\"]"}', 'bogus {profile:"Bramwick"}',
        "$execute as @a if entity @s[name=Bramwick] run bogus $(a)",
    ],
)  # fmt: skip
def test_players_in_real_commands_are_hidden(tmp_path, line):
    name = "Bram_wick7" if "Bram_wick7" in line else "Bramwick"
    path = imported(tmp_path / "root", [line, tellraw(f"Built by {name.upper()} and friends"), tellraw("Built by nobody")])
    [record] = [record for record in hidden_texts(path) if record.line == 2]
    assert record.anchor["player_from"].endswith("第 1 行的指令")
    assert name.lower() not in (path / records.STRINGS).read_text(encoding="utf-8").lower()


def board(scores=(), members=()):
    """把記分板換成自編的分數與隊伍成員。"""
    listed = ",".join(f'{{Name:"{name}",Objective:"coins",Score:3}}' for name in scores)
    team = f'{{Name:"g",DisplayName:"G",Players:[{",".join(json.dumps(name) for name in members)}]}}'
    data = f'{{DataVersion:4440,data:{{Objectives:[{{Name:"coins",CriteriaName:"dummy",DisplayName:"Gold"}}],Teams:[{team}],PlayerScores:[{listed}]}}}}'
    return lambda world: (world / "data/scoreboard.dat").write_bytes(gzip.compress(nbt_bytes(data)))


@pytest.mark.parametrize("change", [board(["Bramwick"]), board(members=["Bramwick"])], ids=["分數", "隊伍"])
@pytest.mark.parametrize(
    "line",
    [
        "scoreboard players set Bramwick coins 5", "scoreboard players reset Bramwick", "execute if score Bramwick coins matches 1 run say x",
        'tellraw @a {"score":{"name":"Bramwick","objective":"coins"}}', tellraw("High score of the week"), "say The best score Bramwick got",
    ],
)  # fmt: skip
def test_players_on_the_scoreboard_are_hidden_even_if_commands_use_their_scores(tmp_path, change, line):
    path = imported(tmp_path / "root", [line, tellraw("Built by Bramwick")], change=change)
    assert 2 in {record.line for record in hidden_texts(path)}
    assert "bramwick" not in (path / records.STRINGS).read_text(encoding="utf-8").lower()


def test_only_common_words_can_be_fake_players(tmp_path):
    """一般單字要有指令真的用過它的分數，才算計時器之類的假玩家；文字裡提到的不算。"""
    lines = [
        "scoreboard players set cooldown coins 5", "execute if score Phase coins matches 1 run say x", "$scoreboard players set guard coins $(n)",
        tellraw("score king 5"), tellraw("The cooldown is over"), tellraw("Phase two begins"), tellraw("A guard sleeps"), tellraw("The king waits"),
    ]  # fmt: skip
    path = imported(tmp_path / "root", lines, change=board(["cooldown", "Phase", "guard", "king"]))
    assert [record.line for record in hidden_texts(path)] == [4, 8]


def test_names_in_text_components_of_the_world_are_players(tmp_path):
    def change(world):
        bar = '{DataVersion:4440,data:{Objectives:[],PlayerScores:[],Teams:[{Name:"g",DisplayName:{selector:"Bramwick"},Players:[]}]}}'
        (world / "data/scoreboard.dat").write_bytes(gzip.compress(nbt_bytes(bar)))

    [record] = hidden_texts(imported(tmp_path / "root", [tellraw("Built by Bramwick")], change=change))
    assert record.anchor["player_from"] == "記分板 的文字"


def test_the_agent_never_sees_a_workspace_name_with_a_player(tmp_path):
    """工作區名稱常取自檔名，_ 會換成 -；介面仍然看得到，選取也用原本的名稱。"""
    root = tmp_path / "root"
    lines = [tellraw("Hello dear reader")]
    for name in ("bram-wick7-castle", "quiet-harbor"):
        imported(root, lines, name=name, change=board(["Bram_wick7"]))

    async def scenario(person, helper):
        for name, shown in (("bram-wick7-castle", PRIVATE_NAME), ("quiet-harbor", "quiet-harbor")):
            await person("select_workspace", name=name)
            assert (await person("progress"))["workspace"] == name
            assert (await helper("progress"))["workspace"] == shown
            await work(helper)
            await person("confirm_names", all=True)
            assert (await work(helper))["stage"] == "done"
            strings = root / name / records.STRINGS
            strings.write_bytes(strings.read_bytes()[:50])
            await helper.error("next_batch")
        return "\n".join(helper.seen).lower()

    assert "bram" not in run(scenario, ui(root), agent(root))
    assert not players.in_workspace_name(root / "quiet-harbor")
    (root / "quiet-harbor" / players.NAMES).unlink()
    assert players.in_workspace_name(root / "quiet-harbor")  # 沒有名單時無法判斷，也不顯示


def test_a_wrong_guess_can_be_released(tmp_path):
    """誤判時：看得到依據，放行之後才會送給 Agent；同名的一起放行，重新抽取也不再遮住。"""
    root, name = tmp_path / "root", "Corvelle"
    lines = [
        f"tag {name} add seen", tellraw(f"{name} is a lovely city"), tellraw(f"Nobody left {name} alive"),
        f'give @s stick[custom_name="{name} Key"]', f'give @s stone[custom_name="{name} Key"]', tellraw("Go home now"),
    ]  # fmt: skip
    path = imported(root, lines)

    async def released(person, helper):
        items = (await person("list_texts", query="玩家名稱", limit=500))["items"]
        assert [item["where"][-5:] for item in items] == [f"第 {line} 行" for line in (2, 3, 4, 5)]
        assert all("talk.mcfunction 第 1 行的指令" in item["reason"] and "退回重翻" in item["reason"] for item in items)
        for action in ("confirm", "unskip"):
            assert (await person("set_status", ids=[items[0]["id"]], action=action))["changed"] == 0
        assert await person("set_status", ids=[items[0]["id"]], action="release") == {"changed": 0, "hidden": 0, "names": 1}
        await work(helper)
        await person("confirm_names", all=True)
        assert (await work(helper))["stage"] == "done"
        assert name not in "\n".join(helper.seen)

        assert (await person("set_status", ids=[items[0]["id"]], action="release", allow_names=True))["changed"] == 1
        batch = await helper("next_batch")
        assert [item["text"] for item in batch["items"]] == [f"{name} is a lovely city"]
        await helper("submit_translations", batch=batch["batch"], translations=[fake(item) for item in batch["items"]])
        assert (await person("set_status", ids=[items[2]["id"]], action="release", allow_names=True))["changed"] == 2  # 同名的物品
        assert [item["text"] for item in (await helper("next_batch"))["items"]] == [f"{name} Key"]
        assert f"Nobody left {name}" not in "\n".join(helper.seen)
        await person.result("build")
        [snapshot] = (await person("list_snapshots"))["snapshots"]
        await person("set_status", ids=[items[1]["id"]], action="release", allow_names=True)
        await person.result("restore", id=snapshot["id"])
        assert (await person("list_texts", query="玩家名稱"))["total"] == 1

    run(released, ui(root), agent(root))
    before = {record.uid: (record.status, record.translation) for record in records.load(path)}
    extract(path)
    assert {record.uid: (record.status, record.translation) for record in records.load(path)} == before
    assert [record.line for record in hidden_texts(path)] == [3]
    (path / records.HIDDEN_TEXTS).unlink()
    with pytest.raises(WorkspaceError, match="重新匯入"):
        Progress(path).release([hidden_texts(path)[0].uid], allow_names=True)


def test_released_names_keep_the_mechanism_working(tmp_path):
    """機關比對的名稱放行之後，顯示和比對的地方一起改。"""
    root = tmp_path / "root"
    lines = ["tag Corvelle add seen", 'summon villager ~ ~ ~ {CustomName:"Old Corvelle"}', 'kill @e[type=villager,name="Old Corvelle"]']
    path = imported(root, lines)

    async def scenario(person, helper):
        [item] = (await person("list_texts", query="玩家名稱"))["items"]
        await person("set_status", ids=[item["id"]], action="release", allow_names=True)
        await work(helper)
        await person("confirm_names", all=True)
        await person.result("build")
        assert (await person("check"))["errors"] == []

    run(scenario, ui(root), agent(root))
    [record] = [record for record in records.load(path) if record.raw_text_joined == "Old Corvelle"]
    text = next((path / workspaces.BUILT).rglob("talk.mcfunction")).read_text(encoding="utf-8")
    assert "Old Corvelle" not in text and text.count(visible_text(record.translation)) == 2


def test_damaged_maps_stay_in_the_list(root):
    strings = root / "demo" / records.STRINGS

    async def scenario(person):
        await person.result("build")
        [item] = (await person("list_workspaces"))["workspaces"]
        assert item["problem"] is None
        good = strings.read_bytes()
        strings.write_bytes(good[:500])
        [item] = (await person("list_workspaces"))["workspaces"]
        assert (item["name"], item["total"]) == ("demo", 0) and "還原" in item["problem"]
        await person.result("restore", id=(await person("list_snapshots"))["snapshots"][0]["id"])
        [item] = (await person("list_workspaces"))["workspaces"]
        assert item["problem"] is None and item["total"] > 0 and strings.read_bytes() == good
        # 還原前保存的那一份是損壞的，選到它不能又把地圖弄壞。
        newest = (await person("list_snapshots"))["snapshots"][0]
        assert newest["note"] == snapshots.BROKEN
        assert "請選另一份" in (await person.job("restore", id=newest["id"]))["error"]
        assert strings.read_bytes() == good and (await person("progress"))["unfinished_restore"] is None

    run(scenario, ui(root))


def test_replacing_an_export_needs_consent(root, tmp_path):
    source = zip_folder(build(MAP, tmp_path / "again"), tmp_path / "again.zip")
    target = tmp_path / "out.zip"

    async def scenario(person):
        await person.result("import_map", path=str(source), name="zipped")
        await person("select_workspace", name="zipped")
        await person.result("build")
        await person.result("export", path=str(target))
        first = target.read_bytes()
        assert "已經有東西" in (await person.job("export", path=str(target)))["error"]
        target.write_bytes(b"old")
        await person.result("export", path=str(target), replace=True)
        assert target.read_bytes() == first
        assert "原始地圖" in (await person.job("export", path=str(source), replace=True))["error"]

    run(scenario, ui(root))
