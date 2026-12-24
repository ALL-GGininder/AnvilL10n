"""A4 的〔機〕驗收：打包好的元件在隔離環境跑完全部流程，結果要和原始碼執行逐檔相同。

隔離環境：PATH 只有系統資料夾（找不到 Git 和 Python）、沒有 Python 相關變數、元件和地圖都放在含
中文與空白的路徑，並確認執行檔載入的程式庫只來自元件資料夾或 Windows。
"""

import ctypes
import hashlib
import json
import os
import re
import shutil
import statistics
import subprocess
import sys
import time
import zipfile
from collections.abc import Callable
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import package
from agents import Session, fake, run, separate, work
from build_maps import IDS, build
from build_mods import fake as fake_mod
from build_mods import jar
from build_mods import pack as build_modpack
from mcp import StdioServerParameters
from openpyxl import load_workbook
from test_media import picture, png

# 上限：依 2026-12-23 的實測訂，見 docs/acceptance/P3/A4.md
MAX_ZIP = 30_000_000
MAX_FOLDER = 75_000_000
MAX_COLD = 6  # 秒；剛解開，或檔案不在記憶體時的第一次啟動，取最長的一次
MAX_WARM = 3  # 秒；中位數

PERSON = "001，由人決定"  # 用表格改的那一句
# 每次執行都不同的欄位：快照的時間、工作區的識別碼
_VARIES = {re.compile(r"(.+/)?snapshots/\d+\.json"): "time", re.compile(r"(.+/)?l10n/progress\.json"): "id"}


def bundle(out: Path) -> bool:
    """做兩次，確認結果相同，並量大小。"""
    folder = package.build(out / "dist", out / "work")
    first = package.pack(folder)
    again = package.pack(package.build(out / "again", out / "work"))
    same = first.read_bytes() == again.read_bytes()
    shutil.rmtree(out / "again")
    files, size = package.total(folder)
    print(f"下載 {first.stat().st_size:,} 位元組（上限 {MAX_ZIP:,}），解開 {size:,} 位元組（上限 {MAX_FOLDER:,}），{files} 個檔案")
    print(f"再做一次{'逐位元組相同' if same else '不同'}；沒有本機路徑，檔案來源檢查過；{len(package.missing_licenses(folder))} 個程式庫的授權文字待補")
    return same and first.stat().st_size <= MAX_ZIP and size <= MAX_FOLDER


def unpack(out: Path, name: str) -> Path:
    """像主程式一樣解開並逐檔核對；回傳執行檔。"""
    [archive] = (out / "dist").glob("*.zip")
    folder = out / name
    with zipfile.ZipFile(archive) as file:
        file.extractall(folder)
    manifest = json.loads((folder / package.MANIFEST).read_text(encoding="utf-8"))
    found = {name: digest for name, digest in tree(folder).items() if name != package.MANIFEST}
    assert found == manifest["files"], "解開後的檔案和 component.json 不同"
    return folder / manifest["entry"]


def tree(folder: Path) -> dict[str, str]:
    """相對路徑 → SHA-256；zip 直接比整個檔案。"""
    long = Path(f"\\\\?\\{folder}")
    return {
        path.relative_to(long).as_posix(): hashlib.sha256(path.read_bytes()).hexdigest()
        for path in sorted(long.rglob("*")) if path.is_file()
    }  # fmt: skip


def differences(one: Path, other: Path) -> list[str]:
    first, second = tree(one), tree(other)
    return [
        name for name in sorted(first.keys() | second.keys())
        if first.get(name) != second.get(name) and not _same_content(name, one / name, other / name)
    ]  # fmt: skip


def _same_content(name: str, *paths: Path) -> bool:
    """除了 _VARIES 的那個欄位，內容是否相同。"""
    fields = [field for pattern, field in _VARIES.items() if pattern.fullmatch(name)]
    if not fields or not all(path.is_file() for path in paths):
        return False
    one, other = (json.loads(path.read_bytes()) for path in paths)
    return one.pop(fields[0]) and other.pop(fields[0]) and one == other


