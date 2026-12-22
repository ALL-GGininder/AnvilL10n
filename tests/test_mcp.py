"""用 MCP client 走完整個流程，結果要和命令列相同。"""

import asyncio
import sys
from pathlib import Path

import pytest
from build_maps import build
from helpers import contents
from mcp import Client, StdioServerParameters

from anvill10n import records
from anvill10n.cli import main
from anvill10n.engines import FakeEngine
from anvill10n.mcp_server import create_server

TOOLS = {"scan_map", "extract_strings", "lookup_glossary", "apply_patch", "validate_map", "rollback"}


class Session:
    """讓測試可以用一般的函式呼叫工具。"""

    def __init__(self, client: Client) -> None:
        self.client = client

    async def __call__(self, tool: str, **arguments):
        result = await self.client.call_tool(tool, arguments)
        assert not result.is_error, result.content[0].text
        return result.structured_content

    async def error(self, tool: str, **arguments) -> str:
        result = await self.client.call_tool(tool, arguments)
        assert result.is_error
        return result.content[0].text


def run(scenario, server) -> None:
    async def connect():
        async with Client(server) as client:
            await scenario(Session(client))

    asyncio.run(connect())


@pytest.fixture
def maps(tmp_path):
    build("snbt_1_21_8", tmp_path / "maps")
    return tmp_path / "maps"


async def translate_everything(call: Session, workspace: str) -> None:
    """像 AI 助理一樣，一頁一頁翻譯並提交，直到沒有剩下的。"""
    engine = FakeEngine()
    while True:
        page = await call("extract_strings", workspace=workspace, limit=20)
        if not page["strings"]:
            break
        answer = await call("apply_patch", workspace=workspace, translations=[
            {"uid": item["uid"], "text": engine.text(item["text"], item["must_use"])} for item in page["strings"]
        ])  # fmt: skip
        assert answer["rejected"] == []


def test_whole_flow_matches_the_command_line(maps, tmp_path):
    root, by_hand = tmp_path / "workspaces", tmp_path / "by_hand"
    world = maps / "Lost Lantern"

    async def scenario(call):
        assert {tool.name for tool in (await call.client.list_tools()).tools} == TOOLS
        scanned = await call("scan_map", map_path=str(world), name="demo")
        assert (scanned["workspace"], scanned["minecraft_version"]) == ("demo", "1.21.8")
        assert scanned["pack_format"] == {"data": [81, 0], "resource": [64, 0]}
        first = await call("extract_strings", workspace="demo", limit=5)
        assert len(first["strings"]) == 5 and first["remaining"] > 5
        assert {"Blacksmith", "Old Key", "Silver Coin", "Vault Key"} <= set(first["logic_bound"])
        await translate_everything(call, "demo")
        for batch in (1, 2, 3, 4):
            written = await call("apply_patch", workspace="demo", batch=batch)
            assert written["written"] and written["failed"] == [] and "changed" in written["diff"]
        assert (await call("validate_map", workspace="demo"))["result"] == "PASS"

    run(scenario, create_server(root, [maps]))

    assert main(["scan", str(world), "--name", "demo", "--workspaces", str(by_hand)]) == 0
    path = by_hand / "demo"
    assert main(["extract", str(path)]) == main(["translate", str(path), "--engine", "fake"]) == 0
    for batch in "1234":
        assert main(["apply", str(path), "--batch", batch]) == 0
    assert contents(root / "demo/map") == contents(path / "map")

    async def undo(call):
        assert (await call("rollback", workspace="demo"))["changed"]
        assert not (await call("rollback", workspace="demo"))["changed"]

    run(undo, create_server(root))
    assert "patched" not in {record.status for record in records.load(root / "demo")}


