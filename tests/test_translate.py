import json
import re
from pathlib import Path

import pytest
from build_maps import IDS, build
from samples import record

from anvill10n import engines, glossary, records
from anvill10n.cli import main
from anvill10n.engines import Batch, EngineError, FakeEngine, GeminiEngine, Replies, Reply, read_doctor
from anvill10n.extract import extract
from anvill10n.glossary import OfficialTerms, Term
from anvill10n.translate import REPORT, suggest_terms, translate
from anvill10n.workspace import scan

ROOT = Path(__file__).resolve().parent.parent


class Script(FakeEngine):
    """依照函式回覆；函式收到一筆文字與它是第幾次嘗試，回傳譯文、None（不回覆）或 Reply。"""

    def __init__(self, answer, quota_after: int | None = None) -> None:
        self.answer = answer
        self.batches: list[Batch] = []
        self.tries: dict[str, int] = {}
        self.quota_after = quota_after

    def translate(self, batches):
        replies = {}
        for batch in batches:
            if self.quota_after is not None and len(self.batches) >= self.quota_after:
                return Replies(replies, True)
            self.batches.append(batch)
            for item in batch.strings:
                self.tries[item["uid"]] = self.tries.get(item["uid"], 0) + 1
                answer = self.answer(item, self.tries[item["uid"]])
                if answer is not None:
                    replies[item["uid"]] = answer if isinstance(answer, Reply) else Reply(False, answer)
        return Replies(replies)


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


@pytest.mark.parametrize("map_id", IDS)
def test_every_pending_text_gets_a_result(map_id, tmp_path):
    path = scan(build(map_id, tmp_path / "source"), tmp_path / "workspaces", "demo").path
    before = extract(path).records
    report = translate(path, FakeEngine(), None)
    after = records.load(path)
    assert [r.uid for r in after] == [r.uid for r in before]
    for old, new in zip(before, after):
        if old.status == records.PENDING:
            assert new.status == records.TRANSLATED and new.translation
        else:
            assert new == old
    assert report.requested == sum(r.status == records.PENDING for r in before)
    assert json.loads((path / REPORT).read_text(encoding="utf-8"))["counts"] == {"translated": report.requested}


def test_rejected_translations_are_sent_again_with_the_reason(workspace):
    path = workspace(record("<1>x"), record("Good", line=2))
    engine = Script(lambda item, attempt: "好" if item["text"] == "Good" else ("沒有標記 <1/>" if attempt == 1 else "\\<1>好"))
    translate(path, engine, None)
    assert states(path) == [("translated", "\\<1>好"), ("translated", "好")]
    [first, second] = engine.batches
    assert [item["text"] for item in second.strings] == ["\\<1>x"]
    assert second.strings[0]["previous"] == "沒有標記 <1/>"
    assert "原文沒有標記" in second.strings[0]["problems"][0]


def test_gives_up_after_three_attempts(workspace):
    path = workspace(record("Never"), record("Silent", line=2))
    engine = Script(lambda item, attempt: "still English" if item["text"] == "Never" else None)
    report = translate(path, engine, None)
    assert set(engine.tries.values()) == {3}
    [never, silent] = records.load(path)
    assert (never.status, never.translation) == ("guard_failed", "still English")
    assert "沒有中文" in never.reason and "沒有回傳" in silent.reason
    assert [failure["source"] for failure in report.failures] == ["Never", "Silent"]

    assert translate(path, FakeEngine(), None).requested == 0
    translate(path, FakeEngine(), None, retry_failed=True)
    assert [status for status, _ in states(path)] == ["translated", "translated"]


def test_model_may_skip(workspace):
    path = workspace(record("debug_id_7"))
    translate(path, Script(lambda item, attempt: Reply(True, "debug_id_7")), None)
    [found] = records.load(path)
    assert (found.status, found.reason, found.translation) == ("skip", "model_skip", None)


def test_unknown_ids_are_ignored(workspace):
    path = workspace(record("One"))

    class Extra(FakeEngine):
        def translate(self, batches):
            replies = super().translate(batches).by_uid
            return Replies(replies | {"unknown": Reply(False, "多的")})

    translate(path, Extra(), None)
    assert [status for status, _ in states(path)] == ["translated"]


