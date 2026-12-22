"""命令列入口。子指令由之後的里程碑逐一加入。"""

import argparse
from collections.abc import Sequence

from anvill10n import __version__


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="anvill10n", description="Minecraft Java 版地圖漢化工具")
    parser.add_argument("--version", action="version", version=f"anvill10n {__version__}")
    parser.parse_args(argv)
    parser.print_help()
    return 0
