"""匯入時的清單（l10n/map.json）：每個檔案的來源、位置與雜湊。"""

import json
from functools import lru_cache
from pathlib import Path

from anvill10n.common.errors import WorkspaceError
from anvill10n.workspace.layout import FORMAT, MANIFEST


KIND_MODS = "mods"  # 清單的 kind；地圖沒有這一欄


def is_mods(workspace: Path) -> bool:
    """這是模組翻譯的專案，不是地圖。舊版建立的工作區雖然不能用，仍然可以把譯文匯出，所以不檢查格式。"""
    path = workspace / MANIFEST
    info = path.stat()
    return _parse_manifest(path, info.st_mtime_ns, info.st_size).get("kind") == KIND_MODS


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


def write_manifest(workspace: Path, manifest: dict) -> None:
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
