"""做內建字型：從 GNU Unifont 的點陣檔取出需要的字。

用法（Python 3.12，不需要其他套件）：
    python -I toolkit/scripts/make_font.py unifont-17.0.05.bdf.gz [語言檔.json …]

- 點陣檔從 https://unifoundry.com/pub/unifont/ 下載，以 SIL OFL 1.1 授權；**不要用遊戲裡的 unifont.zip**。
- 語言檔（選用）只用來知道要涵蓋哪些字，內容不會寫進任何檔案；沒有指定時沿用 required.txt 已有的字。
- 輸出在 crates/theme/font/：unifont-subset.zip（和遊戲相同的 .hex 格式）與 required.txt（要涵蓋的漢字與標點）。
"""

import gzip
import io
import json
import sys
import zipfile
from pathlib import Path

TOOLKIT = Path(__file__).resolve().parent.parent
FONT = TOOLKIT / "crates" / "theme" / "font"


def big5() -> set[str]:
    found = set()
    for lead in range(0xA1, 0xFA):
        for trail in [*range(0x40, 0x7F), *range(0xA1, 0xFF)]:
            for codec in ("big5", "cp950"):
                try:
                    found.add(bytes([lead, trail]).decode(codec))
                except UnicodeDecodeError:
                    pass
    # cp950 的造字區沒有對應的字形。
    return {c for c in found if not 0xE000 <= ord(c) <= 0xF8FF}


def glyphs(bdf: Path) -> dict[int, str]:
    """字碼 → .hex 格式的點陣（8 點寬是 32 個十六進位字元，16 點寬是 64 個）。"""
    found, code, rows = {}, 0, None
    with gzip.open(bdf, "rt", encoding="utf-8") as lines:
        for line in lines:
            line = line.strip()
            if line.startswith("ENCODING "):
                code = int(line.split()[1])
            elif line == "BITMAP":
                rows = []
            elif line == "ENDCHAR":
                assert rows is not None and len(rows) == 16, f"U+{code:04X} 不是 16 點高"
                found[code], rows = "".join(rows), None
            elif rows is not None:
                rows.append(line)
    return found


def main() -> None:
    sys.stdout.reconfigure(encoding="utf-8")
    source, *langs = map(Path, sys.argv[1:])
    listed = FONT / "required.txt"
    required = set(listed.read_text(encoding="utf-8")) if listed.exists() else set()
    for lang in langs:
        required |= {c for text in json.loads(lang.read_text(encoding="utf-8")).values() for c in text}
    interface = {c for f in (TOOLKIT / "ui" / "src").rglob("*.ts") for c in f.read_text(encoding="utf-8")}
    required = {c for c in required if ord(c) > 0x7E and c.isprintable()}

    have = glyphs(source)
    wanted = big5() | required | interface | set(map(chr, range(0x20, 0x7F))) | set(map(chr, range(0xA1, 0x100)))
    # 全形空白沒有點，但寬度要對，所以也要留。
    wanted = {ord(c) for c in wanted if c.isprintable() or c == "\u3000"}
    kept = sorted(wanted & have.keys())
    missing = sorted({ord(c) for c in required} - have.keys())

    text = "".join(f"{code:04X}:{have[code]}\n" for code in kept)
    packed = io.BytesIO()
    with zipfile.ZipFile(packed, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
        # 固定時間，重跑的結果才會相同。
        archive.writestr(zipfile.ZipInfo("unifont-subset.hex", (2026, 1, 1, 0, 0, 0)), text, zipfile.ZIP_DEFLATED, 9)
    FONT.mkdir(parents=True, exist_ok=True)
    (FONT / "unifont-subset.zip").write_bytes(packed.getvalue())
    listed.write_text("".join(sorted(required)), encoding="utf-8", newline="")
    print(f"{len(kept)} 個字，{len(packed.getvalue()):,} 位元組；語言檔用到 {len(required)} 個非英數字")
    if missing:
        print("Unifont 沒有的字（介面會改用系統字型）：", " ".join(f"U+{code:04X}" for code in missing))


if __name__ == "__main__":
    main()
