"""模擬 Minecraft 伺服器的記錄檔與指令，供離線測試。

函式裡有一行含有 BROKEN 或缺少右括號，就像遊戲一樣回報整個函式載入失敗。
"""

import re
import sys
import zipfile
from pathlib import Path


def log(level: str, message: str, thread: str = "Server thread") -> None:
    print(f"[12:34:56] [{thread}/{level}]: {message}", flush=True)


def functions():
    for pack in sorted(Path("world/datapacks").iterdir()):
        if pack.is_dir():
            files = {p.relative_to(pack).as_posix(): p.read_bytes() for p in pack.rglob("*") if p.is_file()}
        else:
            with zipfile.ZipFile(pack) as file:
                files = {name: file.read(name) for name in file.namelist() if not name.endswith("/")}
        for name, data in files.items():
            if match := re.fullmatch(r"data/([^/]+)/functions?/(.+)\.mcfunction", name):
                yield f"{match[1]}:{match[2]}", data.decode("utf-8")


def load() -> None:
    for name, text in functions():
        for number, line in enumerate(re.split(r"\r\n|\n", text), 1):
            if "BROKEN" in line or line.count("{") > line.count("}") and not line.endswith("\\"):
                log("ERROR", f"Failed to load function {name}", "Worker-Main-7")
                print("java.util.concurrent.CompletionException: java.lang.IllegalArgumentException: "
                      f"Whilst parsing command on line {number}: Expected '}}' at position 9: ...{line[-9:]}<--[HERE]")
                print("\tat java.base/java.util.concurrent.CompletableFuture.run(Unknown Source) ~[?:?]", flush=True)
                break
    log("INFO", "Loaded 1290 recipes")
    log("INFO", "Loaded 1399 advancements")


mode = sys.argv[1]
Path("world/touched.txt").write_text("the server writes into its copy")
if mode == "crash":
    log("ERROR", "Failed to start the minecraft server")
    sys.exit(1)
log("INFO", "Starting minecraft server version 1.21.8")
log("WARN", f"Can't keep up! Is the server overloaded? Running {len(sys.argv)}ms behind")
load()
if mode != "hang":
    log("INFO", 'Done (3.210s)! For help, type "help"')
for command in sys.stdin:
    command = command.strip()
    if command == "reload":
        load()
    elif command == "stop":
        log("INFO", "Stopping server")
        break
    elif command == "die":
        sys.exit(3)
    else:
        log("INFO", f"Ran {command}")
