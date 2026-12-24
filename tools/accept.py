"""元件的〔機〕驗收：量時間、試包、用真正的 AI 助理翻一次。

    python tools/accept.py A1 --workspace <真實地圖的工作區>      依序執行全部
    python tools/accept.py A1 speed --workspace <…>
    python tools/accept.py A1 package --workspace <…>
    python tools/accept.py A1 agent
    python tools/accept.py A2 --workspace <…>                    重建的時間，以及還原後是否逐檔相同
    python tools/accept.py A3 excel [--workspace <…>]             用本機的 Excel 開啟、修改、存檔表格
    python tools/accept.py A4 [--workspace <…>]                   打包，在隔離環境跑完全部流程，量大小與啟動時間

暫存檔放在 cache/accept（不進 repo），可以用 --out 換位置。只輸出數字，不輸出地圖的文字。指定的工作區只讀取，會先複製到 --out。agent 只用測試裡自編的
地圖，因為內容會送給模型。
"""

import argparse
import json
import os
import shutil
import subprocess
import sys
import time
from contextlib import contextmanager
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(REPO / "tests"))

import isolated  # noqa: E402
import package as packaging  # noqa: E402
from agents import fake, run, select, separate, work  # noqa: E402
from build_maps import IDS, build  # noqa: E402

from anvill10n import workspace as workspaces  # noqa: E402
from anvill10n.build import restore, snapshots  # noqa: E402
from anvill10n.build import build as rebuild  # noqa: E402
from anvill10n.common.errors import WorkspaceError  # noqa: E402
from anvill10n.common.files import remove_tree  # noqa: E402
from anvill10n.extract import GRAPH, extract  # noqa: E402
from anvill10n.translate import translate  # noqa: E402
from anvill10n.translate.engines import FakeEngine  # noqa: E402
from anvill10n.translate.guardrail import normalize  # noqa: E402
from anvill10n.translate.names import dumps  # noqa: E402
from anvill10n.translate.progress import Progress  # noqa: E402
from anvill10n.translate.table import export_table, import_table  # noqa: E402
from anvill10n.workspace import records  # noqa: E402
from anvill10n.workspace.layout import ORIGINAL  # noqa: E402
from anvill10n.workspace.manifest import original_hashes  # noqa: E402
from anvill10n.workspace.records import NAME_KINDS  # noqa: E402

MAX_SECONDS = 3  # 每次提交的上限
MAX_ANSWER = 45  # 任何工具的回應時間上限
MAX_BUILD = 40  # 重建一次的上限
MODEL = "haiku"
OUT = REPO / "cache/accept"


def fresh(folder: Path) -> Path:
    remove_tree(folder)
    folder.mkdir(parents=True)
    return folder


def copied(source: Path, target: Path) -> Path:
    """複製工作區；舊版的配置（原圖直接放在 map/）改成目前的，譯文保留。"""
    shutil.copytree(source, target, ignore=shutil.ignore_patterns(".git", ".lock", ".build.lock"))
    path = target / workspaces.MANIFEST
    manifest = json.loads(path.read_text(encoding="utf-8"))
    if manifest["format"] < workspaces.FORMAT:
        (target / ORIGINAL).mkdir()
        for name in ("map", "outer", "packs"):
            if (target / name).exists():
                (target / name).rename(target / ORIGINAL / name)
        path.write_text(json.dumps({**manifest, "format": workspaces.FORMAT}), encoding="utf-8")
        extract(target)  # 會核對原圖，寫過譯文的舊工作區不能用
    return target


# ---------------------------------------------------------------- 提交的時間