def test_quota_stops_and_the_next_run_continues(workspace, monkeypatch):
    monkeypatch.setattr("anvill10n.chunking.TARGET_CHARS", 1)
    path = workspace(*(record(f"Text {letter}", file=letter) for letter in "abcd"))
    engine = Script(lambda item, attempt: "好", quota_after=2)
    report = translate(path, engine, None)
    assert report.quota_exhausted
    assert [status for status, _ in states(path)] == ["translated", "translated", "pending", "pending"]
    engine = Script(lambda item, attempt: "好")
    assert not translate(path, engine, None).quota_exhausted
    assert [item["text"] for batch in engine.batches for item in batch.strings] == ["Text c", "Text d"]


def test_names_come_first_and_are_shared(workspace):
    path = workspace(
        record("Beware the Ancient Golem!"),
        record("Ancient Golem", "bossbar", "b"),
        record("Ancient Golem", "entity_name", "c"),
        record(["", {"text": "Ancient", "color": "red"}, " Golem"], "item_name", "d"),
    )

    def answer(item, attempt):
        if item["text"].startswith("Beware"):
            return "小心魔像！"
        if "<1>" in item["text"]:
            return "<1>古代</1>魔像" if attempt == 1 else "<1>遠古</1>魔像"
        return "遠古魔像"

    engine = Script(answer)
    translate(path, engine, None)
    assert [text for _, text in states(path)] == ["小心魔像！", "遠古魔像", "遠古魔像", "<1>遠古</1>魔像"]
    assert engine.batches[0].strings[0]["context"] == "Beware the Ancient Golem!"
    assert engine.batches[-1].must_use == {"Ancient Golem": "遠古魔像"}

    # 之後新增的同名物品沿用先前的譯名，不再詢問
    records.save(path, [*records.load(path), record("Ancient Golem", "item_name", "e")])
    engine = Script(answer)
    translate(path, engine, None)
    assert engine.batches == [] and states(path)[-1] == ("translated", "遠古魔像")


def test_descriptions_translated_earlier_are_reused(workspace):
    """先後兩次翻譯的同一句說明要相同，物品才能堆疊。"""
    path = workspace(record("Heals you.", "item_lore", "a"))
    translate(path, Script(lambda item, attempt: "恢復生命。"), None)
    records.save(path, [*records.load(path), record("Heals you.", "item_lore", "b"), record("Heals you.", file="c")])
    engine = Script(lambda item, attempt: "它會治療你。")
    translate(path, engine, None)
    assert [text for _, text in states(path)] == ["恢復生命。", "恢復生命。", "它會治療你。"]


def test_a_rejected_name_is_not_reused(workspace):
    """伺服器不接受的譯名要真的重翻，不能又拿回同一個。"""
    first, second = record("Old Key", "item_name", "a"), record("Old Key", "item_name", "b")
    first.status, first.translation = records.PATCHED, "壞掉的"
    path = workspace(first, second)
    engine = Script(lambda item, attempt: "舊鑰匙")
    translate(path, engine, None, feedback={second.uid: ("壞掉的", ["遊戲無法載入"])}, only={second.uid})
    assert states(path)[1] == ("translated", "舊鑰匙")


def test_commands_explain_what_is_missing(tmp_path, capsys):
    path = scan(build("json_1_21_4", tmp_path / "source"), tmp_path / "workspaces", "demo").path
    assert main(["translate", str(path), "--engine", "fake"]) == 1
    assert "請先執行 extract" in capsys.readouterr().err
    assert main(["extract", str(tmp_path / "missing")]) == 1
    assert "這不是工作區" in capsys.readouterr().err
    assert main(["apply", str(tmp_path), "--batch", "1"]) == 1
    assert "這不是工作區" in capsys.readouterr().err


def test_locked_and_official_names_are_sent(workspace):
    path = workspace(record("Mara wants a Diamond Sword"), record("Nothing here", line=2))
    glossary.save(path, [Term("Mara", "瑪拉", True), Term("Tom", "湯姆", True), Term("Diamond", "鑽", False)])
    engine = Script(lambda item, attempt: "瑪拉想要鑽石劍" if "Mara" in item["text"] else "空")
    translate(path, engine, OfficialTerms({"Diamond Sword": ["鑽石劍"], "Map": ["地圖"]}, "test"))
    [batch] = engine.batches
    assert batch.must_use == {"Mara": "瑪拉"}
    assert batch.reference == {"Diamond Sword": ["鑽石劍"]}


def test_limit(workspace):
    path = workspace(*(record(f"Text {number}", line=number) for number in range(9)))
    assert translate(path, FakeEngine(), None, limit=4).requested == 4
    assert [status for status, _ in states(path)].count("pending") == 5


