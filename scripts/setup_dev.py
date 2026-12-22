"""建立開發環境：.venv、鎖定版本的套件，並讓 .venv 找得到 src。可重複執行。"""

import ast
import subprocess
import sys
import venv
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
VENV = ROOT / ".venv"


def main() -> None:
    if sys.version_info < (3, 14):
        sys.exit(f"需要 Python 3.14 以上，目前是 {sys.version.split()[0]}")
    python = VENV / ("Scripts/python.exe" if sys.platform == "win32" else "bin/python")
    if not python.exists():
        venv.create(VENV, with_pip=True)
    subprocess.run(
        [python, "-m", "pip", "install", "--disable-pip-version-check", "--quiet",
         "--only-binary", ":all:", "-r", ROOT / "requirements.lock"],
        check=True,
    )
    site = subprocess.run(
        [python, "-c", "import sysconfig; print(ascii(sysconfig.get_path('purelib')))"],
        check=True, capture_output=True, text=True,
    ).stdout.strip()
    # 用 .pth 指向 src，不必另外下載打包工具
    Path(ast.literal_eval(site)).joinpath("anvill10n.pth").write_text(f"{ROOT / 'src'}\n", encoding="utf-8")
    subprocess.run([python, "-m", "anvill10n", "--version"], check=True)


if __name__ == "__main__":
    main()