def speed(arguments: argparse.Namespace) -> bool:
    root = fresh(arguments.out / "speed")
    copied(arguments.workspace, root / "demo")
    select(root)
    pending = Progress(root / "demo").pending
    times = {"next_batch": [], "submit_translations": []}
    sizes, submitted = [], []

    async def timed(call, tool, **options):
        started = time.perf_counter()
        answer = await call(tool, **options)
        times.setdefault(tool, []).append(time.perf_counter() - started)
        return answer

    async def scenario(person, helper):
        while True:
            batch = await timed(helper, "next_batch", max_items=40)
            if batch["stage"] == "waiting_for_person":
                await timed(person, "confirm_names", all=True)
                continue
            if not batch["items"]:
                break
            sizes.append(len(dumps(batch)))
            answer = await timed(
                helper, "submit_translations", batch=batch["batch"], translations=[fake(item) for item in batch["items"]]
            )
            submitted.append((len(batch["items"]), len(answer["accepted"])))
        for tool in ("list_workspaces", "progress", "list_texts", "list_names", "check"):
            await timed(person, tool)
        started = time.perf_counter()
        built = await person.result("build")
        times["build"] = [time.perf_counter() - started]
        return (await person("progress"))["counts"], built

    counts, built = run(scenario, separate("ui", root), separate("agent", root))
    submits = times["submit_translations"]
    print(f"待翻 {pending} 筆，取批 {len(sizes)} 次，交出 {sum(n for n, _ in submitted)} 筆，接受 {sum(n for _, n in submitted)} 筆")
    print(f"每次提交：第一次 {submits[0]:.2f} 秒，最長 {max(submits):.2f} 秒，平均 {sum(submits) / len(submits):.2f} 秒")
    print(f"每批最多 {max(sizes)} 字元")
    for tool, values in times.items():
        print(f"  {tool}：{len(values)} 次，最長 {max(values):.2f} 秒")
    print(f"最後：{counts}；寫入 {built['written']} 筆，保留原文 {len(built['kept_english'])} 筆，新問題 {len(built['report']['errors'])} 個")
    quick = [max(values) for tool, values in times.items() if tool != "build"]
    return max(submits) <= MAX_SECONDS and max(quick) <= MAX_ANSWER and counts["pending"] == 0


# ---------------------------------------------------------------- 試包


def package(arguments: argparse.Namespace) -> bool:
    out = fresh(arguments.out / "package")
    folder = packaging.build(out / "dist", out / "work")
    program = folder / f"{folder.name}.exe"
    files, size = packaging.total(folder)
    print(f"資料夾 {size / 1024**2:.0f} MB，{files} 個檔案")

    maps = [build(map_id, out / "maps" / map_id) for map_id in IDS]
    if arguments.workspace:
        copy = copied(arguments.workspace, out / "original")
        remove_tree(copy / workspaces.BUILT)
        maps.append(workspaces.export(copy, out / "maps/real.zip"))
    environment = packaging.system_only()
    print(f"PATH 有 {environment['PATH'].count(os.pathsep) + 1} 個資料夾，都是系統資料夾")
    same = 0
    for number, source in enumerate(maps):
        name = f"map{number}"
        workspaces.scan(source, out / "from_source", name, prepare=extract)
        started = time.perf_counter()
        for command in (["scan", source, "--name", name, "--workspaces", out / "from_package"], ["extract", out / "from_package" / name]):
            result = subprocess.run([program, *command], cwd=out, env=environment, capture_output=True)
            if result.returncode:
                print(f"第 {number + 1} 張地圖失敗，結束代碼 {result.returncode}")
                (out / f"{name}.log").write_bytes(result.stdout + result.stderr)
                break
        else:
            seconds = time.perf_counter() - started
            files = (records.STRINGS, GRAPH, workspaces.MANIFEST)
            equal = all((out / "from_source" / name / f).read_bytes() == (out / "from_package" / name / f).read_bytes() for f in files)
            count = len(records.load(out / "from_package" / name))
            print(f"第 {number + 1} 張地圖：{count} 筆，{seconds:.1f} 秒，和原始碼執行{'相同' if equal else '不同'}")
            same += equal
    served = serve_from(program, out / "from_package", environment)
    return same == len(maps) and served


def serve_from(program: Path, root: Path, environment: dict[str, str]) -> bool:
    """包好的執行檔也要能當 MCP 伺服器。"""
    from mcp import StdioServerParameters

    select(root, "map0")
    arguments = ["serve", "--mode", "agent", "--workspaces", str(root)]
    server = StdioServerParameters(command=str(program), args=arguments, env=environment, cwd=str(root))

    async def scenario(call):
        started = time.perf_counter()
        last = await work(call)
        return last["stage"], time.perf_counter() - started

    stage, seconds = run(scenario, server)
    print(f"包好的伺服器翻完名稱：stage {stage}，{seconds:.1f} 秒")
    return stage == "waiting_for_person"


# ---------------------------------------------------------------- 真正的 AI 助理


