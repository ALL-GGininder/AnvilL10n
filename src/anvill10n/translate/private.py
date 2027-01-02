"""哪些名稱裡有玩家名稱。名稱表、錯誤訊息和圖片的文字都不是一筆 Record，送給 AI 之前要問這裡。"""

import re
from collections.abc import Iterable, Mapping
from pathlib import Path

from anvill10n.extract import players
from anvill10n.translate.glossary import Term
from anvill10n.translate.names import is_translatable, source_of
from anvill10n.workspace import records
from anvill10n.workspace.manifest import is_mods
from anvill10n.workspace.records import Record


class Private:
    def __init__(self, workspace: Path, found: Iterable[Record], hidden_texts: Mapping[str, dict]) -> None:
        names = players.load_names(workspace)
        self._mentioned = players.finder(names or ())
        # 地圖的名單不見了就無法判斷，只有本來就會送出的文字裡有的才算安全；重新抽取會補回來
        self._is_unsure = names is None and not is_mods(workspace)
        self._ordinary = []
        self._sources, self._allowed, self._released = set(), [], set()
        self._answers: dict[str, bool] = {}  # 每交一筆譯文就要問過整份名稱表
        for record in found:
            if record.reason == records.PLAYER_NAME:
                self._sources.add(hidden_texts.get(record.uid, {}).get("raw_text_joined", "").strip())
            elif record.has_player:
                self._sources.add(source_of(record))
            elif record.allowed:
                self._allowed.append(record.raw_text_joined)
                self._released.add(source_of(record))
            elif self._is_unsure and is_translatable(record):
                self._ordinary.append(record.raw_text_joined)

    def __contains__(self, text: str) -> bool:
        """使用者放行過的文字裡有的，不算。整句都放行過的更不算，即使另一處是自己填的。"""
        if text not in self._answers:
            is_private = text in self._sources or (self.mentions(text) and not self._is_known(text))
            self._answers[text] = text not in self._released and is_private
        return self._answers[text]

    def _is_known(self, text: str) -> bool:
        """本來就會送出的文字裡有沒有它；要是完整的單字，有 Annual 不代表可以送出 Ann。"""
        whole = re.compile(rf"(?<![A-Za-z0-9_]){re.escape(text)}(?![A-Za-z0-9_])")
        return any(text in known and whole.search(known) for known in (*self._allowed, *self._ordinary))

    def mentions(self, text: str) -> bool:
        """有沒有提到玩家，不管使用者放行過什麼；無法判斷時也算有。"""
        return self._is_unsure or self._mentioned(text) is not None


def private_in(workspace: Path, found: Iterable[Record]) -> Private:
    return Private(workspace, found, records.hidden_or_none(workspace))


def sendable(terms: Iterable[Term], private: Private) -> list[Term]:
    return [term for term in terms if term.source not in private]
