"""給使用者看的錯誤。"""

import errno
from collections.abc import Iterator
from contextlib import contextmanager
from pathlib import Path

_TOO_LONG = 248  # 資料夾的上限；檔案是 260
SHORTER = "請把工作區放到路徑較短的資料夾（例如 C:\\maps），再匯入一次"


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
