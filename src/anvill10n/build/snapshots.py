"""快照：重建成品需要的輸入，原圖除外。每次產生成品時存一份，保留最近 MAX_SNAPSHOTS 份。

    snapshots/<編號>.json    時間、說明、選擇的批次，以及每個檔案的 SHA-256
    snapshots/data/<SHA-256>.gz  檔案內容；相同的內容只存一份

這裡的函式都假設呼叫者已經鎖住工作區。
"""

import gzip
import hashlib
import json
import zlib
from collections.abc import Collection
from dataclasses import asdict, dataclass, field
from datetime import datetime
from pathlib import Path

from anvill10n.common.errors import WorkspaceError, explained
from anvill10n.common.files import read_shared, remove, write_atomic
from anvill10n.extract import GRAPH
from anvill10n.media import pictures
from anvill10n.translate import glossary
from anvill10n.translate.glossary import GLOSSARY
from anvill10n.translate.mods import EXISTING, MODS, REMOVED
from anvill10n.translate.state import State, load_state, save_state
from anvill10n.workspace import RESTORED, RESTORING, records
from anvill10n.workspace.records import STRINGS, sha256

FOLDER = "snapshots"
MAX_SNAPSHOTS = 20
BUILT = "產生地圖"
BEFORE_RESTORE = "還原前自動保存"
BEFORE_RELOAD = "重新讀取模組之前"
PACKED = "建立資源包"
BROKEN = "還原前自動保存（當時的紀錄已損壞，不能還原）"

# hidden.json 和 graph.json 由原圖抽取而來，但要和 strings.jsonl 同一次抽取的才對得起來，所以一起存
# 最後三個只有模組翻譯的專案才有
_FILES = (STRINGS, records.HIDDEN_TEXTS, GLOSSARY, GRAPH, pictures.LIST, MODS, EXISTING, REMOVED)


@dataclass(frozen=True)
class Snapshot:
    id: str
    time: str  # ISO 8601，含時區
    note: str
    translated: int
    batches: list[int]
    files: dict[str, str] = field(default_factory=dict)  # 工作區裡的位置 → 內容的 SHA-256

    @property
    def digest(self) -> str:
        """內容相同就相同，和時間、說明無關。"""
        content = json.dumps([self.batches, sorted(self.files.items())])
        return hashlib.sha256(content.encode()).hexdigest()


def list_all(workspace: Path) -> list[Snapshot]:
    """新的在前；損壞的不列出，下次 prune 會刪掉。"""
    found = (_load(path) for path in sorted(_paths(workspace), key=_number, reverse=True))
    return [snapshot for snapshot in found if snapshot]


def _paths(workspace: Path) -> list[Path]:
    return [path for path in (workspace / FOLDER).glob("*.json") if path.stem.isascii() and path.stem.isdigit()]


def _number(path: Path) -> int:
    return int(path.stem)


def _load(path: Path) -> Snapshot | None:
    """讀不懂的回傳 None；列出清單時別的程序可能剛好把它刪掉。"""
    try:
        snapshot = Snapshot(**json.loads(read_shared(path)))
        return snapshot if snapshot.id == path.stem and isinstance(snapshot.files, dict) else None
    except (FileNotFoundError, ValueError, TypeError):
        return None


def get(workspace: Path, name: str) -> Snapshot:
    path = workspace / FOLDER / f"{name}.json"
    if not name.isascii() or not name.isdigit() or not path.is_file():
        raise WorkspaceError(f"沒有這份快照：{name}；只保留最近 {MAX_SNAPSHOTS} 份，請重新整理清單")
    if (snapshot := _load(path)) is None:
        raise WorkspaceError(f"快照 {name} 已損壞，不能使用；請選另一份")
    return snapshot


def capture(workspace: Path, batches: Collection[int], note: str, *, reuse: bool = False) -> Snapshot:
    """把目前的輸入存成新的快照。reuse 為真時，和最新的一份相同就沿用，不重複存。"""
    contents = {name: read_shared(workspace / name) for name in _FILES if (workspace / name).exists()}
    contents |= pictures.candidates(workspace)
    files = {name: sha256(data) for name, data in sorted(contents.items())}
    existing = list_all(workspace)
    translated = _translated(contents.get(STRINGS, b""))
    number = max(map(_number, _paths(workspace)), default=0) + 1
    now = datetime.now().astimezone().isoformat(timespec="seconds")
    snapshot = Snapshot(f"{number:04d}", now, note, translated, sorted(batches), files)
    for name, data in contents.items():
        if _stored(workspace, files[name]) is None:  # 還沒有，或先前那一份損壞了
            write_atomic(_data_path(workspace, files[name]), gzip.compress(data, mtime=0))
    if reuse and existing and existing[0].digest == snapshot.digest:
        return existing[0]
    text = json.dumps(asdict(snapshot), ensure_ascii=False, indent=1)
    write_atomic(workspace / FOLDER / f"{snapshot.id}.json", f"{text}\n".encode())  # 內容都存好才出現在清單
    return snapshot


def _translated(strings: bytes) -> int:
    """已翻好的筆數；目前的檔案損壞時照樣保存，才能還原成之前的。"""
    try:
        return sum(record.status == records.TRANSLATED for record in records.parse(strings))
    except WorkspaceError:
        return 0


