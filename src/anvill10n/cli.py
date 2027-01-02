"""命令列入口。子指令由各里程碑逐一加入。"""

import argparse
import io
import sys
from collections import Counter
from collections.abc import Sequence
from contextlib import nullcontext
from pathlib import Path

from anvill10n import __version__
from anvill10n.build import REPORT, BuildResult, CheckFailed, Report, build, not_built, restore, snapshots, validate
from anvill10n.build.patch import BATCHES
from anvill10n.common.errors import WorkspaceError, describe
from anvill10n.common.game import MinecraftNotFound
from anvill10n.common.settings import load_settings
from anvill10n.extract import extract
from anvill10n.media import pictures, visual
from anvill10n.media.ocr import OcrUnavailable, WindowsOcr
from anvill10n.profiles import UnsupportedVersion, release_for
from anvill10n.server import check_server, heal
from anvill10n.server.process import ServerError
from anvill10n.translate import glossary, guardrail, suggest_terms, table, translate
from anvill10n.translate.engines import OPTIONAL, Engine, EngineError, create
from anvill10n.translate.progress import Progress
from anvill10n.workspace import build_lock, export, lock, read_manifest, records, scan, tidy


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="anvill10n", description="Minecraft Java 版地圖漢化工具")
    parser.add_argument("--version", action="version", version=f"anvill10n {__version__}")
    commands = parser.add_subparsers(dest="command", metavar="指令")

    command = commands.add_parser("scan", help="匯入地圖並建立工作區（不會修改原始地圖）")
    command.add_argument("map", type=Path, help="世界資料夾，或包含世界的 zip")
    command.add_argument("--name", help="工作區名稱；預設由檔名產生")
    command.add_argument("--workspaces", type=Path, default=Path("workspaces"), help="工作區的上層資料夾")
    command.add_argument(
        "--resource-pack", type=Path, action="append", default=[], metavar="PACK",
        help="不在存檔裡的資源包（zip 或資料夾），可重複指定",
    )  # fmt: skip
    command.set_defaults(run=_scan)

    command = commands.add_parser("extract", help="抽取要翻譯的文字")
    command.add_argument("workspace", type=Path)
    command.set_defaults(run=_extract)

    command = commands.add_parser("glossary", help="列出地圖的名稱表，並鎖定已填好的譯名")
    command.add_argument("workspace", type=Path)
    command.add_argument("--set", nargs=2, action="append", default=[], metavar=("原文", "譯名"), help="填入譯名")
    command.add_argument("--lock", action="store_true", help="確認並鎖定所有已填的譯名與已翻好的名稱")
    command.add_argument("--suggest", action="store_true", help="請選配的翻譯引擎建議還沒填的譯名")
    _engine_options(command)
    command.set_defaults(run=_glossary)

    command = commands.add_parser("translate", help="用選配的翻譯引擎翻譯；用 AI 助理或表格時不需要")
    command.add_argument("workspace", type=Path)
    command.add_argument("--limit", type=int, help="最多翻譯幾筆，用來試翻")
    command.add_argument("--retry-failed", action="store_true", help="連同先前不合格的一起重翻")
    _engine_options(command)
    command.set_defaults(run=_translate)

    command = commands.add_parser("export-table", help="把要翻譯的文字匯出成 Excel 表格")
    command.add_argument("workspace", type=Path, help="工作區；也接受舊版程式建立的，用來搬移譯文")
    command.add_argument("table", type=Path, help="表格的位置（.xlsx），不能在工作區裡面")
    command.add_argument("--overwrite", action="store_true", help="取代已有的檔案")
    command.set_defaults(run=_export_table, locks=False, any_version=True)

    command = commands.add_parser("import-table", help="匯入改過譯文的表格；預設只預覽")
    command.add_argument("workspace", type=Path)
    command.add_argument("table", type=Path)
    command.add_argument("--apply", action="store_true", help="確認預覽的內容之後，真的套用")
    command.add_argument(
        "--keep-simplified", nargs="+", default=[], metavar="ID",
        help="因為簡體字被退回，但你確認用字正確的編號（表格的第一欄）",
    )  # fmt: skip
    command.set_defaults(run=_import_table)

    command = commands.add_parser("build", help="從原圖重新產生漢化後的地圖，並檢查一次")
    command.add_argument("workspace", type=Path)
    batches = "；".join(f"{number}：{name}" for number, name in BATCHES.items())
    command.add_argument(
        "--batches", type=int, nargs="+", choices=BATCHES, metavar="N",
        help=f"這次要包含哪幾批，預設全部；上次還原沒有做完時，預設是還原的那幾批。{batches}",
    )  # fmt: skip
    command.set_defaults(run=_build, locks=False)

    command = commands.add_parser("validate", help="檢查漢化後的地圖")
    command.add_argument("workspace", type=Path)
    command.add_argument("--server", action="store_true", help="另外用測試伺服器載入地圖，比對原圖的記錄檔")
    command.add_argument("--fix", action="store_true", help="把造成伺服器錯誤的譯文退回重翻（搭配 --server）")
    _engine_options(command)
    command.set_defaults(run=_validate, locks=False)

    command = commands.add_parser("visual", help="列出需要人工看過的排版、字型、圖片與音訊")
    command.add_argument("workspace", type=Path)
    command.add_argument("--no-images", action="store_true", help="不檢查圖片裡的英文")
    command.set_defaults(run=_visual)

    command = commands.add_parser("media", help="把圖片裡的英文重畫成中文；你逐張確認過的，產生地圖時會寫入")
    command.add_argument("workspace", type=Path)
    command.add_argument(
        "step", choices=["prepare", "translate", "render", "approve"],
        help="prepare 建立清單；translate 翻譯；render 產生候選圖；approve 確認",
    )  # fmt: skip
    command.add_argument("ids", nargs="*", help="approve 要確認的圖片編號")
    _engine_options(command)
    command.set_defaults(run=_media)

    command = commands.add_parser("export", help="把漢化後的地圖匯出成原本的形式")
    command.add_argument("workspace", type=Path)
    command.add_argument("--out", type=Path, help="匯出位置；預設在工作區的 out 資料夾")
    command.set_defaults(run=_export, locks=False)

    command = commands.add_parser("snapshots", help=f"列出快照；每次 build 存一份，保留最近 {snapshots.MAX_SNAPSHOTS} 份")
    command.add_argument("workspace", type=Path)
    command.set_defaults(run=_snapshots, locks=False)

    command = commands.add_parser("restore", help="換回快照當時的譯文、名稱、圖片與批次，並重新產生地圖")
    command.add_argument("workspace", type=Path)
    command.add_argument("id", help="快照的編號，見 snapshots")
    command.set_defaults(run=_restore, locks=False)

    command = commands.add_parser("serve", help="啟動 MCP 伺服器，讓工具包或 AI 助理使用（透過標準輸入輸出）")
    command.add_argument(
        "--mode", choices=["ui", "agent"], required=True,
        help="ui 給工具包的介面；agent 給 AI 助理，只能取批、提交譯文與查詢",
    )  # fmt: skip
    command.add_argument("--kind", choices=["map", "mods"], default="map", help="map 翻譯地圖（預設）；mods 翻譯模組")
    command.add_argument("--workspaces", type=Path, default=Path("workspaces"), help="工作區的上層資料夾")
    command.add_argument(
        "--workspace", dest="fixed", metavar="NAME",
        help="固定使用這個工作區（只用於 agent）；省略時使用工具包目前選的",
    )  # fmt: skip
    command.set_defaults(run=_serve)

    for stream in (sys.stdout, sys.stderr):
        if isinstance(stream, io.TextIOWrapper):
            stream.reconfigure(errors="replace")  # 輸出到檔案時，系統編碼沒有的字不要讓程式中斷

    arguments = parser.parse_args(argv)
    if arguments.command is None:
        parser.print_help()
        return 0
    workspace = getattr(arguments, "workspace", None)
    try:
        if workspace and not getattr(arguments, "any_version", False):
            read_manifest(workspace)
            tidy(workspace)
        # build 等指令自己決定什麼時候鎖住譯文，其他的從頭到尾都鎖住
        with lock(workspace) if workspace and getattr(arguments, "locks", True) else nullcontext():
            arguments.run(arguments)
    except (WorkspaceError, UnsupportedVersion, EngineError, ServerError, MinecraftNotFound, OcrUnavailable) as error:
        message = str(error)
        if isinstance(error, CheckFailed):
            _show_report(workspace, error.report)
            message = message.split("\n")[0]  # 後面是問題的清單，上面已經列過
        print(f"錯誤：{message}", file=sys.stderr)
        return 1
    except OSError as error:
        print(f"錯誤：{describe(error)}", file=sys.stderr)
        return 1
    return 0


