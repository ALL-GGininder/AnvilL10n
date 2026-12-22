"""地圖工作區：匯入（scan）、匯出（export）、還原（rollback）。

工作區的結構：

    workspaces/<名稱>/
      map/          世界資料夾的內容；資料包與資源包的 zip 解開成同名資料夾
      outer/        來源 zip 中，世界資料夾以外的檔案
      packs/        不在存檔裡、另外指定的資源包
      l10n/map.json 還原成原本形式需要的資訊
      out/          匯出結果（不進 git）
      .lock         正在使用這個工作區的程序會鎖住它（不進 git）
      unfinished.json  寫到一半、還沒完成的指令；平常不存在（不進 git）
      .git          這張地圖自己的版本紀錄，標籤 baseline 是匯入時的狀態

原始地圖只讀取，不寫入。
"""

import hashlib
import io
import json
import lzma
import os
import re
import secrets
import shutil
import stat
import subprocess
import tarfile
import time
import warnings
import zipfile
import zlib
from collections.abc import Callable, Iterator, Mapping, Sequence
from contextlib import contextmanager
from dataclasses import dataclass, field
from functools import lru_cache
from pathlib import Path, PurePosixPath

from anvill10n.profiles import PROFILES, LevelInfo, read_level

MAX_FILES = 300_000
MAX_BYTES = 10 * 1024**3
MAX_LEVEL_SIZE = 64 * 1024**2
SPACE_FACTOR = 3  # 工作區、git 紀錄與匯出結果各約一份
MAX_PATH = 240  # Windows 傳統路徑上限是 260，保留餘裕給暫存檔名

BASELINE = "baseline"
RAW = "__raw__"  # 檔名無法直接放在磁碟上的檔案，改以編號存放
MANIFEST = "l10n/map.json"
LOCK = ".lock"
UNFINISHED = "unfinished.json"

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
    """無法完成操作；訊息直接顯示給使用者。"""


class Busy(WorkspaceError):
    """工作區正被另一個程序使用。"""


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
            raise WorkspaceError(f"工作區已經存在：{target}")
        workspaces.mkdir(parents=True, exist_ok=True)
        budget = _Budget(shutil.disk_usage(workspaces).free)
        container.reserve(budget)

        building = _temporary_folder(workspaces)
        try:
            importer = _Importer(building, target, budget, level)
            files = importer.container(container, root)
            packs = [importer.resource_pack(Path(pack)) for pack in resource_packs]
            manifest = {
                "format": 1,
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
                "warnings": importer.warnings,
            }
            _write_manifest(building, manifest)
            _init_git(building)
            if prepare:
                prepare(building)
            _rename(building, target)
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
        parts = name.split("/")
        if "\0" in name or name.startswith("/") or re.match(r"[A-Za-z]:", name) or ".." in parts:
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
        with self.path.open("rb") as stream:
            return hashlib.file_digest(stream, "sha256").hexdigest()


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
    """遊戲開啟世界時會鎖住 session.lock；此時複製可能得到不完整的存檔。"""
    if not lock.is_file():
        return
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
        raise WorkspaceError("這張地圖正被 Minecraft 開啟，請先關閉遊戲或離開世界") from error


# ---------------------------------------------------------------- 寫入工作區


