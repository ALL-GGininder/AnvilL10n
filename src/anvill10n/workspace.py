"""地圖工作區：匯入（scan）、匯出（export），以及原圖與成品的存放。

工作區的結構：

    workspaces/<名稱>/
      original/       匯入時的唯讀複本，永遠不改；底下是 map、outer、packs
        map/          世界資料夾的內容；資料包與資源包的 zip 解開成同名資料夾
        outer/        來源 zip 中，世界資料夾以外的檔案
        packs/        不在存檔裡、另外指定的資源包
      built/          最近一次產生的成品：只放和原圖不同的檔案，加上 build.json
      l10n/map.json   每個檔案的 SHA-256，以及還原成原本形式需要的資訊
      snapshots/      譯文、名稱表、圖片與選項的快照，見 snapshots.py
      out/            匯出結果
      .lock           正在讀寫譯文的程序會鎖住它
      .build.lock     正在產生或讀取成品的程序會鎖住它

檔案的位置都寫成 map/…、outer/…、packs/…，依序到 built、original 裡找。原始地圖只讀取，不寫入。
"""

import errno
import hashlib
import json
import lzma
import os
import re
import secrets
import shutil
import stat
import time
import warnings
import zipfile
import zlib
from collections.abc import Callable, Iterator, Sequence
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager, nullcontext
from dataclasses import dataclass, field
from functools import lru_cache
from pathlib import Path, PurePosixPath

from anvill10n.profiles import PROFILES, LevelInfo, read_level

MAX_FILES = 300_000
MAX_BYTES = 10 * 1024**3
MAX_LEVEL_SIZE = 64 * 1024**2
SPACE_FACTOR = 3  # 原圖的複本、成品與匯出結果各約一份
BUILD_SPACE_FACTOR = 2  # 重建需要的空間：新舊成品最多各一份
MAX_PATH = 240  # Windows 傳統路徑上限是 260，保留餘裕給暫存檔名

FORMAT = 2
RAW = "__raw__"  # 檔名無法直接放在磁碟上的檔案，改以編號存放
MANIFEST = "l10n/map.json"
LOCK = ".lock"
BUILD_LOCK = ".build.lock"
ORIGINAL = "original"
BUILT = "built"
NEW, OLD = "built.new", "built.old"  # 做好但還沒換上的成品、正要換掉的成品
RESTORING = "restoring.json"  # 還原到一半的記號，見 snapshots.py
RESTORED = "restored.json"  # 還原的批次；譯文已經換回去，但成品還沒換上
BUILD = "build.json"  # 成品的說明，放在成品資料夾裡，和成品一起換

_TOO_LONG = 248  # 資料夾的上限；檔案是 260
SHORTER = "請把工作區放到路徑較短的資料夾（例如 C:\\maps），再匯入一次"
_CHUNK = 1024 * 1024
_RESERVED = re.compile(r"(con|prn|aux|nul|com[0-9¹²³]|lpt[0-9¹²³])(\..*)?", re.IGNORECASE)
_ILLEGAL = re.compile(r'[<>:"|?*\\\x00-\x1f]')
_ZIP_ERRORS = (
    zipfile.BadZipFile,
    zlib.error,
    lzma.LZMAError,
    EOFError,
    NotImplementedError,
    RuntimeError,
    OSError,
)


class WorkspaceError(Exception):
    """無法完成操作；訊息直接顯示給使用者。

    code 是介面要分辨的錯誤才有的固定代碼，列在 docs/介面規格.md；訊息的句子可以改，代碼不能改。
    workspace 是和這個錯誤有關的工作區名稱。
    """

    code: str | None = None
    workspace: str | None = None


class WorkspaceExists(WorkspaceError):
    """同名的工作區已經存在。"""

    code = "workspace_exists"

    def __init__(self, path: Path) -> None:
        super().__init__(f"工作區已經存在：{path}")
        self.workspace = path.name


class Busy(WorkspaceError):
    """工作區正被另一個程序使用。"""


def describe(error: OSError, state: str = "") -> str:
    """讀寫失敗的原因、目前的狀態與下一步。"""
    if error.errno == errno.ENOSPC:
        reason, advice = "磁碟空間不足", "請清出空間再試"
    elif len(str(error.filename or "")) >= _TOO_LONG:
        reason, advice = f"路徑太長，Windows 無法讀寫：{error.filename}", SHORTER
    else:
        reason, advice = f"讀寫檔案失敗：{error}", "請確認磁碟可以寫入，而且檔案沒有被其他程式開著，再試一次"
    return "。".join(filter(None, (reason, state, advice)))


@contextmanager
def explained(state: str) -> Iterator[None]:
    """讀寫失敗時說明原因；state 說明目前的狀態，例如舊的成品沒有變動。"""
    try:
        yield
    except OSError as error:
        raise WorkspaceError(describe(error, state)) from error


class _Unreadable(WorkspaceError):
    """zip 損壞、有密碼，或使用不支援的壓縮方式。"""