def _engine_options(command: argparse.ArgumentParser) -> None:
    command.add_argument("--engine", choices=[*OPTIONAL, "fake"], help="選配的翻譯引擎，要另外設定；fake 只供離線測試")
    command.add_argument("--model", help="引擎使用的模型；預設寫在 anvill10n.toml")


def _engine(arguments: argparse.Namespace) -> Engine:
    return create(arguments.engine, (arguments.workspace / "translate").resolve(), arguments.model)


def _official(workspace: Path) -> glossary.OfficialTerms | None:
    try:
        return glossary.official_terms(release_for(read_manifest(workspace)["data_version"]))
    except MinecraftNotFound as error:
        print(f"警告：{error}")
        return None


def _scan(arguments: argparse.Namespace) -> None:
    result = scan(arguments.map, arguments.workspaces, arguments.name, arguments.resource_pack)
    level = result.level
    print(f"地圖：{level.name}")
    print(f"版本：{level.version or '未知'}（DataVersion {level.data_version}，{level.profile.id}）")
    print(f"檔案：{result.files}")
    if level.profile.experimental:
        print("注意：這個版本的支援是實驗性的")
    for warning in result.warnings:
        print(f"警告：{warning}")
    print(f"工作區：{result.path}")


def _extract(arguments: argparse.Namespace) -> None:
    result = extract(arguments.workspace)
    print(f"共 {len(result.records)} 筆：")
    for status, count in Counter(record.status for record in result.records).most_common():
        print(f"  {status}：{count}")
    problems = [r for r in result.records if r.status in (records.UNPARSED, records.MANUAL)]
    for record in problems[:20]:
        print(f"  {record.status}（{record.reason}）{record.place}：{record.raw_text_joined[:60]}")
    if len(problems) > 20:
        print(f"  ……另有 {len(problems) - 20} 筆，見 {arguments.workspace / records.STRINGS}")
    if result.ignored:
        print(f"這個版本用不到的檔案：{len(result.ignored)}")


