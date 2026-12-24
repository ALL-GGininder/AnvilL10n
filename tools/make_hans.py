"""由 OpenCC 的字典產生 src/anvill10n/translate/hans_data.py（簡體字 → 正體字）。

    python tools/make_hans.py <opencc 的 dictionary 資料夾>

字典取自 PyPI 的 opencc-python-reimplemented 0.1.7（Apache License 2.0），用到
STCharacters.txt 與 TWVariants.txt。只收錄「一定要換成別的字」的字；繁簡共用、要看詞的字不在
這裡，規則寫在 src/anvill10n/translate/hans.py。
"""

import sys
from pathlib import Path

OUTPUT = Path(__file__).resolve().parent.parent / "src/anvill10n/translate/hans_data.py"
WIDTH = 50  # 一行放幾組

HEADER = '''\
"""簡體字與對應的正體字，兩個字一組。由 tools/make_hans.py 產生，不要手動修改。

資料取自 OpenCC（https://github.com/BYVoid/OpenCC）的 STCharacters 與 TWVariants，
由 BYVoid 與貢獻者製作，Apache License 2.0；授權全文在 licenses/OpenCC.txt，聲明在
licenses/OpenCC-NOTICE.txt。
只取出其中一部分，並改用台灣的字形。
"""

'''


def table(path: Path) -> dict[str, list[str]]:
    lines = path.read_text(encoding="utf-8-sig").splitlines()
    return {key: values.split() for key, _, values in (line.partition("\t") for line in lines) if values}


def main() -> None:
    folder = Path(sys.argv[1])
    taiwan = {key: values[0] for key, values in table(folder / "TWVariants.txt").items()}
    pairs = []
    for simplified, values in sorted(table(folder / "STCharacters.txt").items()):
        # 對應的字換成台灣字形後和原本相同的（例如 群、峰），本來就是正體字
        if simplified not in values and (target := taiwan.get(values[0], values[0])) != simplified:
            pairs.append(simplified + target)
    lines = ["".join(pairs[start : start + WIDTH]) for start in range(0, len(pairs), WIDTH)]
    body = "PAIRS = (\n" + "".join(f'    "{line}"\n' for line in lines) + ")\n"
    OUTPUT.write_text(HEADER + body, encoding="utf-8", newline="\n")
    print(f"{len(pairs)} 個字：{OUTPUT}")


if __name__ == "__main__":
    main()