def test_bad_translations_come_back_with_reasons(maps, tmp_path):
    async def scenario(call):
        await call("scan_map", map_path=str(maps / "Lost Lantern"), name="demo")
        found = {item["text"]: item["uid"] for item in (await call("extract_strings", workspace="demo", limit=100))["strings"]}
        answer = await call("apply_patch", workspace="demo", translations=[
            {"uid": found["Click <1>here</1> to help her."], "text": "點這裡幫她"},
            {"uid": found["Chapter One"], "text": "第一章"},
            {"uid": found["Starts the quest"], "action": "SKIP"},
            {"uid": "unknown", "text": "x"},
        ])  # fmt: skip
        assert answer["accepted"] == 2
        assert {item["uid"]: item["problems"] for item in answer["rejected"]} == {
            found["Click <1>here</1> to help her."]: ["缺少標記 <1>"],
            "unknown": ["沒有這一筆，或已經翻譯過"],
        }
        again = (await call("extract_strings", workspace="demo", limit=100))["strings"]
        texts = {item["text"] for item in again}
        assert "Click <1>here</1> to help her." in texts
        assert not {"Chapter One", "Starts the quest"} & texts

    run(scenario, create_server(tmp_path / "workspaces", [maps]))


def test_paths_outside_the_allowed_folders_are_refused(maps, tmp_path):
    outside = build("json_1_21_4", tmp_path / "private")

    async def scenario(call):
        for path in (outside, maps / "../private/Broken Bridge", tmp_path):
            assert "只能讀取" in await call.error("scan_map", map_path=str(path))
        for name in ("../private", "..", "C:/Windows", "a/b", ""):
            for tool in ("extract_strings", "apply_patch", "validate_map", "rollback"):
                assert "工作區名稱不正確" in await call.error(tool, workspace=name)
        assert "不是工作區" in await call.error("validate_map", workspace="missing")
        assert "名稱" in await call.error("scan_map", map_path=str(maps / "Lost Lantern"), name="../x")

    run(scenario, create_server(tmp_path / "workspaces", [maps]))
    assert not (tmp_path / "workspaces").exists() or not list((tmp_path / "workspaces").iterdir())


def test_glossary_lookup(maps, tmp_path):
    async def scenario(call):
        await call("scan_map", map_path=str(maps / "Lost Lantern"), name="demo")
        await call("extract_strings", workspace="demo")
        assert main(["glossary", str(tmp_path / "workspaces/demo"), "--set", "Mara", "瑪拉", "--lock"]) == 0
        answer = await call("lookup_glossary", terms=["Mara", "Nothing"], workspace="demo")
        assert answer["Mara"] == {"official": [], "project": "瑪拉", "locked": True}
        assert answer["Nothing"] == {"official": [], "project": None, "locked": False}
        [item] = [item for item in (await call("extract_strings", workspace="demo", limit=100))["strings"]
                  if item["text"].startswith("<1>Mara")]  # fmt: skip
        assert item["must_use"] == {"Mara": "瑪拉"}

    run(scenario, create_server(tmp_path / "workspaces", [maps]))


def test_problems_have_a_place(maps, tmp_path):
    async def scenario(call):
        await call("scan_map", map_path=str(maps / "Lost Lantern"), name="demo")
        await translate_everything(call, "demo")
        await call("apply_patch", workspace="demo", batch=2)
        intro = tmp_path / "workspaces/demo/map/datapacks/quest.zip/data/quest/function/intro.mcfunction"
        intro.write_text("nonsense")
        answer = await call("validate_map", workspace="demo")
        assert answer["result"] == "FAIL"
        assert answer["problems"][0]["place"].endswith("intro.mcfunction:1")
        assert "沒有第 9 批" in await call.error("apply_patch", workspace="demo", batch=9)

    run(scenario, create_server(tmp_path / "workspaces", [maps]))


def test_over_standard_input_and_output(maps, tmp_path):
    """像真正的 MCP client 一樣，另外啟動一個程序。"""
    server = StdioServerParameters(
        command=sys.executable,
        args=["-X", "utf8", "-m", "anvill10n", "mcp", "--workspaces", str(tmp_path / "workspaces"), "--maps", str(maps)],
        cwd=str(Path(__file__).resolve().parent.parent),
    )

    async def scenario(call):
        scanned = await call("scan_map", map_path=str(maps / "Lost Lantern"), name="demo")
        assert scanned["name"] == "§6The Lost Lantern"
        assert (await call("extract_strings", workspace="demo", limit=1))["remaining"] > 10

    run(scenario, server)
