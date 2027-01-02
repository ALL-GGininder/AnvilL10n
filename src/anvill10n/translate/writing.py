"""決定譯文：寫入一筆、同名的一起改，以及改名後重新檢查用過舊譯名的句子。"""

from collections import Counter
from collections.abc import Sequence
from dataclasses import replace
from functools import cached_property

from anvill10n.textcomp.markup import visible_text
from anvill10n.translate import glossary, guardrail
from anvill10n.translate.glossary import Term, mentioned
from anvill10n.translate.names import (
    NOT_CHOSEN,
    SAME_ENGLISH,
    UNUSABLE,
    Name,
    is_kept,
    is_replaceable,
    is_translatable,
    names_in,
    shown_text,
    source_of,
    uses_old_name,
)
from anvill10n.translate.reading import Reading
from anvill10n.translate.state import STATE, save_state
from anvill10n.workspace import records
from anvill10n.workspace.records import AGENT, NAME_KINDS, PERSON, SHARED_KINDS, Record
from anvill10n.workspace.switching import switch


class Groups:
    """依名稱與內容分好組的紀錄，各組維持原本的順序。

    整合包有好幾萬筆，每決定一筆就掃過全部會慢到逾時。這裡只放不會因為翻譯而改變的內容，
    狀態與原因由使用的地方檢查。名稱、原文或例外改變之後要重做，見 Writing.regroup。
    """

    def __init__(self, found: Sequence[Record]) -> None:
        self.found = found
        self.names: dict[str, list[Record]] = {}
        self.shared: dict[tuple[str, str, str], list[Record]] = {}  # 名稱以外，內容相同就共用譯文的
        self.sources = Counter(map(source_of, found))
        for record in found:
            if record.kind in NAME_KINDS:
                self.names.setdefault(record.name, []).append(record)
            elif record.kind in SHARED_KINDS:
                self.shared.setdefault(self.key(record), []).append(record)

    @staticmethod
    def key(record: Record) -> tuple[str, str, str]:
        return record.kind, record.name, record.markup

    @cached_property
    def texts(self) -> list[tuple[str, Record]]:
        """名稱以外的文字，連同玩家看到的原文。"""
        return [(visible_text(record.markup), record) for record in self.found if record.kind not in NAME_KINDS]


