"""在另一個程序執行 CLI，並在指定的階段停住，讓測試可以強制結束它或趁機執行別的指令。

python driver.py <階段> <marker 檔> <go 檔> <CLI 參數…>
到達階段時建立 marker，等到 go 出現才繼續。階段：
  write:N   apply 寫第 N 個地圖檔之前（N 從 0 起）
  tmp:N     第 N 個地圖檔的暫存檔已寫好、還沒換上去
  applied   地圖檔都寫好，還沒寫 l10n/applied.json
  commit    applied.json 已寫好，還沒 commit
  save      strings.jsonl 已讀入、還沒存回去
  engine    translate 已讀入 strings.jsonl，正在等模型回覆
"""

import sys
import time
from pathlib import Path


def install(stage: str, reached) -> None:
    """在 stage 呼叫 reached()；測試也直接用它來丟例外。"""
    from anvill10n import patch, records, translate
    from anvill10n.engines import FakeEngine

    name, _, number = stage.partition(":")
    original_write, original_commit = patch.write_atomic, patch.commit
    original_save, original_translate = records.save, FakeEngine.translate
    written = []

    def write(path, data):
        if path.name == "applied.json":
            if name == "applied":
                reached()
        else:
            if name == "write" and len(written) == int(number):
                reached()
            if name == "tmp" and len(written) == int(number):
                path.parent.mkdir(parents=True, exist_ok=True)
                path.with_name(path.name + ".tmp").write_bytes(data)
                reached()
            written.append(path)
        original_write(path, data)

    def commit(*arguments):
        if name == "commit":
            reached()
        return original_commit(*arguments)

    def save(*arguments):
        if name == "save":
            reached()
        original_save(*arguments)

    def reply(self, batches):
        if name == "engine":
            reached()
        return original_translate(self, batches)

    patch.write_atomic, patch.commit = write, commit
    records.save, FakeEngine.translate = save, reply
    assert translate.records is records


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

    install(stage, reached)
    from anvill10n.cli import main as cli

    return cli(arguments)


if __name__ == "__main__":
    raise SystemExit(main())
