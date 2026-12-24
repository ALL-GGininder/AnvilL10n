"""選配的 Gemini 引擎（不連網），以及沒有它時核心照常可用。

批次翻譯工具用 BATCH_TOOL 代替，它照 optional/gemini.py 用到的約定留下結果，不需要任何個人腳本。
"""

import json
import os
import re
import subprocess
import sys
from pathlib import Path

import pytest
from build_maps import build
from samples import record

from anvill10n.cli import main
from anvill10n.common.errors import WorkspaceError
from anvill10n.common.settings import load_settings
from anvill10n.optional import gemini
from anvill10n.optional.gemini import GeminiEngine, read_doctor
from anvill10n.translate import engines, translate
from anvill10n.translate.engines import EngineError
from anvill10n.workspace import records, scan

ROOT = Path(__file__).resolve().parent.parent

# 每一批的回覆存在 out/raw，同一個編號不會再問一次；額度用完回傳 3，有缺回傳 5
BATCH_TOOL = '''
import json, pathlib, sys
here = pathlib.Path(__file__).parent
option = lambda name: sys.argv[sys.argv.index(name) + 1]
out = pathlib.Path(option("--out"))
raw = out / "raw"
raw.mkdir(parents=True, exist_ok=True)
assert "strings" in option("--schema") or json.loads(pathlib.Path(option("--schema")).read_text(encoding="utf-8"))
mode = (here / "mode.txt").read_text()
calls = here / "calls.txt"
results, quota, stop = [], False, []
lines = pathlib.Path(option("--input")).read_text(encoding="utf-8").split("\\n")
for item in map(json.loads, filter(None, lines)):
    kept = raw / (item["id"] + ".ok.json")
    if not kept.exists():
        asked = calls.read_text().split() if calls.exists() else []
        if len(asked) >= int((here / "limit.txt").read_text()):
            quota = True
            break
        calls.write_text(" ".join([*asked, item["id"]]))
        failed = raw / f"{item['id']}.{len(asked)}.json"
        if mode == "offline":
            failed.write_text(json.dumps({"kind": "error", "detail": "network unreachable"}))
            continue
        if mode == "unguarded":
            stop.append("沒有對話紀錄")
            break
        if mode == "silent":
            failed.write_text(json.dumps({"kind": "empty"}))
            continue
        text = "still English" if mode == "bad" else "譯文"
        strings = [{"uid": s["uid"], "action": "TRANSLATE", "text": text} for s in item["strings"]]
        kept.write_text(json.dumps({"kind": "ok", "result": {"id": item["id"], "strings": strings}}))
    results.append(json.dumps({"result": json.loads(kept.read_text())["result"]}))
(out / "results.jsonl").write_text("".join(line + "\\n" for line in results), encoding="utf-8")
(out / "summary.json").write_text(json.dumps({"guard_failed": [], "stop_reasons": stop}), encoding="utf-8")
wanted = sum(1 for line in lines if line)
sys.exit(3 if quota else 5 if len(results) < wanted else 0)
'''


@pytest.fixture
def workspace(tmp_path):
    """只有自訂紀錄的工作區。"""

    def make(*found) -> Path:
        path = scan(build("snbt_1_21_8", tmp_path / "source"), tmp_path / "workspaces", "demo").path
        records.save(path, found)
        return path

    return make


def states(path: Path) -> list[tuple]:
    return [(r.status, r.translation) for r in records.load(path)]


@pytest.fixture
def agy(tmp_path, monkeypatch):
    """含有空白的路徑裡的批次工具，以及指向它的設定檔。"""
    folder = tmp_path / "batch tool"
    folder.mkdir()
    (folder / "batch.py").write_text(BATCH_TOOL, encoding="utf-8")
    (folder / "limit.txt").write_text("99")
    (folder / "mode.txt").write_text("")
    settings = f'[gemini]\nmodel = "m"\nworkers = 1\nbatch_tool = {json.dumps(str(folder / "batch.py"))}\n'
    (tmp_path / "anvill10n.toml").write_text(settings, encoding="utf-8")
    monkeypatch.chdir(tmp_path)
    return folder


