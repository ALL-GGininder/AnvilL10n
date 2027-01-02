"""哪些名稱裡有玩家名稱。名稱表、錯誤訊息和圖片的文字都不是一筆 Record，送給 AI 之前要問這裡。"""

from collections.abc import Iterable, Mapping
from pathlib import Path

from anvill10n.extract import players
from anvill10n.translate.glossary import Term
from anvill10n.translate.names import source_of
from anvill10n.workspace import records
from anvill10n.workspace.records import Record


class Private:
    def __init__(self, workspace: Path, found: Iterable[Record], hidden_texts: Mapping[str, dict]) -> None:
        self._mentioned = players.finder(players.load_names(workspace))
        self._sources, self._allowed = set(), []
        self._answers: dict[str, bool] = {}  # 每交一筆譯文就要問過整份名稱表
        for record in found:
            if record.reason == records.PLAYER_NAME:
                self._sources.add(hidden_texts.get(record.uid, {}).get("raw_text_joined", "").strip())
            elif record.has_player:
                self._sources.add(source_of(record))
            elif record.allowed:
                self._allowed.append(record.raw_text_joined)

    def __contains__(self, text: str) -> bool:
        """使用者放行過的文字裡有的，不算。"""
        if text not in self._answers:
            is_mentioned = self._mentioned(text) is not None and not any(text in allowed for allowed in self._allowed)
            self._answers[text] = text in self._sources or is_mentioned
        return self._answers[text]


def private_in(workspace: Path, found: Iterable[Record]) -> Private:
    return Private(workspace, found, records.hidden_or_none(workspace))


def sendable(terms: Iterable[Term], private: Private) -> list[Term]:
    return [term for term in terms if term.source not in private]