# ---------------------------------------------------------------- 全部流程


def flows(out: Path, real: Path | None) -> bool:
    """real 是真實地圖的 zip；只印出數字。"""
    program = unpack(out, "隔離 環境/地圖翻譯 元件")
    environment = package.system_only()
    missing = [name for name in ("git", "python", "py") if shutil.which(name, path=environment["PATH"])]
    python = sorted(name for name in environment if name.upper().startswith("PYTHON"))
    print(f"PATH 有 {environment['PATH'].count(os.pathsep) + 1} 個系統資料夾；找得到的 Git 或 Python：{missing or '沒有'}；Python 變數：{python or '沒有'}")
    maps = [build(map_id, out / "maps" / map_id) for map_id in IDS]
    pictured = IDS.index("snbt_1_21_8")
    with zipfile.ZipFile(maps[pictured] / "resources.zip", "a") as pack:
        pack.writestr("assets/quest/textures/gui/poster.png", png(picture("KEEP OUT\nDANGER HERE", size=(256, 128))))
    maps += [real] if real else []

    def compare(number: int) -> bool:
        roots = [out / "原始碼 執行" / f"地圖 {number}", program.parents[1] / f"地圖 {number}"]
        seconds = []
        for root, command, env in zip(roots, ([sys.executable, "-X", "utf8", "-m", "anvill10n"], [program]), (None, environment)):
            root.mkdir(parents=True)
            started = time.perf_counter()
            _commands(command, env, maps[number], root, number == pictured)
            seconds.append(time.perf_counter() - started)
        different = differences(*roots)
        restored = differences(roots[1] / "first", roots[1] / "restored")
        count = len(tree(roots[1]))
        print(
            f"指令，第 {number + 1} 張地圖：{count} 個檔案，和原始碼執行{f'有 {len(different)} 個不同' if different else '逐檔相同'}，"
            f"還原後和當時{'不同' if restored else '逐檔相同'}；同時跑 4 張，原始碼 {seconds[0]:.0f} 秒，元件 {seconds[1]:.0f} 秒", flush=True,
        )  # fmt: skip
        if number < len(IDS):
            print("".join(f"  不同：{name}\n" for name in different[:10]), end="")
        return not different and not restored

    with ThreadPoolExecutor(4) as pool:
        same = list(pool.map(compare, range(len(maps))))
    # 兩個都要做完，才看得到全部的結果
    return all([*same, _served(program, environment, maps[pictured], out), _mods_served(program, environment, out)])


def _commands(command: list, environment: dict | None, source: Path, root: Path, pictured: bool) -> None:
    """用指令從匯入做到還原；pictured 時也重畫圖片。在 root 執行，路徑都用相對的，兩邊的結果才能直接比。"""

    def l10n(*arguments: object) -> None:
        result = subprocess.run([*command, *arguments], cwd=root, env=environment, stdin=subprocess.DEVNULL, capture_output=True)
        (root.parent / f"{root.name}.log").open("ab").write(result.stdout + result.stderr)
        if result.returncode:
            raise RuntimeError(f"{arguments[0]} 失敗（結束代碼 {result.returncode}），記錄在 {root.parent}")

    l10n("scan", source, "--name", "demo", "--workspaces", ".")
    l10n("extract", "demo")
    l10n("glossary", "demo")
    l10n("translate", "demo", "--engine", "fake")
    l10n("glossary", "demo", "--lock")
    l10n("export-table", "demo", "table.xlsx")
    edit_table(root / "table.xlsx")
    l10n("import-table", "demo", "table.xlsx", "--apply")
    if PERSON not in (root / "demo/l10n/strings.jsonl").read_text(encoding="utf-8"):
        raise RuntimeError("表格改的那一句沒有套用")
    (root / "table.xlsx").unlink()  # 存檔時間不同；內容已經匯入
    if pictured:
        l10n("visual", "demo")
        l10n("media", "demo", "prepare")
        l10n("media", "demo", "translate", "--engine", "fake")
        l10n("media", "demo", "render")
        [item] = json.loads((root / "demo/l10n/media/pictures.json").read_text(encoding="utf-8"))
        l10n("media", "demo", "approve", item["id"])
    else:
        l10n("visual", "demo", "--no-images")
    l10n("build", "demo")
    l10n("validate", "demo")
    l10n("export", "demo", "--out", "first")
    l10n("build", "demo", "--batches", "1", "2")
    l10n("export", "demo", "--out", "partial")
    l10n("snapshots", "demo")
    l10n("restore", "demo", "0001")
    l10n("export", "demo", "--out", "restored")


