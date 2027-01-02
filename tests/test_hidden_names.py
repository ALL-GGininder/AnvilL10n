"""因為玩家名稱遮住的文字：使用者看得到原文，可以自己填譯文；Agent 從頭到尾都拿不到。"""

from dataclasses import replace

import pytest
from agents import agent, run, ui, work
from test_serve import imported, tellraw

from anvill10n import workspace as workspaces
from anvill10n.build import build
from anvill10n.common.errors import WorkspaceError
from anvill10n.extract import extract, players
from anvill10n.media import pictures
from anvill10n.server import servercheck
from anvill10n.serve import agent_tools
from anvill10n.translate import glossary, suggest_terms, table, translate
from anvill10n.translate.chunking import chunk
from anvill10n.translate.engines import FakeEngine
from anvill10n.translate.names import version_of
from anvill10n.translate.progress import Progress
from anvill10n.workspace import records

NAME = "Corvelle"
SEEN = f"tag {NAME} add seen"  # 讓程式把它當成玩家


@pytest.fixture(autouse=True)
def without_the_game(monkeypatch):
    """結果不能取決於這台電腦有沒有安裝遊戲。"""
    monkeypatch.setattr(agent_tools, "official_for", lambda workspace: None)


def result_of(path) -> str:
    return next((path / workspaces.BUILT).rglob("talk.mcfunction")).read_text(encoding="utf-8")


def line(path, number: int) -> records.Record:
    return next(record for record in records.load(path) if record.line == number and record.source_type == "mcfunction")


def fill(path, number: int, text: str) -> Progress:
    current = Progress(path)
    record = next(r for r in current.found if r.line == number and r.source_type == "mcfunction")
    current.edit(record.uid, text, version_of(record))
    return current


def test_a_person_can_read_and_fill_them(tmp_path):
    root = tmp_path / "root"
    path = imported(root, [SEEN, tellraw(f"{NAME} guards the gate"), tellraw("Go home now")])

    async def scenario(person, helper):
        await work(helper)
        await person("confirm_names", all=True)
        done = await work(helper)
        assert done["stage"] == "done" and (await person("progress"))["counts"]["hidden"] == 1
        for query in ({"filter": "hidden"}, {"query": "guards the GATE"}, {"query": "玩家名稱"}):
            [item] = (await person("list_texts", **query))["items"]
            assert (item["text"], item["status"], item["translation"]) == (f"{NAME} guards the gate", "hidden", None)
            assert "talk.mcfunction 第 1 行的指令" in item["reason"] and "自己填" in item["reason"]

        assert "沒有儲存" in await person.error("edit_text", id=item["id"], translation=" ", base_version=item["version"])
        assert line(path, 2).raw_text_joined == records.HIDDEN  # 退回時仍然遮著

        total = (await person("progress"))["counts"]["total"]
        edited = (await person("edit_text", id=item["id"], translation="柯維守著大門", base_version=item["version"]))["item"]
        assert (edited["text"], edited["translation"], edited["status"], edited["by"]) == (item["text"], "柯維守著大門", "translated", "person")
        counts = (await person("progress"))["counts"]
        assert (counts["hidden"], counts["total"], counts["translated"]) == (0, total + 1, total + 1)
        again = await person("edit_text", id=item["id"], translation="柯維看守大門", base_version=edited["version"])
        await person.result("build")
        assert "柯維看守大門" in result_of(path)

        # Agent 的每一個工具都試過，還是沒有這個名稱
        assert (await helper("next_batch"))["items"] == []
        await helper("submit_translations", batch="x.0.0", translations=[{"id": item["id"], "text": "x"}])
        await helper("lookup_names", limit=500)
        await helper("progress")

        # 先遮回去，再按一次才是放行
        assert await person("set_status", ids=[item["id"]], action="release") == {"changed": 1, "hidden": 1, "names": 0}
        [back] = (await person("list_texts", filter="hidden"))["items"]
        assert (back["text"], back["translation"]) == (item["text"], None) and again["item"]["id"] == back["id"]
        assert (await helper("next_batch"))["items"] == []
        assert await person("set_status", ids=[item["id"]], action="release") == {"changed": 0, "hidden": 0, "names": 1}
        assert (await helper("next_batch"))["items"] == [] and NAME not in "\n".join(helper.seen)
        await person("set_status", ids=[item["id"]], action="release", allow_names=True)
        assert [item["text"] for item in (await helper("next_batch"))["items"]] == [f"{NAME} guards the gate"]

    run(scenario, ui(root), agent(root))


