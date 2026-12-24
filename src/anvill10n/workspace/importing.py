"""匯入：把地圖複製成新的工作區。"""

import hashlib
import re
import shutil
import stat
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from pathlib import Path, PurePosixPath

from anvill10n.common.errors import SHORTER, WorkspaceError, WorkspaceExists
from anvill10n.common.files import remove_tree, rename, temporary_folder
from anvill10n.profiles import LevelInfo, read_level
from anvill10n.workspace.layout import FORMAT, ORIGINAL, RAW, RESERVED, is_usable
from anvill10n.workspace.manifest import write_manifest
from anvill10n.workspace.sources import Budget, Container, Entry, Unreadable, in_order, open_folder, open_zip

MAX_PATH = 240  # Windows 傳統路徑上限是 260，保留餘裕給暫存檔名


@dataclass(frozen=True)
class ScanResult:
    path: Path
    level: LevelInfo
    files: int
    warnings: list[str]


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
        opened = open_folder(source)
    elif source.is_file():
        opened = open_zip(source)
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
        budget = Budget(shutil.disk_usage(workspaces).free)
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
            write_manifest(building, manifest)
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


def _world_root(container: "Container") -> str:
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
        if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]{0,63}", name) or RESERVED.fullmatch(name):
            raise WorkspaceError(f"工作區名稱只能用英文字母、數字、_ 與 -：{name}")
        return name
    stem = source.resolve().stem if source.is_file() else source.resolve().name
    slug = re.sub(r"[^a-z0-9]+", "-", stem.lower()).strip("-")[:40].strip("-")
    if len(slug) < 3 or RESERVED.fullmatch(slug):
        return f"map-{digest[:8]}"
    return slug


class _Importer:
    def __init__(self, building: Path, target: Path, budget: Budget, level: LevelInfo) -> None:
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
        self._waiting: list[tuple[dict, Container, Entry, Path]] = []  # 已經決定位置，還沒寫入的檔案

    def finish(self) -> list[str]:
        """全部寫入後的警告。"""
        if self._long:
            self.warnings.append(f"有 {len(self._long)} 個檔案的路徑太長，只能原樣保留，裡面的文字不會翻譯。{SHORTER}")
        return self.warnings

    def container(self, container: Container, root: str) -> list[dict]:
        """寫入最外層的內容，回傳清單。"""
        records = []
        for entry in container.entries:
            inside = entry.name.startswith(root) and entry.name != root
            if root and entry.name.startswith(f"{root}/"):  # 「World//Users/…」去掉開頭後是絕對路徑
                raise WorkspaceError(f"zip 內含不安全的路徑，拒絕匯入：{entry.name!r}")
            relative = entry.name.removeprefix(root) if inside else entry.name
            area = "map" if inside or not root else "outer"
            if inside and not entry.is_dir and self._is_pack(relative):
                self._write_waiting()  # 維持原本的順序，錯誤才會是最前面的那一個
                records.append(self._pack(container, entry, f"{area}/{relative}"))
            else:
                records.append(self._plain(container, entry, area, relative))
        self._write_waiting()
        return records

    def resource_pack(self, path: Path) -> dict:
        """匯入另外提供的資源包，形式可以是 zip 或資料夾。"""
        name = path.resolve().name
        if not path.exists():
            raise WorkspaceError(f"找不到資源包：{path}")
        stored = f"packs/{name}"
        if not self._claim(stored, is_dir=True):
            raise WorkspaceError(f"資源包的名稱重複或不能使用：{name}")
        opened = open_folder(path) if path.is_dir() else open_zip(path)
        with opened as pack:
            if not any(entry.name == "pack.mcmeta" for entry in pack.entries):
                raise WorkspaceError(f"這不是資源包，最上層沒有 pack.mcmeta：{name}")
            pack.reserve(self.budget)
            files = [self._plain(pack, entry, stored, entry.name) for entry in pack.entries]
            self._write_waiting()
            comment = pack.comment.decode("latin-1")
        return {"name": name, "kind": pack.kind, "path": stored, "files": files, "comment_zip": comment}

    def _is_pack(self, relative: str) -> bool:
        lowered = relative.lower()
        return (
            re.fullmatch(r"datapacks/[^/]+\.zip", lowered) is not None
            or lowered == self.level.profile.resource_pack
        )

    def _plain(self, container: Container, entry: Entry, area: str, relative: str) -> dict:
        record = {"name": entry.name, **_zip_meta(entry)}
        if entry.is_dir:
            return record
        stored = self._place(area, relative)
        record["path"] = stored
        path = self.building / stored
        if container.parallel:
            record["sha256"] = ""  # 寫入時才知道
            self._waiting.append((record, container, entry, path))
        else:
            record["sha256"] = self._write(container, entry, path)
        self.count += 1
        return record

    def _write_waiting(self) -> None:
        """同時寫入幾個檔案，並補上清單裡的 sha256。"""
        waiting, self._waiting = self._waiting, []
        digests = in_order(lambda item: self._write(*item[1:]), waiting)
        for (record, *_), digest in zip(waiting, digests, strict=True):
            record["sha256"] = digest

    def _pack(self, container: Container, entry: Entry, stored: str) -> dict:
        """把資料包或資源包解開；解不開就原樣保留並提出警告。"""
        record = {"name": entry.name, **_zip_meta(entry)}
        packed = self.building / "pack.tmp"
        record["sha256"] = self._write(container, entry, packed)
        before = dict(self._taken), set(self._long), self._raw, self.count
        if self._claim(stored, is_dir=True):
            try:
                with open_zip(packed) as pack:
                    pack.reserve(self.budget)
                    record["files"] = [self._plain(pack, e, stored, e.name) for e in pack.entries]
                    record["comment_zip"] = pack.comment.decode("latin-1")
                record["path"] = stored
                packed.unlink()
                return record
            except Unreadable as error:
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
        if not force and (len(stored) > self._room or not all(map(is_usable, stored.split("/")))):
            return False
        key = stored.casefold()
        parents = [key[: match.start()] for match in re.finditer("/", key)]
        if key in self._taken or any(self._taken.get(parent) is False for parent in parents):
            return False
        self._taken.update(dict.fromkeys(parents, True))
        self._taken[key] = is_dir
        return True

    @staticmethod
    def _write(container: Container, entry: Entry, path: Path) -> str:
        path.parent.mkdir(parents=True, exist_ok=True)
        digest = hashlib.sha256()
        with path.open("wb") as target:
            for chunk in container.chunks(entry):
                digest.update(chunk)
                target.write(chunk)
        return digest.hexdigest()


def _zip_meta(entry: Entry) -> dict:
    return {"zip": entry.meta} if entry.meta else {}


def _set_read_only(folder: Path) -> None:
    for path in folder.rglob("*"):
        if path.is_file():
            path.chmod(stat.S_IREAD)
