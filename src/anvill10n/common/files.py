"""檔案與資料夾：安全地寫入、替換、改名與刪除。"""

import contextlib
import os
import re
import secrets
import shutil
import stat
import time
from pathlib import Path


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


def temporary_folders(parent: Path) -> list[Path]:
    """temporary_folder 在 parent 建立的資料夾。"""
    return [path for path in parent.glob(".tmp-*") if is_temporary(path)]


def is_temporary(path: Path) -> bool:
    named = re.fullmatch(r"\.tmp-[0-9a-f]{12}", path.name) is not None
    return named and path.is_dir() and not path.is_symlink() and not path.is_junction()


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
        path = Path(f"\\\\?\\{os.path.abspath(path)}")  # 裡面可能有超過 260 字的路徑；不用 long_path，它會跟著連結走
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


def long_path(folder: Path) -> Path:
    """Windows 上超過 260 字的路徑要加上開頭的記號才能讀寫。"""
    folder = folder.resolve()
    if os.name != "nt" or str(folder).startswith("\\\\"):
        return folder
    return Path(f"\\\\?\\{folder}")