def test_names_are_filled_together_and_never_looked_up(tmp_path):
    """同名的物品一起填，機關的條件一起改；名稱表有譯名，但是不給 Agent。"""
    root, name = tmp_path / "root", f"Old {NAME}"
    path = imported(root, [SEEN, f'summon villager ~ ~ ~ {{CustomName:"{name}"}}', f'kill @e[type=villager,name="{name}"]',
                           f'give @s stone[custom_name="{name}"]'])  # fmt: skip

    async def scenario(person, helper):
        items = (await person("list_texts", filter="hidden"))["items"]
        assert [item["text"] for item in items] == [name, name]
        await person("edit_text", id=items[0]["id"], translation="老柯維", base_version=items[0]["version"])
        assert (await person("progress"))["counts"]["hidden"] == 0
        assert [n["target"] for n in (await person("list_names", query=name))["items"]] == ["老柯維"]
        assert (await person.result("build"))["report"]["errors"] == []
        text = result_of(path)
        assert name not in text and text.count("老柯維") == 3
        await work(helper)
        assert (await helper("lookup_names", query=NAME))["names"] == (await helper("lookup_names", query="老柯維"))["names"] == []
        assert (await person("set_status", ids=[items[1]["id"]], action="release"))["changed"] == 2
        assert (await person("progress"))["counts"]["hidden"] == 2
        assert "老柯維" not in repr(await helper("lookup_names", limit=500))
        assert NAME not in "\n".join(helper.seen)

    run(scenario, ui(root), agent(root))


def test_a_style_the_name_does_not_fit_waits_for_the_person(tmp_path):
    """譯名放不進另一種樣式時，留給使用者；不能變成待翻而送給 Agent。"""
    path = imported(tmp_path / "root", [SEEN, f'give @s stone[custom_name="Old {NAME}"]', "say hi",
                                        f'give @s stick[custom_name=[{{text:"Old ",color:"red"}},{{text:"{NAME}",color:"blue"}}]]'])  # fmt: skip
    fill(path, 2, "老柯維")
    other = line(path, 4)
    assert (other.status, other.reason) == (records.GUARD_FAILED, records.NEEDS_PERSON)
    current = Progress(path)
    assert current.summary()["person"] >= 1 and chunk(current.found, {})[0] == chunk([r for r in current.found if not r.has_player], {})[0]
    for action in ("skip", "unskip", "confirm", "separate", "join"):
        Progress(path).set_status([other.uid], action)
        assert not [r for r in records.load(path) if r.has_player and r.status == records.PENDING], action
    fill(path, 4, "<1>老</1>柯維")
    build(path)
    assert "柯維" in result_of(path).splitlines()[3]


class Listening(FakeEngine):
    """記下送出去的全部內容。"""

    def __init__(self):
        super().__init__()
        self.sent = ""

    def translate(self, batches):
        self.sent += "".join(map(repr, batches))
        return super().translate(batches)


def test_command_line_translation_never_sends_them(tmp_path, monkeypatch):
    """命令列也會把文字送出去：重翻不合格的、伺服器檢查退回的，都不能包含它們。"""
    path = imported(tmp_path / "root", [SEEN, tellraw(f"{NAME} guards the Old Gate"), tellraw("The Old Gate is shut")])
    fill(path, 2, "柯維守著舊門")
    engine = Listening()
    found = records.load(path)
    for record in found:
        if record.has_player:
            record.status, record.reason = records.GUARD_FAILED, "不合格"
    records.save(path, found)
    translate(path, engine, None, retry_failed=True)
    assert line(path, 3).status == records.TRANSLATED and engine.sent and NAME not in engine.sent
    assert not any(NAME in term.source for term in glossary.update(path, None))

    fill(path, 2, "柯維守著舊門")
    build(path)
    # 找不到行號時整個檔案都算，訊息又附上檔案的內容，而且可能只有半個名稱
    issue = servercheck.ServerIssue(f'missed input: "{NAME[3:]} guards"', line(path, 2).file)
    answers = iter([([issue], None), ([], None)])
    monkeypatch.setattr(servercheck, "check_server", lambda *_: next(answers))
    monkeypatch.setattr(servercheck, "_blame", lambda workspace, issues, found: {r.uid: (r, issue) for r in found if r.translation})
    engine.sent = ""
    servercheck.heal(path, engine, None)
    assert (line(path, 2).status, line(path, 2).reason) == (records.MANUAL, records.SERVER_ERROR)
    assert "遊戲無法載入這個譯文" in engine.sent and NAME[3:] not in engine.sent


