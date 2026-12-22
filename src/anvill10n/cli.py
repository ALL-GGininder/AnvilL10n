"""命令列入口。子指令由各里程碑逐一加入。"""

import argparse
import io
import sys
from collections import Counter
from collections.abc import Sequence
from contextlib import nullcontext
from pathlib import Path

from anvill10n import __version__, glossary, records, visual
from anvill10n.engines import CONFIG, Engine, EngineError, FakeEngine, GeminiEngine, load_settings
from anvill10n.extract import extract
from anvill10n.media import pictures
from anvill10n.media.ocr import OcrUnavailable, WindowsOcr
from anvill10n.patch import BATCHES, apply, sync_after_rollback
from anvill10n.profiles import UnsupportedVersion, release_for
from anvill10n.progress import Progress
from anvill10n.server import MinecraftNotFound, ServerError
from anvill10n.servercheck import check_server, heal
from anvill10n.translate import suggest_terms, translate
from anvill10n.validate import REPORT, validate
from anvill10n.workspace import BASELINE, WorkspaceError, commit, export, lock, read_manifest, rollback, scan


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

    command = commands.add_parser("glossary", help="列出地圖的專有名詞，並鎖定已填好的譯名")
    command.add_argument("workspace", type=Path)
    command.add_argument("--set", nargs=2, action="append", default=[], metavar=("原文", "譯名"), help="填入譯名")
    command.add_argument("--lock", action="store_true", help="確認並鎖定所有已填的譯名與已翻好的名稱")
    command.add_argument("--suggest", action="store_true", help="請模型建議還沒填的譯名")
    _engine_options(command)
    command.set_defaults(run=_glossary)

    command = commands.add_parser("translate", help="翻譯抽取出來的文字")
    command.add_argument("workspace", type=Path)
    command.add_argument("--limit", type=int, help="最多翻譯幾筆，用來試翻")
    command.add_argument("--retry-failed", action="store_true", help="連同先前不合格的一起重翻")
    _engine_options(command)
    command.set_defaults(run=_translate)

    command = commands.add_parser("apply", help="把譯文寫進地圖")
    command.add_argument("workspace", type=Path)
    batches = "；".join(f"{number}：{name}" for number, name in BATCHES.items())
    command.add_argument("--batch", type=int, required=True, choices=BATCHES, help=batches)
    command.set_defaults(run=_apply)

    command = commands.add_parser("validate", help="檢查漢化後的地圖")
    command.add_argument("workspace", type=Path)
    command.add_argument("--server", action="store_true", help="另外用測試伺服器載入地圖，比對原圖的記錄檔")
    command.add_argument("--fix", action="store_true", help="把造成伺服器錯誤的譯文退回重翻（搭配 --server）")
    _engine_options(command)
    command.set_defaults(run=_validate)

    command = commands.add_parser("visual", help="列出需要人工看過的排版、字型、圖片與音訊")
    command.add_argument("workspace", type=Path)
    command.add_argument("--no-images", action="store_true", help="不檢查圖片裡的英文")
    command.set_defaults(run=_visual)

    command = commands.add_parser("media", help="把圖片裡的英文重畫成中文；要由你逐張確認才會寫入")
    command.add_argument("workspace", type=Path)
    command.add_argument(
        "step", choices=["prepare", "translate", "render", "approve", "apply"],
        help="prepare 建立清單；translate 翻譯；render 產生候選圖；approve 確認；apply 寫入確認過的",
    )  # fmt: skip
    command.add_argument("ids", nargs="*", help="approve 要確認的圖片編號")
    _engine_options(command)
    command.set_defaults(run=_media)

    command = commands.add_parser("export", help="把工作區匯出成原本的形式")
    command.add_argument("workspace", type=Path)
    command.add_argument("--out", type=Path, help="匯出位置；預設在工作區的 out 資料夾")
    command.set_defaults(run=_export)

    command = commands.add_parser("rollback", help="把地圖內容還原到先前的版本")
    command.add_argument("workspace", type=Path)
    command.add_argument("--to", default=BASELINE, help="commit 或標籤；預設是剛匯入時的狀態")
    command.set_defaults(run=_rollback)

    command = commands.add_parser("serve", help="啟動 MCP 伺服器，讓工具包或 AI 助理使用（透過標準輸入輸出）")
    command.add_argument(
        "--mode", choices=["ui", "agent"], required=True,
        help="ui 給工具包的介面；agent 給 AI 助理，只能取批、提交譯文與查詢",
    )  # fmt: skip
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
        with lock(workspace) if workspace else nullcontext():
            arguments.run(arguments)
    except (WorkspaceError, UnsupportedVersion, EngineError, ServerError, MinecraftNotFound, OcrUnavailable) as error:
        print(f"錯誤：{error}", file=sys.stderr)
        return 1
    return 0