class _Importer:
    def __init__(self, building: Path, target: Path, budget: _Budget, level: LevelInfo) -> None:
        self.building = building
        self.budget = budget
        self.level = level
        self.warnings: list[str] = []
        self.count = 0
        self._room = MAX_PATH - max(len(str(building.resolve())), len(str(target.resolve()))) - 1
        self._taken: dict[str, bool] = {}  # 已使用的路徑（不分大小寫）→ 是否為資料夾
        self._raw = 0

    def container(self, container: _Container, root: str) -> list[dict]:
        """寫入最外層的內容，回傳清單。"""
        records = []
        for entry in container.entries:
            inside = entry.name.startswith(root) and entry.name != root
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
        before = dict(self._taken), self._raw, self.count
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
        else:
            self.warnings.append(f"{entry.name} 的檔名無法解開成資料夾，裡面的文字不會翻譯")
        record.pop("files", None)
        remove_tree(self.building / stored)
        self._taken, self._raw, self.count = before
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
        self._raw += 1
        stored = f"{area.split('/')[0]}/{RAW}/{self._raw:05d}"
        self._claim(stored, is_dir=False, force=True)
        return stored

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
    """這個名稱能否直接當成檔名，並且能放進 git。"""
    return not (
        part in ("", ".")
        or part.casefold() in (".git", "git~1", RAW)
        or part[-1] in " ."
        or _ILLEGAL.search(part)
        or _RESERVED.fullmatch(part)
    )


# ---------------------------------------------------------------- 匯出


def export(workspace: Path, out: Path | None = None) -> Path:
    """把工作區還原成原本的形式（資料夾或 zip）。不會覆蓋已存在的檔案。"""
    manifest = read_manifest(workspace)
    if problem := unfinished_problem(workspace):
        raise WorkspaceError(problem)
    source = manifest["source"]
    out = Path(out) if out is not None else workspace / "out" / source["name"]
    if out.exists():
        raise WorkspaceError(f"匯出位置已經有東西，請先移走或換一個位置：{out}")
    for folder in out.resolve().parents:  # 放進工作區的地圖裡，下次匯出就會夾帶這一份
        if (folder / MANIFEST).is_file() and out.resolve().relative_to(folder).parts[0].casefold() != "out":
            raise WorkspaceError(f"不能匯出到工作區裡面，請換一個位置：{out}")
    out.parent.mkdir(parents=True, exist_ok=True)
    building = _temporary_folder(out.parent)
    try:
        result = building / "result"
        writer = _Exporter(workspace, building, manifest)
        if source["kind"] == "zip":
            writer.write_zip(result, manifest["files"], source["comment"], writer.added_to_map())
        else:
            writer.write_folder(result, manifest["files"], writer.added_to_map())
        for pack in manifest["packs"]:
            target = out.parent / pack["name"]
            if target.exists():
                raise WorkspaceError(f"匯出位置已經有東西，請先移走或換一個位置：{target}")
            writer.write_pack(building / pack["name"], pack)
        _rename(result, out)
        for pack in manifest["packs"]:
            _rename(building / pack["name"], out.parent / pack["name"])
    finally:
        remove_tree(building)
    return out


def export_world(workspace: Path, out: Path, *, original: bool = False) -> None:
    """把世界資料夾寫到 out，供伺服器測試使用；不含伺服器用不到的資源包。

    original 為真時寫出剛匯入的內容，否則是目前的內容。
    """
    manifest = read_manifest(workspace)
    root = manifest["source"]["root"]
    [profile] = [profile for profile in PROFILES if profile.id == manifest["profile"]]
    building = _temporary_folder(out.parent)
    try:
        content = workspace
        if original:
            content = building / "baseline"
            content.mkdir()
            archive = _run_git(workspace, "archive", "--format=tar", BASELINE, "--", "map")
            with tarfile.open(fileobj=io.BytesIO(archive)) as tar:
                tar.extractall(content, filter="data")
        writer = _Exporter(content, building, manifest)
        records = [
            {**record, "name": record["name"].removeprefix(root)}
            for record in manifest["files"]
            if record["name"].startswith(root) and record["name"] != root
            and record["name"].removeprefix(root) != profile.resource_pack
        ]  # fmt: skip
        added = [{**record, "name": record["name"].removeprefix(root)} for record in writer.added_to_map()]
        writer.write_folder(building / "world", records, added)
        _rename(building / "world", out)
    finally:
        remove_tree(building)


