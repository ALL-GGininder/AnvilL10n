"""把待翻譯的文字分成一批一批。

同一個檔案、同一段對話鏈的文字放在同一批，讓模型看得到前後文。重複的文字只翻一次：
名稱、物品說明與書的內文在整張地圖共用一個譯文，其餘只在同一批、同一種類型內共用。
"""

import hashlib
import json
from collections import defaultdict
from collections.abc import Iterable, Mapping
from dataclasses import dataclass, field
from pathlib import Path

from anvill10n.extract import GRAPH
from anvill10n.workspace import records
from anvill10n.workspace.records import NAME_KINDS, SHARED_KINDS, Record

MAX_CHARS = 20_000  # 一批序列化後的上限；batch.py 整個 prompt 的上限是 30,000
TARGET_CHARS = 6_000  # 小檔案合併到大約這個大小，減少呼叫次數
MAX_CALLS = 8  # 呼叫太多函式的檔案（例如 tick）是總開關，不算對話鏈


@dataclass
class Task:
    """要翻譯一次的文字，譯文套用到 uids 中的每一筆。"""

    uid: str  # 代表的紀錄
    kind: str
    hint: str
    text: str  # 標記文字
    uids: list[str] = field(default_factory=list)
    same_as: str | None = None  # 名稱與這個 Task 相同但標記不同；譯名要一致
    separate: bool = False  # 名稱的例外：不沿用其他地方的譯名

    def payload(self) -> dict:
        return {"uid": self.uid, "kind": self.kind, "where": self.hint, "text": self.text}


@dataclass
class Chunk:
    tasks: list[Task]

    @property
    def id(self) -> str:
        """內容相同編號就相同，中斷後可以接續。"""
        return hashlib.sha256(self.serialized().encode("utf-8", "surrogatepass")).hexdigest()[:16]

    def serialized(self) -> str:
        return json.dumps([task.payload() for task in self.tasks], ensure_ascii=False)


def load_calls(workspace: Path) -> dict[str, list[str]]:
    path = workspace / GRAPH
    try:
        return json.loads(path.read_text(encoding="utf-8"))["calls"] if path.exists() else {}
    except ValueError as error:
        raise records.damaged(GRAPH, error) from error


def chunk(found: Iterable[Record], calls: Mapping[str, list[str]]) -> tuple[list[Chunk], list[Record]]:
    """把 pending 的紀錄分批；回傳分批結果，以及太長而無法放進一批的紀錄。

    送給 AI 的都從這裡出去，所以含有玩家名稱的在這裡再擋一次。
    """
    by_file: dict[str, list[Record]] = defaultdict(list)
    for record in found:
        if record.status == records.PENDING and not record.has_player:
            by_file[record.file].append(record)

    shared = _shared_tasks(record for group in by_file.values() for record in group)
    chunks: list[Chunk] = []
    too_long: list[Record] = []
    current: list[Task] = []
    size = 0

    def close() -> None:
        nonlocal current, size
        if current:
            chunks.append(Chunk(current))
        current, size = [], 0

    for files in _scenes(list(by_file), calls):
        tasks = _tasks([record for file in files for record in by_file[file]], shared)
        sizes = [len(json.dumps(task.payload(), ensure_ascii=False)) + 2 for task in tasks]
        if size + sum(sizes) > TARGET_CHARS:
            close()  # 新的場景不和前面的合併，盡量完整放在同一批
        for task, length in zip(tasks, sizes):
            if length + 2 > MAX_CHARS:
                too_long += [r for file in files for r in by_file[file] if r.uid in task.uids]
                continue
            if size + length + 2 > MAX_CHARS:
                close()
            current.append(task)
            size += length
    close()
    return chunks, too_long


def _shared_tasks(found: Iterable[Record]) -> dict[str, Task]:
    """全地圖共用譯文的紀錄 uid → Task。"""
    groups: dict[tuple[str, str], dict[str, Task]] = defaultdict(dict)
    result = {}
    for record in found:
        if record.kind not in SHARED_KINDS:
            continue
        variants = groups[shared_kind(record.kind), record.name]
        task = variants.setdefault(record.markup, _new_task(record))
        task.uids.append(record.uid)
        result[record.uid] = task
    for (kind, _), variants in groups.items():
        if kind != "name":
            continue  # 說明文字較長，樣式不同時不要求逐字相同
        first, *others = sorted(variants.values(), key=lambda task: (task.text.count("<"), len(task.text)))
        for task in others:
            task.same_as = first.uid
    return result


def shared_kind(kind: str) -> str:
    """不同類型的名稱共用譯名，例如生怪蛋與實體；其他類型各自共用。"""
    return "name" if kind in NAME_KINDS else kind


def _tasks(found: list[Record], shared: Mapping[str, Task]) -> list[Task]:
    tasks: dict[tuple, Task] = {}
    for record in found:
        if record.uid in shared:
            task = shared[record.uid]
            if task.uid == record.uid:  # 只放在第一次出現的地方
                tasks[("shared", task.uid)] = task
            continue
        task = tasks.setdefault((record.kind, record.markup), _new_task(record))
        task.uids.append(record.uid)
    return list(tasks.values())


def _new_task(record: Record) -> Task:
    return Task(record.uid, record.kind, record.context_hint, record.markup, separate=record.separate)


def _scenes(files: list[str], calls: Mapping[str, list[str]]) -> list[list[str]]:
    """把用 function、schedule 一段接一段的檔案排在一起，依對話順序。"""
    callers: dict[str, set[str]] = defaultdict(set)
    for caller, targets in calls.items():
        for target in targets:
            if target != caller:
                callers[target].add(caller)
    wanted, placed = set(files), set()

    def follow(file: str, scene: list[str]) -> None:
        stack = [file]
        while stack:
            current = stack.pop()
            if current in placed:
                continue
            placed.add(current)
            if current in wanted:
                scene.append(current)
            targets = calls.get(current, [])
            if len(targets) <= MAX_CALLS:
                # 只有一個來源的才接續；多處共用的函式自成一段
                stack += [target for target in reversed(targets) if callers[target] == {current}]

    def first_of_chain(start: str) -> str:
        file, seen = start, {start}
        while len(callers[file]) == 1:
            [caller] = callers[file]
            if caller in seen:
                return start  # 互相呼叫的迴圈，沒有真正的開頭
            if len(calls[caller]) > MAX_CALLS:
                break
            seen.add(caller)
            file = caller
        return file

    scenes = []
    for file in files:
        if file not in placed:
            scene: list[str] = []
            follow(first_of_chain(file), scene)
            scenes.append(scene)
    return scenes
