"""翻譯流程：分批送出、檢查譯文、退回不合格的，最後寫回 strings.jsonl。

名稱先翻，再翻其他文字；這樣對話裡提到的名稱可以沿用已決定的譯名。
"""

import json
from collections import Counter
from collections.abc import Callable, Collection, Iterable, Mapping
from dataclasses import dataclass, field
from pathlib import Path

from anvill10n import glossary, guardrail, records
from anvill10n.chunking import Chunk, Task, chunk, load_calls
from anvill10n.engines import Batch, Engine, Reply
from anvill10n.glossary import NAME_KINDS, SHARED_KINDS, OfficialTerms, occurs
from anvill10n.records import Record, write_atomic
from anvill10n.textcomp.markup import visible_text
from anvill10n.workspace import commit

MAX_ATTEMPTS = 3
MAX_REFERENCES = 60  # 一批最多附上的官方譯名
MAX_CONTEXT = 200
REPORT = "l10n/translate_report.json"


@dataclass
class Outcome:
    status: str
    text: str | None = None
    problems: list[str] = field(default_factory=list)


@dataclass
class Report:
    engine: str
    requested: int  # 要翻譯的紀錄數
    counts: dict[str, int]
    failures: list[dict]
    quota_exhausted: bool


def translate(
    workspace: Path,
    engine: Engine,
    official: OfficialTerms | None,
    *,
    limit: int | None = None,
    retry_failed: bool = False,
    feedback: Mapping[str, tuple[str, list[str]]] | None = None,
    only: Collection[str] | None = None,
    progress: Callable[[str], None] = lambda message: None,
) -> Report:
    """翻譯所有 pending 的文字。每一輪結束就存檔，中斷後重跑會接續。

    feedback 是先前已知不能用的譯文與原因（uid → 譯文, 問題）；only 限制只翻這些 uid。
    """
    found = records.load(workspace)
    failed = [record for record in found if record.status == records.GUARD_FAILED] if retry_failed else []
    if failed:
        engine.forget()
        for record in failed:
            record.status, record.reason, record.translation = records.PENDING, None, None
    selected = [record for record in found if only is None or record.uid in only]
    chunks, too_long = chunk(selected, load_calls(workspace))
    for record in too_long:
        record.status, record.reason = records.MANUAL, "too_long"
    if failed or too_long:
        records.save(workspace, found)  # 先存檔：中斷後重跑時，這次已經收到的回覆可以沿用
    if limit is not None:
        chunks = _limited(chunks, limit)

    main = {uid: task.uid for part in chunks for task in part.tasks for uid in task.uids}  # 重複的文字 → 送出的那一筆
    engine.prepare()

    def save(finished: Mapping[str, Outcome]) -> None:
        """只填入這次的譯文；等待模型的期間，使用者可能手動改過 strings.jsonl。"""
        current = records.load(workspace)
        for record in current:
            if record.status == records.PENDING and (outcome := finished.get(main.get(record.uid))):
                _apply(outcome, [record])
        records.save(workspace, current)

    session = Session(engine, glossary.locked(glossary.load(workspace)), official, found, progress)
    session.rejected |= feedback or {}
    quota = session.run(chunks, save)
    save(session.outcomes)
    by_uid = {record.uid: record for record in records.load(workspace)}
    wanted = [by_uid[uid] for uid in main if uid in by_uid]

    report = Report(
        engine=engine.name,
        requested=len(wanted),
        counts=dict(Counter(record.status for record in wanted)),
        failures=[
            {"uid": r.uid, "file": r.file, "line": r.line, "place": r.place, "source": r.markup, "reason": r.reason,
             "translation": r.translation}
            for r in wanted if r.status == records.GUARD_FAILED
        ],
        quota_exhausted=quota,
    )  # fmt: skip
    text = json.dumps(report.__dict__, ensure_ascii=False, indent=1)
    write_atomic(workspace / REPORT, f"{text}\n".encode("utf-8", "replace"))
    commit(workspace, f"translate: {len(wanted)} 筆（{engine.name}）")
    return report


def _limited(chunks: list[Chunk], limit: int) -> list[Chunk]:
    """只取前面幾筆；相依的名稱要一起取。"""
    result, room = [], limit
    for part in chunks:
        tasks = part.tasks[:room]
        room -= len(tasks)
        if tasks:
            result.append(Chunk(tasks))
    return result


def _apply(outcome: Outcome, targets: Iterable[Record]) -> None:
    for record in targets:
        record.status = outcome.status
        record.translation = outcome.text
        record.reason = "；".join(outcome.problems) or None