@dataclass(frozen=True)
class ScanResult:
    path: Path
    level: LevelInfo
    files: int
    warnings: list[str]


# ---------------------------------------------------------------- 匯入


def scan(
    source: Path,
    workspaces: Path,
    name: str | None = None,
    resource_packs: Sequence[Path] = (),
    prepare: Callable[[Path], object] | None = None,
) -> ScanResult:
    """把地圖（資料夾或 zip）與另外提供的資源包複製成新的工作區。

    prepare 在工作區正式出現之前執行（例如抽取文字）；失敗時整個工作區都不留下。
    """
    source = Path(source)
    if source.is_dir():
        opened = _open_folder(source)
    elif source.is_file():
        opened = _open_zip(source)
    else:
        raise WorkspaceError(f"找不到地圖：{source}")

    with opened as container:
        root = _world_root(container)
        level = read_level(container.read(f"{root}level.dat"))
        digest = container.digest()
        target = workspaces / _workspace_name(name, source, digest)
        if target.exists():
            raise WorkspaceExists(target)
        workspaces.mkdir(parents=True, exist_ok=True)
        budget = _Budget(shutil.disk_usage(workspaces).free)
        container.reserve(budget)

        building = temporary_folder(workspaces)
        try:
            importer = _Importer(building / ORIGINAL, target / ORIGINAL, budget, level)
            files = importer.container(container, root)
            packs = [importer.resource_pack(Path(pack)) for pack in resource_packs]
            manifest = {
                "format": FORMAT,
                "name": level.name,
                "version": level.version,
                "data_version": level.data_version,
                "profile": level.profile.id,
                "source": {
                    "name": source.resolve().name,
                    "kind": container.kind,
                    "sha256": digest,
                    "root": root,
                    "comment": container.comment.decode("latin-1"),
                },
                "files": files,
                "packs": packs,
                "warnings": importer.finish(),
            }
            _write_manifest(building, manifest)
            _set_read_only(building / ORIGINAL)
            if prepare:
                prepare(building)
            try:
                rename(building, target)
            except OSError as error:
                if target.exists():  # 匯入的時候，另一個程序先建立了同名的工作區
                    raise WorkspaceExists(target) from error
                raise
        except BaseException:
            remove_tree(building)
            raise
    return ScanResult(target, level, importer.count, importer.warnings)


def _world_root(container: "_Container") -> str:
    """找出世界資料夾在來源中的位置，例如 "My Map/"；就在最上層時是空字串。"""
    roots = sorted(
        entry.name.removesuffix("level.dat")
        for entry in container.entries
        if not entry.is_dir and PurePosixPath(entry.name).name == "level.dat"
    )
    # 世界資料夾裡面的備份不算另一個世界
    roots = [r for r in roots if not any(r != other and r.startswith(other) for other in roots)]
    if not roots:
        raise WorkspaceError("找不到 level.dat，這不是 Java 版的世界存檔")
    if len(roots) > 1:
        listing = "、".join(root or "（最上層）" for root in roots)
        raise WorkspaceError(f"裡面有 {len(roots)} 個世界，請分開後再匯入：{listing}")
    if container.kind == "folder" and roots[0]:
        raise WorkspaceError(f"世界存檔在裡面的「{roots[0].rstrip('/')}」，請直接指定那個資料夾")
    return roots[0]


def _workspace_name(name: str | None, source: Path, digest: str) -> str:
    if name is not None:
        if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]{0,63}", name) or _RESERVED.fullmatch(name):
            raise WorkspaceError(f"工作區名稱只能用英文字母、數字、_ 與 -：{name}")
        return name
    stem = source.resolve().stem if source.is_file() else source.resolve().name
    slug = re.sub(r"[^a-z0-9]+", "-", stem.lower()).strip("-")[:40].strip("-")
    if len(slug) < 3 or _RESERVED.fullmatch(slug):
        return f"map-{digest[:8]}"
    return slug


class _Budget:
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


# ---------------------------------------------------------------- 來源


@dataclass
class _Entry:
    name: str  # 以 / 分隔的完整名稱；資料夾以 / 結尾
    size: int
    is_dir: bool = False
    path: Path | None = None
    info: zipfile.ZipInfo | None = None
    meta: dict = field(default_factory=dict)  # 重建 zip 時需要的屬性


class _Container:
    kind: str
    entries: list[_Entry]
    comment = b""

    def open(self, entry: _Entry):
        raise NotImplementedError

    def digest(self) -> str:
        raise NotImplementedError

    def read(self, name: str) -> bytes:
        [entry, *_] = [entry for entry in self.entries if entry.name == name]
        if entry.size > MAX_LEVEL_SIZE:
            raise WorkspaceError(f"{name} 大得不合理，拒絕讀取")
        return b"".join(self.chunks(entry))

    def chunks(self, entry: _Entry) -> Iterator[bytes]:
        try:
            with self.open(entry) as stream:
                while chunk := stream.read(_CHUNK):
                    yield chunk
        except _ZIP_ERRORS as error:
            raise _Unreadable(f"{entry.name} 無法讀取：{error}") from error

    def reserve(self, budget: _Budget) -> None:
        budget.reserve(len(self.entries), sum(entry.size for entry in self.entries))


