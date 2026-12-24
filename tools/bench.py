"""改程式前後的比對：輸出有沒有變、有沒有變慢。

    python tools/bench.py fingerprint --out before.json      走完全部流程，記下每個檔案與回答的雜湊
    python tools/bench.py compare before.json after.json     有任何不同就列出來，結束代碼是 1
    python tools/bench.py speed --out before-speed.json      量時間與閒置記憶體，取中位數

只透過命令列與 MCP（標準輸入輸出）操作，不匯入 anvill10n 裡的模組，所以改前改後用的是同一支。預設量這份原始碼；
--python 換成另一份原始碼的 .venv，--exe 換成打包好的元件。地圖都是自編的，每次產生的內容相同。
"""

import argparse
import hashlib
import json
import os
import random
import re
import shutil
import statistics
import subprocess
import sys
import time
import zipfile
import zlib
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from pathlib import Path
from unittest.mock import patch

REPO = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(REPO / "tests"))

from build_maps import IDS, build, nbt_bytes, region_bytes, zip_folder  # noqa: E402
from build_mods import fake as fake_mod  # noqa: E402
from build_mods import many, write  # noqa: E402

TIMES = 5
PAGE = 500  # 介面一次讀的筆數
IDLE = 30  # 和 real.test.ts 的 idleMemory 相同
COMMANDS = (
    "scan", "extract", "glossary", "translate", "export-table", "import-table", "build", "validate", "visual", "media",
    "export", "snapshots", "restore", "serve",
)  # fmt: skip
# 每次執行都不同：隨機的識別碼、建立的時間
VARYING = re.compile(r"l10n/progress\.json|snapshots/.*|.*/build\.json|\.(?:build\.)?lock")


# ---------------------------------------------------------------- 自編的地圖


@contextmanager
def fixed_time():
    """gzip 與 zip 會記下當時的時間；固定下來，每次產生的地圖才會相同。"""
    from_file = zipfile.ZipInfo.from_file

    def dated(*arguments, **options) -> zipfile.ZipInfo:
        info = from_file(*arguments, **options)
        info.date_time = (2024, 1, 1, 0, 0, 0)
        return info

    with patch("time.time", return_value=1_704_067_200), patch.object(zipfile.ZipInfo, "from_file", dated):
        yield


def many_texts(folder: Path) -> Path:
    """文字多：和 real.test.ts 的大地圖相同，兩萬多筆。"""
    world = build("snbt_1_21_8", folder / "world")
    for part in range(200):
        lines = [f'tellraw @a {{"text":"Traveler {part} reads page {line} of the old journal."}}' for line in range(100)]
        path = world / f"datapacks/extras/data/extras/function/page_{part}.mcfunction"
        path.write_text("\n".join(lines))
    return zip_folder(world, folder / "Many Texts.zip")