PROMPT = "用 anvill10n 的工具翻譯目前的地圖，照伺服器的說明重複取批與提交，直到 stage 是 waiting_for_person 或 done。最後只回覆 stage。"


def agent(arguments: argparse.Namespace) -> bool:
    out = fresh(arguments.out / "agent")
    root = out / "root"
    path = workspaces.scan(build(arguments.map, out / "source"), root, "demo", prepare=extract).path
    select(root)
    server = separate("agent", root)
    config = out / "mcp.json"
    config.write_text(json.dumps({"mcpServers": {"anvill10n": {"command": server.command, "args": server.args, "cwd": server.cwd}}}))
    usage: dict[str, int] = {}
    batches: list[int] = []
    for stage in ("names", "text"):
        print(f"{stage}：待翻 {Progress(path).pending} 筆")
        if not claude(config, out / f"{stage}.jsonl", usage, batches):
            return False
        if stage == "names":
            with workspaces.lock(path):
                print(f"確認 {Progress(path).confirm_names()} 個名稱")
    summary = Progress(path).summary()
    found = records.load(path)
    names = sum(r.kind in NAME_KINDS and r.status == records.TRANSLATED for r in found)
    print(f"最後：stage {summary['stage']}，{summary['counts']}（名稱 {names} 筆）")
    print(f"用量：{usage}；每批 {batches} 字元")
    report = rebuild(path).report
    print(f"寫入地圖後的新問題：{len(report.new_issues)} 個")
    return summary["stage"] == "done" and summary["counts"]["pending"] == 0 and not report.new_issues


def claude(config: Path, log: Path, usage: dict[str, int], batches: list[int]) -> bool:
    """執行一次 claude -p，只開放這個 MCP 的工具；累計用量與每批的大小。"""
    command = [
        shutil.which("claude"), "-p", PROMPT, "--model", MODEL, "--max-turns", "60", "--output-format", "stream-json", "--verbose",
        "--mcp-config", str(config), "--strict-mcp-config", "--tools", "", "--allowedTools", "mcp__anvill10n",
        "--setting-sources", "", "--no-session-persistence",
    ]  # fmt: skip
    result = subprocess.run(command, cwd=config.parent, stdin=subprocess.DEVNULL, capture_output=True, encoding="utf-8", timeout=1200)
    log.write_text(result.stdout + result.stderr, encoding="utf-8")
    finished = None
    for line in result.stdout.splitlines():
        try:
            event = json.loads(line)
        except ValueError:
            continue
        if event.get("type") == "result":
            finished = event
        for block in event.get("message", {}).get("content", []) if event.get("type") == "user" else []:
            content = block.get("content") if isinstance(block, dict) else None
            text = content if isinstance(content, str) else "".join(c.get("text", "") for c in content or [])
            if '"notice":' in text:
                batches.append(len(text))
    if finished is None or finished.get("is_error"):
        reason = str((finished or {}).get("result", ""))[:200]
        print(f"claude 沒有完成（結束代碼 {result.returncode}）：{reason}（記錄在 {log.name}）")
        return False
    for key, value in finished.get("usage", {}).items():
        if isinstance(value, int):
            usage[key] = usage.get(key, 0) + value
    usage["turns"] = usage.get("turns", 0) + finished.get("num_turns", 0)
    return True


# ---------------------------------------------------------------- 重建與還原