def test_batch_tool_resumes_after_quota(workspace, agy, monkeypatch, tmp_path):
    monkeypatch.setattr("anvill10n.translate.chunking.TARGET_CHARS", 1)
    path = workspace(*(record(f"Text {letter}\u2028", file=letter) for letter in "abcd"))

    def run(limit: int):
        (agy / "limit.txt").write_text(str(limit))
        return translate(path, GeminiEngine(tmp_path / "work"), None)

    assert run(2).quota_exhausted
    assert [status for status, _ in states(path)].count("translated") == 2
    first = (agy / "calls.txt").read_text().split()
    assert not run(99).quota_exhausted
    assert [status for status, _ in states(path)] == ["translated"] * 4
    calls = (agy / "calls.txt").read_text().split()
    assert calls[:2] == first and len(calls) == len(set(calls)) == 4  # 已完成的沒有重送


def test_replies_survive_an_interrupted_run(workspace, agy, tmp_path):
    """回覆已經收到、但程式還沒存檔就中斷時，重跑不會再花一次額度。"""
    path = workspace(record("Text"))
    (agy / "limit.txt").write_text("1")
    for _ in range(2):
        records.save(path, [record("Text")])
        translate(path, GeminiEngine(tmp_path / "work"), None)
        assert states(path) == [("translated", "譯文")]


@pytest.mark.parametrize("mode, reason", [("offline", "連不上模型"), ("unguarded", "提前停止")])
def test_tool_failure_is_not_a_bad_translation(workspace, agy, tmp_path, mode, reason):
    """網路或工具出錯時要說出來；文字維持待翻譯，修好後重跑就能完成。"""
    path = workspace(record("Text"))
    (agy / "mode.txt").write_text(mode)
    with pytest.raises(EngineError, match=reason):
        translate(path, GeminiEngine(tmp_path / "work"), None)
    assert states(path) == [("pending", None)]
    (agy / "mode.txt").write_text("")
    translate(path, GeminiEngine(tmp_path / "work"), None)
    assert states(path) == [("translated", "譯文")]


def test_a_text_the_model_never_answers_does_not_block_the_rest(workspace, agy, tmp_path):
    path = workspace(record("Text"))
    (agy / "mode.txt").write_text("silent")
    translate(path, GeminiEngine(tmp_path / "work"), None)
    assert states(path) == [("guard_failed", None)]


def test_retry_asks_the_model_again(workspace, agy, tmp_path):
    """重翻不合格的文字時，不能拿到上次留下的回覆。"""
    path = workspace(record("Text"))
    (agy / "mode.txt").write_text("bad")
    translate(path, GeminiEngine(tmp_path / "work"), None)
    assert states(path)[0][0] == "guard_failed"
    calls = (agy / "calls.txt").read_text().split()
    assert len(calls) == len(set(calls)) == 3  # 每次重送都真的問了模型
    (agy / "mode.txt").write_text("")
    translate(path, GeminiEngine(tmp_path / "work"), None, retry_failed=True)
    assert states(path) == [("translated", "譯文")]


def test_missing_tool_is_explained(tmp_path, monkeypatch):
    monkeypatch.chdir(tmp_path)
    with pytest.raises(EngineError, match="沒有設定 model、workers、batch_tool"):
        GeminiEngine(tmp_path)
    settings = tmp_path / "anvill10n.toml"
    settings.write_text('[gemini]\nmodel="m"\nworkers=1\nbatch_tool="no/batch.py"')
    with pytest.raises(EngineError, match="找不到批次翻譯工具"):
        GeminiEngine(tmp_path).prepare()
    settings.write_text("[gemini\n")
    with pytest.raises(WorkspaceError, match="格式不正確"):
        GeminiEngine(tmp_path)


@pytest.mark.parametrize(
    ("output", "problem"),
    [
        ("[OK  ] model: gemini-x\n[OK  ] agy quota: Gemini Models\tWeekly Limit Remaining\t42%\t2030-01-01T00:00:00Z", None),
        ("[OK  ] agy quota: Gemini Models\tWeekly Limit Remaining\t0%\t2030-01-01T00:00:00Z", "2030-01-01T00:00:00Z"),
        ("[OK  ] agy quota: Claude Models\tWeekly\t0%\tX | Gemini Models\tWeekly\t7%\tY", None),
        ("[WARN] model: gemini-x not listed", "不在可用清單"),
        ("[FAIL] agy: not found", "agy: not found"),
    ],
)
def test_reading_the_environment_check(output, problem):
    result = read_doctor(output, "gemini-x")
    assert result is None if problem is None else problem in result