class _Folder(_Container):
    kind = "folder"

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
                self.entries.append(_Entry(f"{name}/", 0, is_dir=True))
                self._walk(Path(child.path), f"{name}/")
            else:
                self.entries.append(_Entry(name, child.stat().st_size, path=Path(child.path)))

    def open(self, entry: _Entry):
        return entry.path.open("rb")

    def digest(self) -> str:
        total = hashlib.sha256()
        for entry in self.entries:
            total.update(entry.name.encode("utf-8", "surrogatepass") + b"\0")
            if not entry.is_dir:
                with self.open(entry) as stream:
                    total.update(hashlib.file_digest(stream, "sha256").digest())
        return total.hexdigest()


class _Zip(_Container):
    kind = "zip"

    def __init__(self, path: Path) -> None:
        self.path = path
        try:
            self.file = zipfile.ZipFile(path)
        except _ZIP_ERRORS as error:
            raise _Unreadable(f"zip 無法開啟：{error}") from error
        self.comment = self.file.comment
        try:
            self.entries = [self._entry(info) for info in self.file.infolist()]
        except BaseException:
            self.file.close()
            raise

    @staticmethod
    def _entry(info: zipfile.ZipInfo) -> _Entry:
        name = info.orig_filename.replace("\\", "/")  # 有些舊工具用反斜線
        if _escapes(name):
            raise WorkspaceError(f"zip 內含不安全的路徑，拒絕匯入：{name!r}")
        if info.flag_bits & 0x1:
            raise _Unreadable(f"{name} 有密碼保護")
        meta = {"time": list(info.date_time), "method": info.compress_type}
        if info.external_attr:
            meta["attr"] = info.external_attr
        if info.create_system:
            meta["system"] = info.create_system
        if info.comment:
            meta["comment"] = info.comment.decode("latin-1")
        if not info.flag_bits & 0x800 and not name.isascii():
            meta["cp437"] = True  # 檔名沒有標示 UTF-8，匯出時要還原成相同的位元組
        return _Entry(name, info.file_size, name.endswith("/"), info=info, meta=meta)

    def open(self, entry: _Entry):
        return self.file.open(entry.info)

    def digest(self) -> str:
        return _digest(self.path)


def _digest(path: Path) -> str:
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
def _open_folder(path: Path) -> Iterator[_Folder]:
    _refuse_if_running(path / "session.lock")
    yield _Folder(path)


@contextmanager
def _open_zip(path: Path) -> Iterator[_Zip]:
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


# ---------------------------------------------------------------- 寫入工作區