def edit_table(path: Path) -> None:
    """改第一句沒有標記的文字。"""
    book = load_workbook(path)
    for row in book["其他文字"].iter_rows(min_row=2):
        if not re.search(r"[<%§$\n]", row[2].value or ""):
            row[3].value = PERSON
            break
    book.save(path)


# ---------------------------------------------------------------- MCP


def _served(program: Path, environment: dict[str, str], source: Path, out: Path) -> bool:
    """介面和 Agent 兩個程序同時使用同一個工作區，從匯入做到還原。"""
    answers, roots = [], []
    for label, packaged in (("原始碼", False), ("元件", True)):
        root = out / "隔離 環境" / f"介面 {label}"
        (root / "工作區").mkdir(parents=True)
        roots.append(root)

        def server(mode: str) -> StdioServerParameters:
            if not packaged:
                return separate(mode, root / "工作區")
            arguments = ["serve", "--mode", mode, "--workspaces", str(root / "工作區")]
            return StdioServerParameters(command=str(program), args=arguments, env=environment, cwd=str(root))

        loaded: list[str] = []

        async def scenario(ui: Session, agent: Session) -> list:
            return await _use(ui, agent, source, root, lambda: loaded.extend(libraries(program)))

        answers.append(run(scenario, server("ui"), server("agent")))
    different = differences(*roots)
    same = answers[0] == answers[1]
    print(f"MCP：{len(answers[1])} 個回答{'都' if same else '沒有都'}和原始碼執行相同；{len(tree(roots[1]))} 個檔案，{f'有 {len(different)} 個不同' if different else '逐檔相同'}")
    for one, other in zip(*answers):
        if one != other:
            print(f"  不同：{str(one)[:200]}\n        {str(other)[:200]}")
    print("".join(f"  不同：{name}\n" for name in different[:10]), end="")

    windows = Path(os.environ["SystemRoot"])
    inside = [path for path in loaded if Path(path).is_relative_to(program.parent)]
    outside = sorted({path for path in loaded if not Path(path).is_relative_to(program.parent) and not Path(path).is_relative_to(windows)})
    print(f"載入的程式庫：元件資料夾 {len(set(inside))} 個，Windows {len(set(loaded)) - len(set(inside)) - len(outside)} 個，其他地方 {len(outside)} 個")
    print("".join(f"  {path}\n" for path in outside), end="")
    restored = tree(roots[1] / "first") == tree(roots[1] / "restored")
    print(f"還原後{'和當時逐檔相同' if restored else '和當時不同'}")
    return same and not different and restored and bool(inside) and not outside