class Session:
    """一次翻譯工作：記住每一筆的嘗試次數與結果。"""

    def __init__(
        self,
        engine: Engine | None,
        locked: Mapping[str, str],
        official: OfficialTerms | None,
        found: Collection[Record],
        progress: Callable[[str], None],
    ) -> None:
        self.engine = engine
        self.locked = dict(locked)
        self.official = official
        self.progress = progress
        self.outcomes: dict[str, Outcome] = {}
        self._attempts: Counter[str] = Counter()
        self.rejected: dict[str, tuple[str, list[str]]] = {}  # uid → 上次的譯文與問題
        # 全地圖共用譯文的類型中，先前已經翻好的：標記文字 → 譯文
        done = [r for r in found if r.translation and r.status in (records.TRANSLATED, records.PATCHED)]
        self._shared = {(r.kind in NAME_KINDS, r.markup): r.translation for r in done if r.kind in SHARED_KINDS}
        self._sentences = [r.raw_text_joined for r in found if r.kind not in NAME_KINDS]
        # 名稱原文 → 譯名；包含先前已經翻好的
        self.names = {
            r.raw_text_joined.strip(): visible_text(r.translation).strip()
            for r in done
            if r.kind in NAME_KINDS
        }

    def run(self, chunks: list[Chunk], after_round: Callable[[Mapping[str, Outcome]], None]) -> bool:
        """處理完所有 Task 為止；回傳是否因為額度用完而中斷。"""
        tasks = {task.uid: task for part in chunks for task in part.tasks}
        self._reuse_known(tasks.values())
        for names_first in (True, False):
            while ready := self._ready(chunks, tasks, names_first):
                count = sum(len(part) for part in ready)
                self.progress(f"送出 {count} 筆，分成 {len(ready)} 批")
                replies = self.engine.translate([self.batch(part) for part in ready])
                for part in ready:
                    for task in part:
                        if reply := replies.by_uid.get(task.uid):
                            self.judge(task, reply.skip, reply.text)
                        elif not replies.quota_exhausted:
                            self._reject(task, None, ["模型沒有回傳這一筆"])
                after_round(self.outcomes)
                if replies.quota_exhausted:
                    return True
        return False

    def _reuse_known(self, tasks: Iterable[Task]) -> None:
        """沿用先前的譯文；但這次就是因為不能用才重翻的除外。"""
        for task in tasks:
            if task.kind not in SHARED_KINDS:
                continue
            known = self._shared.get((task.kind in NAME_KINDS, task.text))
            if known is None and task.kind in NAME_KINDS and "<" not in task.text:
                known = self.names.get(task.text.strip())
            if known is not None and task.uid not in self.rejected:
                text = guardrail.normalize(task.text, known)
                if not guardrail.check(task.text, text, task.kind, self.locked):
                    self.outcomes[task.uid] = Outcome(records.TRANSLATED, text)

    def _ready(self, chunks: list[Chunk], tasks: Mapping[str, Task], names: bool) -> list[list[Task]]:
        ready = []
        for part in chunks:
            waiting = [
                task
                for task in part.tasks
                if task.uid not in self.outcomes
                and (task.kind in NAME_KINDS or not names)
                # 同名但標記不同的，等主要的譯名決定後再翻
                and (task.same_as is None or task.same_as not in tasks or task.same_as in self.outcomes)
            ]
            if waiting:
                ready.append(waiting)
        return ready

    def batch(self, tasks: list[Task]) -> Batch:
        """交給模型的內容，附上相關的譯名。"""
        strings = []
        for task in tasks:
            item = task.payload()
            if task.kind in NAME_KINDS and (context := self._mention(visible_text(task.text).strip())):
                item["context"] = context
            if rejected := self.rejected.get(task.uid):
                previous, item["problems"] = rejected
                if previous is not None:
                    item["previous"] = previous
            strings.append(item)
        text = "\n".join(visible_text(task.text) for task in tasks)
        must_use = {term: target for term, target in self.locked.items() if occurs(term, text)}
        for name, target in self.names.items():
            if name not in must_use and occurs(name, text):
                must_use[name] = target
        reference = self.official.found_in(text) if self.official else {}
        reference = {name: targets for name, targets in reference.items() if name not in must_use}
        attempt = max(self._attempts[task.uid] for task in tasks)
        return Batch(strings, must_use, dict(list(reference.items())[:MAX_REFERENCES]), attempt)

    def _mention(self, name: str) -> str | None:
        """提到這個名稱的句子，讓模型知道它是什麼。"""
        return next((s[:MAX_CONTEXT] for s in self._sentences if occurs(name, s) and s.strip() != name), None)

    def judge(self, task: Task, skip: bool, text: str) -> None:
        """檢查一筆譯文，記到 outcomes（通過）或 rejected（要重翻）。"""
        if skip:
            self.outcomes[task.uid] = Outcome(records.SKIP, None, ["model_skip"])
            return
        name = visible_text(task.text).strip()
        text = guardrail.normalize(task.text, text)
        exact = self.names.get(name) if task.same_as else None
        problems = guardrail.check(task.text, text, task.kind, self.locked, exact)
        if problems:
            self._reject(task, text, problems)
            return
        self.outcomes[task.uid] = Outcome(records.TRANSLATED, text)
        if task.kind in NAME_KINDS:
            self.names.setdefault(name, visible_text(text).strip())

    def _reject(self, task: Task, text: str | None, problems: list[str]) -> None:
        self._attempts[task.uid] += 1
        if self._attempts[task.uid] >= MAX_ATTEMPTS:
            self.outcomes[task.uid] = Outcome(records.GUARD_FAILED, text, problems)
        else:
            self.rejected[task.uid] = text, problems