class Writing(Reading):
    """決定一筆譯文，並讓同名的、用到這個名稱的跟著改。"""

    _groups: Groups | None = None

    @property
    def groups(self) -> Groups:
        if self._groups is None or self._groups.found is not self.found:
            self._groups = Groups(self.found)
        return self._groups

    def regroup(self) -> None:
        """紀錄的名稱、原文或例外改過之後呼叫；整份換成新的清單時不用。"""
        self._groups = None
        self.__dict__.pop("private", None)

    @property
    def names(self) -> dict[str, Name]:
        return names_in(self.found, self.terms)  # 修改後會不同，所以每次重新整理

    @property
    def enforced(self) -> dict[str, str]:
        """譯文一定要照用的譯名。模組的常用詞只是參考：同一個英文在不同的詞裡，中文可能不同。"""
        return {} if self.is_mods else glossary.locked(self.terms.values())

    def _save(self, *, terms: bool = False) -> None:
        if terms:
            self._save_together()
        else:
            records.save(self.workspace, self.found)
            save_state(self.workspace, self.state)
        self.revision = records.revision(self.workspace)

    def _save_together(self) -> None:
        """名稱表和譯文一次換掉。只換了名稱表的話，下次就看不出名稱改過，用舊譯名的句子不會重翻。"""
        files = {records.STRINGS: records.lines(self.found), glossary.GLOSSARY: glossary.file_of(self.terms.values())}
        files = {name: data for name, data in files.items() if records.differs(self.workspace, name, data)}
        number = records.revision(self.workspace) + len(files)
        more = {records.REVISION: str(number).encode()} if files else {}
        switch(self.workspace, {**files, STATE: self.state.file(), **more})

    def identify(self) -> None:
        """讓識別碼固定下來；還沒有存過進度時，每次讀到的都不同。"""
        if not (self.workspace / STATE).exists():
            save_state(self.workspace, self.state)

    def apply_names(self) -> bool:
        """把每個名稱的譯名套用到所有同名的地方；回傳有沒有改變。

        確認過的譯名以名稱表為準；還沒確認的，以各處一致的譯文為準，並記到名稱表。各處的譯文不同
        又還沒確認時不猜測，留給人決定；產生地圖時整組保留英文。
        """
        before = [(r.status, r.translation, r.reason, r.by) for r in self.found], [replace(t) for t in self.terms.values()]
        decided = glossary.locked(self.terms.values())
        for record in self.found:  # 換了譯名，先前放不下的可以再試
            if record.kind in NAME_KINDS and not record.separate and record.reason == records.REBUILD_FAILED:
                if (target := decided.get(source_of(record))) and target != shown_text(record):
                    self._reopen(record)
        for name in self.names.values():
            if name.separate or not (target := decided.get(name.source, name.target)):
                continue
            by = PERSON if name.source in decided else AGENT
            for record in name.records:
                same = record.status == records.TRANSLATED and shown_text(record) == target
                if not same and not (is_kept(record) and target == name.source):
                    self._adapt(record, target, by)
            self._remember(name.main, target, len(name.records))
        return before != ([(r.status, r.translation, r.reason, r.by) for r in self.found], list(self.terms.values()))

    def _remember(self, record: Record, target: str, places: int = 0) -> None:
        """把還沒確認的譯名記到名稱表；places 是已知的處數。"""
        if not record.separate:
            term = self.terms.setdefault(source_of(record), Term(source_of(record)))
            if not term.locked:
                term.target = target
            term.count = term.count or places or len(self._same_name(record))

    def _decided(self, record: Record) -> str | None:
        """這個名稱已經決定的譯名；同名的都要一樣。"""
        term = None if record.separate else self.terms.get(source_of(record))
        if term and term.locked and term.target:
            return term.target
        return next((shown_text(r) for r in self._same_name(record) if r.status == records.TRANSLATED), None)

    def _accept(self, record: Record, text: str, by: str, *, confirmed: bool = False) -> None:
        record.status, record.translation, record.reason = records.TRANSLATED, text, None
        record.by, record.confirmed = by, confirmed
        self.state.forget(record.uid)

    def _reopen(self, record: Record) -> None:
        """退回待翻，次數重新計算。含有玩家名稱的不能交給 Agent，留給人填。"""
        record.status, record.translation, record.reason = records.PENDING, None, None
        if record.has_player:
            record.status, record.reason = records.GUARD_FAILED, records.NEEDS_PERSON
        record.by, record.confirmed = None, False
        self.state.forget(record.uid)

    def _keep_original(self, record: Record, by: str) -> None:
        """決定不翻譯，保留原文。"""
        self._reopen(record)
        record.status, record.by = records.SKIP, by
        record.confirmed = record.separate and by == PERSON  # 例外沒有名稱表可以鎖定，人決定了就算確認
        record.reason = records.PERSON_SKIP if by == PERSON else records.MODEL_SKIP

    def _same_name(self, record: Record) -> list[Record]:
        """同名的紀錄；標成例外的只有自己。譯文放不回去的要由人重新決定，所以只和同樣情況的一起處理。"""
        unusable = record.reason in UNUSABLE
        return [
            r for r in self.groups.names.get(record.name, ())
            if (is_translatable(r) or (unusable and r.reason in UNUSABLE))
            and (r.status != records.SKIP or is_kept(r) or record.status == records.SKIP)
        ]  # fmt: skip

    def _group(self, record: Record) -> list[Record]:
        """和這一筆共用譯文的紀錄：同名的名稱，或內容相同的物品說明。"""
        if record.kind in NAME_KINDS:
            return self._same_name(record)
        if record.kind in SHARED_KINDS:
            same = self.groups.shared.get(Groups.key(record), ())
            unusable = record.reason in UNUSABLE
            return [
                r for r in same
                if (is_translatable(r) and r.reason not in (NOT_CHOSEN, SAME_ENGLISH)) or (unusable and r.reason in UNUSABLE)
            ]  # fmt: skip
        return [record]

    def _spread(self, decided: Record, target: str, by: str) -> None:
        """把決定好的譯名套用到同名但樣式不同的地方；套不上去的留在待翻。"""
        for record in self._same_name(decided):
            if record.status == records.TRANSLATED and shown_text(record) == target:
                record.by = PERSON if by == PERSON else record.by
            elif not self._adapt(record, target, by) and (by == PERSON or record.status == records.TRANSLATED):
                self._reopen(record)

    def _adapt(self, record: Record, target: str, by: str) -> bool:
        """把名稱的原文直接換成譯名，保留標記；換不了時回傳 False。"""
        source = source_of(record)
        if target == source:
            self._keep_original(record, by)
            return True
        text = record.markup.replace(source, target) if is_replaceable(record) else ""
        if not text or guardrail.check(record.markup, text, record.kind, None, target):
            return False
        self._accept(record, text, by)
        return True

    def set_term(self, source: str, target: str, *, locked: bool, old: str | None = None) -> None:
        """決定一個名詞的譯名；和之前（old）不同時，用到舊譯名的句子要重新處理。"""
        term = self.terms.setdefault(source, Term(source))
        # 交還給 Agent 重翻的名稱，舊譯名留在 previous，要到再次確認時才比對
        old = old or (term.target if term.target != target else None) or (None if term.locked else term.previous)
        term.target, term.locked = target, locked
        term.count = term.count or self.groups.sources[source]
        if old and old != target:
            term.previous, term.changed = old, self.revision + 1
            self._revisit(source, old, target)

    def _undecide(self, source: str) -> None:
        """名稱要重新決定；記住舊譯名，決定之後才找得到用過它的句子。"""
        if term := self.terms.get(source):
            term.target, term.previous, term.locked = None, term.target or term.previous, False

    def _revisit(self, source: str, old: str, new: str) -> None:
        if self.is_mods:
            return  # 常用詞只是參考，改了也不影響已經翻好的
        texts = [(text, r) for text, r in self.groups.texts if source in text and r.status == records.TRANSLATED]
        # 和提交時的檢查一致，只看已確認的名詞；還沒決定的候選詞（例如 Amber Key Shop）不能蓋住 Amber Key
        decided = {*glossary.locked(self.terms.values()), source} if texts else ()
        for text, record in texts:
            used = mentioned(decided, text)
            if source not in used:
                continue
            shown = visible_text(record.translation)
            if not uses_old_name(shown, old, new):
                if record.reason == records.NAME_CHANGED and all((self.terms[t].target or "") in shown for t in used):
                    record.reason = None  # 名稱又改回來了
            elif record.by == PERSON or record.confirmed:
                record.reason = records.NAME_CHANGED
            else:
                self._reopen(record)

    def save(self) -> None:
        self._save(terms=True)