async def _use(ui: Session, agent: Session, source: Path, root: Path, look: Callable[[], None]) -> list:
    """每一步的回答；時間與識別碼之類每次不同的拿掉。"""
    seen: list = []

    async def done(tool: str, **arguments) -> dict:
        answer = await ui.result(tool, **arguments)
        seen.append(json.loads(re.sub(r'"seconds": [\d.]+', '"seconds": 0', json.dumps(answer | {"path": ""}))))
        return answer

    async def ask(call: Session, tool: str, **arguments) -> dict:
        answer = await call(tool, **arguments)
        seen.append(answer)
        return answer

    seen.append([await call("component_info") for call in (ui, agent)])
    await done("import_map", path=str(source), name="demo")
    seen.append(await agent.error("next_batch"))  # 還沒有選地圖
    await ask(ui, "select_workspace", name="demo")
    await ask(ui, "list_workspaces")
    seen.append((await ui.job("import_map", path=str(source), name="demo"))["code"])  # 同名的已經存在
    seen.append((await work(agent))["stage"])
    await ask(ui, "list_names")
    await ask(ui, "confirm_names", all=True)
    seen.append((await work(agent, lambda items: [fake(item) for item in items], max_items=20))["stage"])
    table = str(root / "表格.xlsx")
    await ask(ui, "export_table", path=table)
    edit_table(Path(table))
    await ask(ui, "import_table", path=table, apply=True)
    Path(table).unlink()
    await ask(ui, "progress")
    await done("build")
    await ask(ui, "check")
    await done("export", path=str(root / "first"))
    [item] = (await ask(ui, "list_texts", query=PERSON))["items"][:1]
    await ask(ui, "edit_text", id=item["id"], translation="又改了一次", base_version=item["version"], workspace="demo")
    await done("build")
    await done("export", path=str(root / "second"))
    snapshots = (await ui("list_snapshots"))["snapshots"]
    seen.append(len(snapshots))
    await done("restore", id=snapshots[-1]["id"], workspace="demo")
    await done("export", path=str(root / "restored"))
    await ask(agent, "progress")
    look()
    return seen


def _mods_served(program: Path, environment: dict[str, str], out: Path) -> bool:
    """模組翻譯：同樣的模組，原始碼和元件各做一次，回答、專案與資源包都要相同。"""
    answers, roots = [], []
    for label, packaged in (("原始碼", False), ("元件", True)):
        root = out / "隔離 環境" / f"模組 {label}"
        (root / "專案").mkdir(parents=True)
        roots.append(root)
        # 專案會記下模組的位置與修改時間，所以兩邊要相同
        source = out / "隔離 環境" / "模組 來源"
        shutil.rmtree(source, ignore_errors=True)
        build_modpack(source)
        for path in source.rglob("*.jar"):
            os.utime(path, (FIXED, FIXED))

        def server(mode: str) -> StdioServerParameters:
            if not packaged:
                return separate(mode, root / "專案", "--kind", "mods")
            arguments = ["serve", "--mode", mode, "--workspaces", str(root / "專案"), "--kind", "mods"]
            return StdioServerParameters(command=str(program), args=arguments, env=environment, cwd=str(root))

        async def scenario(ui: Session, agent: Session) -> list:
            return await _use_mods(ui, agent, source, root)

        answers.append(run(scenario, server("ui"), server("agent")))
    different = differences(*roots)
    same = answers[0] == answers[1]
    print(f"模組：{len(answers[1])} 個回答{'都' if same else '沒有都'}和原始碼執行相同；{len(tree(roots[1]))} 個檔案，{f'有 {len(different)} 個不同' if different else '逐檔相同'}")
    print("".join(f"  不同：{name}\n" for name in different[:10]), end="")
    return same and not different


FIXED = 1_700_000_000  # 自編模組的修改時間


async def _use_mods(ui: Session, agent: Session, source: Path, root: Path) -> list:
    seen: list = []

    def keep(answer: dict) -> dict:
        seen.append(answer | {"path": "", "batch": ""})
        return answer

    async def translate() -> None:
        while (batch := keep(await agent("next_batch", max_items=100)))["items"]:
            translations = [{"id": item["id"], "text": fake_mod(item["text"])} for item in batch["items"]]
            keep(await agent("submit_translations", batch=batch["batch"], translations=translations))

    paths = [str(source)]
    version = keep(await ui.result("inspect_mods", paths=paths))["versions"][0]
    name = keep(await ui.result("import_mods", paths=paths, version=version))["workspace"]
    await ui("select_workspace", name=name)
    keep(await ui("choose_mods", all=True))
    await translate()
    keep(await ui("confirm_names", all=True))
    await translate()
    keep(await ui("list_mods"))
    keep(await ui.result("build_pack", path=str(root / "第一次.zip")))
    extra = source / "mods/extra.jar"
    extra.write_bytes(jar("extra", {"item.extra.rope": "Extra Rope"}))
    os.utime(extra, (FIXED, FIXED))
    keep(await ui.result("reload_mods"))
    keep(await ui("choose_mods", all=True, include_same=True))
    keep(await ui("skip_terms"))
    await translate()
    keep(await ui.result("build_pack", path=str(root / "第二次.zip")))
    keep(await ui("progress"))
    return seen


