"""查詢翻譯進度：清單、名稱與各種狀態的筆數。"""

from collections import Counter
from collections.abc import Iterable, Iterator, Mapping
from dataclasses import replace
from functools import cached_property
from pathlib import Path

from anvill10n.common.errors import WorkspaceError
from anvill10n.common.files import read_shared
from anvill10n.textcomp.markup import has_marks
from anvill10n.translate import glossary, guardrail
from anvill10n.translate.names import (
    FAILED,
    HIDDEN,
    NOT_CHOSEN,
    PENDING,
    SAME_ENGLISH,
    TRANSLATED,
    UNUSABLE,
    WAITS,
    Entry,
    Name,
    dumps,
    is_kept,
    is_replaceable,
    is_translatable,
    names_in,
    readable,
    reason_of,
    source_of,
    status_of,
    version_of,
)
from anvill10n.translate.private import Private
from anvill10n.translate.state import STATE, load_state
from anvill10n.translate.styling import spans
from anvill10n.workspace import records
from anvill10n.workspace.manifest import is_mods
from anvill10n.workspace.records import NAME_KINDS, SHARED_KINDS, TERM, Record

MAX_CHARS = 9_000  # 一批回傳內容的上限；Claude Code 超過 10,000 tokens 會警告

# 階段
NAMES, WAITING, TEXT, DONE = "names", "waiting_for_person", "text", "done"


