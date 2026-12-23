"""用本機已安裝的 Minecraft 啟動專用伺服器，執行指令並讀取記錄檔。

遊戲資料夾只讀取，不寫入；伺服器的檔案全部寫在呼叫端指定的工作目錄。伺服器只接受本機
連線，而且只能在使用者自己同意 Minecraft EULA（server/eula.txt）之後啟動。
"""

import json
import os
import queue
import re
import shutil
import socket
import subprocess
import sys
import threading
import time
from collections.abc import Callable, Mapping
from dataclasses import dataclass, field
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
            raise MinecraftNotFound(
                f"本機沒有 Minecraft {version}（缺少 {path.name}），請用官方啟動器安裝這個版本並執行一次"
            )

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
        # 記錄檔一律輸出 UTF-8；Windows 預設會用系統的編碼，中文會變成亂碼
        "-Dfile.encoding=UTF-8",
        "-Dstdout.encoding=UTF-8",
        "-Dstderr.encoding=UTF-8",
        # 1.18.1 之前附的 log4j 會執行訊息裡的 ${jndi:…}（CVE-2021-44228）；地圖的內容不可信任，一律關閉
        "-Dlog4j2.formatMsgNoLookups=true",
        "-cp",
        os.pathsep.join([*classpath, str(jar)]),
        "net.minecraft.server.Main",
        "--nogui",
    ]


# ---------------------------------------------------------------- 執行伺服器

EULA = Path("server/eula.txt")
START_TIMEOUT = 300
STOP_TIMEOUT = 60
QUIET = 3  # 記錄檔這麼多秒沒有新內容，就當作載入完成

_LOG = re.compile(r"\[\d\d:\d\d:\d\d\] \[[^\]]*/(TRACE|DEBUG|INFO|WARN|ERROR|FATAL)\]: (.*)")
_PROPERTIES = {
    "level-name": "world",
    "server-ip": "127.0.0.1",
    "white-list": "true",  # 沒有人能加入
    "enforce-whitelist": "true",
    "online-mode": "false",  # 不連線到 Mojang
    "enable-command-block": "true",
    "function-permission-level": "2",
    "max-tick-time": "-1",
    "view-distance": "2",
    "simulation-distance": "2",
    "spawn-monsters": "false",
    "generate-structures": "false",
    "level-type": "minecraft\\:flat",  # 只影響還沒產生的區塊
    "generator-settings": '{"layers":[{"block":"minecraft:bedrock","height":1}],"biome":"minecraft:plains"}',
    "snooper-enabled": "false",
}


class ServerError(Exception):
    """伺服器無法啟動或中途停止；訊息直接顯示給使用者。"""


class EulaNotAccepted(ServerError):
    """使用者還沒有同意 Minecraft EULA。"""


@dataclass
class LogEntry:
    level: str
    message: str
    details: list[str] = field(default_factory=list)  # 後續的堆疊追蹤

    @property
    def text(self) -> str:
        return "\n".join([self.message, *self.details])


def require_eula(path: Path | None = None) -> Path:
    path = path or EULA
    accepted = path.is_file() and re.search(r"^\s*eula\s*=\s*true\s*$", path.read_text("utf-8"), re.M | re.I)
    if not accepted:
        raise EulaNotAccepted(
            f"啟動測試伺服器前，請先閱讀 Minecraft EULA（https://aka.ms/MinecraftEULA），"
            f"同意的話自行把 {path} 裡的 eula=false 改成 eula=true"
        )
    return path


class Server:
    """在 folder 裡執行伺服器，世界是 folder/world。用法：with Server(...) as server。"""

    def __init__(
        self,
        folder: Path,
        version: str,
        *,
        command: Callable[[str], list[str]] = server_command,
        eula: Path | None = None,
        properties: Mapping[str, str] | None = None,
    ) -> None:
        self.folder = folder
        self.entries: list[LogEntry] = []
        shutil.copyfile(require_eula(eula), folder / "eula.txt")
        settings = {**_PROPERTIES, "server-port": str(_free_port()), **(properties or {})}
        lines = [f"{key}={value}\n" for key, value in settings.items()]
        (folder / "server.properties").write_text("".join(lines), encoding="utf-8")
        self._command = command(version)
        self._lines: queue.Queue[str | None] = queue.Queue()  # None 代表輸出結束
        self._ended = False

    def __enter__(self) -> "Server":
        self._process = subprocess.Popen(
            self._command, cwd=self.folder,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        )  # fmt: skip
        threading.Thread(target=self._read, daemon=True).start()
        try:
            self.wait_for(r"^Done \(", START_TIMEOUT)
        except BaseException:
            self._kill()
            raise
        return self

    def __exit__(self, kind, error, trace) -> None:
        if kind is not None:
            self._kill()
            return
        try:
            self.send("stop")
            self._process.wait(STOP_TIMEOUT)
            while self._next(1):
                pass
        except (subprocess.TimeoutExpired, ServerError):
            pass
        finally:
            self._kill()

    def send(self, command: str) -> None:
        try:
            self._process.stdin.write(f"{command}\n".encode())
            self._process.stdin.flush()
        except OSError as error:
            raise ServerError(f"伺服器已經停止：{self._tail()}") from error

    def wait_for(self, pattern: str, timeout: float, *, since: int = 0) -> LogEntry:
        """等到記錄檔出現符合的訊息；since 之前的不算。"""
        deadline = time.monotonic() + timeout
        checked = since
        while True:
            for entry in self.entries[checked:]:
                checked += 1
                if re.search(pattern, entry.message):
                    return entry
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise ServerError(f"等了 {timeout:.0f} 秒沒有等到「{pattern}」：{self._tail()}")
            if not self._next(min(remaining, 1)) and self._ended:
                raise ServerError(f"伺服器提早結束（代碼 {self._process.wait(30)}）：{self._tail()}")

    def ask(self, command: str, pattern: str, timeout: float = 30) -> LogEntry:
        """送出指令並等待符合的回應。"""
        since = len(self.entries)
        self.send(command)
        return self.wait_for(pattern, timeout, since=since)

    def reload(self) -> None:
        """重新載入資料包，等到載入完成。"""
        # 遊戲沒有「重新載入完成」的訊息；載入進度是最後幾步之一，之後再等記錄檔安靜下來
        since = len(self.entries)
        self.send("reload")
        try:
            self.wait_for(r"^Loaded \d+ advancements", 120, since=since)
        except ServerError:
            if self._ended:
                raise
        while self._next(QUIET):
            pass

    def _read(self) -> None:
        for raw in self._process.stdout:
            self._lines.put(raw.decode("utf-8", "replace").rstrip("\r\n"))
        self._lines.put(None)

    def _next(self, timeout: float) -> bool:
        """讀進一行記錄；逾時或已經結束時回傳 False。"""
        if self._ended:
            return False
        try:
            line = self._lines.get(timeout=timeout)
        except queue.Empty:
            return False
        if line is None:
            self._ended = True
            return False
        if match := _LOG.match(line):
            self.entries.append(LogEntry(match[1], match[2]))
        elif self.entries:
            self.entries[-1].details.append(line)
        else:
            self.entries.append(LogEntry("INFO", line))
        return True

    def _kill(self) -> None:
        if self._process.poll() is None:
            self._process.kill()  # 只結束自己啟動的這一個
            self._process.wait(30)
        for stream in (self._process.stdin, self._process.stdout):
            try:
                stream.close()
            except (OSError, ValueError):
                pass

    def _tail(self) -> str:
        return " / ".join(entry.message for entry in self.entries[-3:]) or "沒有任何輸出"


def _free_port() -> int:
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]