def libraries(program: Path) -> list[str]:
    """正在執行的元件載入的所有檔案。"""
    import win32api
    import win32con
    import win32process

    found = []
    for number in win32process.EnumProcesses():
        try:
            process = win32api.OpenProcess(win32con.PROCESS_QUERY_INFORMATION | win32con.PROCESS_VM_READ, False, number)
        except win32api.error:
            continue  # 別人的程序
        try:
            modules = [win32process.GetModuleFileNameEx(process, module) for module in win32process.EnumProcessModulesEx(process, 3)]
        except win32api.error:
            continue
        finally:
            process.Close()
        if modules and Path(modules[0]) == program:
            found += modules
    return found


# ---------------------------------------------------------------- 啟動時間


def startup(out: Path) -> bool:
    """從啟動程序到回答 component_info 的時間，也就是主程式要等多久。"""
    environment = package.system_only()
    unpacked, cold = [], []
    for number in range(3):
        # 執行過的程式會留在記憶體，清不掉；所以要從沒執行過的那一份開始量
        program = unpack(out, f"啟動/冷 {number + 1}")
        drop_cache(program.parent)
        cold.append(_answer(program, program.parents[1], environment))
        program = unpack(out, f"啟動/第 {number + 1} 份")
        root = program.parents[1]
        unpacked.append(_answer(program, root, environment))  # 剛解開，內容還在記憶體；防毒第一次看到這些檔案
    warm = [_answer(program, root, environment) for _ in range(10)]
    source = [_answer(None, root, environment) for _ in range(5)]
    for label, times in (("剛解開後第一次", unpacked), ("從磁碟讀取的第一次", cold), ("熱", warm), ("原始碼執行（熱）", source)):
        print(f"{label}：中位數 {statistics.median(times):.2f} 秒，最長 {max(times):.2f} 秒（{len(times)} 次）")
    print(f"上限：冷 {MAX_COLD} 秒，熱 {MAX_WARM} 秒")
    return max(unpacked + cold) <= MAX_COLD and statistics.median(warm) <= MAX_WARM


def _answer(program: Path | None, root: Path, environment: dict[str, str]) -> float:
    if program:
        arguments = ["serve", "--mode", "ui", "--workspaces", str(root)]
        server = StdioServerParameters(command=str(program), args=arguments, env=environment, cwd=str(root))
    else:
        server = separate("ui", root)

    async def scenario(call: Session) -> float:
        info = await call("component_info")
        assert info["protocol"] == 1
        if program:  # 執行檔自己說的版本要和 component.json 相同
            manifest = json.loads((program.parent / package.MANIFEST).read_text(encoding="utf-8"))
            assert {key: info[key] for key in ("name", "version", "protocol")} == {key: manifest[key] for key in ("name", "version", "protocol")}
        return time.perf_counter() - started

    started = time.perf_counter()
    return run(scenario, server)


def drop_cache(folder: Path) -> None:
    """先寫回磁碟，再用不經過快取的方式開啟檔案，Windows 會丟掉它在記憶體裡的內容；不需要管理員權限。"""
    create = ctypes.windll.kernel32.CreateFileW
    create.restype = ctypes.c_void_p
    for path in folder.rglob("*"):
        if path.is_file():
            with path.open("r+b") as file:
                os.fsync(file.fileno())
            handle = create(str(path), 0x80000000, 1, None, 3, 0x20000000, None)  # 讀取、共用讀取、FILE_FLAG_NO_BUFFERING
            if handle != ctypes.c_void_p(-1).value:
                ctypes.windll.kernel32.CloseHandle(ctypes.c_void_p(handle))


