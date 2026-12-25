"""還要幾批：照 next_batch 的規則實際切一次，不是用筆數除。"""

from collections.abc import Iterable, Mapping

from anvill10n.textcomp.markup import visible_text
from anvill10n.translate.chunking import Task, chunk
from anvill10n.translate.glossary import OfficialTerms
from anvill10n.translate.names import dumps
from anvill10n.translate.progress import MAX_ITEMS, MODS_NOTICE, item_of
from anvill10n.translate.reading import MAX_CHARS, Reading
from anvill10n.workspace.records import NAME_KINDS

_ROOM = MAX_CHARS - len(dumps({
    "stage": "names", "batch": "00000000.00.00000", "notice": MODS_NOTICE, "items": [], "remaining": 10_000, "person": 10,
    "names": [],
}))  # fmt: skip


class Estimator:
    """記得每一筆的大小，譯文改變之後不必全部重算。"""

    def __init__(self) -> None:
        self._known: Mapping[str, str] = {}
        self._official: OfficialTerms | None = None
        self._sizes: dict[tuple[str, str], tuple[int, tuple[str, ...]]] = {}

    def batches(self, current: Reading, official: OfficialTerms | None) -> int:
        """待翻的全部發完還要幾批；每批都拿滿時。"""
        # 還沒決定的常用詞，之後也會附上；先當成四個字
        known = {name.source: name.target or "四字譯名" for name in current.names.values()}
        if known != self._known or official is not self._official:  # 附上的譯名不同，大小也不同
            self._known, self._official, self._sizes = known, official, {}
        tasks = [task for part in chunk(current.found, {})[0] for task in part.tasks]
        terms = [task for task in tasks if task.kind in NAME_KINDS]
        texts = [task for task in tasks if task.kind not in NAME_KINDS]
        return self._pack(terms, official) + self._pack(texts, official)

    def _pack(self, tasks: Iterable[Task], official: OfficialTerms | None) -> int:
        """和 progress.Batch 相同的算法，只是不留下內容。"""
        count = items = 0
        room, shared = _ROOM, set()
        for task in tasks:
            size, names = self._size(task, official)
            needed = size + sum(len(name) + 1 for name in names if name not in shared)
            if items == 0 or items >= MAX_ITEMS or needed > room:
                count, items, room, shared = count + 1, 0, _ROOM, set()
                needed = size + sum(len(name) + 1 for name in names)
            items, room = items + 1, room - needed
            shared.update(names)
        return count

    def _size(self, task: Task, official: OfficialTerms | None) -> tuple[int, tuple[str, ...]]:
        key = (task.uid, task.text)
        if key not in self._sizes:
            item = item_of(task, visible_text(task.text), self._known, official)
            names = tuple(map(dumps, item.pop("names")))
            self._sizes[key] = len(dumps(item)) + 1, names
        return self._sizes[key]