class _Importer:
    def __init__(self, building: Path, target: Path, budget: _Budget, level: LevelInfo) -> None:
        self.building = building
        self.budget = budget
        self.level = level
        self.warnings: list[str] = []
        self.count = 0
        # 成品放在 built.new，比 original 長一個字
        self._room = MAX_PATH - max(len(str(building.resolve())), len(str(target.resolve()))) - 2
        self._taken: dict[str, bool] = {}  # 已使用的路徑（不分大小寫）→ 是否為資料夾
        self._long: set[str] = set()  # 路徑太長，不能照原名存放的檔案
        self._raw = 0

    def finish(self) -> list[str]:
        """全部寫入後的警告。"""
        if self._long:
            self.warnings.append(f"有 {len(self._long)} 個檔案的路徑太長，只能原樣保留，裡面的文字不會翻譯。{SHORTER}")
        return self.warnings

    def container(self, container: _Container, root: str) -> list[dict]:
        """寫入最外層的內容，回傳清單。"""
        records = []
        for entry in container.entries:
            inside = entry.name.startswith(root) and entry.name != root
            if root and entry.name.startswith(f"{root}/"):  # 「World//Users/…」去掉開頭後是絕對路徑
                raise WorkspaceError(f"zip 內含不安全的路徑，拒絕匯入：{entry.name!r}")
            relative = entry.name.removeprefix(root) if inside else entry.name
            area = "map" if inside or not root else "outer"
            if inside and not entry.is_dir and self._is_pack(relative):
                records.append(self._pack(container, entry, f"{area}/{relative}"))
            else:
                records.append(self._plain(container, entry, area, relative))
        return records

    def resource_pack(self, path: Path) -> dict:
        """匯入另外提供的資源包，形式可以是 zip 或資料夾。"""
        name = path.resolve().name
        if not path.exists():
            raise WorkspaceError(f"找不到資源包：{path}")
        stored = f"packs/{name}"
        if not self._claim(stored, is_dir=True):
            raise WorkspaceError(f"資源包的名稱重複或不能使用：{name}")
        opened = _open_folder(path) if path.is_dir() else _open_zip(path)
        with opened as pack:
            if not any(entry.name == "pack.mcmeta" for entry in pack.entries):
                raise WorkspaceError(f"這不是資源包，最上層沒有 pack.mcmeta：{name}")
            pack.reserve(self.budget)
            files = [self._plain(pack, entry, stored, entry.name) for entry in pack.entries]
            comment = pack.comment.decode("latin-1")
        return {"name": name, "kind": pack.kind, "path": stored, "files": files, "comment_zip": comment}

    def _is_pack(self, relative: str) -> bool:
        lowered = relative.lower()
        return (
            re.fullmatch(r"datapacks/[^/]+\.zip", lowered) is not None
            or lowered == self.level.profile.resource_pack
        )

    def _plain(self, container: _Container, entry: _Entry, area: str, relative: str) -> dict:
        record = {"name": entry.name, **_zip_meta(entry)}
        if entry.is_dir:
            return record
        stored = self._place(area, relative)
        record["path"] = stored
        record["sha256"] = self._write(container, entry, self.building / stored)
        self.count += 1
        return record

    def _pack(self, container: _Container, entry: _Entry, stored: str) -> dict:
        """把資料包或資源包解開；解不開就原樣保留並提出警告。"""
        record = {"name": entry.name, **_zip_meta(entry)}
        packed = self.building / "pack.tmp"
        record["sha256"] = self._write(container, entry, packed)
        before = dict(self._taken), set(self._long), self._raw, self.count
        if self._claim(stored, is_dir=True):
            try:
                with _open_zip(packed) as pack:
                    pack.reserve(self.budget)
                    record["files"] = [self._plain(pack, e, stored, e.name) for e in pack.entries]
                    record["comment_zip"] = pack.comment.decode("latin-1")
                record["path"] = stored
                packed.unlink()
                return record
            except _Unreadable as error:
                self.warnings.append(f"{entry.name} 解不開，裡面的文字不會翻譯：{error}")
        elif not self._too_deep(stored):
            self.warnings.append(f"{entry.name} 的檔名無法解開成資料夾，裡面的文字不會翻譯")
        record.pop("files", None)
        remove_tree(self.building / stored)
        self._taken, self._long, self._raw, self.count = before
        if self._too_deep(stored):
            self._long.add(stored)
        record["path"] = self._place(*stored.split("/", 1))
        (self.building / record["path"]).parent.mkdir(parents=True, exist_ok=True)
        packed.replace(self.building / record["path"])
        self.count += 1
        return record

    def _place(self, area: str, relative: str) -> str:
        """決定檔案在工作區的路徑；檔名不能用時改放到 __raw__ 並編號。"""
        stored = f"{area}/{relative}"
        if self._claim(stored, is_dir=False):
            return stored
        if self._too_deep(stored):
            self._long.add(stored)
        self._raw += 1
        stored = f"{area.split('/')[0]}/{RAW}/{self._raw:05d}"
        self._claim(stored, is_dir=False, force=True)
        return stored

    def _too_deep(self, stored: str) -> bool:
        """放不下是因為工作區的位置太深；名稱本身就太長的，換位置也沒有用。"""
        return self._room < len(stored) <= MAX_PATH - 40

    def _claim(self, stored: str, *, is_dir: bool, force: bool = False) -> bool:
        if not force and (len(stored) > self._room or not all(map(_usable, stored.split("/")))):
            return False
        key = stored.casefold()
        parents = [key[: match.start()] for match in re.finditer("/", key)]
        if key in self._taken or any(self._taken.get(parent) is False for parent in parents):
            return False
        self._taken.update(dict.fromkeys(parents, True))
        self._taken[key] = is_dir
        return True

    @staticmethod
    def _write(container: _Container, entry: _Entry, path: Path) -> str:
        path.parent.mkdir(parents=True, exist_ok=True)
        digest = hashlib.sha256()
        with path.open("wb") as target:
            for chunk in container.chunks(entry):
                digest.update(chunk)
                target.write(chunk)
        return digest.hexdigest()


def _zip_meta(entry: _Entry) -> dict:
    return {"zip": entry.meta} if entry.meta else {}


def _usable(part: str) -> bool:
    """這個名稱能否直接當成檔名。"""
    return not (
        part in ("", ".")
        or part.casefold() == RAW
        or part[-1] in " ."
        or _ILLEGAL.search(part)
        or _RESERVED.fullmatch(part)
    )


# ---------------------------------------------------------------- 匯出


