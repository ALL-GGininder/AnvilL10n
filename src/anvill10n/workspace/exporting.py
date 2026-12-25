"""匯出：把成品組成地圖原本的形式。"""

import json
import shutil
import warnings
import zipfile
from collections.abc import Callable
from contextlib import nullcontext
from pathlib import Path

from anvill10n.common.errors import WorkspaceError
from anvill10n.common.files import long_path, read_shared, remove_tree, rename, temporary_folder, write_atomic
from anvill10n.profiles import PROFILES
from anvill10n.workspace.layout import BUILT, EXPORTED, EXPORTING, MANIFEST, is_usable, locate
from anvill10n.workspace.locks import build_lock
from anvill10n.workspace.manifest import read_manifest
from anvill10n.workspace.products import damaged, verify_original
from anvill10n.workspace.sources import CHUNK, sha256_file

MAX_REMEMBERED = 100  # 記得最近匯出的幾個資源包


def export(
    workspace: Path, out: Path | None = None, wait: float = 0, *,
    replace: bool = False, cancelled: Callable[[], bool] = lambda: False,
) -> Path:  # fmt: skip
    """把成品組成原本的形式（資料夾或 zip）。原圖或成品被改過時不匯出。

    不會覆蓋已存在的東西；replace 為真時（使用者已經同意）可以取代 zip 檔，新的做好才換上。旁邊的資源包
    是之前匯出的時候也一起換。
    cancelled 變成真時停止，並清掉做到一半的檔案。
    """
    manifest = read_manifest(workspace)
    source = manifest["source"]
    out = Path(out) if out is not None else workspace / "out" / source["name"]
    replace = replace and source["kind"] == "zip" and out.is_file()
    if out.exists() and not replace:
        raise WorkspaceError(f"匯出位置已經有東西，請先移走或換一個位置：{out}")
    if replace and sha256_file(out) == source["sha256"]:
        raise WorkspaceError(f"這個檔案的內容和原始地圖相同，不能取代，以免失去原圖。請換一個檔名：{out}")
    for folder in out.resolve().parents:  # 工作區裡的檔案由程式管理，不能夾帶別的東西
        if (folder / MANIFEST).is_file() and out.resolve().relative_to(folder).parts[0].casefold() != "out":
            raise WorkspaceError(f"不能匯出到工作區裡面，請換一個位置：{out}")
        if (folder / "level.dat").is_file():
            raise WorkspaceError(f"不能匯出到世界存檔的資料夾裡面，請換一個位置：{out}")
    parent = long_path(out.parent)
    with build_lock(workspace, wait):
        verify_original(workspace)
        if damage := damaged(workspace, workspace / BUILT):
            stored, reason = next(iter(damage.items()))
            raise WorkspaceError(f"沒有匯出：{stored} {reason}（共 {len(damage)} 個檔案）。請重新產生地圖再匯出")
        parent.mkdir(parents=True, exist_ok=True)
        building = temporary_folder(parent)
        try:
            # 那裡是使用者的資料夾，中途被結束時留下的東西要記得回來清
            (workspace / EXPORTING).write_text(json.dumps({"folder": str(building)}), encoding="utf-8")
            result = building / "result"
            writer = _Exporter(workspace, building, manifest, workspace / BUILT, cancelled)
            if source["kind"] == "zip":
                writer.write_zip(result, manifest["files"], source["comment"], writer.added_to_map())
            else:
                writer.write_folder(result, manifest["files"], writer.added_to_map())
            packs, ours = [], _exported(workspace)
            for pack in manifest["packs"]:
                made, target = building / pack["name"], parent / pack["name"]
                if target.name.casefold() == out.name.casefold():  # 和地圖同名，放不進同一個資料夾
                    target = target.with_name(f"{target.stem}-資源包{target.suffix}")
                writer.write_pack(made, pack)
                digest = sha256_file(made) if made.is_file() else None
                there = sha256_file(target) if target.is_file() else None
                if digest is not None and digest == there:
                    continue  # 相同的就留著
                if target.exists() and not (replace and digest and there in ours):
                    raise WorkspaceError(f"匯出位置已經有東西，請先移走或換一個位置：{out.parent / target.name}")
                packs.append((made, target, digest if writer.is_changed(pack) else None))
            if new := [digest for *_, digest in packs if digest]:
                write_atomic(workspace / EXPORTED, json.dumps([*ours, *new][-MAX_REMEMBERED:]).encode())
            rename(result, parent / out.name, replace=replace)
            for made, target, _ in packs:
                rename(made, target, replace=target.is_file())
        finally:
            remove_tree(building)
            (workspace / EXPORTING).unlink(missing_ok=True)
    return out


def _exported(workspace: Path) -> list[str]:
    """之前匯出過的資源包的 SHA-256；只有這些可以取代，才不會蓋掉使用者自己的檔案。

    沒有譯文的和原本的資源包相同，不記，免得取代掉使用者唯一的一份。
    """
    try:
        return [digest for digest in json.loads(read_shared(workspace / EXPORTED)) if isinstance(digest, str)]
    except (OSError, ValueError, TypeError):
        return []


def export_world(workspace: Path, out: Path, *, original: bool = False) -> None:
    """把世界資料夾寫到 out，供伺服器測試使用；不含伺服器用不到的資源包。

    original 為真時寫出剛匯入的內容，否則是成品。這個系統放不下的檔名會略過，遊戲也讀不到它們。
    """
    manifest = read_manifest(workspace)
    [profile] = [profile for profile in PROFILES if profile.id == manifest["profile"]]
    parent = long_path(out.parent)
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
            and record["name"].removeprefix(root).lower() != resource_pack
        ]  # fmt: skip
        usable = [record for record in records if all(map(is_usable, record["name"].rstrip("/").split("/")))]
        writer.write_folder(building / "world", usable, [])
        rename(building / "world", out)
    finally:
        remove_tree(building)


class _Exporter:
    """由原圖與成品 built 組出完整的地圖；built 為 None 時只用原圖。"""

    def __init__(
        self, workspace: Path, building: Path, manifest: dict, built: Path | None,
        cancelled: Callable[[], bool] = lambda: False,
    ) -> None:  # fmt: skip
        self.workspace = workspace
        self.cancelled = cancelled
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

    def is_changed(self, pack: dict) -> bool:
        """成品有沒有改到這個資源包。"""
        folder = f"{pack['path'].casefold()}/"
        return self.built is not None and any(
            path.relative_to(self.built).as_posix().casefold().startswith(folder)
            for path in self.built.rglob("*") if path.is_file()
        )  # fmt: skip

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
                    shutil.copyfileobj(source, target, CHUNK)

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
        if self.cancelled():
            raise WorkspaceError("程式關閉了，沒有匯出")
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