@pytest.mark.parametrize(("target", "damaged", "told"), [(NAME, False, False), ("@a", True, False), ("@a", False, True)])
def test_half_a_name_in_the_server_message(tmp_path, monkeypatch, target, damaged, told):
    """只有指令的對象是玩家，文字本身沒有名稱；遊戲附上的那一段仍然可能有半個名稱。沒有玩家的檔案照樣附上。"""
    path = imported(tmp_path / "root", ["say hi", f'tellraw {target} "Welcome home"'])
    if damaged:
        (path / players.NAMES).unlink()
    fill(path, 2, "歡迎回家")
    build(path)
    issue = servercheck.ServerIssue(f'Malformed JSON at position 20: ...{target[2:]} "歡迎<--[HERE]', line(path, 2).file)
    answers = iter([([issue], None), ([], None)])
    monkeypatch.setattr(servercheck, "check_server", lambda *_: next(answers))
    monkeypatch.setattr(servercheck, "_blame", lambda workspace, issues, found: {r.uid: (r, issue) for r in found if r.translation})
    engine = Listening()
    servercheck.heal(path, engine, None)
    assert "遊戲無法載入這個譯文" in engine.sent and ("<--[HERE]" in engine.sent) == told


@pytest.mark.parametrize("content", [None, "{", "null", '{"a": 1}', "[1]"])
def test_without_the_list_of_players_nothing_unsure_is_sent(tmp_path, content):
    """名單不見或損壞時無法判斷，寧可不送；本來就會送出的名稱照常使用。"""
    path = imported(tmp_path / "root", [SEEN, tellraw(f"{NAME} guards the gate"), 'give @s stone[custom_name="Old Ferry"]'])
    fill(path, 3, "舊渡船")
    texts = [pictures.Text(words, [0, 0, 9, 9], 9, True) for words in (f"{NAME}'s Shop", "Old Ferry")]
    pictures.save(path, [pictures.PictureItem("a", "a.png", False, texts)])
    glossary.save(path, [*glossary.load(path), glossary.Term(NAME, "柯維", True)])
    file = path / players.NAMES
    file.unlink() if content is None else file.write_text(content, encoding="utf-8")
    engine = Listening()
    assert pictures.translate(path, engine, None) == (1, 1)
    assert "Old Ferry" in engine.sent and NAME not in engine.sent and "柯維" not in engine.sent
    assert "Old Ferry" in looked_up(path) and NAME not in looked_up(path)
    extract(path)
    assert players.load_names(path) == {NAME.casefold()}


def test_even_a_pending_one_is_not_sent(tmp_path):
    path = imported(tmp_path / "root", [SEEN, tellraw(f"{NAME} guards the gate"), tellraw("Go home now")])
    fill(path, 2, "柯維守著大門")
    found = [replace(record, status=records.PENDING) for record in records.load(path) if record.line in (2, 3)]
    assert [task.text for part in chunk(found, {})[0] for task in part.tasks if task.kind == "tellraw"] == ["Go home now"]


def test_tables_leave_them_out(tmp_path):
    """使用者可能把表格交給別的 AI。"""
    path = imported(tmp_path / "root", [SEEN, tellraw(f"{NAME} guards the gate"), f'give @s stone[custom_name="{NAME}"]'])
    fill(path, 2, "柯維守著大門")
    fill(path, 3, "柯維")
    current = Progress(path)
    assert not any(NAME in entry.main.raw_text_joined for entry in current.entries())
    table.export_table(current, tmp_path / "out.xlsx", everything=True)
    assert table.import_table(Progress(path), tmp_path / "out.xlsx", False)["skipped"] == []


