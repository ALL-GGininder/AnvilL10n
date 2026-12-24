"""翻譯進度的存檔：識別碼，以及每一筆發出與退回的次數。"""

import json
import secrets
from dataclasses import dataclass, field
from pathlib import Path

from anvill10n.common.files import read_shared, write_atomic

STATE = "l10n/progress.json"


@dataclass
class State:
    """工作區的識別碼、還原次數，以及每一筆的發出與退回次數。"""

    id: str = field(default_factory=lambda: secrets.token_hex(4))
    restores: int = 0
    issued: dict[str, int] = field(default_factory=dict)  # uid → 次數
    rejected: dict[str, int] = field(default_factory=dict)
    reasons: dict[str, str] = field(default_factory=dict)  # uid → 上次退回的原因

    def forget(self, uid: str) -> None:
        for counts in (self.issued, self.rejected, self.reasons):
            counts.pop(uid, None)

    def file(self) -> bytes:
        """progress.json 的內容。"""
        return f"{json.dumps(self.__dict__, ensure_ascii=False)}\n".encode("utf-8", "replace")


def load_state(workspace: Path) -> State:
    """檔案損壞時重新開始：譯文不在這裡，只會讓發出去的批次作廢，次數重新計算。"""
    path = workspace / STATE
    try:
        return State(**json.loads(read_shared(path))) if path.exists() else State()
    except (ValueError, TypeError):
        return State()


def save_state(workspace: Path, state: State) -> None:
    write_atomic(workspace / STATE, state.file())
