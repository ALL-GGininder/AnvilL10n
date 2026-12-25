"""一次換掉工作區裡的好幾個檔案：要嘛全部換好，要嘛維持原狀。

先把新的內容放在旁邊，再留下記號，最後逐一換上。留下記號之前中斷，等於沒有做過；之後中斷，下次
鎖住工作區時接著做完。第一個檔案就換不上去（例如正被防毒軟體開著）時當作沒有做過，所以把最大、
最常被占用的放在最前面。
"""

import json
from collections.abc import Mapping
from pathlib import Path

from anvill10n.common.files import read_shared, remove, remove_tree, rename, write_atomic
from anvill10n.workspace.layout import SWITCHING

_FOLDER = "switch.new"


def switch(workspace: Path, files: Mapping[str, bytes]) -> None:
    """files 是工作區裡的位置 → 新的內容。呼叫者已經鎖住工作區。"""
    folder = workspace / _FOLDER
    remove_tree(folder)
    folder.mkdir()
    for number, data in enumerate(files.values()):
        (folder / str(number)).write_bytes(data)
    write_atomic(workspace / SWITCHING, json.dumps(list(files)).encode())
    try:
        finish_switch(workspace)
    except OSError:
        if all((folder / str(number)).exists() for number in range(len(files))):
            remove(workspace / SWITCHING)
            remove_tree(folder)
        raise


def finish_switch(workspace: Path) -> None:
    """做完記號所說的；重複執行結果相同。"""
    folder = workspace / _FOLDER
    for number, name in enumerate(json.loads(read_shared(workspace / SWITCHING))):
        if (source := folder / str(number)).exists():  # 已經換上的就不在這裡了
            (workspace / name).parent.mkdir(parents=True, exist_ok=True)
            rename(source, workspace / name, replace=True)
    remove(workspace / SWITCHING)
    remove_tree(folder)
