"""strings.jsonl：每一行是一筆要翻譯（或不翻譯）的文字，是所有步驟共用的唯一紀錄。

欄位沿用原計畫書第 4 節，差別是譯文存成標記文字（translation），不是文字元件：
模型不會看到也不能修改元件的結構。

file、line、span 都以剛匯入的地圖（baseline）為準，不隨翻譯改變。
"""

import hashlib
import json
import os
import re
from collections.abc import Iterable
from dataclasses import asdict, dataclass, field
from pathlib import Path

from anvill10n.workspace import WorkspaceError, read_manifest

STRINGS = "l10n/strings.jsonl"

PENDING = "pending"  # 等待翻譯
TRANSLATED = "translated"  # 已有通過檢查的譯文
GUARD_FAILED = "guard_failed"  # 重試後譯文仍不合格
PATCHED = "patched"  # 譯文已寫入地圖
SKIP = "skip"  # 不需要翻譯
LOGIC_BOUND = "logic_bound"  # 原文被地圖的機關拿來比對，單獨翻譯會弄壞地圖
MANUAL = "manual"  # 程式無法安全處理，需要人工判斷
UNPARSED = "unparsed"  # 無法解析

# 變數與格式碼：%s、%1$s、$(名稱)、§6
PLACEHOLDER = re.compile(r"%(?:\d+\$)?[sdf]|%%|\$\([A-Za-z0-9_]+\)|§.")


@dataclass
class Record:
    uid: str
    source_type: str  # lang、pack_mcmeta、mcfunction…
    file: str  # 邏輯路徑，見 workspace.map_files
    anchor: dict  # line、kind、unit，語言檔另有 key
    span: list[int] | None  # 在文字檔中的起訖位置（以字元計）；世界存檔的位置記在 anchor
    file_sha256: str
    profile: str
    syntax: str  # 這段原文的語法，見 extract.syntax
    risk: str  # SAFE 或 LOGIC_BOUND
    context_hint: str
    raw_text_joined: str  # 玩家看到的文字
    markup: str  # 給模型看的標記文字
    placeholders: list[str] = field(default_factory=list)
    status: str = PENDING
    reason: str | None = None
    translation: str | None = None

    @property
    def kind(self) -> str:
        return self.anchor["kind"]

    @property
    def line(self) -> int:
        return self.anchor["line"]

    @property
    def place(self) -> str:
        """給人看的位置：檔案與行號，世界存檔則是方塊或實體的座標。"""
        return f"{self.file}:{self.anchor.get('at') or self.line}"


def load(workspace: Path) -> list[Record]:
    path = workspace / STRINGS
    if not path.exists():
        read_manifest(workspace)  # 不是工作區時，錯誤訊息要說清楚
        raise WorkspaceError("還沒有抽取文字，請先執行 extract")
    with path.open(encoding="utf-8", newline="\n") as file:
        return [Record(**json.loads(line)) for line in file]


def save(workspace: Path, records: Iterable[Record]) -> None:
    lines = [_dump(asdict(record)) + "\n" for record in records]
    write_atomic(workspace / STRINGS, "".join(lines).encode("utf-8"))


def _dump(value: dict) -> str:
    text = json.dumps(value, ensure_ascii=False)
    return re.sub(r"[\ud800-\udfff]", lambda match: f"\\u{ord(match[0]):04x}", text)


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def write_atomic(path: Path, data: bytes) -> None:
    """先寫到暫存檔再換上去，中途中斷也不會留下寫到一半的檔案。"""
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_name(path.name + ".tmp")
    temporary.write_bytes(data)
    os.replace(temporary, path)
