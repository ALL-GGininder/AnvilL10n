"""資料包 JSON 檔與指令參數裡的文字。"""

import json

import pytest
from helpers import built, translated_workspace
from hypothesis import given, settings
from hypothesis import strategies as st

from anvill10n.build import validate
from anvill10n.build import build as rebuild
from anvill10n.extract import content, syntax
from anvill10n.extract.mcfunction import CommandParser
from anvill10n.profiles import release_for
from anvill10n.textcomp import ComponentError, snbt_codec
from anvill10n.workspace import records

NEW, MIDDLE, OLD = (CommandParser(release_for(version)) for version in (4440, 4189, 3218))


def texts(parser: CommandParser, command: str) -> list[tuple[str, str]]:
    """指令中每個文字的（類型, 玩家看到的內容）。"""
    text_format = "snbt" if parser is NEW else "json"
    found = []
    for fragment in parser.fragments(command):
        source = command[fragment.start : fragment.end]
        if not fragment.syntax:
            found.append((fragment.kind, source))
            continue
        for unit in syntax.parse(fragment.syntax, source, text_format).units():
            found.append((unit.kind or fragment.kind, unit.text))
    return found


# ---------------------------------------------------------------- 指令參數


@pytest.mark.parametrize(
    ("command", "found"),
    [
        ('give @s stone[custom_name={text:"A"},item_name="B",lore=["C",{text:"D"}],damage=3]',
         [("item_name", "A"), ("item_name", "B"), ("item_lore", "C"), ("item_lore", "D")]),
        ('give @s chest[container=[{slot:0,item:{id:"stone",components:{"minecraft:custom_name":"In"}}}]]',
         [("item_name", "In")]),
        ('give @s written_book[written_book_content={title:"T",author:"Me",pages:["P1",{raw:{text:"P2"}}]}]',
         [("book_title", "T"), ("book", "P1"), ("book", "P2")]),
        ('give @s written_book[written_book_content={title:{raw:"T"},author:"Me",pages:[]}]', [("book_title", "T")]),
        ('give @s writable_book[writable_book_content={pages:["One",{raw:"Two"}]}]', [("book", "One"), ("book", "Two")]),
        ('give @s stick[custom_data={custom_name:"hidden"},can_break={blocks:"stone"}]', []),
        ('summon villager ~ ~ ~ {CustomName:"V",equipment:{head:{id:"stone",components:{custom_name:"Hat"}}}}',
         [("entity_name", "V"), ("item_name", "Hat")]),
        ('summon text_display ~ ~ ~ {text:{text:"Shown"},Passengers:[{id:"minecraft:text_display",text:"Two"}]}',
         [("text_display", "Shown"), ("text_display", "Two")]),
        ('summon pig ~ ~ ~ {text:"not shown"}', []),
        ('setblock ~ ~ ~ oak_sign[rotation=1]{front_text:{messages:["","Hello","there",""]},back_text:{color:"red"}}',
         [("sign", "Hello\nthere")]),
        ('fill 0 0 0 1 1 1 chest{CustomName:"Loot"} replace stone', [("entity_name", "Loot")]),
        ('item replace entity @s hotbar.0 with stone[item_name="Q"]', [("item_name", "Q")]),
        ('item modify entity @s hotbar.0 {function:"set_name",name:{text:"N"}}', [("item_name", "N")]),
        ('data merge entity @e[type=text_display,limit=1] {text:"New text"}', [("text_display", "New text")]),
        ('data modify entity @s CustomName set value "Renamed"', [("entity_name", "Renamed")]),
        ('data modify entity @s equipment.head.components set value {custom_name:"X"}', [("item_name", "X")]),
        ('data modify block 0 0 0 front_text.messages set value ["a","b","",""]', [("sign", "a\nb")]),
        ('data modify block 0 0 0 Items append value {id:"stone",components:{custom_name:"Y"}}', [("item_name", "Y")]),
        ('data modify storage a:b text.hi set value [{text:"Hi "},{selector:"@s"}]', [("storage_text", "Hi ")]),
        ('data modify storage a:b n set value {msg:"Two words",id:"word",list:[{text:"T"}]}',
         [("storage_string", '"Two words"'), ("storage_text", "T")]),
        ('function quest:a {title:"Two words",id:"x"}', [("macro_argument", '"Two words"')]),
        ('dialog show @s {type:"notice",title:"T",body:[{type:"plain_message",contents:"C"}],action:{label:"OK"}}',
         [("dialog", "T"), ("dialog", "C"), ("dialog", "OK")]),
        ("loot give @s mine 0 0 0 stick[custom_name='Tool']", []),
        ("clear @s stone[custom_name='Taken']", []),
    ],
)  # fmt: skip
def test_texts_in_command_arguments(command, found):
    assert sorted(texts(NEW, command)) == sorted(found)