def test_extracting_again_keeps_what_the_person_wrote(tmp_path):
    path = imported(tmp_path / "root", [SEEN, tellraw(f"{NAME} guards the gate"), f'give @s stone[custom_name="{NAME}"]', tellraw(f"{NAME} left")])
    fill(path, 2, "柯維守著大門")
    fill(path, 3, "柯維")
    before = records.load(path)
    extract(path)
    assert records.load(path) == before
    # 原文和先前不同時，譯文不能沿用；也不能變成待翻
    for record in before:
        record.markup += "!" if record.has_player and record.reason != records.PLAYER_NAME else ""
    records.save(path, before)
    extract(path)
    assert (line(path, 2).status, line(path, 2).raw_text_joined) == (records.MANUAL, records.HIDDEN)
    assert (line(path, 3).status, line(path, 3).translation) == (records.GUARD_FAILED, None)


def test_what_cannot_be_translated_anyway_is_not_counted(tmp_path):
    """本來就不能翻的，看得到原文和真正的原因，但不算在可以自己填的裡面。"""
    path = imported(tmp_path / "root", [SEEN, f'$tellraw @a "{NAME} gives you $(n) coins"', tellraw(f"{NAME} guards the gate")])
    current = Progress(path)
    assert current.summary()["counts"]["hidden"] == 1
    [item] = [item for item in current.texts(query="gives you", revealed=True)["items"]]
    assert item["status"] == "unsupported" and "巨集" in item["reason"]
    with pytest.raises(Exception, match="不能修改.*巨集"):
        fill(path, 2, "給你 $(n) 枚金幣")
    assert line(path, 2).raw_text_joined == records.HIDDEN


def test_a_damaged_original_only_affects_these(tmp_path):
    path = imported(tmp_path / "root", [SEEN, tellraw(f"{NAME} guards the gate"), tellraw("Go home now")])
    (path / records.HIDDEN_TEXTS).write_text("{", encoding="utf-8")
    current = Progress(path)
    assert current.summary()["counts"]["hidden"] == 1
    [item] = current.texts("hidden", revealed=True)["items"]
    assert item["text"] == records.HIDDEN
    with pytest.raises(Exception, match="重新匯入"):
        fill(path, 2, "柯維")


def names_of(path, number: int = 2) -> str:
    return line(path, number).uid


def looked_up(path) -> list[str]:
    return [name["source"] for name in Progress(path).lookup(limit=500)["names"]]


def test_the_glossary_never_gives_them_away(tmp_path):
    """名稱表不是一筆文字，遮住之後還留著譯名；不論怎麼操作，Agent 和建議譯名都拿不到。"""
    path = imported(tmp_path / "root", [SEEN, f'give @s stone[custom_name="Old {NAME}"]', f'give @s stick[custom_name="Old {NAME}"]', "say The Ferry left. Take the Ferry"])
    fill(path, 2, "老柯維")
    for number in (2, 3):
        Progress(path).set_status([names_of(path, number)], "separate")
    for number in (2, 3):
        assert Progress(path).set_status([names_of(path, number)], "release") == 1
    assert line(path, 2).raw_text_joined == records.HIDDEN and looked_up(path) == []

    (tmp_path / "again").mkdir()
    path = imported(tmp_path / "again" / "root", [SEEN, f'give @s stone[custom_name="Old {NAME}"]', "say The Ferry left. Take the Ferry"])
    fill(path, 2, "老柯維")
    for action in ("skip", "unskip"):
        Progress(path).set_status([names_of(path)], action)
        engine = Listening()
        suggest_terms(path, engine, None)
        assert NAME not in engine.sent and NAME not in repr(looked_up(path))
    assert NAME in repr(glossary.load(path)) and not all(term.target for term in glossary.load(path))
    # 使用者在命令列自己加的
    terms = glossary.load(path)
    glossary.save(path, [*terms, glossary.Term(f"Old {NAME}", "老柯維", True), glossary.Term(NAME, "柯維", True)])
    assert NAME not in "".join(looked_up(path))
    engine = Listening()
    translate(path, engine, None)
    assert engine.sent and NAME not in engine.sent and "柯維" not in engine.sent