def export(workspace: Path, out: Path | None = None, wait: float = 0, *, replace: bool = False) -> Path:
    """把成品組成原本的形式（資料夾或 zip）。原圖或成品被改過時不匯出。

    不會覆蓋已存在的東西；replace 為真時（使用者已經同意）可以取代 zip 檔，新的做好才換上。
    """
    manifest = read_manifest(workspace)
    source = manifest["source"]
    out = Path(out) if out is not None else workspace / "out" / source["name"]
    replace = replace and source["kind"] == "zip" and out.is_file()
    if out.exists() and not replace:
        raise WorkspaceError(f"匯出位置已經有東西，請先移走或換一個位置：{out}")
    if replace and _digest(out) == source["sha256"]:
        raise WorkspaceError(f"這個檔案的內容和原始地圖相同，不能取代，以免失去原圖。請換一個檔名：{out}")
    for folder in out.resolve().parents:  # 工作區裡的檔案由程式管理，不能夾帶別的東西
        if (folder / MANIFEST).is_file() and out.resolve().relative_to(folder).parts[0].casefold() != "out":
            raise WorkspaceError(f"不能匯出到工作區裡面，請換一個位置：{out}")
    parent = _long(out.parent)
    with build_lock(workspace, wait):
        verify_original(workspace)
        if damage := damaged(workspace, workspace / BUILT):
            stored, reason = next(iter(damage.items()))
            raise WorkspaceError(f"沒有匯出：{stored} {reason}（共 {len(damage)} 個檔案）。請重新產生地圖再匯出")
        parent.mkdir(parents=True, exist_ok=True)
        building = temporary_folder(parent)
        try:
            result = building / "result"
            writer = _Exporter(workspace, building, manifest, workspace / BUILT)
            if source["kind"] == "zip":
                writer.write_zip(result, manifest["files"], source["comment"], writer.added_to_map())
            else:
                writer.write_folder(result, manifest["files"], writer.added_to_map())
            packs = []
            for pack in manifest["packs"]:
                made, target = building / pack["name"], parent / pack["name"]
                writer.write_pack(made, pack)
                if not target.exists():
                    packs.append((made, target))
                elif not (made.is_file() and target.is_file() and _digest(made) == _digest(target)):  # 相同的就留著
                    raise WorkspaceError(f"匯出位置已經有東西，請先移走或換一個位置：{out.parent / pack['name']}")
            rename(result, parent / out.name, replace=replace)
            for made, target in packs:
                rename(made, target)
        finally:
            remove_tree(building)
    return out


def export_world(workspace: Path, out: Path, *, original: bool = False) -> None:
    """把世界資料夾寫到 out，供伺服器測試使用；不含伺服器用不到的資源包。

    original 為真時寫出剛匯入的內容，否則是成品。這個系統放不下的檔名會略過，遊戲也讀不到它們。
    """
    manifest = read_manifest(workspace)
    [profile] = [profile for profile in PROFILES if profile.id == manifest["profile"]]
    parent = _long(out.parent)
    with nullcontext() if original else build_lock(workspace):
        _write_world(workspace, manifest, parent / out.name, profile.resource_pack, original)


def _write_world(workspace: Path, manifest: dict, out: Path, resource_pack: str, original: bool) -> None:
    root = manifest["source"]["root"]
    building = temporary_folder(out.parent)
    try:
        writer = _Exporter(workspace, building, manifest, None if original else workspace / BUILT)
        records = [
            {**record, "name": record["name"].removeprefix(root)}
            for record in [*manifest["files"], *writer.added_to_map()]
            if record["name"].startswith(root) and record["name"] != root
            and record["name"].removeprefix(root) != resource_pack
        ]  # fmt: skip
        usable = [record for record in records if all(map(_usable, record["name"].rstrip("/").split("/")))]
        writer.write_folder(building / "world", usable, [])
        rename(building / "world", out)
    finally:
        remove_tree(building)


