"""命令列入口。子指令由各里程碑逐一加入。"""

import argparse
import sys
from collections.abc import Sequence
from pathlib import Path

from anvill10n import __version__
from anvill10n.profiles import UnsupportedVersion
from anvill10n.workspace import BASELINE, WorkspaceError, export, rollback, scan


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="anvill10n", description="Minecraft Java 版地圖漢化工具")
    parser.add_argument("--version", action="version", version=f"anvill10n {__version__}")
    commands = parser.add_subparsers(dest="command", metavar="指令")

    command = commands.add_parser("scan", help="匯入地圖並建立工作區（不會修改原始地圖）")
    command.add_argument("map", type=Path, help="世界資料夾，或包含世界的 zip")
    command.add_argument("--name", help="工作區名稱；預設由檔名產生")
    command.add_argument("--workspaces", type=Path, default=Path("workspaces"), help="工作區的上層資料夾")
    command.set_defaults(run=_scan)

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
    result = scan(arguments.map, arguments.workspaces, arguments.name)
    level = result.level
    print(f"地圖：{level.name}")
    print(f"版本：{level.version or '未知'}（DataVersion {level.data_version}，{level.profile.id}）")
    print(f"檔案：{result.files}")
    if level.profile.experimental:
        print("注意：這個版本的支援是實驗性的")
    for warning in result.warnings:
        print(f"警告：{warning}")
    print(f"工作區：{result.path}")


def _export(arguments: argparse.Namespace) -> None:
    print(f"已匯出：{export(arguments.workspace, arguments.out)}")


def _rollback(arguments: argparse.Namespace) -> None:
    revision = rollback(arguments.workspace, arguments.to)
    print(f"已還原到 {arguments.to}" if revision else "內容相同，不需要還原")
