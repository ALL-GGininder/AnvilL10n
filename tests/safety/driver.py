"""在另一個程序執行 CLI，並在指定的階段停住，讓測試可以強制結束它或趁機執行別的指令。

python driver.py <階段> <marker 檔> <go 檔> <CLI 參數…>
到達階段時建立 marker，等到 go 出現才繼續。階段：
  capture   build 已鎖住譯文，還沒存快照
  write:N   寫第 N 個成品檔之前（N 從 0 起）；這時已經解除譯文的鎖
  check     成品都寫好，還沒檢查
  ready     新的成品做好了，還沒換上
  swap      舊的成品已經移開，新的還沒換上
  replace   restore 已存好目前的狀態並留下記號，還沒動譯文
  half      restore 換到一半
  strings   restore 正要換掉 strings.jsonl
  snapshot  正要寫入快照的內容
  exported  export 的檔案都寫好，還沒改成正式的名稱
  save      strings.jsonl 已讀入、還沒存回去
  engine    translate 已讀入 strings.jsonl，正在等模型回覆
"""

import sys
import time
from contextlib import contextmanager
from pathlib import Path


@contextmanager
def installed(stage: str, reached):
    """在 stage 呼叫 reached()；測試也直接用它來丟例外。"""
    from anvill10n import workspace
    from anvill10n.build import rebuild as build
    from anvill10n.build import snapshots
    from anvill10n.translate.engines import FakeEngine
    from anvill10n.workspace import exporting, products, records

    name, _, number = stage.partition(":")
    originals, counts = [], {}

    def hook(owner, attribute, wanted, when=lambda *_: True, after=0):
        original = getattr(owner, attribute)
        originals.append((owner, attribute, original))

        def replacement(*arguments, **options):
            if name == wanted and when(*arguments):
                counts[wanted] = counts.get(wanted, 0) + 1
                if counts[wanted] == after + 1:
                    reached()
            return original(*arguments, **options)

        setattr(owner, attribute, replacement)

    hook(snapshots, "capture", "capture")
    hook(build, "_put", "write", after=int(number or 0))
    hook(build, "validate", "check")
    hook(workspace, "swap_in", "ready")
    hook(products, "rename", "swap", lambda source, target: source.name == workspace.NEW)
    hook(snapshots, "finish_restore", "replace")
    hook(snapshots, "write_atomic", "half", lambda path, data: path.name == "glossary.json")
    hook(snapshots, "write_atomic", "strings", lambda path, data: path.name == "strings.jsonl")
    hook(snapshots, "write_atomic", "snapshot", lambda path, data: path.parent.name == "data")
    hook(exporting, "rename", "exported", lambda source, target: source.name == "result")
    hook(records, "save", "save")
    hook(FakeEngine, "translate", "engine")
    try:
        yield
    finally:
        for owner, attribute, original in reversed(originals):
            setattr(owner, attribute, original)


def main() -> int:
    stage, marker, go, *arguments = sys.argv[1:]
    marker, go = Path(marker), Path(go)

    def reached():
        if marker.exists():
            return
        marker.write_text("reached")
        deadline = time.monotonic() + 60
        while not go.exists():
            if time.monotonic() > deadline:
                raise SystemExit("driver: 等太久")
            time.sleep(0.02)

    from anvill10n.cli import main as cli

    with installed(stage, reached):
        return cli(arguments)


if __name__ == "__main__":
    raise SystemExit(main())