class _Exporter:
    def __init__(self, workspace: Path, building: Path, manifest: dict) -> None:
        self.workspace = workspace
        self.temporary = building / "pack.tmp"
        self.root = manifest["source"]["root"]
        self.packs = [record for record in manifest["files"] if "files" in record]
        packs = [*self.packs, *manifest["packs"]]
        known = [*manifest["files"], *(file for pack in packs for file in pack["files"])]
        self.known = {record["path"].casefold() for record in known if "path" in record}

    def added_to_map(self) -> list[dict]:
        """匯入之後才新增的檔案，不含資料包與資源包裡面的。"""
        packs = tuple(f"{pack['path'].casefold()}/" for pack in self.packs)
        return [
            {"name": self.root + path.removeprefix("map/"), "path": path}
            for path in self._added("map")
            if not path.casefold().startswith(packs)
        ]

    def _added(self, folder: str) -> list[str]:
        paths = (path for path in (self.workspace / folder).rglob("*") if path.is_file())
        stored = (path.relative_to(self.workspace).as_posix() for path in paths)
        return sorted(path for path in stored if path.casefold() not in self.known)

    def write_folder(self, out: Path, records: list[dict], added: list[dict]) -> None:
        out.mkdir()
        for record in [*records, *added]:
            target = out / record["name"]
            if "path" not in record:
                target.mkdir(parents=True, exist_ok=True)
            elif (path := self._content(record)) is not None:
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(path, target)

    def write_zip(self, out: Path, records: list[dict], comment: str, added: list[dict]) -> None:
        with warnings.catch_warnings(), zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as file:
            warnings.filterwarnings("ignore", "Duplicate name")  # 原檔就有重複，照樣保留
            file.comment = comment.encode("latin-1")
            for record in [*records, *added]:
                info = _zip_info(record)
                if "path" not in record:
                    file.writestr(info, b"")
                elif (path := self._content(record)) is not None:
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

    def _content(self, record: dict) -> Path | None:
        """檔案內容的位置；已從工作區刪除時回傳 None。"""
        if "files" not in record:
            path = self.workspace / record["path"]
            return path if path.is_file() else None
        added = self._added_to_pack(record["path"])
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
def lock(workspace: Path, wait: float = 0, cancelled: Callable[[], bool] = lambda: False) -> Iterator[None]:
    """同一個工作區一次只讓一個程序使用；等了 wait 秒還是有人在用時丟出 Busy。

    cancelled 回傳真時不再等。

    每個步驟都是讀入整份 strings.jsonl、處理、再存回去，兩個指令同時執行時，後存的會蓋掉
    先存的。使用作業系統的檔案鎖，所以程式當掉時會自動解除。
    """
    read_manifest(workspace)
    with (workspace / LOCK).open("a+b") as file:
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
            yield
        finally:
            _lock(file, release=True)


def _lock(file, *, release: bool = False) -> None:
    if os.name == "nt":
        import msvcrt

        file.seek(0)
        msvcrt.locking(file.fileno(), msvcrt.LK_UNLCK if release else msvcrt.LK_NBLCK, 1)
    else:
        import fcntl

        fcntl.flock(file, fcntl.LOCK_UN if release else fcntl.LOCK_EX | fcntl.LOCK_NB)


def begin_change(workspace: Path, command: str, hashes: Mapping[str, str]) -> None:
    """開始寫入地圖之前留下記號；到 finish_change 為止如果中斷，地圖可能只改了一半。

    command 是重新執行就能完成的指令；hashes 是打算寫入的檔案與內容的 SHA-256，之後才認得
    出哪些檔案是自己寫的。
    """
    _save_unfinished(workspace, {**unfinished(workspace), command: dict(hashes)})


def finish_change(workspace: Path, command: str | None = None) -> None:
    """command 已經完成；省略時代表地圖已經還原，先前沒做完的都不必再做。"""
    left = {} if command is None else unfinished(workspace)
    left.pop(command, None)
    _save_unfinished(workspace, left)