class _Exporter:
    """由原圖與成品 built 組出完整的地圖；built 為 None 時只用原圖。"""

    def __init__(self, workspace: Path, building: Path, manifest: dict, built: Path | None) -> None:
        self.workspace = workspace
        self.built = built
        self.temporary = building / "pack.tmp"
        self.root = manifest["source"]["root"]
        self.packs = [record for record in manifest["files"] if "files" in record]
        packs = [*self.packs, *manifest["packs"]]
        known = [*manifest["files"], *(file for pack in packs for file in pack["files"])]
        self.known = {record["path"].casefold() for record in known if "path" in record}
        self.cp437 = not self.root.isascii() and any(
            record.get("zip", {}).get("cp437") for record in manifest["files"] if record["name"].startswith(self.root)
        )

    def added_to_map(self) -> list[dict]:
        """成品新增的檔案，不含資料包與資源包裡面的。"""
        packs = tuple(f"{pack['path'].casefold()}/" for pack in self.packs)
        # 世界資料夾的名稱沒有標示 UTF-8 時，新增的檔案要用相同的位元組，解壓後才在同一個資料夾
        extra = {"zip": {"cp437": True}} if self.cp437 else {}
        return [
            {"name": self.root + path.removeprefix("map/"), "path": path, **extra}
            for path in self._added("map")
            if not path.casefold().startswith(packs)
        ]

    def _added(self, folder: str) -> list[str]:
        if self.built is None:
            return []
        paths = (path for path in (self.built / folder).rglob("*") if path.is_file())
        stored = (path.relative_to(self.built).as_posix() for path in paths)
        return sorted(path for path in stored if path.casefold() not in self.known)

    def write_folder(self, out: Path, records: list[dict], added: list[dict]) -> None:
        out.mkdir()
        for record in [*records, *added]:
            target = out.joinpath(*record["name"].split("/"))
            if not target.is_relative_to(out):
                raise WorkspaceError(f"檔名不安全，不能寫出：{record['name']}")
            if "path" not in record:
                target.mkdir(parents=True, exist_ok=True)
            else:
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(self._content(record), target)

    def write_zip(self, out: Path, records: list[dict], comment: str, added: list[dict]) -> None:
        with warnings.catch_warnings(), zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as file:
            warnings.filterwarnings("ignore", "Duplicate name")  # 原檔就有重複，照樣保留
            file.comment = comment.encode("latin-1")
            for record in [*records, *added]:
                info = _zip_info(record)
                if "path" not in record:
                    file.writestr(info, b"")
                    continue
                path = self._content(record)
                info.file_size = path.stat().st_size
                with path.open("rb") as source, file.open(info, "w") as target:
                    shutil.copyfileobj(source, target, _CHUNK)

    def write_pack(self, out: Path, pack: dict) -> None:
        added = self._added_to_pack(pack["path"])
        if pack["kind"] == "folder":
            self.write_folder(out, pack["files"], added)
        else:
            self.write_zip(out, pack["files"], pack["comment_zip"], added)

    def _added_to_pack(self, folder: str) -> list[dict]:
        return [{"name": path.removeprefix(f"{folder}/"), "path": path} for path in self._added(folder)]

    def _content(self, record: dict) -> Path:
        """檔案內容的位置；解開的 zip 會重新壓縮。"""
        if "files" not in record:
            path = locate(self.workspace, record["path"], self.built)
            if not path.is_file():
                raise WorkspaceError(f"原圖的複本少了檔案：{record['path']}；請重新匯入地圖")
            return path
        added = self._added_to_pack(record["path"])
        # 沒有改到的包也重新壓縮，結果才不會取決於有沒有翻譯
        self.write_zip(self.temporary, record["files"], record["comment_zip"], added)
        return self.temporary


class _NamedZipInfo(zipfile.ZipInfo):
    """能以 cp437 寫回檔名的 ZipInfo；標準函式庫一律改用 UTF-8。"""

    cp437 = False

    def _encodeFilenameFlags(self):
        if self.cp437:
            return self.filename.encode("cp437"), self.flag_bits & ~0x800
        return super()._encodeFilenameFlags()


def _zip_info(record: dict) -> zipfile.ZipInfo:
    meta = record.get("zip", {})
    info = _NamedZipInfo(record["name"], tuple(meta.get("time", (1980, 1, 1, 0, 0, 0))))
    info.filename = record["name"]
    info.compress_type = meta.get("method", zipfile.ZIP_DEFLATED)
    info.external_attr = meta.get("attr", 0)
    info.create_system = meta.get("system", 0)
    info.comment = meta.get("comment", "").encode("latin-1")
    info.cp437 = meta.get("cp437", False)
    return info


# ---------------------------------------------------------------- 同時執行與中斷


@contextmanager
def lock(
    workspace: Path, wait: float = 0, cancelled: Callable[[], bool] = lambda: False, *,
    name: str = LOCK, finish: bool = True,
) -> Iterator[None]:  # fmt: skip
    """同一個工作區的譯文一次只讓一個程序修改；等了 wait 秒還是有人在用時丟出 Busy。

    cancelled 回傳真時不再等。上次還原到一半就中斷時先做完；finish 為假時由呼叫者處理。

    每個步驟都是讀入整份 strings.jsonl、處理、再存回去，兩個指令同時執行時，後存的會蓋掉
    先存的。使用作業系統的檔案鎖，所以程式當掉時會自動解除。
    """
    read_manifest(workspace)
    with (workspace / name).open("a+b") as file:
        deadline = time.monotonic() + wait
        while True:
            try:
                _lock(file)
                break
            except OSError as error:
                if time.monotonic() >= deadline or cancelled():
                    raise Busy(f"另一個指令正在使用這個工作區，請等它完成再執行：{workspace}") from error
                time.sleep(0.05)
        try:
            if finish and name == LOCK and (workspace / RESTORING).exists():
                from anvill10n.snapshots import finish_restore

                finish_restore(workspace)
            yield
        finally:
            _lock(file, release=True)


@contextmanager
def build_lock(workspace: Path, wait: float = 0, cancelled: Callable[[], bool] = lambda: False) -> Iterator[None]:
    """產生或讀取成品時使用；和 lock 分開，重建時不擋住翻譯。同時清掉上次中斷留下的東西。"""
    with lock(workspace, wait, cancelled, name=BUILD_LOCK):
        built, old = workspace / BUILT, workspace / OLD
        if old.exists():
            if built.exists():
                remove_tree(old)
            else:  # 換到一半就中斷：先回到舊的，做好的新成品留在 built.new
                rename(old, built)
        for folder in [*_temporary_folders(workspace), *_temporary_folders(workspace / "out")]:
            try:
                remove_tree(folder)
            except OSError:
                pass  # 被其他程式占用；不影響結果，下次再清
        yield


