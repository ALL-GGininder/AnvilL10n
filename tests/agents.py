"""透過 MCP 操作的共用工具，以及用固定規則翻譯的假 Agent。"""

import asyncio
import json
import os
import sys
import time
from pathlib import Path

from mcp import Client, StdioServerParameters

from anvill10n.serve.service import Service
from anvill10n.serve.stdio import create_server
from anvill10n.translate.engines import FakeEngine

REPO = Path(__file__).resolve().parent.parent


class Session:
    """讓測試可以用一般的函式呼叫工具；seen 記下所有回傳的文字。"""

    def __init__(self, client: Client) -> None:
        self.client = client
        self.seen: list[str] = []

    async def __call__(self, tool: str, **arguments) -> dict:
        result = await self._call(tool, arguments)
        assert not result.is_error, result.content[0].text
        assert json.loads(result.content[0].text) == result.structured_content
        return result.structured_content

    async def error(self, tool: str, **arguments) -> str:
        result = await self._call(tool, arguments)
        assert result.is_error, result.structured_content
        return result.content[0].text

    async def _call(self, tool: str, arguments: dict):
        result = await self.client.call_tool(tool, arguments)
        self.seen.append(result.content[0].text)
        return result

    async def job(self, tool: str, **arguments) -> dict:
        """啟動工作並等到結束；回傳最後的狀態。"""
        name = (await self(tool, **arguments))["job"]
        deadline = time.monotonic() + 90
        while (status := await self("job_status", job=name))["state"] == "running":
            assert time.monotonic() < deadline, status
            await asyncio.sleep(0.05)
        return status

    async def result(self, tool: str, **arguments) -> dict:
        status = await self.job(tool, **arguments)
        assert status["state"] == "done", status
        return status["result"]


def run(scenario, *servers):
    """連上每一個伺服器，把對應的 Session 依序交給 scenario。"""

    async def connect(sessions, left):
        if not left:
            return await scenario(*sessions)
        async with Client(left[0]) as client:
            return await connect([*sessions, Session(client)], left[1:])

    return asyncio.run(connect([], servers))


def ui(root: Path):
    return create_server(Service("ui", root))


def agent(root: Path, workspace: str | None = None):
    return create_server(Service("agent", root, workspace))


def separate(mode: str, root: Path, *extra: str) -> StdioServerParameters:
    """像真正的用戶端一樣，另外啟動一個程序。指定用這一份原始碼：安裝在 .venv 裡的可能是另一個工作區。"""
    arguments = ["-X", "utf8", "-m", "anvill10n", "serve", "--mode", mode, "--workspaces", str(root), *extra]
    environment = os.environ | {"PYTHONPATH": str(REPO / "src")}
    return StdioServerParameters(command=sys.executable, args=arguments, cwd=str(REPO), env=environment)


def select(root: Path, name: str = "demo") -> None:
    (root / "selected.json").write_text(json.dumps({"workspace": name}))


def fake(item: dict) -> dict:
    """照固定規則翻譯一筆；一定合格。"""
    names = {}
    for name in item["names"]:
        names.setdefault(name["source"], name["target"])
    return {"id": item["id"], "text": FakeEngine().text(item["text"], names)}


async def work(call: Session, answer=lambda items: [fake(item) for item in items], **options) -> dict:
    """一直取批、提交，直到沒有可以翻的；回傳最後一次取批的結果。answer 決定交什麼。"""
    for _ in range(1000):
        batch = await call("next_batch", **options)
        if not batch["items"]:
            return batch
        if translations := answer(batch["items"]):
            await call("submit_translations", batch=batch["batch"], translations=translations)
    raise AssertionError("取批停不下來")