def unfinished(workspace: Path) -> dict[str, dict[str, str]]:
    """中斷而沒有完成的指令 → 它打算寫入的檔案。"""
    path = workspace / UNFINISHED
    return json.loads(path.read_text(encoding="utf-8")) if path.exists() else {}


def unfinished_problem(workspace: Path) -> str | None:
    if commands := "、".join(sorted(unfinished(workspace))):
        return f"先前的寫入中斷了，地圖可能只改了一半；請重新執行 {commands}，或用 rollback 還原"
    return None


def _save_unfinished(workspace: Path, content: dict) -> None:
    path = workspace / UNFINISHED
    if not content:
        path.unlink(missing_ok=True)
        return
    temporary = path.with_suffix(".tmp")
    temporary.write_text(json.dumps(content, ensure_ascii=False, indent=1), encoding="utf-8")
    os.replace(temporary, path)


# ---------------------------------------------------------------- 工作區紀錄


def read_manifest(workspace: Path) -> dict:
    """匯入時的清單；不能修改回傳的內容。"""
    path = workspace / MANIFEST
    try:
        info = path.stat()
    except FileNotFoundError as error:
        raise WorkspaceError(f"這不是工作區：{workspace}") from error
    return _parse_manifest(path, info.st_mtime_ns, info.st_size)


@lru_cache(maxsize=8)
def _parse_manifest(path: Path, _modified: int, _size: int) -> dict:
    """大地圖的清單有好幾 MB，內容沒變就不重讀。"""
    return json.loads(path.read_text(encoding="utf-8"))


def _write_manifest(workspace: Path, manifest: dict) -> None:
    path = workspace / MANIFEST
    path.parent.mkdir(parents=True, exist_ok=True)
    text = json.dumps(manifest, ensure_ascii=True, indent=1)
    path.write_text(text + "\n", encoding="utf-8", newline="\n")


def map_files(workspace: Path) -> dict[str, Path]:
    """世界資料夾與另外提供的資源包裡的檔案：邏輯路徑 → 工作區中的實際位置。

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
    return {name: workspace / path for name, path in files.items()}


def baseline_file(workspace: Path, path: Path) -> bytes:
    """檔案剛匯入時的內容。"""
    stored = path.relative_to(workspace).as_posix()
    return _run_git(workspace, "cat-file", "blob", f"{BASELINE}:{stored}")


def changed_since_baseline(workspace: Path) -> list[str]:
    """匯入之後內容有變動、新增或刪除的檔案。"""
    folders = [name for name in ("map", "packs") if (workspace / name).exists()]
    _git(workspace, "add", "--all", "--force", "--", *folders)
    changed = _git(workspace, "-c", "core.quotePath=false", "diff", "--cached", "--name-only", BASELINE, "--", *folders)
    return changed.splitlines()


def commit(workspace: Path, message: str) -> str | None:
    """把 map、outer、l10n 的變更記成一個 commit；沒有變更時回傳 None。"""
    folders = [name for name in ("map", "outer", "packs", "l10n") if (workspace / name).exists()]
    # --force：地圖自帶的 .gitignore 不能讓檔案漏掉
    _git(workspace, "add", "--all", "--force", "--", *folders)
    if not _git(workspace, "diff", "--cached", "--name-only"):
        return None
    _git(workspace, "commit", "--quiet", "--no-verify", "-m", message)
    return _git(workspace, "rev-parse", "HEAD")


def last_change(workspace: Path) -> str:
    """最近一個 commit 對地圖的修改摘要。"""
    return _git(workspace, "-c", "core.quotePath=false", "show", "--stat=120", "--format=", "HEAD", "--", "map", "packs")


def rollback(workspace: Path, revision: str = BASELINE) -> str | None:
    """把 map 與 packs 還原到指定的 commit 或標籤，並另外建立一個 commit。

    只還原地圖內容，不動 l10n。尚未 commit 的變更會先存成一個 commit，不會遺失。
    回傳新 commit 的編號；內容本來就相同時回傳 None。
    """
    read_manifest(workspace)
    try:
        target = _git(
            workspace, "rev-parse", "--verify", "--quiet", "--end-of-options", f"{revision}^{{commit}}"
        )
    except WorkspaceError as error:
        raise WorkspaceError(f"找不到這個版本：{revision}") from error
    commit(workspace, "rollback 前自動保存")
    folders = [name for name in ("map", "packs") if (workspace / name).exists()]
    _git(workspace, "restore", f"--source={target}", "--staged", "--worktree", "--", *folders)
    return commit(workspace, f"rollback: 還原到 {revision}")


_GIT_CONFIG = """\
[user]
	name = anvill10n
	email = anvill10n@localhost
