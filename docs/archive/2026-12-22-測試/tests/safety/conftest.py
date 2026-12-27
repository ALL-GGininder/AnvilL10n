import os
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = Path(os.environ["ANVILL10N_REPO"])  # repo 的資料夾
sys.path[:0] = [str(HERE), str(REPO / "tests")]


def pytest_sessionfinish():
    """結束後刪除這個程序自己建立的暫存資料夾，不碰其他正在執行的測試。"""
    from anvill10n.workspace import remove_tree

    for folder in (HERE / "tmp").glob("*"):
        if str(os.getpid()) in folder.name.split("-"):
            remove_tree(folder)
    try:
        (HERE / "tmp").rmdir()
    except OSError:
        pass  # 不存在，或還有別的程序在用