# ---------------------------------------------------------------- 由外部（例如 MCP）提供譯文


def pending_strings(workspace: Path, official: OfficialTerms | None) -> list[dict]:
    """待翻譯的文字，名稱在前；重複的只列一次。每一筆附上相關的譯名。"""
    found = records.load(workspace)
    session = Session(None, glossary.locked(glossary.load(workspace)), official, found, lambda message: None)
    tasks = [task for part in chunk(found, load_calls(workspace))[0] for task in part.tasks]
    result = []
    for task in sorted(tasks, key=lambda task: task.kind not in NAME_KINDS):
        batch = session.batch([task])
        result.append({**batch.strings[0], "must_use": batch.must_use, "reference": batch.reference})
    return result


def submit(
    workspace: Path, official: OfficialTerms | None, replies: Mapping[str, Reply]
) -> tuple[int, list[dict]]:
    """檢查並儲存譯文；回傳（通過的筆數, 不合格的項目與原因）。"""
    found = records.load(workspace)
    session = Session(None, glossary.locked(glossary.load(workspace)), official, found, lambda message: None)
    tasks = {task.uid: task for part in chunk(found, load_calls(workspace))[0] for task in part.tasks}
    by_uid = {record.uid: record for record in found}
    problems = {uid: ["沒有這一筆，或已經翻譯過"] for uid in replies if uid not in tasks}
    for uid in sorted(replies.keys() & tasks.keys(), key=lambda uid: tasks[uid].kind not in NAME_KINDS):
        task, reply = tasks[uid], replies[uid]
        if task.same_as in tasks and task.same_as not in session.outcomes:
            problems[uid] = [f"請先提交相同名稱的主要項目 {task.same_as}"]
            continue
        session.judge(task, reply.skip, reply.text)
        if outcome := session.outcomes.get(uid):
            _apply(outcome, (by_uid[target] for target in task.uids))
        else:
            problems[uid] = session.rejected[uid][1]
    records.save(workspace, found)
    commit(workspace, f"translate: 收到 {len(session.outcomes)} 筆譯文")
    return len(session.outcomes), [{"uid": uid, "problems": reasons} for uid, reasons in problems.items()]


# ---------------------------------------------------------------- 名詞表的建議譯名


def suggest_terms(workspace: Path, engine: Engine, official: OfficialTerms | None) -> int:
    """請模型替還沒有譯名的名詞提出建議；只填入，不鎖定。回傳填入的數量。"""
    terms = glossary.update(workspace, official)
    empty = {f"term_{index}": term for index, term in enumerate(terms) if not term.target}
    if not empty:
        return 0
    tasks = [Task(uid, "entity_name", "地圖的專有名詞", term.source, [uid]) for uid, term in empty.items()]
    engine.prepare()
    session = Session(engine, glossary.locked(terms), official, records.load(workspace), lambda message: None)
    session.run([Chunk(tasks[start : start + 50]) for start in range(0, len(tasks), 50)], lambda outcomes: None)
    filled = 0
    for uid, term in empty.items():
        outcome = session.outcomes.get(uid)
        if outcome and outcome.status == records.TRANSLATED:
            term.target = outcome.text
            filled += 1
    glossary.save(workspace, terms)
    commit(workspace, f"glossary: 模型建議 {filled} 個譯名")
    return filled