class Reading:
    """一個工作區目前的譯文、名稱表與進度；只查詢，不會修改。"""

    def __init__(self, workspace: Path) -> None:
        self.workspace = workspace
        self.revision = records.revision(workspace)  # 先讀編號：讀到一半有人寫入時，下次比對仍會發現
        self.found = records.load(workspace)
        self.by_uid = {record.uid: record for record in self.found}
        self.terms = {term.source: term for term in glossary.load(workspace)}
        self.state = load_state(workspace)
        self.is_mods = is_mods(workspace)

    @cached_property
    def names(self) -> dict[str, Name]:
        return names_in(self.found, self.terms)

    @cached_property
    def styles(self) -> dict[str, dict] | None:
        """每一筆的顏色；舊版建立的工作區還沒有時是 None。"""
        return records.load_styles(self.workspace)

    @cached_property
    def hidden_texts(self) -> dict[str, dict]:
        """因為玩家名稱遮住的原文。"""
        return records.hidden_or_none(self.workspace)

    @cached_property
    def private(self) -> Private:
        """含有玩家名稱、不能給 Agent 的名稱。"""
        return Private(self.workspace, self.found, self.hidden_texts)

    def original(self, record: Record) -> Record | None:
        """遮住的那一筆原本的樣子，只能給使用者看；沒有遮住，或找不到原文時是 None。"""
        content = self.hidden_texts.get(record.uid) if record.reason == records.PLAYER_NAME else None
        return replace(record, **content) if content else None

    def is_hidden(self, record: Record) -> bool:
        """只因為玩家名稱才保留英文的。本來就不能翻的（例如機關會比對）不算。"""
        if record.reason != records.PLAYER_NAME:
            return False
        original = self.original(record)
        return original is None or status_of(original) in (PENDING, WAITS)

    @property
    def pending(self) -> int:
        return sum(record.status == records.PENDING for record in self.found)

    @property
    def person(self) -> int:
        """留給人處理的筆數。"""
        return sum(status_of(record) == WAITS for record in self.found)

    def stage(self) -> str:
        names = self.names.values()
        if any(record.status == records.PENDING for name in names for record in name.records):
            return NAMES
        if not all(name.confirmed for name in names):
            return WAITING
        return TEXT if self.pending else DONE

    def summary(self) -> dict:
        # 模組的常用詞只是參考，不算在筆數裡
        texts = [record for record in self.found if record.kind != TERM] if self.is_mods else self.found
        counts = Counter(map(status_of, texts))
        names = self.names.values()
        return {
            "workspace": self.workspace.name,
            "stage": self.stage(),
            "revision": self.revision,
            "counts": {
                "total": sum(counts[status] for status in (PENDING, TRANSLATED, WAITS, FAILED)),
                "pending": counts[PENDING],
                "translated": counts[TRANSLATED],
                "waiting_for_person": counts[WAITS],
                "failed": counts[FAILED],
                "skipped": sum(map(is_kept, texts)),
                "hidden": sum(map(self.is_hidden, texts)),
            },
            "person": counts[WAITS],
            "names": {"total": len(names), "confirmed": sum(name.confirmed for name in names)},
        }

    def _record(self, uid: str) -> Record:
        if uid not in self.by_uid:
            raise WorkspaceError(f"沒有這一筆文字：{uid}；清單可能已經更新，請重新整理")
        return self.by_uid[uid]

    def entries(self) -> list[Entry]:
        """可以由人翻譯的文字；共用譯文的只算一項。

        用來做表格。使用者可能把表格交給別的 AI，所以不含有玩家名稱的，自己填過的也一樣。
        """
        names, found = self.names, {}
        for record in self.found:
            if record.status == records.SKIP and not is_kept(record) or record.has_player:
                continue  # 抽取時就判斷不需要翻譯，或含有玩家名稱
            if not (is_translatable(record) or record.reason in UNUSABLE):
                continue
            if record.kind in NAME_KINDS:
                key = (record.name, None if is_replaceable(record) else record.markup)
            else:
                key = (record.kind, record.name, record.markup) if record.kind in SHARED_KINDS else record.uid
            found.setdefault(key, []).append(record)
        entries = []
        for group in found.values():
            is_name = group[0].kind in NAME_KINDS
            name = names.get(group[0].name) if is_name else None
            main = next((record for record in group if name and record is name.main), group[0])
            entries.append(Entry(main, group, is_name, name))
        return entries

    def view(self, record: Record, names: Mapping[str, Name] | None = None, *, revealed: bool = False) -> dict:
        """給介面看的一筆。revealed 時，因為玩家名稱遮住的也顯示原文；不能用在會回傳給 Agent 的地方。"""
        version, is_hidden = version_of(record), self.is_hidden(record)
        status = HIDDEN if is_hidden else status_of(record)
        if revealed and (original := self.original(record)):
            record = original if not is_hidden else replace(original, reason=record.reason)
        is_name = record.kind in NAME_KINDS
        confirmed = record.confirmed
        if is_name:
            name = (self.names if names is None else names).get(record.name)
            confirmed = name is not None and name.confirmed
        reason = reason_of(record)
        if record.reason == records.PLAYER_NAME and (source := record.anchor.get("player_from")):
            reason += f"（判斷的依據：{source}）"
            if is_hidden:
                reason += "。可以自己填譯文，或選「不翻譯」保留英文，都不會送給 AI；確定那不是玩家的名稱時，選「退回重翻」交給 Agent"
        if record.status == records.TRANSLATED and not reason:  # 合格但值得看一下的
            reason = "；".join(guardrail.notices(record.markup, record.translation, record.kind)) or None
        return {
            "id": record.uid,
            "kind": "name" if is_name else "text",
            "type": record.kind,
            "where": record.context_hint + (f" 第 {record.line} 行" if record.line else ""),
            "text": record.markup or record.raw_text_joined,
            "translation": record.translation,
            "status": status,
            "reason": reason,
            "by": record.by,
            "confirmed": confirmed,
            "separate": record.separate,
            "version": version,
            "text_spans": spans(record, record.markup, self.styles),
            "translation_spans": spans(record, record.translation, self.styles),
        }

    def texts(
        self, status: str = "all", kind: str | None = None, query: str = "", offset: int = 0, limit: int = 100,
        *, mod: str | None = None, revealed: bool = False,
    ) -> dict:  # fmt: skip
        """mod 只列出這個模組（命名空間）的文字。沒有勾選的模組不列，整合包會有好幾萬筆。

        revealed 見 view；這時也可以用原文搜尋。
        """
        needle, names = query.casefold(), self.names

        def matches(record: Record) -> bool:
            if record.status == records.SKIP and record.reason in (NOT_CHOSEN, SAME_ENGLISH):
                return False
            if status == "skipped":
                chosen = is_kept(record)
            elif status == HIDDEN:
                chosen = self.is_hidden(record)
            else:
                chosen = status in ("all", status_of(record))
            original = self.original(record) if revealed and needle else None
            words = (*_searchable(record), *(_searchable(original) if original else ()))
            return (
                chosen
                and (kind is None or (kind == "name") == (record.kind in NAME_KINDS))
                and (mod is None or mod in record.anchor.get("spaces", ()))
                and (not needle or any(needle in text.casefold() for text in words))
            )

        found = [record for record in self.found if matches(record)]
        page = found[max(0, offset) : max(0, offset) + limit]
        return {"total": len(found), "revision": self.revision, "items": [self.view(record, names, revealed=revealed) for record in page]}

    def name_list(self, query: str = "", offset: int = 0, limit: int = 100) -> dict:
        found = [name for name in self.names.values() if _matches(query, name.source, name.target)]
        return {
            "total": len(found),
            "items": [self._name_view(name) for name in found[max(0, offset) : max(0, offset) + limit]],
        }

    def _name_view(self, name: Name) -> dict:
        main = name.main
        # 退回的譯文不是譯名；決定不翻譯時，譯名就是原文
        written = main.translation if main.status == records.TRANSLATED else main.markup if is_kept(main) else None
        is_marked = has_marks(main.markup)
        return {
            "id": main.uid, "source": name.source, "target": name.target, "confirmed": name.confirmed,
            "places": len(name.records), "separate": name.separate, "version": version_of(main),
            "markup": main.markup if is_marked else None, "marked": written if is_marked else None,
            "text_spans": spans(main, main.markup, self.styles), "translation_spans": spans(main, written, self.styles),
        }  # fmt: skip

    def lookup(self, query: str = "", limit: int = 50) -> dict:
        """名稱表裡已有譯名的詞。Agent 也會用，所以不列含有玩家名稱的。"""
        known = {
            term.source: {"source": term.source, "target": term.target, "confirmed": term.locked}
            for term in self.terms.values()
            if term.target and term.source not in self.private
        }
        for name in self.names.values():
            if name.target and not name.separate and name.source not in self.private:
                known[name.source] = {"source": name.source, "target": name.target, "confirmed": name.confirmed}
        found = [item for item in known.values() if _matches(query, item["source"], item["target"])]
        return {"names": list(_within(found[: max(1, limit)], MAX_CHARS - 20))}