def many_chunks(folder: Path, regions: int = 8, damaged: bool = False) -> Path:
    """區塊多：每 10 個區塊有 1 個放了告示牌與箱子，其他只有方塊。damaged 時混入損壞的區塊。"""
    world = build("snbt_1_21_8", folder / "world")
    dice = random.Random(20261224)
    plain = [_blocks(dice) for _ in range(16)]
    packed = [zlib.compress(b"\x0a\x00\x00" + fields + b"\x00") for fields in plain]
    for region in range(regions):
        chunks = {}
        for index in range(1024):
            shape = index % len(plain)
            if damaged and index % 50 == 7:
                chunks[index] = zlib.compress(_damage(b"\x0a\x00\x00" + plain[shape] + b"\x00", index // 50))
            elif index % 10 == 3:
                chunks[index] = zlib.compress(b"\x0a\x00\x00" + plain[shape] + _entities(region, index) + b"\x00")
            else:
                chunks[index] = packed[shape]
        path = world / f"region/r.{region + 10}.0.mca"
        path.parent.mkdir(exist_ok=True)
        path.write_bytes(region_bytes(chunks))
    return world


def _fields(snbt: str) -> bytes:
    """compound 裡的欄位，去掉外層的開頭與結尾。"""
    return nbt_bytes(snbt)[3:-1]


def _blocks(dice: random.Random) -> bytes:
    """一個區塊的方塊、光照與高度；大小和壓縮率接近真實的區塊。"""
    sections = []
    for y in range(-4, 12):
        palette = ",".join(
            f'{{Name:"minecraft:{dice.choice(("oak", "stone", "dark_prismarine"))}_{number}",Properties:{{facing:"north",half:"lower"}}}}'
            for number in range(18)
        )
        rows = [dice.getrandbits(40) for _ in range(12)]
        data = ",".join(f"{rows[number // 9 % 12]}L" for number in range(342))
        light = ",".join(["0b" if y < 3 else "-1b"] * 2048)
        sections.append(
            f'{{Y:{y}b,block_states:{{palette:[{palette}],data:[L;{data}]}},'
            f'biomes:{{palette:["minecraft:plains"]}},SkyLight:[B;{light}],BlockLight:[B;{light}]}}'
        )
    heights = ",".join(["2486667849728L"] * 37)
    return _fields(
        f'{{DataVersion:4440,xPos:1,zPos:2,Status:"minecraft:full",Heightmaps:{{WORLD_SURFACE:[L;{heights}]}},sections:[{",".join(sections)}]}}'
    )


def _entities(region: int, index: int) -> bytes:
    chests = ",".join(f'{{id:"minecraft:chest",x:{x},y:64,z:8,Items:[]}}' for x in range(6))
    sign = (
        f'{{id:"minecraft:oak_sign",x:1,y:65,z:2,is_waxed:0b,front_text:{{messages:["Camp {region} post {index}","","",""],'
        f'color:"black",has_glowing_text:0b}},back_text:{{messages:["","","",""],color:"black",has_glowing_text:0b}}}}'
    )
    return _fields(f"{{block_entities:[{sign},{chests}]}}")


def _damage(data: bytes, way: int) -> bytes:
    """各種壞法：截斷、多餘的資料、未知的類型、名稱重複、負的長度、根標籤不對。"""
    repeated = _fields('{Status:"minecraft:full"}')
    return (
        data[: len(data) // 2],
        data + b"\x00\x01",
        data[:-1] + b"\x0d\x00\x01x\x00",
        data[:-1] + repeated + b"\x00",
        data[:-1] + b"\x09\x00\x04list\x08\xff\xff\xff\xff\x00",
        b"\x09" + data[1:],
    )[way % 6]


# ---------------------------------------------------------------- 操作元件


class Target:
    """要量的程式：原始碼或打包好的元件。"""

    def __init__(self, options: argparse.Namespace) -> None:
        self.exe = options.exe and options.exe.resolve()
        python = (options.python or Path(sys.executable)).absolute()  # 不能 resolve：.venv 的位置決定用哪一份原始碼
        self.command = [str(self.exe)] if self.exe else [str(python), "-X", "utf8", "-m", "anvill10n"]

    def run(self, folder: Path, *arguments: object, expected: int = 0) -> str:
        environment = os.environ | {"COLUMNS": "100", "PYTHONIOENCODING": "utf-8"}
        result = subprocess.run(
            [*self.command, *map(str, arguments)], cwd=folder, env=environment, stdin=subprocess.DEVNULL, capture_output=True
        )
        output = (result.stdout + result.stderr).decode("utf-8", "replace").replace("\r\n", "\n")
        if result.returncode != expected:
            raise SystemExit(f"{arguments[0]} 的結束代碼是 {result.returncode}：\n{output}")
        return output


class Server:
    """最小的 MCP 用戶端：一次一個請求，只計算來回的時間。"""

    def __init__(self, target: Target, mode: str, root: Path, *extra: str) -> None:
        root.mkdir(parents=True, exist_ok=True)
        self.process = subprocess.Popen(
            [*target.command, "serve", "--mode", mode, "--workspaces", str(root), *extra],
            cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
        )  # fmt: skip
        self.number = 0
        client = {"name": "bench", "version": "1"}
        self.about = self.request("initialize", protocolVersion="2025-06-18", capabilities={}, clientInfo=client)
        self._send({"method": "notifications/initialized"})

    def __enter__(self) -> "Server":
        return self

    def __exit__(self, *_) -> None:
        self.process.stdin.close()
        self.process.wait(60)

    def _send(self, message: dict) -> None:
        self.process.stdin.write(json.dumps({"jsonrpc": "2.0", **message}).encode() + b"\n")
        self.process.stdin.flush()

    def request(self, method: str, **params) -> dict:
        self.number += 1
        self._send({"id": self.number, "method": method, "params": params})
        while line := self.process.stdout.readline():
            answer = json.loads(line)
            if answer.get("id") == self.number:
                if "error" in answer:
                    raise SystemExit(f"{method} 失敗：{answer['error']}")
                return answer["result"]
        raise SystemExit(f"{method} 沒有回答，元件已經結束")

    def __call__(self, tool: str, **arguments) -> dict:
        result = self.request("tools/call", name=tool, arguments=arguments)
        if result.get("isError"):
            raise SystemExit(f"{tool} 失敗：{result['content'][0]['text']}")
        return result["structuredContent"]

    def job(self, tool: str, **arguments) -> tuple[dict, dict[str, float]]:
        """做完一個工作；回傳結果與每個階段的秒數。"""
        steps: dict[str, float] = {}
        since = time.perf_counter()
        name, message = self(tool, **arguments)["job"], None
        while True:
            status = self("job_status", job=name)
            now = time.perf_counter()
            if status["message"] != message and message is not None:
                steps[message], since = steps.get(message, 0) + now - since, now
            message = status["message"]
            if status["state"] != "running":
                break
            time.sleep(0.01)
        if status["state"] != "done":
            raise SystemExit(f"{tool} 失敗：{status}")
        return status["result"], steps

    def pages(self, tool: str, limit: int = PAGE) -> list[dict]:
        found: list[dict] = []
        while True:
            page = self(tool, offset=len(found), limit=limit)
            [items] = [value for value in page.values() if isinstance(value, list)]
            found += items
            if not items or len(found) >= page["total"]:
                return found


# ---------------------------------------------------------------- 指紋


def digest(value: object) -> str:
    data = value if isinstance(value, bytes) else json.dumps(value, ensure_ascii=False, sort_keys=True).encode("utf-8", "replace")
    return hashlib.sha256(data).hexdigest()[:20]


def _tree(folder: Path) -> dict[str, str]:
    names = {path.relative_to(folder).as_posix(): path for path in sorted(folder.rglob("*")) if path.is_file()}
    return {name: digest(path.read_bytes()) for name, path in names.items() if not VARYING.fullmatch(name)}


def _flow(target: Target, source: Path, root: Path) -> dict:
    """用指令從匯入做到還原，再用 MCP 讀一次；路徑都用相對的，結果才能比。"""
    root.mkdir(parents=True)
    outputs = {}

    def l10n(name: str, *arguments: object) -> None:
        output = target.run(root, *arguments)
        output = re.sub(r"[\d.]+ 秒", "N 秒", output).replace(str(source), "<來源>")
        outputs[name] = re.sub(r"\d{4}-\d\d-\d\d[T ]\d\d:\d\d(:\d\d)?(\+\d\d:\d\d)?", "<時間>", output)

    l10n("scan", "scan", source, "--name", "demo", "--workspaces", "work")
    l10n("extract", "extract", "work/demo")
    extracted = _tree(root / "work/demo/l10n")
    l10n("glossary", "glossary", "work/demo")
    l10n("translate", "translate", "work/demo", "--engine", "fake")
    l10n("lock", "glossary", "work/demo", "--lock")
    l10n("translate again", "translate", "work/demo", "--engine", "fake")
    l10n("build", "build", "work/demo")
    l10n("validate", "validate", "work/demo")
    l10n("visual", "visual", "work/demo", "--no-images")
    l10n("export", "export", "work/demo", "--out", "first")
    l10n("build part", "build", "work/demo", "--batches", "1", "2")
    l10n("export part", "export", "work/demo", "--out", "partial")
    l10n("snapshots", "snapshots", "work/demo")
    l10n("restore", "restore", "work/demo", "0001")
    l10n("export restored", "export", "work/demo", "--out", "restored")
    exports = {name: _tree(root / name) if (root / name).is_dir() else digest((root / name).read_bytes()) for name in ("first", "partial", "restored")}
    if exports["first"] != exports["restored"]:
        raise SystemExit(f"{source.name}：還原後和當時不同")

    with Server(target, "ui", root / "work") as ui:
        ui("select_workspace", name="demo")
        answers = {
            "list_workspaces": ui("list_workspaces"), "progress": ui("progress"), "lookup_names": ui("lookup_names"),
            "list_texts": ui.pages("list_texts"), "list_names": ui.pages("list_names"),
            "search": ui("list_texts", query="the", filter="translated", limit=50), "check": ui("check"),
        }  # fmt: skip
    return {
        "outputs": outputs, "extracted": extracted, "workspace": _tree(root / "work/demo"), "exports": exports,
        "answers": {name: digest(answer) for name, answer in answers.items()}, "texts": len(answers["list_texts"]),
    }  # fmt: skip


def fingerprint(target: Target, out: Path) -> dict:
    with fixed_time():
        maps = {map_id: build(map_id, out / "maps" / map_id) for map_id in IDS}
        maps["一千個區塊"] = many_chunks(out / "maps/chunks", regions=1, damaged=True)
        maps["文字多"] = many_texts(out / "maps/texts")
    with ThreadPoolExecutor(4) as pool:
        flows = pool.map(lambda name: _flow(target, maps[name], out / "flows" / name), maps)
        found: dict = {"maps": dict(zip(maps, flows))}
    for mode in ("ui", "agent"):
        with Server(target, mode, out / "tools" / mode) as server:
            tools = server.request("tools/list")["tools"]
            found[f"tools {mode}"] = {"instructions": server.about.get("instructions"), **{tool["name"]: tool for tool in tools}}
    if not target.exe:  # 打包後說明裡的程式名稱不同
        found["help"] = {"": target.run(out, "--help")} | {name: target.run(out, name, "--help") for name in COMMANDS}
    return found


def _flat(value: object, path: str = "") -> dict[str, object]:
    if isinstance(value, dict):
        return {key: leaf for name, child in value.items() for key, leaf in _flat(child, f"{path} › {name}" if path else name).items()}
    return {path: value}


def compare(before: Path, after: Path) -> int:
    one, other = (json.loads(path.read_text(encoding="utf-8")) for path in (before, after))
    if "help" not in other or "help" not in one:
        one.pop("help", None), other.pop("help", None)
    one, other = _flat(one), _flat(other)
    different = [name for name in sorted({*one, *other}) if one.get(name, ...) != other.get(name, ...)]
    for name in different[:40]:
        print(f"不同：{name}\n  {str(one.get(name, '（沒有）'))[:300]!r}\n  {str(other.get(name, '（沒有）'))[:300]!r}")
    print(f"比對 {len({*one, *other})} 項，{f'{len(different)} 項不同' if different else '完全相同'}")
    return bool(different)


# ---------------------------------------------------------------- 時間與記憶體


def speed(target: Target, out: Path, only: str | None) -> dict:
    taken: dict[str, list[float]] = {}

    def add(name: str, seconds: float) -> None:
        taken.setdefault(name, []).append(seconds)

    def timed(name: str, action) -> None:
        since = time.perf_counter()
        action()
        add(name, time.perf_counter() - since)

    def imported(server: Server, label: str, source: Path) -> None:
        _, steps = server.job("import_map", path=str(source), name="demo")
        server("select_workspace", name="demo")
        for step, seconds in steps.items():
            add(f"{label}：匯入，{step}", seconds)
        add(f"{label}：匯入", sum(steps.values()))

    def made(server: Server, label: str, root: Path) -> None:
        for tool, options in (("build", {}), ("export", {"path": str(root / "out")})):
            _, steps = server.job(tool, **options)
            add(f"{label}：{'建立' if tool == 'build' else '匯出'}", sum(steps.values()))

    def rounds(label: str, make):
        if only and only not in label:
            return
        source = make(out / "maps" / label)
        for number in range(TIMES + 1):  # 第一次讓作業系統把檔案放進快取，不計
            root = out / label / str(number)
            kept = {name: list(values) for name, values in taken.items()}
            yield root, source
            if number == 0:
                taken.clear(), taken.update(kept)
            shutil.rmtree(root, onexc=_writable)
            print(f"  {label} {number}/{TIMES}", file=sys.stderr, flush=True)

    memory = None
    for root, source in rounds("小", lambda folder: build("snbt_1_21_8", folder)):
        since = time.perf_counter()
        with Server(target, "ui", root / "work") as ui:
            ui.request("tools/list")
            add("小：啟動", time.perf_counter() - since)
            imported(ui, "小", source)
            made(ui, "小", root)
    for root, source in rounds("文字多", many_texts):
        with Server(target, "ui", root / "work") as ui:
            imported(ui, "文字多", source)
            timed("文字多：讀完全部文字", lambda: ui.pages("list_texts"))
            for _ in range(5):
                timed("文字多：progress", lambda: ui("progress"))
            if root.name == str(TIMES):
                time.sleep(IDLE)
                memory = _private(ui.process.pid)
            made(ui, "文字多", root)
    for root, source in rounds("區塊多", many_chunks):
        with Server(target, "ui", root / "work") as ui:
            imported(ui, "區塊多", source)
    for root, source in rounds("模組", lambda folder: write(folder / "mods", **many(185, 135))):
        with Server(target, "ui", root / "work", "--kind", "mods") as ui, Server(target, "agent", root / "work", "--kind", "mods") as agent:
            _mods(ui, agent, source, root, add, timed)
    result = {name: round(statistics.median(values), 4) for name, values in taken.items()}
    for name, seconds in result.items():
        print(f"{name:<24}{seconds * 1000:>10,.0f} ms（{min(taken[name]) * 1000:,.0f}～{max(taken[name]) * 1000:,.0f}）")
    if memory:
        print(f"文字多：閒置記憶體 {memory:.0f} MB")
        result["文字多：閒置記憶體 MB"] = memory
    return result


def _mods(ui: "Server", agent: "Server", source: Path, root: Path, add, timed) -> None:
    """25,000 筆模組文字（計畫 P4-U5 的 7.7）。"""

    def job(name: str, tool: str, **options) -> dict:
        result, steps = ui.job(tool, **options)
        add(f"模組：{name}", sum(steps.values()))
        return result

    (source / "mod000.jar").write_bytes(many(1, 135)["mod000"])  # 上一輪改過
    name = job("讀取並建立專案", "import_mods", paths=[str(source)], version="1.21.1")["workspace"]
    ui("select_workspace", name=name)
    timed("模組：看會有幾批", lambda: ui("choose_mods", all=True, preview=True))
    timed("模組：全部勾選", lambda: ui("choose_mods", all=True))
    ui("skip_terms")
    timed("模組：讀完清單", lambda: ui.pages("list_texts"))
    for _ in range(3):
        batch = {}
        timed("模組：取一批", lambda: batch.update(agent("next_batch", max_items=100)))
        answers = [{"id": item["id"], "text": fake_mod(item["text"])} for item in batch["items"]]
        timed("模組：交回一批", lambda: agent("submit_translations", batch=batch["batch"], translations=answers))
        timed("模組：progress", lambda: ui("progress"))
    (source / "mod000.jar").write_bytes(many(1, 136)["mod000"])
    job("重新讀取", "reload_mods")
    job("建立資源包", "build_pack", path=str(root / "out.zip"))


def _private(pid: int) -> float:
    """程序與它的子程序的私人工作集，單位 MB；.venv 的 python.exe 會再啟動真正的 Python。"""
    script = (
        f"$all = Get-CimInstance Win32_Process; $ids = @({pid}); for ($i = 0; $i -lt $ids.Count; $i++) "
        "{ $all | Where-Object ParentProcessId -eq $ids[$i] | ForEach-Object { $ids += $_.ProcessId } }; "
        "Get-CimInstance Win32_PerfRawData_PerfProc_Process | Where-Object { $ids -contains $_.IDProcess } | "
        "ForEach-Object { $_.WorkingSetPrivate }"
    )
    output = subprocess.run(["powershell.exe", "-NoProfile", "-Command", script], capture_output=True, text=True, check=True).stdout
    return round(sum(map(int, output.split())) / 1e6, 1)


def _writable(remove, path: str, _error) -> None:
    os.chmod(path, 0o666)  # 工作區的原圖是唯讀的
    remove(path)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    for name in ("fingerprint", "speed"):
        command = commands.add_parser(name)
        command.add_argument("--out", type=Path, required=True, help="結果的 JSON 檔")
        command.add_argument("--work", type=Path, default=REPO / "cache/bench", help="中間檔；預設是 %(default)s")
        command.add_argument("--python", type=Path, help="另一份原始碼的 .venv/Scripts/python.exe")
        command.add_argument("--exe", type=Path, help="打包好的元件")
        if name == "speed":
            command.add_argument("--only", choices=["小", "文字多", "區塊多", "模組"])
    command = commands.add_parser("compare")
    command.add_argument("before", type=Path)
    command.add_argument("after", type=Path)
    options = parser.parse_args()
    if options.command == "compare":
        return compare(options.before, options.after)
    out = options.work.resolve() / f"{options.command}-{os.getpid()}"
    out.mkdir(parents=True)
    try:
        target = Target(options)
        found = fingerprint(target, out) if options.command == "fingerprint" else speed(target, out, options.only)
    finally:
        shutil.rmtree(out, onexc=_writable)
    options.out.parent.mkdir(parents=True, exist_ok=True)
    options.out.write_text(json.dumps(found, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