def _glossary(arguments: argparse.Namespace) -> None:
    workspace = arguments.workspace
    official = _official(workspace)
    if arguments.suggest:
        suggest_terms(workspace, _engine(arguments), official)
    glossary.update(workspace, official)
    progress = Progress(workspace)
    for source, target in arguments.set:
        progress.set_term(source, target, locked=False)
        for notice in guardrail.notices(source, target):
            print(f"  注意 {target}：{notice}")
    if arguments.lock:
        progress.lock_terms()
    progress.save()
    names = progress.names
    for term in [*progress.terms.values(), *(glossary.Term(name) for name in names if name not in progress.terms)]:
        name = names.get(term.source)
        target = term.target or (name and name.target)  # 名稱可能已經翻好，還沒寫進名稱表
        state = "已鎖定" if term.locked else "未確認" if target else "未填"
        target = "保留原文" if target == term.source else target
        count = term.count or (len(name.records) if name else 0)
        print(f"  {count:4}  {term.source} → {target or '？'}（{state}）")
    print(f"名稱表：{workspace / glossary.GLOSSARY}")


def _translate(arguments: argparse.Namespace) -> None:
    report = translate(
        arguments.workspace, _engine(arguments), _official(arguments.workspace),
        limit=arguments.limit, retry_failed=arguments.retry_failed, progress=print,
    )  # fmt: skip
    print(f"共 {report.requested} 筆：" + "、".join(f"{k} {v}" for k, v in report.counts.items()))
    for failure in report.failures[:10]:
        print(f"  不合格 {failure['place']}：{failure['reason']}")
    translated = [record for record in records.load(arguments.workspace) if record.translation]
    doubtful = [(record, notice) for record in translated for notice in guardrail.notices(record.markup, record.translation)]
    for record, notice in doubtful[:10]:
        print(f"  注意 {record.place}：{notice}")
    if report.quota_exhausted:
        raise EngineError("額度用完，已完成的部分都已存檔；額度重置後重跑同一個指令會接續")