def test_oversized_text_is_left_to_the_user(workspace):
    path = workspace(record("word " * 5000))
    translate(path, FakeEngine(), None)
    assert [(r.status, r.reason) for r in records.load(path)] == [("manual", "too_long")]


def test_suggested_names_are_not_locked(workspace):
    path = workspace(record("Mara: Hello there."), record("Tom: Hi.", line=2))
    glossary.save(path, [Term("Tom", "湯姆", True)])
    engine = Script(lambda item, attempt: "瑪拉")
    assert suggest_terms(path, engine, None) == 1
    terms = {term.source: (term.target, term.locked) for term in glossary.load(path)}
    assert terms == {"Mara": ("瑪拉", False), "Tom": ("湯姆", True)}


def test_command_line(tmp_path, capsys):
    path = scan(build("json_1_21_4", tmp_path / "source"), tmp_path / "workspaces", "demo").path
    extract(path)
    assert main(["translate", str(path), "--engine", "fake"]) == 0
    assert "translated 20" in capsys.readouterr().out


# ---------------------------------------------------------------- Gemini（不連網）

FAKE_AGY = '''
import json, os, pathlib, sys, uuid
here = pathlib.Path(__file__).parent
prompt = sys.argv[sys.argv.index("-p") + 1]
state = here / "calls.txt"
calls = state.read_text().split() if state.exists() else []
if len(calls) >= int((here / "limit.txt").read_text()):
    print("RESOURCE_EXHAUSTED: quota exceeded (429)", file=sys.stderr); sys.exit(1)
items = [json.loads(line) for line in prompt.split("\\n") if line.startswith('{"id"')]
state.write_text(" ".join([*calls, *(item["id"] for item in items)]))
mode = (here / "mode.txt").read_text()
if mode == "offline":
    print("network unreachable", file=sys.stderr); sys.exit(1)
name = f"conversation-{uuid.uuid4().hex}"
if mode != "unguarded":  # 批次工具會核對對話紀錄，確認模型沒有動用工具
    logs = pathlib.Path(os.environ["RGS_AGY_BRAIN"], name, ".system_generated", "logs")
    logs.mkdir(parents=True)
    step = {"step_index": 1, "type": "PLANNER_RESPONSE", "tool_calls": []}
    (logs / "transcript_full.jsonl").write_text(json.dumps(step))
text = "still English" if mode == "bad" else "譯文"
answer = [{"id": item["id"], "strings": [
    {"uid": s["uid"], "action": "TRANSLATE", "text": text} for s in item["strings"]]} for item in items]
output = {"items": [] if mode == "silent" else answer}
print(json.dumps({"conversation_id": name, "status": "SUCCESS", "structured_output": output}))
'''


@pytest.fixture
def agy(tmp_path, monkeypatch):
    monkeypatch.chdir(ROOT)
    if not Path(engines.load_settings()["batch_tool"]).expanduser().is_file():
        pytest.skip("沒有安裝批次翻譯工具")
    folder = tmp_path / "agy"
    folder.mkdir()
    (folder / "agy.py").write_text(FAKE_AGY, encoding="utf-8")
    (folder / "limit.txt").write_text("99")
    (folder / "mode.txt").write_text("")
    monkeypatch.setenv("RGS_AGY", str(folder / "agy.py"))
    monkeypatch.setenv("RGS_AGY_BRAIN", str(folder / "brain"))
    monkeypatch.setattr(GeminiEngine, "prepare", lambda self: None)
    return folder


def test_batch_tool_resumes_after_quota(workspace, agy, monkeypatch, tmp_path):
    monkeypatch.setattr("anvill10n.chunking.TARGET_CHARS", 1)
    path = workspace(*(record(f"Text {letter}\u2028", file=letter) for letter in "abcd"))

    def run(limit: int):
        (agy / "limit.txt").write_text(str(limit))
        engine = GeminiEngine(tmp_path / "work")
        engine.workers = 1
        return translate(path, engine, None)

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
    with pytest.raises(EngineError, match="設定檔"):
        GeminiEngine(tmp_path)
    (tmp_path / "anvill10n.toml").write_text('[translate]\nmodel="m"\nworkers=1\nbatch_tool="no/batch.py"')
    with pytest.raises(EngineError, match="找不到批次翻譯工具"):
        GeminiEngine(tmp_path).prepare()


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
    from anvill10n.chunking import MAX_CHARS

    assert len(engines.PROMPT) + MAX_CHARS < 25_000
    assert re.search(r"must_use", engines.PROMPT)
