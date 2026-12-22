"""命令列入口。子指令由各里程碑逐一加入。"""

import argparse
import sys
from collections import Counter
from collections.abc import Sequence
from pathlib import Path

from anvill10n import __version__, glossary, records
from anvill10n.extract import extract
from anvill10n.profiles import UnsupportedVersion, release_for
from anvill10n.server import MinecraftNotFound
from anvill10n.workspace import BASELINE, WorkspaceError, commit, export, read_manifest, rollback, scan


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
    command.add_argument("--lock", action="store_true", help="確認並鎖定所有已填的譯名")
    command.set_defaults(run=_glossary)

    command = commands.add_parser("export", help="把工作區匯出成原本的形式")
    command.add_argument("workspace", type=Path)
    command.add_argument("--out", type=Path, help="匯出位置；預設在工作區的 out 資料夾")
    command.set_defaults(run=_export)

    command = commands.add_parser("rollback", help="把地圖內容還原到先前的版本")
    command.add_argument("workspace", type=Path)
    command.add_argument("--to", default=BASELINE, help="commit 或標籤；預設是剛匯入時的狀態")
    command.set_defaults(run=_rollback)

    arguments = parser.parse_args(argv)
    if arguments.command is None:
        parser.print_help()
        return 0
    try:
        arguments.run(arguments)
    except (WorkspaceError, UnsupportedVersion) as error:
        print(f"錯誤：{error}", file=sys.stderr)
        return 1
    return 0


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
        print(f"  {record.status}（{record.reason}）{record.file}:{record.line}：{record.raw_text_joined[:60]}")
    if len(problems) > 20:
        print(f"  ……另有 {len(problems) - 20} 筆，見 {arguments.workspace / records.STRINGS}")
    if result.ignored:
        print(f"這個版本用不到的檔案：{len(result.ignored)}")


def _glossary(arguments: argparse.Namespace) -> None:
    workspace = arguments.workspace
    release = release_for(read_manifest(workspace)["data_version"])
    try:
        official = glossary.official_terms(release)
        print(f"官方譯名：{official.version}")
    except MinecraftNotFound as error:
        official = None
        print(f"警告：{error}")
    terms = {term.source: term for term in glossary.update(workspace, official)}
    for source, target in arguments.set:
        term = terms.setdefault(source, glossary.Term(source))
        term.target, term.locked = target, False
    if arguments.lock:
        for term in terms.values():
            term.locked = bool(term.target)
    glossary.save(workspace, list(terms.values()))
    commit(workspace, "glossary: 更新名詞表")
    for term in terms.values():
        state = "已鎖定" if term.locked else "未確認" if term.target else "未填"
        print(f"  {term.count:4}  {term.source} → {term.target or '？'}（{state}）")
    print(f"名詞表：{workspace / glossary.GLOSSARY}")


def _export(arguments: argparse.Namespace) -> None:
    print(f"已匯出：{export(arguments.workspace, arguments.out)}")


def _rollback(arguments: argparse.Namespace) -> None:
    revision = rollback(arguments.workspace, arguments.to)
    print(f"已還原到 {arguments.to}" if revision else "內容相同，不需要還原")
