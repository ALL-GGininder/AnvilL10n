"""列出使用說明裡可能要改的地方，給人看，不擋合併。只用標準函式庫。

    python tools/check_guide.py                       對照目前的程式
    python tools/check_guide.py --source <資料夾>     對照另一份程式，例如目前的正式版：git archive v3.0.2 | tar -x -C <資料夾>

列出來的不一定是錯的：「」也用來引用別的軟體或句子。寫法的規定在更新計畫 v8.0 第 4 節。
"""

import argparse
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PAGES = ("docs/usage.md", "docs/guide/*.md")
SOURCES = ("toolkit/ui/src/**/*.ts", "toolkit/crates/*/src/**/*.rs", "toolkit/src-tauri/src/**/*.rs", "src/anvill10n/**/*.py")
LONG = 2000  # 字；超過就考慮拆開
STEPS = 8
NOT_SPLIT = ("命令列.md",)
WORDS = {
    "材質包": "資源包", "命令方塊": "指令方塊", "漢化": "中文地圖或翻譯", "快照": "紀錄", "頁籤": "分頁", "Agent": "AI 助理",
}  # fmt: skip
# Windows、遊戲、瀏覽器和其他程式的文字，不在我們的程式裡
OTHERS = {
    "解壓縮全部", "在終端機中開啟", "命令提示字元", "已安裝的應用程式", "存取被拒", "文件", "其他資訊", "仍要執行", "選項", "資源包", "完成", "和平",
    "繁體中文（台灣）", "設定 → 開發人員 → 編輯設定",
}  # fmt: skip

CODE = re.compile(r"^ *```.*?^ *```|`[^`\n]*`", re.S | re.M)
LINK = re.compile(r"!?\[([^\]]*)\]\([^)]*\)")
WIDE = r"[\u3400-\u9fff\w]"


def plain(text: str) -> str:
    """去掉程式碼、連結的網址和圖片，換行不變，行號才對得上。"""
    return LINK.sub(r"\1", CODE.sub(lambda found: re.sub(r"[^\n]", "", found[0]), text))


def known(quoted: str, source: str) -> bool:
    """「還有 … 筆」的「…」是會變的部分，前後分開找。"""
    parts = [part.strip() for part in re.split(r"…|\d+", quoted)]
    return quoted in OTHERS or all(part in source for part in parts)


def check(name: str, text: str, source: str) -> list[str]:
    text = plain(text)
    found = []
    if name not in NOT_SPLIT and (size := len(re.sub(r"[\s|:#*>-]", "", text))) > LONG:
        found.append(f"{name}：{size} 字，考慮拆開")
    steps = 0
    for at, line in enumerate(text.split("\n"), 1):
        where = f"{name}:{at}"
        found += [f"{where}：程式裡找不到「{q}」" for q in re.findall(r"「([^「」]+)」", line) if not known(q, source)]
        unquoted = re.sub(r"「[^「」]*」", "", line)
        found += [f"{where}：「{word}」建議寫成{better}" for word, better in WORDS.items() if word in unquoted]
        # 結尾的 ** 前面是標點、後面緊接著字時，GitHub 不會變粗，會直接顯示星號
        for bold in re.finditer(r"\*\*[^*]+\*\*", line):
            if re.search(r"[。，：；！？）」]\*\*$", bold[0]) and re.match(WIDE, line[bold.end() :]):
                found.append(f"{where}：這段粗體不會生效：{bold[0]}")
        number = re.match(r"(\d+)\. ", line)
        steps = int(number[1]) if number else 0 if re.match(r"\S", line) else steps
        if number and steps == STEPS + 1:
            found.append(f"{where}：超過 {STEPS} 步，考慮分成小節")
    return found


def main() -> int:
    parser = argparse.ArgumentParser(description="列出使用說明裡可能要改的地方")
    parser.add_argument("--source", type=Path, default=ROOT, help="對照哪一份程式")
    source_root = parser.parse_args().source
    source = "\n".join(path.read_text("utf-8") for pattern in SOURCES for path in sorted(source_root.glob(pattern)))
    if not source:
        sys.exit(f"{source_root} 裡沒有程式")
    found = [line for pattern in PAGES for page in sorted(ROOT.glob(pattern)) for line in check(page.name, page.read_text("utf-8"), source)]
    print("\n".join([*found, f"共 {len(found)} 項，不一定都要改"]))
    return 0


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.exit(main())