def _engine_options(command: argparse.ArgumentParser) -> None:
    command.add_argument("--engine", choices=["gemini", "fake"], default="gemini", help="fake 只供離線測試")
    command.add_argument("--model", help=f"模型名稱；預設寫在 {CONFIG}")


def _engine(arguments: argparse.Namespace) -> Engine:
    if arguments.engine == "fake":
        return FakeEngine()
    return GeminiEngine((arguments.workspace / "translate").resolve(), arguments.model)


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
    if arguments.lock:
        progress.lock_terms()
    progress.save()
    commit(workspace, "glossary: 更新名詞表")
    names = progress.names
    for term in [*progress.terms.values(), *(glossary.Term(name) for name in names if name not in progress.terms)]:
        name = names.get(term.source)
        target = term.target or (name and name.target)  # 名稱可能已經翻好，還沒寫進名詞表
        state = "已鎖定" if term.locked else "未確認" if target else "未填"
        target = "保留原文" if target == term.source else target
        count = term.count or (len(name.records) if name else 0)
        print(f"  {count:4}  {term.source} → {target or '？'}（{state}）")
    print(f"名詞表：{workspace / glossary.GLOSSARY}")


def _translate(arguments: argparse.Namespace) -> None:
    report = translate(
        arguments.workspace, _engine(arguments), _official(arguments.workspace),
        limit=arguments.limit, retry_failed=arguments.retry_failed, progress=print,
    )  # fmt: skip
    print(f"共 {report.requested} 筆：" + "、".join(f"{k} {v}" for k, v in report.counts.items()))
    for failure in report.failures[:10]:
        print(f"  不合格 {failure['place']}：{failure['reason']}")
    if report.quota_exhausted:
        raise EngineError("額度用完，已完成的部分都已存檔；額度重置後重跑同一個指令會接續")


def _apply(arguments: argparse.Namespace) -> None:
    result = apply(arguments.workspace, arguments.batch)
    print(f"第 {arguments.batch} 批：寫入 {result.patched} 筆，更新 {len(result.files)} 個檔案")
    for record in result.failed:
        print(f"  無法組回，保留原文 {record.place}：{record.raw_text_joined[:60]}")


def _validate(arguments: argparse.Namespace) -> None:
    report = validate(arguments.workspace)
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
    print(f"完整報告：{arguments.workspace / REPORT}")
    if report.new_issues:
        raise WorkspaceError("檢查沒有通過")
    if arguments.server:
        _validate_on_server(arguments)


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
        print(f"翻譯了 {pictures.translate(workspace, _engine(arguments), _official(workspace))} 段")
    elif arguments.step == "render":
        for item in pictures.render(workspace, load_settings("media")["font"]):
            print(f"  {item.id}  {folder / f'{item.id}.preview.png'}" + ("（已確認）" if item.is_approved else ""))
            if item.warning:
                print(f"      注意：{item.warning}")
        print("請逐張看過，再用 media approve 加上編號確認")
    elif arguments.step == "approve":
        if not arguments.ids:
            raise WorkspaceError("請列出要確認的圖片編號")
        print(f"已確認 {len(pictures.approve(workspace, arguments.ids))} 張")
    else:
        files = pictures.apply(workspace)
        print(f"寫入 {len(files)} 張確認過的圖片")


def _serve(arguments: argparse.Namespace) -> None:
    from anvill10n.serve import run  # 只有這個指令需要，載入較慢

    run(arguments.mode, arguments.workspaces, arguments.fixed)


def _export(arguments: argparse.Namespace) -> None:
    print(f"已匯出：{export(arguments.workspace, arguments.out)}")


def _rollback(arguments: argparse.Namespace) -> None:
    revision = rollback(arguments.workspace, arguments.to)
    sync_after_rollback(arguments.workspace)
    print(f"已還原到 {arguments.to}" if revision else "內容相同，不需要還原")
