"""strings.jsonl：每一行是一筆要翻譯（或不翻譯）的文字，是所有步驟共用的唯一紀錄。

欄位沿用原計畫書第 4 節，差別是譯文存成標記文字（translation），不是文字元件：
模型不會看到也不能修改元件的結構。

file、line、span 都以原圖為準，不隨翻譯改變。譯文有沒有寫進成品記在成品的 build.json。
"""

import hashlib
import json
import re
from collections.abc import Iterable
from dataclasses import asdict, dataclass, field
from pathlib import Path

from anvill10n.common.errors import WorkspaceError
from anvill10n.common.files import read_shared, write_atomic
from anvill10n.workspace.manifest import read_manifest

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
HIDDEN = "（含有玩家名稱，不送給 AI）"
NEEDS_PERSON = "含有玩家名稱，不送給 AI；請自己填譯文"

# 每一筆的顏色與粗斜體，只用來顯示：uid → {標記編號或 base → 樣式}，沒有樣式的不列。
# 不放進 Record：舊版的元件讀到不認得的欄位會說檔案已損壞，使用者就不能裝回舊版
STYLES = "l10n/styles.json"

# by：譯文由誰決定
PERSON = "person"
AGENT = "agent"

# 整張地圖裡同樣的原文必須有相同譯名的類型：物品要能堆疊，名稱比對也不能斷
NAME_KINDS = {"item_name", "entity_name", "bossbar", "objective", "team", "book_title"}
# 模組翻譯（專案的 kind 是 mods）才有的類型。常用詞的流程和名稱相同：先翻、確認，之後的批次附上
TERM = "term"
MOD_NAME, MOD_TEXT = "mod_name", "mod_text"
MOD_KINDS = {MOD_NAME, MOD_TEXT}
NAME_KINDS |= {TERM}
# 同樣的原文在整張地圖共用一個譯文的類型；說明不同的物品不能堆疊，內文不同的書也不能交易
SHARED_KINDS = NAME_KINDS | {"item_lore", "book", MOD_NAME}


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
    def has_player(self) -> bool:
        """裡面有玩家名稱，而且使用者沒有放行。自己填了譯文的也算：看得到原文，但一樣不能送給 AI。"""
        return "player_from" in self.anchor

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
    save_versioned(workspace, STRINGS, lines(records))


def lines(records: Iterable[Record]) -> bytes:
    """strings.jsonl 的內容，parse 的相反。"""
    return "".join(_dump(asdict(record)) + "\n" for record in records).encode("utf-8")


def load_hidden(workspace: Path) -> dict[str, dict]:
    path = workspace / HIDDEN_TEXTS
    try:
        return json.loads(read_shared(path)) if path.exists() else {}
    except ValueError as error:
        raise damaged(HIDDEN_TEXTS, error) from None


def hidden_or_none(workspace: Path) -> dict[str, dict]:
    """遮住的原文。檔案損壞時是空的：只影響這幾筆，不必讓整張地圖打不開。"""
    try:
        return load_hidden(workspace)
    except WorkspaceError:
        return {}


def save_styles(workspace: Path, styles: dict[str, dict]) -> None:
    write_atomic(workspace / STYLES, f"{json.dumps(styles, indent=0, sort_keys=True)}\n".encode())


def load_styles(workspace: Path) -> dict[str, dict] | None:
    """沒有（舊版建立的工作區）或損壞時是 None；它完全由原圖得到，可以重新產生。"""
    try:
        styles = json.loads(read_shared(workspace / STYLES))
    except (OSError, ValueError):
        return None
    if not isinstance(styles, dict) or not all(isinstance(looks, dict) for looks in styles.values()):
        return None
    is_whole = all(isinstance(look, dict) for looks in styles.values() for look in looks.values())
    return styles if is_whole else None


def hide(record: Record) -> None:
    """遮住含有玩家名稱的文字；原文要先存在 HIDDEN_TEXTS。"""
    record.status, record.reason = MANUAL, PLAYER_NAME
    record.raw_text_joined, record.markup, record.placeholders = HIDDEN, "", []
    record.translation, record.by, record.confirmed = None, None, False


def reveal(record: Record, content: dict) -> None:
    """放回遮住的文字，讓使用者自己填譯文。仍然記著裡面有玩家名稱（has_player），不會送給 AI。"""
    for key in SHOWN_AGAIN:
        setattr(record, key, content[key])
    record.anchor.setdefault("player_from", HIDDEN)  # 舊版的工作區沒有記


def show(record: Record, content: dict) -> None:
    """放行：使用者確認那不是玩家，之後和一般的文字一樣送給 AI。位置說明裡的名稱仍然遮住。"""
    reveal(record, content)
    del record.anchor["player_from"]
    record.allowed = True


def revision(workspace: Path) -> int:
    path = workspace / REVISION
    if not path.exists():
        return 0
    try:
        return int(read_shared(path))
    except ValueError:  # 只是用來發現有沒有改變；損壞時換一個沒用過的數字，不必因此打不開地圖
        return int(path.stat().st_mtime)


def differs(workspace: Path, name: str, data: bytes) -> bool:
    path = workspace / name
    return not path.exists() or read_shared(path) != data


def save_versioned(workspace: Path, name: str, data: bytes) -> None:
    """內容有變時才寫入，並把版本編號加 1。"""
    if differs(workspace, name, data):
        write_atomic(workspace / name, data)
        write_atomic(workspace / REVISION, str(revision(workspace) + 1).encode())


def _dump(value, indent: int | None = None) -> str:
    """地圖裡可能有不成對的代理字元（半個表情符號），不能編碼成 UTF-8，所以寫成 \\uXXXX。"""
    text = json.dumps(value, ensure_ascii=False, indent=indent)
    return re.sub(r"[\ud800-\udfff]", lambda match: f"\\u{ord(match[0]):04x}", text)


def json_file(value) -> bytes:
    return f"{_dump(value, 1)}\n".encode()


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()
