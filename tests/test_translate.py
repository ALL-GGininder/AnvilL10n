import json
from pathlib import Path

import pytest
from build_maps import IDS, build
from samples import record

from anvill10n.cli import main
from anvill10n.extract import extract
from anvill10n.translate import glossary, suggest_terms, translate
from anvill10n.translate.engines import Batch, FakeEngine, Replies, Reply
from anvill10n.translate.glossary import OfficialTerms, Term
from anvill10n.translate.session import REPORT
from anvill10n.workspace import records, scan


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
    monkeypatch.setattr("anvill10n.translate.chunking.TARGET_CHARS", 1)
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
    first.status, first.translation = records.TRANSLATED, "壞掉的"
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
    assert main(["build", str(tmp_path)]) == 1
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