@pytest.mark.parametrize(
    ("parser", "command", "found"),
    [
        (MIDDLE, """give @s stone[custom_name='{"text":"A"}',lore=['"B"']]""", [("item_name", "A"), ("item_lore", "B")]),
        (MIDDLE, """setblock 0 0 0 oak_sign{front_text:{messages:['"a"','{"text":"b"}','""','""']}}""", [("sign", "a\nb")]),
        (OLD, """give @s stone{display:{Name:'{"text":"A"}',Lore:['"B"']}}""", [("item_name", "A"), ("item_lore", "B")]),
        (OLD, """give @s written_book{title:"T",author:"Me",pages:['{"text":"P"}']}""", [("book_title", "T"), ("book", "P")]),
        (OLD, """give @s writable_book{pages:["Plain"]}""", [("book", "Plain")]),
        (OLD, """setblock 0 0 0 oak_sign{Text1:'"a"',Text2:'"b"'}""", [("sign", "a"), ("sign", "b")]),
        (OLD, """summon pig ~ ~ ~ {CustomName:'"P"',HandItems:[{id:"stone",Count:1b,tag:{display:{Name:'"H"'}}},{}]}""",
         [("entity_name", "P"), ("item_name", "H")]),
    ],
)  # fmt: skip
def test_older_versions_store_json_in_strings(parser, command, found):
    assert sorted(texts(parser, command)) == sorted(found)


@pytest.mark.parametrize("parser", [OLD, MIDDLE, NEW], ids=["1.19.3", "1.21.4", "1.21.8"])
def test_rewritten_arguments_are_valid_commands(parser):
    """用各種麻煩的字元當譯文，重組後的指令仍要能解析，內容也要正確。"""
    text_format = "snbt" if parser is NEW else "json"

    @settings(max_examples=150, deadline=None)
    @given(st.text(alphabet="譯文 '\"\\{}[],:<>/%§😀", min_size=1, max_size=12), st.booleans())
    def check(text, styled):
        if not text.strip():
            return
        name = {"text": "Old", "color": "red"} if styled else "Old"
        value = name if parser is NEW else json.dumps(name)
        quoted = syntax._dump_legacy_snbt(value) if parser is not NEW else snbt_text(value)
        command = (
            f"give @s stone{{display:{{Name:{quoted}}}}}" if parser is OLD else f"give @s stone[custom_name={quoted}]"
        )
        [fragment] = parser.fragments(command)
        source = command[fragment.start : fragment.end]
        parsed = syntax.parse(fragment.syntax, source, text_format)
        rebuilt = parsed.rebuild([text])
        after = command[: fragment.start] + rebuilt + command[fragment.end :]
        [again] = texts(parser, after)
        assert again == ("item_name", text)

    check()


def snbt_text(value) -> str:
    return json.dumps(value, ensure_ascii=False)


def test_old_commands_cannot_contain_line_breaks():
    fragment = syntax.parse("snbt:plain", '"One"', "json")
    with pytest.raises(ComponentError, match="換行"):
        fragment.rebuild(["一\n二"])


# ---------------------------------------------------------------- 告示牌


def sign(messages, text_format="snbt"):
    return syntax.open_value(content.SIGN, messages, text_format)


@pytest.mark.parametrize(
    ("before", "markup", "after"),
    [
        (["", "Silent Archive", "of Tides", ""], "潮汐的\n寂靜檔案館", ["", "潮汐的", "寂靜檔案館", ""]),
        (["", "Silent Archive", "of Tides", ""], "潮汐寂靜檔案館", ["", "潮汐寂靜檔案館", "", ""]),
        (["", "", "Two", "lines"], "一\n二\n三", ["", "一", "二", "三"]),
        (["", "", "", "End"], "一\n二", ["", "", "一", "二"]),
        (["One"], "一", ["一"]),
        (["", "", "", ""], "", ["", "", "", ""]),
    ],
)
def test_sign_lines_are_translated_together(before, markup, after):
    face = sign(before)
    assert face.units()[0].markup == "\n".join(before).strip("\n")
    assert face.rebuild([markup]) == after


def test_sign_styles():
    face = sign([{"text": "GATE", "color": "red"}, {"text": "OF", "color": "red"}, "home", ""])
    assert face.units()[0].markup == "GATE\nOF\n<1>home</1>"
    assert face.rebuild(["<1>家</1>的\n大門"]) == [["", "家", {"text": "的", "color": "red"}], {"text": "大門", "color": "red"}, "", ""]


@pytest.mark.parametrize("text_format", ["json", "snbt"])
def test_sign_commands_stay_on_their_line(text_format):
    """點擊事件可能藏在沒有文字的行；遊戲只執行每一行最外層的事件。"""
    key = "clickEvent" if text_format == "json" else "click_event"
    events = [{"action": "run_command", "command": str(number)} for number in range(4)]
    lines = [
        {"text": "Start", key: events[0]},
        {"text": "", key: events[1]},
        {"text": "", "extra": ["now"], key: events[2]},
        {"text": "", key: events[3]},
    ]
    stored = lines if text_format == "snbt" else [json.dumps(line) for line in lines]
    face = sign(stored, text_format)
    assert face.units()[0].text == "Start\n\nnow"
    markup = face.units()[0].markup.replace("Start", "立刻").replace("now", "開始")
    for translated in (markup, "<1>立刻開始</1>" if "<1>" in markup else "立刻開始"):
        if translated.count("<1>") != markup.count("<1>") or translated.count("<2>") != markup.count("<2>"):
            continue
        result = face.rebuild([translated])
        roots = [line if text_format == "snbt" else json.loads(line) for line in result]
        assert [root[key] for root in roots] == events