def test_prompt_and_payload_fit_the_limit():
    """說明加上最大的一批，不能超過批次工具的 30,000 字元。"""
    from anvill10n.translate.chunking import MAX_CHARS

    assert len(gemini.PROMPT) + MAX_CHARS < 25_000
    assert re.search(r"must_use", gemini.PROMPT)


# ---------------------------------------------------------------- 沒有選配的引擎


def test_the_settings_file_matches_the_code(monkeypatch):
    monkeypatch.chdir(ROOT)
    assert load_settings("gemini").keys() == {"model", "workers", "batch_tool"}
    assert load_settings("media").keys() == {"font"}


def test_an_engine_has_to_be_chosen(workspace, tmp_path, monkeypatch, capsys):
    """沒有指定引擎時不會把文字送出去，並說明其他的做法。"""
    path = workspace(record("Text"))
    monkeypatch.chdir(tmp_path)
    for command in (["translate", path], ["glossary", path, "--suggest"], ["media", path, "translate"]):
        assert main([*map(str, command)]) == 1
        message = capsys.readouterr().err
        assert "serve" in message and "export-table" in message and "--engine gemini" in message
    assert states(path) == [("pending", None)]


def test_an_engine_that_is_not_included_is_explained(tmp_path, monkeypatch):
    monkeypatch.setitem(sys.modules, "anvill10n.optional.gemini", None)
    with pytest.raises(EngineError, match="沒有附 gemini"):
        engines.create("gemini", tmp_path)


CORE_ONLY = """
import importlib.abc, pathlib, sys
class Refuse(importlib.abc.MetaPathFinder):
    def find_spec(self, name, path=None, target=None):
        if name.startswith("anvill10n.optional"):
            raise ModuleNotFoundError(name)
sys.meta_path.insert(0, Refuse())
import tables
from anvill10n import cli
from anvill10n.translate.engines import FakeEngine
from anvill10n.translate.progress import Progress
import anvill10n.serve

def run(*arguments):
    assert cli.main([*map(str, arguments)]) == 0, arguments

source, folder = map(pathlib.Path, sys.argv[1:])
run("scan", source, "--name", "demo", "--workspaces", folder / "ws")
path = folder / "ws/demo"
run("extract", path)
for part in ("names", "text"):
    sheet = folder / f"{part}.xlsx"
    run("export-table", path, sheet)
    names = {name.source: name.target for name in Progress(path).names.values() if name.target}
    tables.fill(sheet, lambda source: FakeEngine().text(source, names))
    run("import-table", path, sheet, "--apply")
    run("glossary", path, "--lock")
assert Progress(path).stage() == "done", Progress(path).summary()
for command in ("build", "validate", "export", "snapshots"):
    run(command, path)
run("visual", path, "--no-images")
run("restore", path, "0001")
"""


def test_the_core_works_without_personal_tools(tmp_path):
    """使用者資料夾是空的、沒有設定檔、也沒有附選配的模組：從匯入做到匯出。"""
    home = tmp_path / "home"
    home.mkdir()
    environment = {key: value for key, value in os.environ.items() if not key.startswith(("RGS_", "PYTHON"))}
    environment |= {"USERPROFILE": str(home), "HOME": str(home), "PYTHONUTF8": "1"}
    environment["PYTHONPATH"] = os.pathsep.join(map(str, (ROOT / "src", ROOT / "tests")))
    source = build("snbt_1_21_8", tmp_path / "source")
    result = subprocess.run(
        [sys.executable, "-c", CORE_ONLY, str(source), str(tmp_path)],
        cwd=home, env=environment, capture_output=True, encoding="utf-8",
    )  # fmt: skip
    assert result.returncode == 0, result.stdout + result.stderr
    assert (tmp_path / "ws/demo/out").is_dir()
