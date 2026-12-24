"""地圖的來源：世界資料夾或 zip，只讀取。"""

import hashlib
import lzma
import os
import re
import time
import zipfile
import zlib
from collections.abc import Callable, Iterable, Iterator
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from dataclasses import dataclass, field
from itertools import batched
from pathlib import Path

from anvill10n.common.errors import WorkspaceError

MAX_FILES = 300_000
MAX_BYTES = 10 * 1024**3
MAX_LEVEL_SIZE = 64 * 1024**2
SPACE_FACTOR = 3  # 原圖的複本、成品與匯出結果各約一份

CHUNK = 1024 * 1024
_ZIP_ERRORS = (
    zipfile.BadZipFile,
    zlib.error,
    lzma.LZMAError,
    EOFError,
    NotImplementedError,
    RuntimeError,
    OSError,
    UnicodeDecodeError,  # 檔名標示是 UTF-8，內容卻不是
)


class Unreadable(WorkspaceError):
    """zip 損壞、有密碼，或使用不支援的壓縮方式。"""


class Budget:
    """限制檔案數與總大小，避免壓縮炸彈或磁碟被塞滿。"""

    def __init__(self, free: int) -> None:
        self.free = free
        self.files = 0
        self.bytes = 0

    def reserve(self, files: int, size: int) -> None:
        self.files += files
        self.bytes += size
        if self.files > MAX_FILES:
            raise WorkspaceError(f"檔案超過 {MAX_FILES:,} 個，拒絕匯入")
        if self.bytes > MAX_BYTES:
            raise WorkspaceError(f"解壓後超過 {MAX_BYTES / 1024**3:.0f} GB，拒絕匯入")
        needed = self.bytes * SPACE_FACTOR
        if needed > self.free:
            raise WorkspaceError(
                f"磁碟空間不足：需要約 {needed / 1024**3:.1f} GB，目前可用 {self.free / 1024**3:.1f} GB"
            )


@dataclass
class Entry:
    name: str  # 以 / 分隔的完整名稱；資料夾以 / 結尾
    size: int
    is_dir: bool = False
    path: Path | None = None
    info: zipfile.ZipInfo | None = None
    meta: dict = field(default_factory=dict)  # 重建 zip 時需要的屬性


def in_order[T, R](work: Callable[[T], R], items: Iterable[T]) -> Iterator[R]:
    """用 8 個執行緒處理，結果依原本的順序回傳。

    失敗時丟出的是順序中的第一個錯誤：後面還沒開始的會取消，正在做的等它停下來。
    """
    with ThreadPoolExecutor(8) as pool:
        for batch in batched(items, 1000):  # 檔案最多 30 萬個，不一次全部排進去
            yield from pool.map(work, batch)


class Container:
    kind: str
    parallel = False  # 能不能讓好幾個執行緒同時讀取；同一個 ZipFile 不行
    entries: list[Entry]
    comment = b""

    def open(self, entry: Entry):
        raise NotImplementedError

    def digest(self) -> str:
        raise NotImplementedError

    def read(self, name: str) -> bytes:
        [entry, *_] = [entry for entry in self.entries if entry.name == name]
        if entry.size > MAX_LEVEL_SIZE:
            raise WorkspaceError(f"{name} 大得不合理，拒絕讀取")
        return b"".join(self.chunks(entry))

    def chunks(self, entry: Entry) -> Iterator[bytes]:
        try:
            with self.open(entry) as stream:
                while chunk := stream.read(CHUNK):
                    yield chunk
        except _ZIP_ERRORS as error:
            raise Unreadable(f"{entry.name} 無法讀取：{error}") from error

    def reserve(self, budget: Budget) -> None:
        budget.reserve(len(self.entries), sum(entry.size for entry in self.entries))


