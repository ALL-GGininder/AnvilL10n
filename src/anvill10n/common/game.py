"""本機安裝的 Minecraft。只讀取，不寫入。"""

import os
import sys
from pathlib import Path


class MinecraftNotFound(Exception):
    """本機缺少啟動伺服器需要的檔案。"""


def minecraft_dir() -> Path:
    if override := os.environ.get("ANVILL10N_MINECRAFT"):
        return Path(override)
    if sys.platform == "win32":
        return Path(os.environ["APPDATA"]) / ".minecraft"
    if sys.platform == "darwin":
        return Path.home() / "Library/Application Support/minecraft"
    return Path.home() / ".minecraft"