def _export_table(arguments: argparse.Namespace) -> None:
    workspace, path = arguments.workspace, arguments.table
    old = table.is_old(workspace)
    if path.exists() and not arguments.overwrite:
        raise WorkspaceError(f"已經有這個檔案，請換一個名稱，或加上 --overwrite 取代它：{path}")
    with nullcontext() if old else lock(workspace):
        result = table.export_table(Progress(workspace), path, everything=old)
    print(f"匯出 {result['rows']} 列：{path}")
    if result["names_only"]:
        print("名稱還沒全部確認，所以只有名稱；確認之後再匯出一次，就會有其他文字")
    for item in result["too_long"]:
        print(f"  太長，沒有匯出 {item['where']}：{item['length']} 字元（{item['id']}）")
    if old:
        print("這是舊版程式建立的工作區。請用目前的程式重新匯入地圖並抽取，再用 import-table 匯入這個表格")


def _import_table(arguments: argparse.Namespace) -> None:
    result = table.import_table(
        Progress(arguments.workspace), arguments.table, arguments.apply, arguments.keep_simplified
    )
    changes, skipped = result["changes"], result["skipped"]
    print(f"{'已套用' if arguments.apply else '會改變'} {len(changes)} 筆")
    for item in [] if arguments.apply else changes:
        before, after = (str(text or "（沒有譯文）").replace("\n", " ") for text in (item["before"], item["after"]))
        print(f"  {before[:40]} → {after[:40]}")
    if skipped:
        print(f"沒有套用 {len(skipped)} 列：")
    for item in skipped:
        print(f"  第 {item['row']} 列，{item['reason']}")
    if any(guardrail.SIMPLIFIED in item["reason"] for item in skipped):
        print("  確定用字正確、要保留的，加上 --keep-simplified 和那一列的編號再匯入一次")
    for item in result["notices"]:
        print(f"注意：{item['id']} {item['reason']}")
    if changes and not arguments.apply:
        print("這是預覽，還沒有改變任何內容；確認之後加上 --apply 套用")


def _build(arguments: argparse.Namespace) -> None:
    _show_build(arguments.workspace, build(arguments.workspace, arguments.batches))


def _show_build(workspace: Path, result: BuildResult) -> None:
    batches = "、".join(map(str, result.batches)) or "0"
    print(f"第 {batches} 批：寫入 {result.written} 筆譯文，更新 {len(result.files)} 個檔案（{result.seconds} 秒）")
    for item in result.kept_english[:20]:
        print(f"  保留英文 {item['name'][:60]}：{item['reason']}")
    if len(result.kept_english) > 20:
        print(f"  ……另有 {len(result.kept_english) - 20} 項")
    _show_report(workspace, result.report)


def _validate(arguments: argparse.Namespace) -> None:
    with build_lock(arguments.workspace):
        report = validate(arguments.workspace)
    _show_report(arguments.workspace, report)
    if report.new_issues:
        raise WorkspaceError("檢查沒有通過")
    if arguments.server:
        _validate_on_server(arguments)


def _show_report(workspace: Path, report: Report) -> None:
    print("狀態：" + "、".join(f"{status} {count}" for status, count in report.counts.items()))
    existing = len(report.issues) - len(report.new_issues)
    print(f"新問題 {len(report.new_issues)} 個，原圖就有的問題 {existing} 個")
    if existing:
        print("  （原圖就有的，也包括遊戲接受、但這個工具看不懂的指令寫法）")
    for issue in report.new_issues[:20]:
        print(f"  {issue.file}:{issue.line}：{issue.message}")
    for notice in report.notices:
        print(f"注意：{notice}")
    reasons = Counter((item["status"], item["reason"]) for item in report.untranslated)
    for (status, reason), count in reasons.most_common():
        print(f"  未寫入譯文 {count} 筆：{status}" + (f"（{reason}）" if reason else ""))
    print(f"殘留英文清單 {len(report.leftovers)} 筆：程式無法翻譯、會留在地圖裡的英文，位置與原因在完整報告的 leftovers")
    print(f"完整報告：{workspace / REPORT}")