class _Folder(Container):
    kind = "folder"
    parallel = True

    def __init__(self, root: Path) -> None:
        self.entries = []
        self._walk(root, "")

    def _walk(self, folder: Path, prefix: str) -> None:
        with os.scandir(folder) as listing:
            children = sorted(listing, key=lambda child: child.name)
        for child in children:
            name = prefix + child.name
            if child.is_symlink() or child.is_junction():
                raise WorkspaceError(f"地圖裡有連結，拒絕匯入：{name}")
            if child.is_dir():
                self.entries.append(Entry(f"{name}/", 0, is_dir=True))
                self._walk(Path(child.path), f"{name}/")
            else:
                self.entries.append(Entry(name, child.stat().st_size, path=Path(child.path)))

    def open(self, entry: Entry):
        return entry.path.open("rb")

    def digest(self) -> str:
        def content(entry: Entry) -> bytes:
            if entry.is_dir:
                return b""
            with self.open(entry) as stream:
                return hashlib.file_digest(stream, "sha256").digest()

        total = hashlib.sha256()
        for entry, digest in zip(self.entries, in_order(content, self.entries), strict=True):
            total.update(entry.name.encode("utf-8", "surrogatepass") + b"\0" + digest)
        return total.hexdigest()


class _Zip(Container):
    kind = "zip"

    def __init__(self, path: Path) -> None:
        self.path = path
        try:
            self.file = zipfile.ZipFile(path)
        except _ZIP_ERRORS as error:
            why = "裡面有檔名的編碼不正確，請解壓縮再重新壓縮" if isinstance(error, UnicodeDecodeError) else error
            raise Unreadable(f"zip 無法開啟：{why}") from error
        self.comment = self.file.comment
        try:
            self.entries = [self._entry(info) for info in self.file.infolist()]
        except BaseException:
            self.file.close()
            raise

    @staticmethod
    def _entry(info: zipfile.ZipInfo) -> Entry:
        name = info.orig_filename.replace("\\", "/")  # 有些舊工具用反斜線
        if _escapes(name):
            raise WorkspaceError(f"zip 內含不安全的路徑，拒絕匯入：{name!r}")
        if info.flag_bits & 0x1:
            raise Unreadable(f"{name} 有密碼保護")
        meta = {"time": list(info.date_time), "method": info.compress_type}
        if info.external_attr:
            meta["attr"] = info.external_attr
        if info.create_system:
            meta["system"] = info.create_system
        if info.comment:
            meta["comment"] = info.comment.decode("latin-1")
        if not info.flag_bits & 0x800 and not name.isascii():
            meta["cp437"] = True  # 檔名沒有標示 UTF-8，匯出時要還原成相同的位元組
        return Entry(name, info.file_size, name.endswith("/"), info=info, meta=meta)

    def open(self, entry: Entry):
        return self.file.open(entry.info)

    def digest(self) -> str:
        return sha256_file(self.path)


def sha256_file(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def _escapes(name: str) -> bool:
    """解開後可能寫到資料夾外面的名稱。

    世界資料夾的名稱之後會去掉，所以磁碟代號不論在哪一層都不行：「World/C:/…」會變成絕對路徑。
    """
    first, *rest = name.split("/")
    drive = re.match(r"[A-Za-z]:", first) or any(re.fullmatch(r"[A-Za-z]:", part) for part in rest)
    return "\0" in name or not first or ".." in (first, *rest) or bool(drive)


@contextmanager
def open_folder(path: Path) -> Iterator[_Folder]:
    _refuse_if_running(path / "session.lock")
    yield _Folder(path)


@contextmanager
def open_zip(path: Path) -> Iterator[_Zip]:
    container = _Zip(path)
    with container.file:
        yield container


def _refuse_if_running(lock: Path) -> None:
    """遊戲開啟世界時會鎖住 session.lock；此時複製可能得到不完整的存檔。

    檢查時也會短暫鎖住它，所以被鎖住時多試幾次，不把另一個同時匯入的程序當成遊戲。
    """
    if not lock.is_file():
        return
    for wait in (0.05, 0.1, 0.2, 0.4):
        if not _locked(lock):
            return
        time.sleep(wait)
    if error := _locked(lock):
        raise WorkspaceError("這張地圖正被 Minecraft 開啟，請先關閉遊戲或離開世界") from error


def _locked(lock: Path) -> OSError | None:
    try:
        with lock.open("rb") as file:
            if os.name == "nt":
                import msvcrt

                msvcrt.locking(file.fileno(), msvcrt.LK_NBLCK, 1)
                file.seek(0)
                msvcrt.locking(file.fileno(), msvcrt.LK_UNLCK, 1)
            else:
                import fcntl

                fcntl.lockf(file, fcntl.LOCK_SH | fcntl.LOCK_NB)
    except OSError as error:
        return error
    return None