def test_plurals_are_found_the_same_way_everywhere(tmp_path):
    """名稱表認得 Marshes，找玩家時也要認得，否則人名會當成參考譯名送出去。"""
    path = imported(tmp_path / "root", ["tag Marsh add seen", 'give @s stone[custom_name="Marsh"]', tellraw("Cross the Marshes at night")])
    assert [line(path, number).raw_text_joined for number in (2, 3)] == [records.HIDDEN] * 2
    fill(path, 2, "馬許")
    # 以前抽取的工作區沒有遮住這一句
    content = records.load_hidden(path)[line(path, 3).uid]
    found = records.load(path)
    for record in found:
        if record.line == 3:
            records.show(record, content)
            record.allowed = False
    records.save(path, found)
    current = Progress(path)
    while (batch := current.next_batch(100, None))["stage"] != "text":  # 先翻完名稱
        current.submit(batch["batch"], [{"id": item["id"], "text": f"譯名{number}"} for number, item in enumerate(batch["items"])])
        current.confirm_names()
    assert "馬許" not in repr(batch)
    batch["items"] = [item for item in batch["items"] if "Marshes" in item["text"]]
    answer = current.submit(batch["batch"], [{"id": batch["items"][0]["id"], "text": "晚上穿越沼澤"}])
    assert answer["rejected"] == []


@pytest.mark.parametrize("words", ["Open it three times", "Read both lines first", "Times are hard", "The mines are closed"])
def test_ordinary_words_are_not_plurals_of_a_name(tmp_path, words):
    """Tim 的複數是 Tims，不是 times；遮住的話，一般的句子都不會翻譯。"""
    names = ["Tim", "Lin", "Min"]
    path = imported(tmp_path / "root", [*(f"give {name} stone" for name in names), 'give @s stone[custom_name="Tim"]', tellraw(words)])
    fill(path, 4, "提姆")
    assert (line(path, 4).has_player, line(path, 5).raw_text_joined) == (True, words)
    engine = Listening()
    translate(path, engine, None)
    assert words in engine.sent and "提姆" not in engine.sent and "Tim" not in engine.sent.replace(words, "")


@pytest.mark.parametrize("words", ["Two Maxes", "Both Foxes left", "Three Marcos", "The Heroes won", "Tims", "Tim's"])
def test_real_plurals_of_a_name_are_found(words):
    assert players.finder({"max", "fox", "marco", "hero", "tim"})(words)


def test_pictures_leave_them_out(tmp_path):
    path = imported(tmp_path / "root", [SEEN, tellraw("Go home now")])
    texts = [pictures.Text(words, [0, 0, 9, 9], 9, True) for words in (f"{NAME}'s Shop", "Danger")]
    pictures.save(path, [pictures.PictureItem("a", "a.png", False, texts)])
    engine = Listening()
    assert pictures.translate(path, engine, None) == (1, 1)
    assert "Danger" in engine.sent and NAME not in engine.sent


@pytest.mark.parametrize("has_list", [True, False])
def test_part_of_a_word_does_not_make_a_name_safe(tmp_path, has_list):
    """放行過 Annual，或名單不見時別處有 Annual，都不代表 Ann 可以送出去；單獨出現過的才可以。"""
    lines = ["tag Ann add seen", "tag RoundLength add seen", tellraw("Annual RoundLength"), tellraw("Annual event today"), tellraw("Go home now")]
    path = imported(tmp_path / "root", lines)
    Progress(path).release([line(path, 3).uid], allow_names=True)
    if not has_list:
        (path / players.NAMES).unlink()
    texts = [pictures.Text(words, [0, 0, 9, 9], 9, True) for words in ("Ann", "RoundLength", "event today", "home")]
    pictures.save(path, [pictures.PictureItem("a", "a.png", False, texts)])
    engine = Listening()
    assert pictures.translate(path, engine, None) == (3, 1)
    assert "RoundLength" in engine.sent and "event today" in engine.sent and "Ann" not in engine.sent