def tidy(workspace: Path) -> None:
    """啟動時清掉上次中斷留下的暫存；有人正在使用時不動。"""
    try:
        with build_lock(workspace):
            pass
    except (WorkspaceError, OSError):
        pass


def _lock(file, *, release: bool = False) -> None:
    if os.name == "nt":
        import msvcrt

        file.seek(0)
        msvcrt.locking(file.fileno(), msvcrt.LK_UNLCK if release else msvcrt.LK_NBLCK, 1)
    else:
        import fcntl

        fcntl.flock(file, fcntl.LOCK_UN if release else fcntl.LOCK_EX | fcntl.LOCK_NB)


# ---------------------------------------------------------------- 原圖與成品


def locate(workspace: Path, stored: str, built: Path | None = None) -> Path:
    """檔案的位置：成品 built 裡有就用它，否則用原圖。"""
    if built is not None and (path := built / stored).is_file():
        return path
    return workspace / ORIGINAL / stored


def read_original(workspace: Path, stored: str) -> bytes:
    return (workspace / ORIGINAL / stored).read_bytes()


def original_hashes(workspace: Path) -> dict[str, str]:
    """檔案（map/…）→ 匯入時內容的 SHA-256。"""
    manifest = read_manifest(workspace)
    groups = [manifest["files"], *(r["files"] for r in [*manifest["files"], *manifest["packs"]] if "files" in r)]
    return {
        record["path"]: record["sha256"]
        for group in groups
        for record in group
        if "path" in record and "files" not in record
    }


def verify_original(workspace: Path) -> int:
    """核對原圖的複本；有變動就停下來。回傳總大小。"""

    def check(item: tuple[str, str]) -> tuple[str | None, int]:
        stored, expected = item
        try:
            with (workspace / ORIGINAL / stored).open("rb") as file:
                matches = hashlib.file_digest(file, "sha256").hexdigest() == expected
                return None if matches else stored, file.tell()
        except OSError:
            return stored, 0

    with ThreadPoolExecutor(8) as pool:
        results = list(pool.map(check, original_hashes(workspace).items(), chunksize=64))
    if changed := [stored for stored, _ in results if stored]:
        raise WorkspaceError(
            f"工作區裡的原圖被改過或不見了（{len(changed)} 個檔案，例如 {changed[0]}），沒有寫入任何東西。"
            "請重新匯入地圖；譯文可以先用快照或 l10n/strings.jsonl 保存"
        )
    return sum(size for _, size in results)


def check_space(workspace: Path, size: int) -> None:
    """重建前確認磁碟空間；size 是原圖的大小。"""
    needed, free = size * BUILD_SPACE_FACTOR, shutil.disk_usage(workspace).free
    if needed > free:
        raise WorkspaceError(
            f"磁碟空間不足，沒有寫入任何東西：需要約 {needed / 1024**2:,.0f} MB，目前可用 {free / 1024**2:,.0f} MB。"
            "請清出空間再試"
        )


def read_build(workspace: Path, built: Path | None = None) -> dict:
    """成品的說明：batches、written（uid → 寫入的譯文）、kept_english、files；沒有成品或說明損壞時都是空的。"""
    try:
        return json.loads(((built or workspace / BUILT) / BUILD).read_text(encoding="utf-8"))
    except (FileNotFoundError, ValueError):
        return {"inputs": None, "batches": [], "written": {}, "kept_english": [], "files": {}}


def damaged(workspace: Path, built: Path) -> dict[str, str]:
    """成品產生之後被其他程式動過的檔案 → 原因。"""
    expected = read_build(workspace, built)["files"]
    folder = _long(built)
    stored = {path.relative_to(folder).as_posix() for path in folder.rglob("*") if path.is_file()} - {BUILD}
    found = {}
    for name in sorted({*expected, *stored}):
        if name not in stored:
            found[name] = "在成品裡不見了"
        elif name not in expected:
            found[name] = "不是這個工具產生的，卻出現在成品裡"
        elif hashlib.sha256((folder / name).read_bytes()).hexdigest() != expected[name]:
            found[name] = "在成品裡被其他程式改過"
    return found


def swap_in(workspace: Path) -> None:
    """用 built.new 換掉目前的成品。舊的被占用時保留新的，之後再換。"""
    built, new, old = workspace / BUILT, workspace / NEW, workspace / OLD
    try:
        remove_tree(old)
        if built.exists():
            rename(built, old)
        try:
            rename(new, built)
        except BaseException:
            if old.exists():
                rename(old, built)
            raise
    except PermissionError as error:
        raise WorkspaceError(
            "新的成品已經做好並保留，但舊的成品正被遊戲或其他程式使用，還沒有換上。請關閉遊戲或那個程式，再按一次產生"
        ) from error
    try:
        remove_tree(old)
    except OSError:
        pass  # 還有程式開著裡面的檔案；下次啟動再清