def _validate_on_server(arguments: argparse.Namespace) -> None:
    print("用測試伺服器載入原圖與漢化後的地圖，需要幾分鐘……")
    if arguments.fix:
        result = heal(arguments.workspace, _engine(arguments), _official(arguments.workspace), print)
        issues = result.issues
        for record in result.reverted:
            print(f"  改回原文 {record.place}：{record.raw_text_joined[:60]}")
    else:
        issues, _ = check_server(arguments.workspace)
    print(f"伺服器新增的錯誤：{len(issues)}")
    for issue in issues[:20]:
        place = f"{issue.file}:{issue.line or '?'}：" if issue.file else ""
        print(f"  {place}{issue.message}")
    if issues:
        raise WorkspaceError("伺服器檢查沒有通過")


def _visual(arguments: argparse.Namespace) -> None:
    ocr = None
    if not arguments.no_images:
        try:
            ocr = WindowsOcr()
        except OcrUnavailable as error:
            print(f"警告：{error}，略過圖片")
    todo = visual.find(arguments.workspace, ocr, print)
    print(f"可能放不下的譯文：{len(todo.overflow)}")
    print(f"字型缺字：{len(todo.missing_characters)}")
    print(f"自訂字型的英文：{len(todo.custom_fonts)}")
    print(f"有英文的貼圖：{len(todo.textures)}，地圖畫：{len(todo.maps)}（檢查了 {todo.checked_images} 張）")
    print(f"可能是配音的音檔：{len(todo.sounds)}")
    print(f"清單：{arguments.workspace / visual.TODO}")


def _media(arguments: argparse.Namespace) -> None:
    workspace, folder = arguments.workspace, arguments.workspace / pictures.FOLDER
    if arguments.step == "prepare":
        for item in pictures.prepare(workspace):
            print(f"  {item.id}  {item.file}" + (f"（{item.note}）" if item.note else ""))
            for text in item.texts:
                print(f"      {text.source}")
        print(f"辨識錯誤的字、漏掉的文字（調整 box 的範圍）可以在這裡校正：{workspace / pictures.LIST}")
    elif arguments.step == "translate":
        done, kept = pictures.translate(workspace, _engine(arguments), _official(workspace))
        print(f"翻譯了 {done} 段")
        if kept:
            print(f"另有 {kept} 段可能含有玩家名稱，沒有送出；請自己在 {folder / 'pictures.json'} 填 translation")
    elif arguments.step == "render":
        for item in pictures.render(workspace, load_settings("media").get("font", pictures.FONT)):
            print(f"  {item.id}  {folder / f'{item.id}.preview.png'}" + ("（已確認）" if item.is_approved else ""))
            if item.warning:
                print(f"      注意：{item.warning}")
        print("請逐張看過，再用 media approve 加上編號確認")
    else:
        if not arguments.ids:
            raise WorkspaceError("請列出要確認的圖片編號")
        print(f"已確認 {len(pictures.approve(workspace, arguments.ids))} 張；下次 build 會寫入地圖")


def _serve(arguments: argparse.Namespace) -> None:
    from anvill10n.serve import run  # 只有這個指令需要，載入較慢

    run(arguments.mode, arguments.workspaces, arguments.fixed, arguments.kind)


def _export(arguments: argparse.Namespace) -> None:
    print(f"已匯出：{export(arguments.workspace, arguments.out)}")
    if (arguments.workspace / records.STRINGS).exists() and (waiting := not_built(arguments.workspace)):
        print(f"注意：有 {waiting} 筆譯文還沒寫入這份地圖；要包含它們，請先執行 build 再匯出")


def _snapshots(arguments: argparse.Namespace) -> None:
    for item in snapshots.list_all(arguments.workspace):
        batches = "、".join(map(str, item.batches))
        print(f"  {item.id}  {item.time}  {item.note}（第 {batches} 批，已翻譯 {item.translated} 筆）")


def _restore(arguments: argparse.Namespace) -> None:
    result = restore(arguments.workspace, arguments.id)
    print(f"已還原成快照 {arguments.id}；還原前的狀態也存成了快照，可以再換回來")
    _show_build(arguments.workspace, result)