def contents_key(workspace: Path) -> tuple | None:
    """Reading 會讀的檔案目前的樣子；和上次相同時，讀出來的內容也相同。無法確定時是 None。

    存檔時 strings.jsonl 或名稱表有改變，版本編號就會加 1；直接修改檔案時看得出時間或大小不同。
    progress.json 改變時版本編號不變，所以比對內容，它很小。
    """

    def content(name: str) -> bytes | None:
        path = workspace / name
        return read_shared(path) if path.exists() else None

    def appearance(name: str) -> tuple[int, int] | None:
        try:
            found = (workspace / name).stat()
        except FileNotFoundError:
            return None
        return found.st_mtime_ns, found.st_size

    try:
        return (
            workspace, content(records.REVISION), appearance(records.STRINGS), appearance(glossary.GLOSSARY),
            appearance(records.STYLES),
            records.sha256(content(STATE) or b""),
        )  # fmt: skip
    except OSError:
        return None


def _within(items: Iterable[dict], room: int) -> Iterator[dict]:
    for item in items:
        room -= len(dumps(item)) + 1
        if room < 0:
            return
        yield item


def _matches(query: str, *texts: str | None) -> bool:
    return any(query.casefold() in (text or "").casefold() for text in texts)


def _searchable(record: Record) -> tuple[str, ...]:
    return record.raw_text_joined, readable(record.translation or ""), record.context_hint