@pytest.mark.parametrize("reason", [records.REBUILD_FAILED, records.SERVER_ERROR])
def test_shared_texts_that_did_not_fit_can_still_be_changed(tmp_path, reason):
    """物品說明共用譯文；放不回地圖之後，改寫和退回都要有作用，沒有玩家名稱的也一樣。"""
    path = imported(tmp_path / "root", [SEEN, *(f'give @s stone[lore=["{words}"]]' for words in (f"{NAME} made this", "Made in a cave"))])
    for number in (2, 3):
        fill(path, number, "手工製作")
        found = records.load(path)
        for record in found:
            if record.line == number:
                record.status, record.reason = records.MANUAL, reason
        records.save(path, found)
        fill(path, number, "親手做的")
        assert (line(path, number).status, line(path, number).translation) == (records.TRANSLATED, "親手做的")
        records.save(path, found)
        assert Progress(path).set_status([names_of(path, number)], "release") == 1
    assert (line(path, 2).raw_text_joined, line(path, 3).status) == (records.HIDDEN, records.PENDING)


def test_an_exception_is_filled_alone(tmp_path):
    """單獨翻譯的那一處填好之後，其他同名的仍然遮著；變成待確認的話，Agent 會整個停下來。"""
    path = imported(tmp_path / "root", [SEEN, *(f'give @s {item}[custom_name="Old {NAME}"]' for item in ("stone", "stick"))])
    for alone, number in ((2, 2), (2, 3)):
        before = records.load(path)
        Progress(path).set_status([names_of(path, alone)], "separate")
        fill(path, number, "老柯維")
        assert line(path, number).translation == "老柯維"
        other = line(path, 5 - number)
        assert (other.reason, other.raw_text_joined) == (records.PLAYER_NAME, records.HIDDEN)
        after = records.load(path)
        assert not [record for record in after if record.reason == records.NEEDS_PERSON]
        extract(path)
        assert records.load(path) == after
        records.save(path, before)
    Progress(path).set_status([names_of(path, 2)], "separate")
    Progress(path).set_status([names_of(path, 2)], "join")
    assert line(path, 2).reason == records.PLAYER_NAME


def test_a_new_name_after_hiding_marks_the_sentences(tmp_path):
    path = imported(tmp_path / "root", [SEEN, f'give @s stone[custom_name="Old {NAME}"]', tellraw(f"Old {NAME} left town")])
    fill(path, 2, "老柯維")
    fill(path, 3, "老柯維走了")
    Progress(path).set_status([names_of(path)], "release")
    fill(path, 2, "柯老")
    assert line(path, 3).reason == records.NAME_CHANGED


@pytest.mark.parametrize("damage", [lambda file: file.unlink(), lambda file: file.write_text("{", encoding="utf-8")])
def test_the_only_copy_is_never_removed(tmp_path, damage):
    path = imported(tmp_path / "root", [SEEN, tellraw(f"{NAME} left town")])
    fill(path, 2, "柯維走了")
    damage(path / records.HIDDEN_TEXTS)
    with pytest.raises(WorkspaceError, match="沒有改變"):
        Progress(path).set_status([names_of(path)], "release")
    assert (line(path, 2).raw_text_joined, line(path, 2).translation) == (f"{NAME} left town", "柯維走了")


def test_what_cannot_be_translated_does_not_release_the_same_text(tmp_path):
    """巨集那一筆看不出和玩家名稱有關；對它按退回，不能把內容相同的一起交出去。"""
    path = imported(tmp_path / "root", [SEEN, f'$tellraw @a "{NAME} guards $(n)"', f'tellraw @a "{NAME} guards $(n)"'])
    before = records.load(path)
    assert Progress(path).release([names_of(path, 2)], allow_names=True) == {"changed": 0, "hidden": 0, "names": 0}
    assert records.load(path) == before


