"""用測試伺服器載入原圖與漢化後的地圖，比對記錄檔，找出漢化才出現的錯誤。

兩次都使用拋棄式的副本；伺服器碰過的副本用完就刪，永遠不會匯出。

限制：伺服器不載入資源包，語言檔只能靠靜態檢查；巨集行在呼叫時才解析，這裡抓不到。
"""

import json
import re
import tempfile
from collections import Counter
from collections.abc import Callable
from dataclasses import asdict, dataclass
from pathlib import Path

from anvill10n.build import build
from anvill10n.common.files import remove_tree, write_atomic
from anvill10n.extract import Extractor, mcfunction
from anvill10n.server.process import LogEntry, Server, require_eula
from anvill10n.translate import translate
from anvill10n.translate.engines import Engine
from anvill10n.translate.glossary import OfficialTerms
from anvill10n.translate.private import Private, private_in
from anvill10n.workspace import BUILT, export_world, lock, read_build, records
from anvill10n.workspace.records import NAME_KINDS, Record

REPORT = "l10n/server_report.json"
MAX_ROUNDS = 3

_ID = r"([a-z0-9_.\-]+):([a-z0-9_./\-]+)"
_FUNCTION = re.compile(rf"Failed to load function {_ID}")
_LINE = re.compile(r"\bon line (\d+)")
# 各版本對 JSON 檔錯誤的寫法不同，但都會提到資源的名稱，例如 quest:chest、loot_tables:quest:chest
_RESOURCE = re.compile(r"[a-z0-9_.\-]+(?::[a-z0-9_./\-]+)+")
_NOISE = re.compile(r"Can't keep up|Ambiguity between arguments|SERVER IS RUNNING IN OFFLINE")


@dataclass(frozen=True)
class ServerIssue:
    message: str
    file: str | None = None  # 邏輯路徑
    line: int | None = None  # 目前檔案中的行號


def check_server(workspace: Path, before: Counter | None = None) -> tuple[list[ServerIssue], Counter]:
    """回傳漢化後新增的問題，以及原圖的記錄（可以傳回來重複使用，不必再跑一次原圖）。"""
    require_eula()
    version = Extractor(workspace).release.name
    if before is None:
        before = Counter(_key(entry) for entry in _problems(_load(workspace, version, original=True)))
    remaining, new = before.copy(), []
    for entry in _problems(_load(workspace, version, original=False)):
        key = _key(entry)
        if remaining[key]:
            remaining[key] -= 1
        else:
            new.append(entry)
    locate = _Locator(workspace)
    issues = [locate(entry) for entry in new]
    text = json.dumps([asdict(issue) for issue in issues], ensure_ascii=False, indent=1)
    write_atomic(workspace / REPORT, f"{text}\n".encode("utf-8", "replace"))
    return issues, before


def _load(workspace: Path, version: str, *, original: bool) -> list[LogEntry]:
    folder = Path(tempfile.mkdtemp(prefix="anvill10n-server-"))
    try:
        export_world(workspace, folder / "world", original=original)
        with Server(folder, version) as server:
            server.reload()
        return server.entries
    finally:
        remove_tree(folder)


def _problems(entries: list[LogEntry]) -> list[LogEntry]:
    return [e for e in entries if e.level in ("WARN", "ERROR", "FATAL") and not _NOISE.search(e.message)]


def _key(entry: LogEntry) -> str:
    """判斷兩次執行的訊息是否為同一個問題；忽略數字、錯誤內容的節錄，以及每次執行都不同的物件代號。"""
    if match := _FUNCTION.search(entry.message):
        return f"function {match[1]}:{match[2]}"
    changing = r"[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}|(?<=\w)@[0-9a-f]{1,8}\b|0x[0-9a-f]+|\d+"
    return re.sub(changing, "#", entry.message)


class _Locator:
    """由記錄檔的訊息找出是哪個檔案、哪一行。"""

    def __init__(self, workspace: Path) -> None:
        self.names: dict[tuple[str, str], str] = {}  # （命名空間, 不含副檔名的路徑）→ 檔案
        for pack in Extractor(workspace).packs:
            for name, file in pack.files.items():
                if match := re.fullmatch(r"data/([^/]+)/([^/]+)/(.+)\.(mcfunction|json)", name):
                    self.names[match[1], f"{match[2]}/{match[3]}"] = file  # quest:loot_table/chest.json
                    self.names.setdefault((match[1], match[3]), file)  # quest:chest
                    if match[4] == "mcfunction":
                        self.names[match[1], f"function {match[3]}"] = file

    def __call__(self, entry: LogEntry) -> ServerIssue:
        message = entry.message
        cause = next((line.strip() for line in entry.details if "Exception" in line), "")
        summary = f"{message}（{cause[:300]}）" if cause else message
        if match := _FUNCTION.search(message):
            line = _LINE.search(entry.text)
            file = self.names.get((match[1], f"function {match[2]}"))
            return ServerIssue(summary, file, int(line[1]) if line else None)
        for match in _RESOURCE.finditer(message):
            namespace, path = match[0].split(":")[-2:]
            if file := self.names.get((namespace, path.rstrip(".").removesuffix(".json"))):
                return ServerIssue(summary, file)
        return ServerIssue(summary)