def _set_read_only(folder: Path) -> None:
    for path in folder.rglob("*"):
        if path.is_file():
            path.chmod(stat.S_IREAD)


# ---------------------------------------------------------------- 工作區紀錄


def read_manifest(workspace: Path) -> dict:
    """匯入時的清單；不能修改回傳的內容。"""
    path = workspace / MANIFEST
    try:
        info = path.stat()
    except FileNotFoundError as error:
        raise WorkspaceError(f"這不是工作區：{workspace}") from error
    manifest = _parse_manifest(path, info.st_mtime_ns, info.st_size)
    if manifest.get("format") != FORMAT:
        raise WorkspaceError(f"這個工作區是舊版程式建立的，不能直接使用，請重新匯入地圖：{workspace}")
    return manifest


@lru_cache(maxsize=8)
def _parse_manifest(path: Path, _modified: int, _size: int) -> dict:
    """大地圖的清單有好幾 MB，內容沒變就不重讀。"""
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except ValueError as error:
        raise WorkspaceError(f"這張地圖的檔案清單（{MANIFEST}）已損壞，不能使用。請重新匯入地圖：{path.parents[1]}") from error


def _write_manifest(workspace: Path, manifest: dict) -> None:
    path = workspace / MANIFEST
    path.parent.mkdir(parents=True, exist_ok=True)
    text = json.dumps(manifest, ensure_ascii=True, indent=1)
    path.write_text(text + "\n", encoding="utf-8", newline="\n")


def map_files(workspace: Path) -> dict[str, str]:
    """世界資料夾與另外提供的資源包裡的檔案：邏輯路徑 → 存放的位置（map/…，見 locate）。

    邏輯路徑以世界資料夾為起點，解開的 zip 視為資料夾，例如
    datapacks/quest.zip/pack.mcmeta；另外提供的資源包以 @packs/<名稱>/ 開頭。
    """
    manifest = read_manifest(workspace)
    root = manifest["source"]["root"]
    files = {}
    for record in manifest["files"]:
        if not record["name"].startswith(root) or "path" not in record:
            continue
        name = record["name"].removeprefix(root)
        if "files" in record:
            files |= {f"{name}/{file['name']}": file["path"] for file in record["files"] if "path" in file}
        else:
            files[name] = record["path"]
    for pack in manifest["packs"]:
        files |= {f"@{pack['path']}/{file['name']}": file["path"] for file in pack["files"] if "path" in file}
    return files


def remove_abandoned(workspaces: Path, older_than: float = 24 * 3600) -> None:
    """清掉匯入到一半就中斷而留下的暫存資料夾；太新的可能還在使用。

    地圖資料夾由使用者選，裡面可能有別人的東西，所以只認自己取的名稱；清不掉也不影響使用。
    """
    for folder in _temporary_folders(workspaces):
        try:
            if time.time() - folder.stat().st_mtime > older_than:
                remove_tree(folder)
        except OSError:
            pass


def _temporary_folders(parent: Path) -> list[Path]:
    """temporary_folder 在 parent 建立的資料夾。"""
    found = [path for path in parent.glob(".tmp-*") if re.fullmatch(r"\.tmp-[0-9a-f]{12}", path.name)]
    return [path for path in found if path.is_dir() and not path.is_symlink() and not path.is_junction()]


def temporary_folder(parent: Path) -> Path:
    # 不用 tempfile.mkdtemp：它在 Windows 會限制存取權限，改名後權限仍會留著
    folder = parent / f".tmp-{secrets.token_hex(6)}"
    folder.mkdir()
    return folder


def remove_tree(path: Path) -> None:
    """刪除資料夾；原圖的複本是唯讀的，要先解除。"""

    def retry(function, name, _error):
        os.chmod(name, stat.S_IWRITE)
        function(name)

    if os.name == "nt" and not str(path).startswith("\\\\"):
        path = Path(f"\\\\?\\{os.path.abspath(path)}")  # 裡面可能有超過 260 字的路徑；不用 _long，它會跟著連結走
    if path.exists():
        shutil.rmtree(path, onexc=retry)


def rename(source: Path, target: Path, *, replace: bool = False) -> None:
    """改名；Windows 上防毒軟體可能短暫占用檔案，所以稍候再試。replace 為真時取代已有的檔案。"""
    for delay in (0.1, 0.3, 1, 3, None):
        try:
            source.replace(target) if replace else source.rename(target)
            return
        except PermissionError:
            if delay is None:
                raise
            time.sleep(delay)


def _long(folder: Path) -> Path:
    """Windows 上超過 260 字的路徑要加上開頭的記號才能讀寫。"""
    folder = folder.resolve()
    if os.name != "nt" or str(folder).startswith("\\\\"):
        return folder
    return Path(f"\\\\?\\{folder}")