def read(workspace: Path, snapshot: Snapshot, name: str) -> bytes | None:
    """快照裡一個檔案的內容；當時沒有這個檔案時回傳 None。"""
    if (digest := snapshot.files.get(name)) is None:
        return None
    if (data := _stored(workspace, digest)) is None:
        current = workspace / name  # 目前的內容剛好相同時就用它，例如 graph.json 很少改變
        data = read_shared(current) if current.exists() else b""
        if sha256(data) != digest:
            raise WorkspaceError(f"快照 {snapshot.id} 的內容不見了或已損壞，不能使用；請選另一份")
    return data


def _stored(workspace: Path, digest: str) -> bytes | None:
    """存好的內容；不見了或損壞時回傳 None。"""
    try:
        data = gzip.decompress(read_shared(_data_path(workspace, digest)))
    except (FileNotFoundError, gzip.BadGzipFile, EOFError, zlib.error):
        return None
    return data if sha256(data) == digest else None


def read_all(workspace: Path, snapshot: Snapshot) -> dict[str, bytes]:
    return {name: read(workspace, snapshot, name) for name in snapshot.files}


def prune(workspace: Path) -> None:
    """只留最近的幾份，並刪掉損壞的快照與沒有快照用到的內容。"""
    kept = {snapshot.id: snapshot for snapshot in list_all(workspace)[:MAX_SNAPSHOTS]}
    for path in _paths(workspace):
        if path.stem not in kept:
            remove(path)
    used = {digest for snapshot in kept.values() for digest in snapshot.files.values()}
    for path in (workspace / FOLDER / "data").glob("*"):
        if path.name.removesuffix(".gz") not in used:
            remove(path)


def _data_path(workspace: Path, digest: str) -> Path:
    return workspace / FOLDER / "data" / f"{digest}.gz"


# ---------------------------------------------------------------- 還原


def replace_with(workspace: Path, snapshot: Snapshot, batches: Collection[int]) -> None:
    """把目前的譯文、名稱表與圖片整個換成快照的內容；換之前先存一份目前的。

    batches 是目前的選擇，和目前的內容一起存。先留下記號再動手，中斷時由 finish_restore 做完。
    """
    if not _usable(read_all(workspace, snapshot)):  # 先確認內容都完整
        raise WorkspaceError(f"快照 {snapshot.id} 保存時，地圖的紀錄已經損壞，不能使用；請選另一份")
    # 損壞的也存起來，想手動修復時還找得到
    current = {name: read_shared(workspace / name) for name in _FILES if (workspace / name).exists()}
    capture(workspace, batches, BEFORE_RESTORE if _usable(current) else BROKEN)
    state = load_state(workspace)
    marker = {"id": snapshot.id, "restores": state.restores + 1, "revision": records.revision(workspace) + 1}
    write_atomic(workspace / RESTORING, json.dumps(marker).encode())
    finish_restore(workspace)


def restore_texts(workspace: Path, name: str) -> None:
    """模組翻譯的還原：只換回當時的譯文與勾選，沒有成品要重做。"""
    replace_with(workspace, get(workspace, name), ())
    remove(workspace / RESTORED)


def _usable(contents: dict[str, bytes]) -> bool:
    try:
        records.parse(contents[STRINGS])
        if GLOSSARY in contents:
            glossary.parse(contents[GLOSSARY])
        if GRAPH in contents:
            json.loads(contents[GRAPH])
    except (WorkspaceError, ValueError, KeyError):
        return False
    return True


def finish_restore(workspace: Path) -> None:
    """完成記號所說的還原；重複執行結果相同。"""
    with explained("還原還沒做完，之後執行任何指令都會先接著做；舊的成品沒有變動"):
        try:
            marker = json.loads(read_shared(workspace / RESTORING))
        except ValueError as error:
            raise WorkspaceError("上次的還原沒有做完，紀錄也損壞了；請從快照清單再還原一次") from error
        snapshot = get(workspace, marker["id"])
        contents = read_all(workspace, snapshot)
        # 先讓發出去的批次作廢，再換內容：每一筆的次數重新計算
        save_state(workspace, State(id=load_state(workspace).id, restores=marker["restores"]))
        for name in _FILES:
            if name not in contents:
                remove(workspace / name)
        for name, data in contents.items():
            write_atomic(workspace / name, data)
        write_atomic(workspace / records.REVISION, str(marker["revision"]).encode())
        write_atomic(workspace / RESTORED, json.dumps({"batches": snapshot.batches}).encode())
        remove(workspace / RESTORING)
        prune(workspace)


def unfinished_restore(workspace: Path) -> dict | None:
    """還沒做完的還原；沒有時是 None。譯文換到一半，或已經換好但成品還沒換上，都算。

    batches 是快照當時的批次；記號或那份快照損壞，要改選另一份時是 None。
    """
    try:
        return {"batches": get(workspace, json.loads(read_shared(workspace / RESTORING))["id"]).batches}
    except FileNotFoundError:
        batches = restored_batches(workspace)
        return None if batches is None else {"batches": batches}
    except (WorkspaceError, ValueError, KeyError, TypeError):
        return {"batches": None}


def restored_batches(workspace: Path) -> list[int] | None:
    """還原後還沒換上成品時，快照當時的批次；否則是 None。"""
    try:
        return json.loads(read_shared(workspace / RESTORED))["batches"]
    except (FileNotFoundError, ValueError):
        return None