def rebuilding(arguments: argparse.Namespace) -> bool:
    path = copied(arguments.workspace, fresh(arguments.out / "build") / "demo")
    translate(path, FakeEngine(), None)
    size = workspaces.verify_original(path)
    print(f"原圖 {size / 1024**2:.0f} MB，{len(original_hashes(path))} 個檔案；{len(records.load(path))} 筆文字")

    def product() -> dict[str, str]:
        return workspaces.read_build(path)["files"]

    times, first = [], None
    for number in range(3):
        remove_tree(path / workspaces.BUILT)  # 真的重做一次，不沿用
        result = rebuild(path)
        times.append(result.seconds)
        first = first or (result, product())
        same = product() == first[1]
        print(f"第 {number + 1} 次重建：{result.seconds} 秒，寫入 {result.written} 筆，改了 {len(result.files)} 個檔案，{'逐檔相同' if same else '不同'}")
        if not same:
            return False
    reasons: dict[str, int] = {}
    for item in first[0].kept_english:
        reasons[item["reason"]] = reasons.get(item["reason"], 0) + 1
    print(f"保留英文 {reasons}；新問題 {len(first[0].report.new_issues)} 個")

    partial = rebuild(path, [1, 2])
    before = product()
    back = restore(path, first[0].snapshot)
    times += [partial.seconds, back.seconds]
    equal = product() == first[1]
    restore(path, snapshots.list_all(path)[0].id)
    print(f"只選兩批：{partial.seconds} 秒；還原：{back.seconds} 秒，和當時{'逐檔相同' if equal else '不同'}")
    again = product() == before
    stored = sum(f.stat().st_size for f in (path / snapshots.FOLDER).rglob("*") if f.is_file())
    print(f"再還原一次{'和還原前逐檔相同' if again else '不同'}；{len(snapshots.list_all(path))} 份快照共 {stored / 1024**2:.1f} MB")
    started = time.perf_counter()
    workspaces.export(path)
    print(f"匯出：{time.perf_counter() - started:.1f} 秒；重建最長 {max(times)} 秒（上限 {MAX_BUILD} 秒）")
    return max(times) <= MAX_BUILD and equal and again and not first[0].report.new_issues


# ---------------------------------------------------------------- 表格與 Excel

# 改成這些內容，確認 Excel 不會動到它們
TYPED = ("=開始 1/2", "001 號房", "+5 攻擊，-3 防禦")


def excel(arguments: argparse.Namespace) -> bool:
    """模擬使用者用 Excel 改表格；真人操作仍要另外確認。真實地圖只用譯文檔的複本。"""
    out = fresh(arguments.out / "excel")
    path = workspaces.scan(build(arguments.map, out / "source"), out / "root", "demo", prepare=extract).path
    results = [excel_round(path, out / "demo.xlsx", "自編地圖")]
    if arguments.workspace:
        copy = out / "real"
        shutil.copytree(arguments.workspace / "l10n", copy / "l10n")
        manifest = copy / workspaces.MANIFEST
        content = json.loads(manifest.read_text(encoding="utf-8"))
        manifest.write_text(json.dumps({**content, "format": workspaces.FORMAT}), encoding="utf-8")
        try:
            results.append(excel_round(copy, out / "real.xlsx", "真實地圖"))
        finally:  # 含有地圖的文字，不留下
            remove_tree(copy)
            (out / "real.xlsx").unlink(missing_ok=True)
    return all(results)


def excel_round(path: Path, file: Path, label: str) -> bool:
    translate(path, FakeEngine(), None)
    current = Progress(path)
    current.confirm_names()
    single = [e.main for e in current.entries() if not e.is_name and len(e.records) == 1 and e.main.raw_text_joined == e.main.markup]
    plain = [r for r in single if not r.placeholders and "\n" not in r.markup and r.kind != "lang"]
    for record, text in zip(plain[3:], ("=1+1 等於二", "@所有人", "-1 分", "TRUE 是真的", "'引號", "1e5 個", "2026-12-23 開始")):
        current.decide(record, text)
    current.save()
    before = {record.uid: vars(record) for record in records.load(path)}
    started = time.perf_counter()
    result = export_table(Progress(path), file)
    print(f"{label}：匯出 {result['rows']} 列，太長 {len(result['too_long'])} 筆，{time.perf_counter() - started:.1f} 秒")

    def refused(action) -> bool:
        try:
            action()
        except WorkspaceError as error:
            return "先在 Excel 關閉" in str(error)
        return False

    with excel_file(file) as book:
        asked = refused(lambda: import_table(Progress(path), file, False)) and refused(lambda: export_table(Progress(path), file))
        book.Save()
    print(f"  Excel 開著時匯入和匯出{'都提示先關閉' if asked else '沒有提示先關閉'}")
    untouched = import_table(Progress(path), file, False)
    print(f"  只開啟再存檔：改變 {len(untouched['changes'])} 筆，不能套用 {len(untouched['skipped'])} 列")

    wanted = {record.uid: text for record, text in zip(plain, TYPED)}
    with excel_file(file) as book:
        sheet = book.Worksheets("其他文字")
        for uid, text in wanted.items():
            sheet.Cells(sheet.Columns(1).Find(What=uid, LookAt=1).Row, 4).Value = text
        book.Save()
    started = time.perf_counter()
    preview = import_table(Progress(path), file, False)
    applied = import_table(Progress(path), file, True)
    after = {record.uid: vars(record) for record in records.load(path)}
    changed = {uid for uid in after if after[uid] != before[uid]}
    # 開頭與結尾的空白會照原文補上
    right = changed == set(wanted) and all(after[uid]["translation"] == normalize(after[uid]["markup"], wanted[uid]) for uid in changed)
    padded = sum(after[uid]["translation"] != wanted[uid] for uid in changed)
    print(f"  改 3 筆：預覽 {len(preview['changes'])} 筆，套用 {len(applied['changes'])} 筆，不能套用 {len(applied['skipped'])} 列，{time.perf_counter() - started:.1f} 秒")
    print(f"  譯文檔有 {len(changed)} 筆不同，{'就是改的那 3 筆，內容相同' if right else '和改的不一致'}（{padded} 筆照原文補了前後空白）")
    return asked and right and untouched["changes"] == untouched["skipped"] == [] and len(changed) == len(applied["changes"]) == 3