@pytest.mark.parametrize("words", ['tellraw @a "{}"', 'give @s stone[custom_name="{}"]', 'give @s stone[lore=["{}"]]'])
def test_a_person_can_keep_the_english(tmp_path, words):
    """決定保留英文之後就不再提醒；恢復時遮回去，不會變成待翻。"""
    path = imported(tmp_path / "root", [SEEN, words.format(f"Old {NAME}"), words.format(f"Old {NAME}"), tellraw("Go home now")])
    current = Progress(path)
    waiting = current.summary()["counts"]["hidden"]
    assert waiting == 2 and current.set_status([names_of(path), names_of(path, 3)], "skip") == 2
    counts = Progress(path).summary()["counts"]
    assert (counts["hidden"], counts["skipped"]) == (0, 2)
    extract(path)
    current = Progress(path)
    assert current.summary()["counts"] == counts and looked_up(path) == []
    assert current.pending and NAME not in repr(current.next_batch(100, None))
    fill(path, 4, "回家吧")
    build(path)
    assert result_of(path).splitlines()[1] == words.format(f"Old {NAME}")
    assert Progress(path).set_status([names_of(path), names_of(path, 3)], "unskip") == 2
    assert Progress(path).summary()["counts"]["hidden"] == 2 and line(path, 2).raw_text_joined == records.HIDDEN


def item(name: str, kind: str = "stone") -> str:
    return f'give @s {kind}[custom_name="{name}"]'


def choose(path, number: int, action: str) -> Progress:
    current = Progress(path)
    current.set_status([names_of(path, number)], action)
    return current


@pytest.mark.parametrize("decide", [lambda path: fill(path, 2, "老柯維"), lambda path: choose(path, 2, "skip")])
def test_released_names_are_still_followed(tmp_path, decide):
    """同一段文字有一處是自己填的，另一處放行了：放行的那一處照樣要用一致的譯名。"""
    name = f"Old {NAME}"
    path = imported(tmp_path / "root", [SEEN, tellraw(name), item(name), tellraw(f"{name} left town")])
    decide(path)
    for number in (3, 4):
        Progress(path).release([names_of(path, number)], allow_names=True)
    fill(path, 3, "老柯維")
    assert name in looked_up(path)
    current = Progress(path)
    batch = current.next_batch(100, None)
    while not any("left town" in one["text"] for one in batch["items"]):
        current.submit(batch["batch"], [{"id": one["id"], "text": f"譯名{number}"} for number, one in enumerate(batch["items"])])
        current.confirm_names()
        batch = current.next_batch(100, None)
    [sentence] = [one for one in batch["items"] if "left town" in one["text"]]
    [rejected] = current.submit(batch["batch"], [{"id": sentence["id"], "text": "別人離開了"}])["rejected"]
    assert "老柯維" in rejected["reason"]


def test_a_released_name_is_translated_again(tmp_path):
    """一般文字也寫著同一個名稱、而且自己填過時，退回的名稱照樣要重翻，不能套回舊的譯名。"""
    name = f"Old {NAME}"
    path = imported(tmp_path / "root", [SEEN, tellraw(name), item(name)])
    fill(path, 2, "老柯維")
    fill(path, 3, "老柯維")
    choose(path, 3, "release")
    Progress(path).release([names_of(path, 3)], allow_names=True)
    assert names_of(path, 3) in [one["id"] for one in Progress(path).next_batch(100, None)["items"]]
    assert (line(path, 3).status, line(path, 2).translation) == (records.PENDING, "老柯維")


@pytest.mark.parametrize("joined", [2, 3])
@pytest.mark.parametrize("words", ["老柯維", None])
def test_joining_brings_the_others_along(tmp_path, joined, words):
    """單獨填好的併回同名，或遮著的併進填好的：同名的要相同，也不能讓 Agent 停下來。"""
    name = f"Old {NAME}"
    path = imported(tmp_path / "root", [SEEN, item(name), item(name, "stick"), tellraw("Go home now")])
    current = Progress(path)
    while current.stage() != "text":  # 示範地圖自己的名稱
        batch = current.next_batch(100, None)
        current.submit(batch["batch"], [{"id": one["id"], "text": f"譯名{number}"} for number, one in enumerate(batch["items"])])
        current.confirm_names()
    choose(path, joined, "separate")
    if words:
        fill(path, 2, words)
    else:
        choose(path, 2, "skip")
    assert Progress(path).stage() == "text"
    choose(path, joined, "join")
    both = [line(path, number) for number in (2, 3)]
    assert [(r.translation, r.status) for r in both] == [(words, records.TRANSLATED if words else records.SKIP)] * 2
    current = Progress(path)
    assert (current.stage(), current.summary()["counts"]["hidden"]) == ("text", 0)
    assert NAME not in repr(current.next_batch(100, None)) and looked_up(path).count(name) == 0