# ---------------------------------------------------------------- 自我修復


@dataclass
class HealResult:
    rounds: int
    issues: list[ServerIssue]  # 修復後仍存在的問題
    reverted: list[Record]  # 重譯後還是不行，改回原文的


def heal(
    workspace: Path,
    engine: Engine,
    official: OfficialTerms | None,
    progress: Callable[[str], None] = lambda message: None,
) -> HealResult:
    """把造成錯誤的譯文退回重翻；最多三輪，仍失敗就還原成原文。"""
    issues, before = check_server(workspace)
    rounds, reverted = 0, []
    while issues:
        found = records.load(workspace)
        blamed = _blame(workspace, issues, found)
        if not blamed:
            break  # 找不到對應的譯文，無法自動修復
        blamed = _with_names(blamed, found)
        rounds += 1
        last = rounds > MAX_ROUNDS
        progress(f"第 {rounds} 輪：{len(issues)} 個錯誤，" + ("改回原文" if last else f"重翻 {len(blamed)} 筆"))
        feedback, private = {}, private_in(workspace, found)
        # 遊戲的訊息常附上檔案的內容，而且可能只有半個名稱，所以檔案裡有玩家名稱時都不附；指令的對象也算
        named = {record.file for record in found if record.has_player or record.reason == records.PLAYER_NAME}
        named |= {file for file in {issue.file for issue in issues if issue.file} if _mentions_player(workspace, file, private)}
        for uid, (record, issue) in blamed.items():
            detail = "" if issue.file in named or issue.message in private else f"：{issue.message[:300]}"
            feedback[uid] = (record.translation, [f"遊戲無法載入這個譯文{detail}"])
            record.translation = None
            keep = last or record.has_player  # 含有玩家名稱的不能送去重翻
            record.status, record.reason = (records.MANUAL, records.SERVER_ERROR) if keep else (records.PENDING, None)
            if keep:
                reverted.append(record)
        with lock(workspace):
            records.save(workspace, found)
            if not last:
                translate(workspace, engine, official, feedback=feedback, only=set(feedback))
        build(workspace, read_build(workspace)["batches"])
        issues, before = check_server(workspace, before)
        if last:
            break
    return HealResult(rounds, issues, reverted)


def _mentions_player(workspace: Path, file: str, private: Private) -> bool:
    try:
        return any(private.mentions(extractor.read(file)) for extractor in (Extractor(workspace), Extractor(workspace, workspace / BUILT)))
    except (OSError, ValueError, KeyError):
        return True  # 讀不到就無法判斷


def _with_names(
    blamed: dict[str, tuple[Record, ServerIssue]], found: list[Record]
) -> dict[str, tuple[Record, ServerIssue]]:
    """同名的地方譯名要一致，所以整組一起退回。"""
    names = {record.name: issue for record, issue in blamed.values() if record.kind in NAME_KINDS}
    whole = dict(blamed)
    for record in found:
        if record.kind in NAME_KINDS and record.name in names and record.translation:
            whole.setdefault(record.uid, (record, names[record.name]))
    return whole


def _blame(workspace: Path, issues: list[ServerIssue], found: list[Record]) -> dict[str, tuple[Record, ServerIssue]]:
    """每個錯誤對應到哪些已寫入的譯文。"""
    built, original = Extractor(workspace, workspace / BUILT), Extractor(workspace)
    written, blamed = read_build(workspace)["written"], {}
    for issue in issues:
        if issue.file is None:
            continue
        candidates = [r for r in found if r.file == issue.file and r.uid in written]
        if issue.line is not None:
            line = _original_line(built, original, issue.file, issue.line)
            candidates = [r for r in candidates if r.line == line] or candidates
        blamed |= {record.uid: (record, issue) for record in candidates}
    return blamed


def _original_line(built: Extractor, original: Extractor, file: str, line: int) -> int | None:
    """把成品的行號換算成原圖的行號；續行合併後行數會減少，但第幾個指令不變。"""
    current, before = (
        [item.number for item in mcfunction.lines(extractor.read(file), extractor.release)] for extractor in (built, original)
    )  # fmt: skip
    position = sum(number <= line for number in current) - 1
    return before[position] if 0 <= position < len(before) else None