@contextmanager
def excel_file(file: Path):
    """用另外啟動的隱藏 Excel 開啟；只關閉自己啟動的那一個。"""
    from win32com.client import DispatchEx

    program = DispatchEx("Excel.Application")
    try:
        program.Visible = program.DisplayAlerts = program.EnableEvents = False
        book = program.Workbooks.Open(str(file), UpdateLinks=0)
        try:
            yield book
        finally:
            book.Close(SaveChanges=False)
    finally:
        program.Quit()


# ---------------------------------------------------------------- 打包成元件


def bundle(arguments: argparse.Namespace) -> bool:
    return isolated.bundle(fresh(arguments.out / "component"))


def flows(arguments: argparse.Namespace) -> bool:
    """要先執行 bundle。真實地圖只用複本，做完全部刪除。"""
    out, copy = arguments.out / "component", arguments.out / "component-real"
    for name in ("maps", "原始碼 執行", "隔離 環境"):
        remove_tree(out / name)
    real = None
    try:
        if arguments.workspace:
            path = copied(arguments.workspace, fresh(copy) / "original")
            remove_tree(path / workspaces.BUILT)
            real = workspaces.export(path, copy / "real.zip")
        return isolated.flows(out, real)
    finally:
        if arguments.workspace:
            for name in ("原始碼 執行", "隔離 環境"):
                remove_tree(out / name)
            remove_tree(copy)


def startup(arguments: argparse.Namespace) -> bool:
    """要先執行 bundle。"""
    remove_tree(arguments.out / "component/啟動")
    return isolated.startup(arguments.out / "component")


STEPS = {
    "A1": {"speed": speed, "package": package, "agent": agent},
    "A2": {"build": rebuilding},
    "A3": {"excel": excel},
    "A4": {"bundle": bundle, "flows": flows, "startup": startup},
}
NEED_MAP = ("speed", "build")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("milestone", choices=[*STEPS])
    parser.add_argument("step", choices=[step for steps in STEPS.values() for step in steps], nargs="?", help="省略時執行全部")
    parser.add_argument("--workspace", type=Path, help="真實地圖的工作區；只讀取")
    parser.add_argument("--out", type=Path, default=OUT, help="暫存資料夾；預設是 %(default)s")
    parser.add_argument("--map", choices=IDS, default="snbt_1_21_8", help="agent 使用的測試地圖")
    arguments = parser.parse_args()
    steps = STEPS[arguments.milestone]
    if arguments.step and arguments.step not in steps:
        parser.error(f"{arguments.milestone} 沒有 {arguments.step}")
    if arguments.step in NEED_MAP and not arguments.workspace:
        parser.error(f"{arguments.step} 需要 --workspace")
    arguments.out = arguments.out.resolve()
    results = {}
    for step in [arguments.step] if arguments.step else steps:
        print(f"== {step}", flush=True)
        if step in NEED_MAP and not arguments.workspace:
            print("沒有執行：要用 --workspace 指定真實地圖的工作區")
            results[step] = False
        else:
            results[step] = steps[step](arguments)
        print("通過" if results[step] else "沒有通過", flush=True)
    return 0 if all(results.values()) else 1


if __name__ == "__main__":
    raise SystemExit(main())