[core]
	autocrlf = false
	longpaths = true
	compression = 1
[gc]
	auto = 0
[maintenance]
	auto = false
"""


def _init_git(workspace: Path) -> None:
    _git(workspace, "init", "--quiet", "--initial-branch=main")
    with (workspace / ".git/config").open("a", encoding="utf-8", newline="\n") as config:
        config.write(_GIT_CONFIG)
    info = workspace / ".git/info"
    info.mkdir(exist_ok=True)
    # info/attributes 優先於地圖自帶的 .gitattributes，確保 git 不改動任何位元組
    attributes = "* -text -ident -filter -working-tree-encoding\n"
    (info / "attributes").write_text(attributes, encoding="utf-8", newline="\n")
    (info / "exclude").write_text(f"/out/\n/{LOCK}\n/{UNFINISHED}\n", encoding="utf-8", newline="\n")
    commit(workspace, "baseline: 匯入原始地圖")
    _git(workspace, "tag", BASELINE)


def _git(workspace: Path, *arguments: str) -> str:
    return _run_git(workspace, *arguments).decode("utf-8", "replace").strip()


def _run_git(workspace: Path, *arguments: str) -> bytes:
    # 不受使用者的 git 設定與環境變數影響
    environment = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
    # 指定 GIT_DIR：工作區的 .git 不見時要失敗，不能往上找到別的 repo
    environment |= {"GIT_DIR": ".git", "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1"}
    try:
        result = subprocess.run(
            ["git", *arguments], cwd=workspace, env=environment, stdin=subprocess.DEVNULL, capture_output=True,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),  # 從圖形介面啟動時不要閃出黑色視窗
        )  # fmt: skip
    except FileNotFoundError as error:
        raise WorkspaceError("找不到 git，請先安裝 Git") from error
    if result.returncode:
        message = result.stderr.decode("utf-8", "replace").strip()
        raise WorkspaceError(f"git {arguments[0]} 失敗：{message}")
    return result.stdout


def remove_abandoned(workspaces: Path, older_than: float = 24 * 3600) -> None:
    """清掉匯入到一半就中斷而留下的暫存資料夾；太新的可能還在使用。"""
    for folder in workspaces.glob(".tmp-*"):
        if time.time() - folder.stat().st_mtime > older_than:
            remove_tree(folder)


def _temporary_folder(parent: Path) -> Path:
    # 不用 tempfile.mkdtemp：它在 Windows 會限制存取權限，改名後權限仍會留著
    folder = parent / f".tmp-{secrets.token_hex(6)}"
    folder.mkdir()
    return folder


def remove_tree(path: Path) -> None:
    """刪除資料夾；git 的物件檔是唯讀的，要先解除。"""

    def retry(function, name, _error):
        os.chmod(name, stat.S_IWRITE)
        function(name)

    if path.exists():
        shutil.rmtree(path, onexc=retry)


def _rename(source: Path, target: Path) -> None:
    """改名；Windows 上防毒軟體可能短暫占用檔案，所以稍候再試。"""
    for delay in (0.1, 0.3, 1, 3, None):
        try:
            source.rename(target)
            return
        except PermissionError:
            if delay is None:
                raise
            time.sleep(delay)