def test_too_many_sign_lines_are_refused():
    with pytest.raises(ComponentError, match="最多 4 行"):
        sign(["a", "b", "c", "d"]).rebuild(["1\n2\n3\n4\n5"])


# ---------------------------------------------------------------- JSON 檔


@pytest.mark.parametrize(
    ("registry", "value", "found"),
    [
        ("advancement", {"display": {"title": "T", "description": "D", "icon": {"id": "x"}}, "criteria": {}},
         [("advancement", ("display", "title")), ("advancement", ("display", "description"))]),
        ("loot_table", {"pools": [{"entries": [{"functions": [
            {"function": "minecraft:set_name", "name": "N", "conditions": [{"components": {"custom_name": "no"}}]},
            {"function": "set_lore", "lore": ["L"]},
            {"function": "set_components", "components": {"minecraft:item_name": "I"}},
            {"function": "set_written_book_pages", "pages": ["P"]},
            {"function": "set_book_cover", "title": "C", "author": "A"},
            {"function": "set_nbt", "tag": "{}"},
        ]}]}]}, ["item_name", "item_lore", "item_name", "book", "book_title", "item_name"]),
        ("item_modifier", [{"function": "set_name", "name": "N"}], [("item_name", (0, "name"))]),
        ("recipe", {"key": {}, "result": {"id": "x", "components": {"custom_name": "R"}}},
         [("item_name", ("result", "components", "custom_name"))]),
        ("dialog", {"title": "T", "inputs": [{"label": "L", "options": [{"display": "O", "id": "o"}]}],
                    "yes": {"label": "Y", "tooltip": "Tip", "action": {"type": "x", "title": "no"}},
                    "body": {"type": "item", "item": {"id": "x"}, "description": {"contents": "D"}}},
         ["dialog"] * 6),
        ("enchantment", {"description": {"translate": "x", "fallback": "F"}}, [("description", ("description",))]),
        ("predicate", {"components": {"custom_name": "no"}}, []),
        ("advancement", [], []),
    ],
)  # fmt: skip
def test_texts_in_data_files(registry, value, found):
    result = [(item.kind, item.path) for item in content.find_in_registry(registry, value)]
    assert (result if found and isinstance(found[0], tuple) else [kind for kind, _ in result]) == found


def test_nbt_written_inside_a_json_string():
    tag = "{display:{Name:'{\"text\":\"Old Sword\"}', Lore:['\"Rusty\"']}, Damage:3, HideFlags:1b}"
    fragment = syntax.parse("json:embedded", json.dumps(tag), "json")
    assert [(unit.kind, unit.markup) for unit in fragment.units()] == [("item_name", "Old Sword"), ("item_lore", "Rusty")]
    result = json.loads(fragment.rebuild(["舊\"劍'", "生鏽"]))
    assert result.endswith(", Damage:3, HideFlags:1b}")
    display = snbt_codec.loads(result)["display"]
    assert [json.loads(display["Name"]), json.loads(display["Lore"][0])] == [{"text": "舊\"劍'"}, "生鏽"]


def test_old_folder_names_are_used_only_by_old_versions(tmp_path):
    def add_files(world):
        for folder in ("advancements", "advancement"):
            target = world / f"datapacks/extras/data/a/{folder}/x.json"
            target.parent.mkdir(parents=True)
            target.write_text(json.dumps({"display": {"title": f"In {folder}", "description": "D"}}))

    path = translated_workspace("snbt_1_21_8", tmp_path, add_files)
    found = {r.raw_text_joined for r in records.load(path) if "/data/a/" in r.file}
    assert found == {"In advancement", "D"}


# ---------------------------------------------------------------- 寫回


@pytest.mark.parametrize("map_id", ["snbt_1_21_8", "json_1_21_4", "legacy_1_19_3"])
def test_items_and_data_files_are_written_back(map_id, tmp_path):
    path = translated_workspace(map_id, tmp_path)
    found = [r for r in records.load(path) if r.kind in ("item_name", "item_lore", "advancement") and r.translation and r.span
             and r.risk == "SAFE"]  # fmt: skip
    assert found
    rebuild(path, [2])
    assert validate(path).new_issues == []
    for record in found:
        text = built(path, f"map/{record.file}").read_text(encoding="utf-8")
        assert record.translation in text and record.raw_text_joined not in text


def test_names_used_by_mechanisms_wait_for_the_last_batch(tmp_path):
    path = translated_workspace("snbt_1_21_8", tmp_path)
    rebuild(path, [2])
    shop = built(path, "map/datapacks/quest.zip/data/quest/function/shop.mcfunction").read_text(encoding="utf-8")
    assert shop.count("Blacksmith") == 2 and shop.count("Old Key") == 2
    assert "Rusty Sword" not in shop
