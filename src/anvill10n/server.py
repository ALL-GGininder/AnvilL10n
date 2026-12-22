"""用本機已安裝的 Minecraft 組出專用伺服器的啟動指令。

遊戲資料夾只讀取，不寫入；伺服器的檔案全部寫在呼叫端指定的工作目錄。
"""

import json
import os
import sys
from pathlib import Path

_OS_NAME = {"win32": "windows", "darwin": "osx"}.get(sys.platform, "linux")
_JAVA_EXE = "java.exe" if sys.platform == "win32" else "java"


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


def _allowed(library: dict) -> bool:
    """依版本描述檔的 rules 判斷這個函式庫是否適用於目前的作業系統。"""
    rules = library.get("rules")
    if not rules:
        return True
    allowed = False
    for rule in rules:
        if rule.get("os", {}).get("name", _OS_NAME) == _OS_NAME:
            allowed = rule["action"] == "allow"
    return allowed


def find_java(component: str) -> Path:
    """找出 Minecraft 啟動器附的 Java，例如 java-runtime-delta（Java 21）。"""
    if override := os.environ.get("ANVILL10N_JAVA"):
        return Path(override)
    roots = [minecraft_dir() / "runtime"]
    if sys.platform == "win32":
        packages = Path(os.environ["LOCALAPPDATA"]) / "Packages"
        roots += packages.glob("Microsoft.4297127D64EC6_*/LocalCache/Local/runtime")
        roots.append(Path(os.environ["ProgramFiles(x86)"]) / "Minecraft Launcher/runtime")
    for root in roots:
        for java in root.glob(f"{component}/*/{component}/**/bin/{_JAVA_EXE}"):
            return java
    raise MinecraftNotFound(f"找不到啟動器附的 Java：{component}")


def server_command(version: str, *, max_memory: str = "2G") -> list[str]:
    """回傳啟動 version 專用伺服器的指令；缺檔案時丟出 MinecraftNotFound。"""
    game = minecraft_dir()
    folder = game / "versions" / version
    manifest, jar = folder / f"{version}.json", folder / f"{version}.jar"
    for path in (manifest, jar):
        if not path.is_file():
            raise MinecraftNotFound(f"本機沒有 Minecraft {version}：缺少 {path.name}")

    info = json.loads(manifest.read_text(encoding="utf-8"))
    classpath, missing = [], []
    for library in info["libraries"]:
        artifact = library.get("downloads", {}).get("artifact")
        if artifact is None or not _allowed(library):
            continue
        path = game / "libraries" / artifact["path"]
        if path.is_file():
            classpath.append(str(path))
        else:
            missing.append(library["name"])
    if missing:
        raise MinecraftNotFound(f"Minecraft {version} 缺少函式庫：{', '.join(missing)}")

    return [
        str(find_java(info["javaVersion"]["component"])),
        f"-Xmx{max_memory}",
        "-cp",
        os.pathsep.join([*classpath, str(jar)]),
        "net.minecraft.server.Main",
        "--nogui",
    ]
