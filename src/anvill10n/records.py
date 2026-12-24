"""strings.jsonl：每一行是一筆要翻譯（或不翻譯）的文字，是所有步驟共用的唯一紀錄。

欄位沿用原計畫書第 4 節，差別是譯文存成標記文字（translation），不是文字元件：
模型不會看到也不能修改元件的結構。

file、line、span 都以原圖為準，不隨翻譯改變。譯文有沒有寫進成品記在成品的 build.json。
"""

import contextlib
import hashlib
import json
import os
import re
import secrets
import time
from collections.abc import Iterable
from dataclasses import asdict, dataclass, field
from pathlib import Path

from anvill10n.textcomp.markup import PLACEHOLDER  # noqa: F401  其他模組由這裡取用
from anvill10n.workspace import WorkspaceError, read_manifest

STRINGS = "l10n/strings.jsonl"
REVISION = "l10n/revision"  # 每次寫入譯文或名稱表就加 1，讓介面知道內容有變

PENDING = "pending"  # 等待翻譯
TRANSLATED = "translated"  # 已有通過檢查的譯文
GUARD_FAILED = "guard_failed"  # 重試後譯文仍不合格
SKIP = "skip"  # 不需要翻譯
LOGIC_BOUND = "logic_bound"  # 原文被地圖的機關拿來比對，單獨翻譯會弄壞地圖
MANUAL = "manual"  # 程式無法安全處理，需要人工判斷
UNPARSED = "unparsed"  # 無法解析

_OLD_STATUS = {"patched": TRANSLATED}  # 舊版把寫入過的另外標記；讀取舊檔時換成現在的狀態

# reason 使用的代號；其他的值是給人看的說明
TOO_LONG = "too_long"
REBUILD_FAILED = "rebuild_failed"
SERVER_ERROR = "server_error"
NAME_CHANGED = "name_changed"  # 譯文用到的名稱改了，由人決定要不要跟著改
MODEL_SKIP = "model_skip"
PERSON_SKIP = "person_skip"
PLAYER_NAME = "player_name"

# 因為玩家名稱遮住的文字，原本的內容：uid → SHOWN_AGAIN 的欄位。只留在本機，使用者放行後才放回 strings.jsonl
HIDDEN_TEXTS = "l10n/hidden.json"
SHOWN_AGAIN = ("status", "reason", "raw_text_joined", "markup", "placeholders")

# by：譯文由誰決定
PERSON = "person"
AGENT = "agent"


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
    by: str | None = None  # PERSON 的譯文，Agent 不能覆蓋
    confirmed: bool = False  # 人看過並同意的譯文；名稱是否確認記在名稱表
    separate: bool = False  # 名稱的例外：和同名的其他地方意思不同，自己有一個譯名
    allowed: bool = False  # 使用者確認過裡面沒有玩家名稱，重新抽取時不再遮住

    @property
    def kind(self) -> str:
        return self.anchor["kind"]

    @property
    def line(self) -> int:
        return self.anchor["line"]

    @property
    def name(self) -> str:
        """名稱在名稱表裡的鍵；標成例外的自己一組。"""
        source = self.raw_text_joined.strip()
        return f"{source}\0{self.uid}" if self.separate else source

    @property
    def place(self) -> str:
        """給人看的位置：檔案與行號，世界存檔則是方塊或實體的座標。"""
        return f"{self.file}:{self.anchor.get('at') or self.line}"


def load(workspace: Path) -> list[Record]:
    path = workspace / STRINGS
    if not path.exists():
        read_manifest(workspace)  # 不是工作區時，錯誤訊息要說清楚
        raise WorkspaceError("還沒有抽取文字，請先執行 extract")
    return parse(read_shared(path))


def parse(data: bytes) -> list[Record]:
    """strings.jsonl 的內容。"""
    found = []
    for number, line in enumerate(data.split(b"\n"), 1):  # 記事本會加上 BOM，手動編輯也常留下空行
        line = line.removeprefix(b"\xef\xbb\xbf").strip()
        try:
            found += [Record(**json.loads(line))] if line else []
        except (ValueError, TypeError) as error:
            raise damaged(f"{STRINGS} 第 {number} 行", error) from None
    for record in found:
        record.status = _OLD_STATUS.get(record.status, record.status)
    return found


def damaged(name: str, error: Exception) -> WorkspaceError:
    return WorkspaceError(f"這張地圖的 {name} 已損壞，不能使用。請按「還原」選一份之前的紀錄；沒有紀錄時，請重新匯入地圖（{error}）")


def save(workspace: Path, records: Iterable[Record]) -> None:
    lines = [_dump(asdict(record)) + "\n" for record in records]
    save_versioned(workspace, STRINGS, "".join(lines).encode("utf-8"))


def load_hidden(workspace: Path) -> dict[str, dict]:
    path = workspace / HIDDEN_TEXTS
    try:
        return json.loads(read_shared(path)) if path.exists() else {}
    except ValueError as error:
        raise damaged(HIDDEN_TEXTS, error) from None


def show(record: Record, content: dict) -> None:
    """放回因為玩家名稱遮住的文字；位置說明裡的名稱仍然遮住。"""
    for key in SHOWN_AGAIN:
        setattr(record, key, content[key])
    record.anchor.pop("player_from", None)
    record.allowed = True


def revision(workspace: Path) -> int:
    path = workspace / REVISION
    return int(read_shared(path)) if path.exists() else 0


def save_versioned(workspace: Path, name: str, data: bytes) -> None:
    """內容有變時才寫入，並把版本編號加 1。"""
    path = workspace / name
    if not path.exists() or read_shared(path) != data:
        write_atomic(path, data)
        write_atomic(workspace / REVISION, str(revision(workspace) + 1).encode())


def _dump(value: dict) -> str:
    text = json.dumps(value, ensure_ascii=False)
    return re.sub(r"[\ud800-\udfff]", lambda match: f"\\u{ord(match[0]):04x}", text)


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def write_atomic(path: Path, data: bytes) -> None:
    """先寫到暫存檔再換上去，中途中斷也不會留下寫到一半的檔案。

    暫存檔每次用不同的名稱：兩邊同時寫同一個檔案時，才不會換上對方寫到一半的內容。
    """
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_name(f"{path.name}.{secrets.token_hex(4)}.tmp")
    try:
        temporary.write_bytes(data)
        _retry(lambda: os.replace(temporary, path))
    except BaseException:
        with contextlib.suppress(OSError):
            temporary.unlink(missing_ok=True)
        raise


def read_shared(path: Path) -> bytes:
    """讀取其他程序可能正在替換的檔案。"""
    return _retry(path.read_bytes)


def remove(path: Path) -> None:
    """刪除其他程序可能正在讀取的檔案；本來就沒有也可以。"""
    _retry(lambda: path.unlink(missing_ok=True))


def _retry(action):
    """Windows 上，別的程序正在讀取或替換同一個檔案時會短暫失敗，稍候再試。"""
    for delay in (0.01, 0.03, 0.1, 0.3, 0.6, None):
        try:
            return action()
        except PermissionError:
            if delay is None:
                raise
            time.sleep(delay)
