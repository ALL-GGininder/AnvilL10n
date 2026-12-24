"""同時執行與中斷：鎖住工作區，並清掉中斷留下的東西。"""

import json
import os
import time
from collections.abc import Callable, Iterator
from contextlib import contextmanager, suppress
from pathlib import Path

from anvill10n.common.errors import Busy, WorkspaceError
from anvill10n.common.files import is_temporary, remove_tree, rename, temporary_folders
from anvill10n.workspace.layout import BUILD_LOCK, BUILT, EXPORTING, LOCK, OLD, RESTORING, SWITCHING
from anvill10n.workspace.manifest import read_manifest
from anvill10n.workspace.switching import finish_switch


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
            if name == LOCK and (workspace / SWITCHING).exists():
                finish_switch(workspace)
            if finish and name == LOCK and (workspace / RESTORING).exists():
                from anvill10n.build.snapshots import finish_restore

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
        for folder in [*temporary_folders(workspace), *temporary_folders(workspace / "out")]:
            with suppress(OSError):  # 被其他程式占用；不影響結果，下次再清
                remove_tree(folder)
        with suppress(OSError):
            _clear_export(workspace)
        yield


def _clear_export(workspace: Path) -> None:
    """清掉上次匯出到一半就被結束，留在使用者資料夾裡的東西。"""
    marker = workspace / EXPORTING
    if not marker.is_file():
        return
    try:
        folder = Path(json.loads(marker.read_bytes())["folder"])
        if is_temporary(folder):
            remove_tree(folder)
    except (ValueError, KeyError, TypeError):
        pass  # 記錄損壞，找不到是哪一個
    marker.unlink(missing_ok=True)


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


def remove_abandoned(workspaces: Path, older_than: float = 24 * 3600) -> None:
    """清掉匯入到一半就中斷而留下的暫存資料夾；太新的可能還在使用。

    地圖資料夾由使用者選，裡面可能有別人的東西，所以只認自己取的名稱；清不掉也不影響使用。
    """
    for folder in temporary_folders(workspaces):
        try:
            if time.time() - folder.stat().st_mtime > older_than:
                remove_tree(folder)
        except OSError:
            pass
