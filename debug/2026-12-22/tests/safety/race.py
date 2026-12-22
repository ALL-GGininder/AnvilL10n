"""不加任何暫停，直接同時啟動兩個 CLI 程序，統計自然發生的衝突。用法：race.py <次數>"""

import subprocess
import sys
from collections import Counter

import conftest  # noqa: F401  設定路徑與暫存資料夾
from conftest import HERE
from helpers import translated_workspace

from anvill10n import patch, records
from anvill10n.workspace import remove_tree

MAP = "snbt_1_21_8"


def start(*arguments):
    return subprocess.Popen(
        [sys.executable, "-X", "utf8", "-m", "anvill10n", *map(str, arguments)],
        cwd=HERE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding="utf-8",
    )  # fmt: skip


def trial(second: tuple) -> str:
    folder = HERE / "tmp/race"
    remove_tree(folder)
    path = translated_workspace(MAP, folder)
    found = records.load(path)
    late = [r for r in found if patch.batch_of(r) == 3 and r.status == "translated"]
    if second[0] == "translate":
        for r in late:
            r.status, r.translation = records.PENDING, None
        records.save(path, found)
    one = start("apply", path, "--batch", 2)
    two = start(second[0], path, *second[1:])
    outputs = [process.communicate()[0] for process in (one, two)]
    codes = one.returncode, two.returncode
    after = {r.uid: r for r in records.load(path)}
    notes = []
    if second[0] == "translate":
        if lost := sum(after[r.uid].translation is None for r in late):
            notes.append(f"遺失譯文 {lost}/{len(late)}")
    states = {r.status for r in after.values() if patch.batch_of(r) == 2 and r.translation}
    if states != {"patched"}:
        notes.append(f"第 2 批已寫入，但狀態是 {sorted(states)}")
    if second[0] == "apply":
        text = (path / "map/datapacks/quest.zip/data/quest/function/shop.mcfunction").read_text(encoding="utf-8")
        notes += ["第 2 批的譯文不在地圖裡"] if "Rusty Sword" in text else []
        notes += ["第 4 批的譯文不在地圖裡"] if "Blacksmith" in text else []
    for output in outputs:
        lines = [line for line in output.splitlines() if "錯誤" in line or "Error" in line]
        notes += [line[:110].replace(str(path), "…") for line in lines[-1:]]
    return f"{codes} " + ("；".join(notes) or "正常")


if __name__ == "__main__":
    for second in (("translate", "--engine", "fake"), ("apply", "--batch", 4), ("export",)):
        results = Counter(trial(second) for _ in range(int(sys.argv[1])))
        print("apply --batch 2 同時執行", *second)
        for result, count in results.most_common():
            print(f"  {count} 次：{result}")
    remove_tree(HERE / "tmp/race")
