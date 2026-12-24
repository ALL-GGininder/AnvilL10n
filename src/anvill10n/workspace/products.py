"""原圖的核對，以及成品的讀取與更換。"""

import hashlib
import json
import shutil
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from anvill10n.common.errors import WorkspaceError
from anvill10n.common.files import long_path, remove_tree, rename
from anvill10n.workspace.layout import BUILD, BUILT, NEW, OLD, ORIGINAL
from anvill10n.workspace.manifest import original_hashes

BUILD_SPACE_FACTOR = 2  # 重建需要的空間：新舊成品最多各一份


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
    folder = long_path(built)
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
