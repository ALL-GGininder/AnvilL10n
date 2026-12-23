# PyInstaller 的設定；由 tools/package.py 執行，產生 dist/anvill10n-component/
import os
from pathlib import Path

from PyInstaller.utils.hooks import collect_data_files

SRC = Path(SPECPATH).parent / "src"
NAME = "anvill10n-component"

# 用不到的套件與功能；有些套件會順便匯入，不排除就會一起包進去
EXCLUDES = [
    "anvill10n.optional",  # 選配的 Gemini；沒有它時程式會說明其他做法
    "numpy", "hypothesis", "pytest", "_pytest", "setuptools", "pkg_resources", "pip",
    "prompt_toolkit", "pygments", "rich", "wcwidth", "tkinter", "unittest", "pydoc", "pydoc_data", "pdb", "_pyrepl",
    "beet.toolchain.cli", "beet.toolchain.commands", "beet.pytest_plugin", "mecha.contrib", "mecha.cli", "mcp.cli",
    "PIL._avif", "PIL._webp", "PIL._imagingcms", "PIL._imagingtk", "PIL.ImageTk", "PIL.ImageQt", "PIL.ImageShow",
]  # fmt: skip


def needed(source: str) -> bool:
    """mecha 每個遊戲版本一份指令表；這個工具只支援 1.17 起的版本。"""
    return not Path(source).name.startswith(("1_14", "1_15", "1_16"))


analysis = Analysis(
    [os.environ["ANVILL10N_ENTRY"]],
    pathex=[str(SRC)],
    datas=[
        *collect_data_files("anvill10n", excludes=["licenses/*"]),
        *(pair for pair in collect_data_files("mecha") if needed(pair[0])),
        *collect_data_files("beet"),
    ],
    excludes=EXCLUDES,
)
executable = EXE(
    PYZ(analysis.pure),
    analysis.scripts,
    [("X utf8", None, "OPTION")],  # 和系統的語言設定無關，讀寫都用 UTF-8
    exclude_binaries=True,
    name=NAME,
    console=True,
    upx=False,  # 壓縮過的執行檔更容易被防毒誤判
    version=os.environ["ANVILL10N_VERSION_INFO"],
)
COLLECT(executable, analysis.binaries, analysis.datas, name=NAME, upx=False)
