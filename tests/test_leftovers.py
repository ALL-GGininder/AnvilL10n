"""補抽的來源與殘留英文清單。文字都是自編的。"""

import json
import re
from dataclasses import replace

import pytest
from gapmap import Run, command_value, dump, values
from test_gaps import ALL, FN, chest, everything, left_in  # noqa: F401  everything 是 fixture

from anvill10n.extract import content
from anvill10n.extract.mcfunction import CommandParser
from anvill10n.profiles import release_for
from anvill10n.textcomp import snbt_codec
from anvill10n.workspace import records

NEW, OLD = CommandParser(release_for(4440)), CommandParser(release_for(3700))


def listed(run: Run) -> list[dict]:
    return run.report["leftovers"]


def kinds(run: Run) -> dict[str, tuple]:
    return {r.raw_text_joined: (r.kind, r.status, r.reason) for r in run.records()}


# ================================================================ 清單的完整與準確


@pytest.mark.parametrize("item", ALL, ids=lambda item: item.id)
def test_every_text_is_translated_or_listed(everything, item):  # noqa: F811
    """匯出後還是英文的，一定在清單裡，而且有位置與原因；已經翻好的不能在清單裡。"""
    for text in item.texts:
        entries = [entry for entry in listed(everything) if text in entry["text"]]
        if left_in(everything, text):
            assert entries, f"留下英文但沒有列出：{text}"
            assert all(entry["file"] and entry["where"] and entry["reason"] for entry in entries)
        else:
            assert not entries, f"已經翻好卻還在清單裡：{text}"


def test_the_list_has_nothing_else(everything):  # noqa: F811
    """清單裡只有測試地圖放進去的英文；southern 是對話框裡直接當成選項的代號。"""
    known = [text for item in ALL for text in item.texts] + ["southern", "Bring rope and oil"]
    assert [entry for entry in listed(everything) if not any(text in entry["text"] for text in known)] == []


@pytest.mark.parametrize("text", [
    "minecraft:stone", "quest:intro/start now", "@e[tag=foo bar]", "execute as @a run function q:go", "time set day",
    "gamemode creative @a", "scoreboard players reset x y", "tag @s add seen it", "setblock ~ ~1 ~ stone", "~ ~ ~",
    "https://example.com/some page", '{id:"minecraft:stone",Count:1b}', '["minecraft:stone","minecraft:dirt"]',
    "3b f5 a1 c9", "x_pos y_pos", "north", "true", "0 64 0", "已經是中文", "", "weather clear", "kill @e[type=pig]",
    "$function q:$(name)", "function q:open $(slot)", "say $(x)",
])  # fmt: skip
@pytest.mark.parametrize("parser", [NEW, OLD], ids=["1.21.8", "1.20.4"])
def test_commands_and_ids_are_not_english(parser, text):
    """storage 的字串（單字也列）與其他資料，兩種標準都不能把它們當成英文。"""
    for kind in ("storage_string", "unknown"):
        assert not re.search(r"[A-Za-z]{2}", re.sub(r"\$\(\w+\)", "", parser.listed(kind, text)))


@pytest.mark.parametrize(("text", "found"), [
    ("Bring rope and oil", None), ("Hello, traveler", None), ("~ Welcome home ~", None), ("Meet at 12:30 today", None),
    ("give me the key", None), ("help me now", None), ("§6The gate§r opens", None), ("Blacksmith", None), ("Victory!", None),
    ('tellraw @a "The gate opens"', "The gate opens"), ("say Hold the line", "Hold the line"),
    ('$tellraw @a "The gate opens for $(who)"', "The gate opens for $(who)"),
    ('tellraw @a "Come back, $(who)"', "Come back, $(who)"),
])  # fmt: skip
def test_english_is_recognized(text, found):
    assert NEW.visible(text, single_words=True) == (found or text)
    assert [f.path for f in content.unknown_texts({"a": text}, [], free=True)] == [("a",)]


def test_unparsed_lines_show_only_their_text(tmp_path):
    run = Run(tmp_path, data={f"{FN}/a.mcfunction": (
        "execute as @a run foo bar baz\n"  # 看不懂的指令，沒有文字
        'mystery @a {note:"The well has run dry"}\n'
    )})  # fmt: skip
    run.validate()
    assert [entry["text"] for entry in listed(run)] == ["The well has run dry"]


def test_waiting_and_decided_texts_are_not_leftovers(tmp_path):
    """還沒翻的、決定不翻的有別的地方可以看，不算程式漏掉的。"""
    run = Run(tmp_path, data={f"{FN}/a.mcfunction": 'say Wait for me\nsay Keep this one\ntellraw @a {text:"Rune","font":"q:f"}\n'})
    found = run.records()
    found[1].status, found[1].reason = records.SKIP, records.PERSON_SKIP
    records.save(run.workspace, found)
    run.validate()
    assert [(entry["text"], entry["reason"]) for entry in listed(run)] == [("Rune", "使用自訂字型")]


# ================================================================ 原樣寫回


def canonical(value):
    """遊戲裡相等的寫法變成相同的值。"""
    if isinstance(value, dict):
        if set(value) == {""}:
            return canonical(value[""])
        if set(value) == {"text", "extra"} and value["text"] == "":  # 和清單 ["", …] 是同一種元件
            return canonical(["", *value["extra"]])
        result = {key: canonical(child) for key, child in value.items()}
        return result["text"] if set(result) == {"text"} else result
    if isinstance(value, list):
        items = [canonical(child) for child in value]
        while len(items) > 1 and items[0] == "":
            items = items[1:]
        texts = [item for item in items if isinstance(item, str)]
        return items[0] if len(items) == 1 and len(value) > 1 else ("".join(texts) if texts and len(texts) == len(items) else items)
    if isinstance(value, bool):
        return int(value)
    return snbt_canonical(value) if isinstance(value, str) else value


def snbt_canonical(text: str):
    """1.21.4 以前，元件是包在字串裡的 JSON。"""
    if text[:1] in ('"', "{", "["):
        try:
            return canonical(json.loads(text))
        except ValueError:
            pass
    if text[:1] == "{":  # 包在字串裡的 SNBT（1.20.4 以前的物品標籤）
        return canonical(_plain_snbt(snbt_codec.loads(text)))
    return text


def pieces(parser: CommandParser, line: str) -> list:
    """一行指令：文字以外的部分逐字相同，文字的部分比較內容。"""
    fragments = sorted(parser.fragments(line) or [], key=lambda f: f.start)
    result, position = [], 0
    for fragment in fragments:
        source = line[fragment.start : fragment.end]
        result.append(line[position : fragment.start])
        result.append(source if fragment.syntax == "chat" else canonical(_plain_snbt(snbt_codec.loads(source))))
        position = fragment.end
    return [*result, line[position:]]


def _plain_snbt(value):
    if isinstance(value, dict):
        return {key: _plain_snbt(child) for key, child in value.items()}
    if isinstance(value, list):
        return [_plain_snbt(child) for child in value]
    return getattr(value, "text", value)


def assert_same_data(run: Run, parser: CommandParser) -> int:
    """每一筆都用原文當譯文寫回去：檔案的結構、順序與文字以外的內容都要和原圖等價。回傳寫入的筆數。"""
    before = run.export()
    found = run.records()
    for record in found:
        if record.status == records.PENDING:
            record.translation, record.status = record.markup, records.TRANSLATED
    records.save(run.workspace, found)
    run.build()
    after = run.export()
    assert {name for name in after if not name.endswith("zh_tw.json")} == set(before)
    for name, old in before.items():
        new = after[name]
        if name.endswith(".mcfunction"):
            assert [pieces(parser, line) for line in new.splitlines()] == [pieces(parser, line) for line in old.splitlines()], name
        elif name.endswith((".json", ".mcmeta")):
            assert canonical(json.loads(new)) == canonical(json.loads(old)), name
        else:
            assert canonical(new) == canonical(old), name
    return sum(record.status == records.TRANSLATED for record in found)


def test_writing_the_same_text_keeps_the_game_data(tmp_path):
    parts = {"blocks": [], "entities": [], "data": {}, "zipped": {}, "assets": {}, "nbt": {}}
    for item in ALL:
        parts["blocks"] += item.blocks
        parts["entities"] += item.entities
        for key in ("data", "zipped", "assets", "nbt"):
            parts[key] |= dict(getattr(item, key))
        if item.function:
            parts["data"][f"{FN}/{item.id}.mcfunction"] = item.function + "\n"
    assert assert_same_data(Run(tmp_path, **parts), NEW) > 60


def test_storage_components_keep_their_shape(tmp_path):
    """機關可能用 lines[0].text 取用，所以物件不能縮成純字串。"""
    halt = '{text:"Halt there traveler"}'
    run = Run(
        tmp_path,
        data={f"{FN}/a.mcfunction": f"data modify storage q:dlg lines set value [{halt},{halt}]\n"},
        nbt={"data/command_storage_q.dat": f"{{DataVersion:4440,data:{{contents:{{dlg:{{lines:[{halt}]}}}}}}}}"},
    ).complete()
    [first] = run.final["data/command_storage_q.dat"]["data"]["contents"]["dlg"]["lines"]
    assert set(first) == {"text"} and not first["text"].isascii()
    line = run.final[f"datapacks/gap/{FN}/a.mcfunction"]
    assert re.search(r'set value \[(\{"?text"?: ?"[^"A-Za-z]+"\}(, ?)?){2}\]', line), line


@pytest.mark.parametrize("version", [4189, 4440])
def test_styled_storage_objects_stay_objects(tmp_path, version):
    """帶 extra 的物件仍然是物件：one.text 取得到值，1.21.4 以前的清單也不會混進別的類型。"""
    lines = '[{text:"First line here"},{text:"Second ",extra:[{text:"line here",color:"red"}]}]'
    run = Run(
        tmp_path, version=version,
        data={f"{FN}/a.mcfunction": (
            f"data modify storage q:t lines set value {lines}\n"
            'data modify storage q:t one set value {text:"Hello ",extra:[{text:"big world",color:"red"}]}\n'
        )},
        nbt={"data/command_storage_q.dat": f"{{DataVersion:{version},data:{{contents:{{s:{{lines:{lines}}}}}}}}}"},
    ).complete()  # fmt: skip
    assert run.exit_code == 0
    stored = run.final["data/command_storage_q.dat"]["data"]["contents"]["s"]["lines"]
    first, second = run.final[f"datapacks/gap/{FN}/a.mcfunction"].splitlines()
    parsed = [_plain_snbt(snbt_codec.loads(line.partition(" set value ")[2])) for line in (first, second)]
    for value in (*stored, *parsed[0], parsed[1]):
        assert isinstance(value, dict) and value["text"] and not re.search("[A-Za-z]", value["text"])
    for value in (stored[1], parsed[0][1], parsed[1]):
        [part] = value["extra"]
        assert part["color"] == "red" and not part["text"].isascii()


# ================================================================ 舊版本的寫法


def test_1_20_4_sources(tmp_path):
    item = "{display:{Name:'{\"text\":\"Torn Ledger\"}',Lore:['\"Pages are missing\"']}}"
    hover = {"text": "Look here", "hoverEvent": {"action": "show_item", "contents": {"id": "minecraft:paper", "count": 1, "tag": item}}}
    run = Run(
        tmp_path,
        version=3700,
        data={"data/q/functions/a.mcfunction": f"tellraw @a {json.dumps(hover)}\n"},
        nbt={
            "data/map_0.dat": '{DataVersion:3700,data:{banners:[{Pos:{X:1,Y:2,Z:3},Color:"white",Name:\'{"text":"Lone Watchtower"}\'}]}}',
            "data/scoreboard.dat": (
                '{DataVersion:3700,data:{Objectives:[{Name:"side",DisplayName:\'"Harbor Board"\','
                'format:{type:"minecraft:fixed",value:{text:"",extra:[{text:"Fixed words",color:"red"},{text:" stay here"}]}}}],'
                'DisplaySlots:{slot_1:"side"},PlayerScores:[{Name:"Ships Docked:",Objective:"side",Score:1}]}}'
            ),
        },
    )  # fmt: skip
    assert_same_data(run, OLD)
    found = run.records()
    for record in found:
        if record.status == records.TRANSLATED:
            record.translation, record.status = None, records.PENDING
    records.save(run.workspace, found)
    run.complete()
    final = dump(run.final)
    for text in ("Torn Ledger", "Pages are missing", "Lone Watchtower", "Harbor Board", "Fixed words", "stay here"):
        assert any(text in r.raw_text_joined for r in run.records())
        assert text not in final, text
    assert [entry["text"] for entry in listed(run)] == ["Ships Docked:"]


def test_1_21_4_descriptions_are_not_json_strings(tmp_path):
    """唱片等的說明直接存成元件；NBT 的清單不能混合字串與元件。"""
    jukebox = ('"minecraft:jukebox_playable":{song:{sound_event:"q:a",length_in_seconds:1.0f,comparator_output:1,'
               'description:{text:"Waltz of ",extra:[{text:"Tides",color:"aqua"}]}}}')  # fmt: skip
    run = Run(tmp_path, version=4189, blocks=chest(1, f'id:"minecraft:music_disc_cat",components:{{{jukebox}}}')).complete()
    [description] = values(run.final["region/r.0.0.mca"], "description")
    assert isinstance(description, list) and all(set(part) >= {"text"} for part in description)
    assert "Tides" not in dump(description) and description[-1]["color"] == "aqua"


# ================================================================ 機關名稱一致

KEY = 'id:"minecraft:tripwire_hook",components:{"minecraft:custom_name":"Pearl Key"}'
CLEAR = 'clear @s tripwire_hook[custom_name=\\"Pearl Key\\"] 1'

COMPARED_IN = {
    "dialog_button": {"data/q/dialog/a.json": {"type": "minecraft:notice", "title": "Gate", "action": {
        "label": "Use it", "action": {"type": "minecraft:run_command", "command": CLEAR.replace("\\", "")}}}},
    "dialog_template": {"data/q/dialog/a.json": {"type": "minecraft:notice", "title": "Gate", "action": {
        "label": "Use it", "action": {"type": "minecraft:dynamic/run_command", "template": CLEAR.replace("\\", "") + " $(n)"}}}},
    "clicked_dialog": {f"{FN}/a.mcfunction": (
        'tellraw @a {text:"Open",click_event:{action:"show_dialog",dialog:{type:"notice",title:"Gate",'
        f'action:{{label:"Use it",action:{{type:"run_command",command:"{CLEAR}"}}}}}}}}}}\n')},
    "placed_command_block": {f"{FN}/a.mcfunction": f'setblock ~ ~ ~ command_block{{Command:"{CLEAR}"}}\n'},
    "loot_lore_click": {"data/q/loot_table/a.json": {"pools": [{"rolls": 1, "entries": [{"type": "minecraft:item", "name": "paper", "functions": [
        {"function": "set_written_book_pages", "mode": "append", "pages": [
            {"text": "Use it", "click_event": {"action": "run_command", "command": CLEAR.replace("\\", "")}}]}]}]}]}},
}  # fmt: skip


def test_names_compared_by_a_dialog_on_a_sign(tmp_path):
    """世界存檔裡的對話框也會執行指令。"""
    dialog = f'{{type:"notice",title:"Gate",action:{{label:"Use it",action:{{type:"run_command",command:"{CLEAR}"}}}}}}'
    sign = (
        '{id:"minecraft:oak_sign",x:5,y:60,z:5,front_text:{messages:['
        f'{{text:"Open",click_event:{{action:"show_dialog",dialog:{dialog}}}}},{{text:""}},{{text:""}},{{text:""}}]}}}}'
    )
    run = Run(tmp_path, blocks=[*chest(1, KEY), sign]).complete()
    assert run.exit_code == 0
    assert list(values(run.final["region/r.0.0.mca"], "custom_name")) == ["Pearl Key"]
    assert "Use it" not in dump(run.final) and 'custom_name=\\"Pearl Key\\"' in dump(run.final)


@pytest.mark.parametrize("place", COMPARED_IN)
def test_names_compared_in_new_sources_stay_consistent(tmp_path, place):
    """補抽的來源裡如果有指令比對名稱，箱子裡的物品要和它一致。"""
    run = Run(tmp_path, blocks=chest(1, KEY), data=COMPARED_IN[place]).complete()
    assert run.exit_code == 0
    [name] = values(run.final["region/r.0.0.mca"], "custom_name")
    [text] = [text for file, text in run.final.items() if file.startswith("datapacks/") and "/q/" in file]
    [wanted] = set(re.findall(r'custom_name=\\*"([^"\\]+)', text))
    assert name == wanted
    assert "Pearl Key" == name  # 位置不固定、不能改寫，所以整組保留英文
    assert any(entry["text"] == "Pearl Key" and "機關" in entry["reason"] for entry in listed(run))


def test_hover_item_follows_the_paired_name(tmp_path):
    """滑鼠提示裡的物品不影響成對改寫，而且顯示同一個譯名。"""
    run = Run(tmp_path, blocks=chest(1, KEY), data={f"{FN}/a.mcfunction": (
        'clear @s tripwire_hook[custom_name="Pearl Key"] 1\n'
        'tellraw @a {text:"You need this item",hover_event:{action:"show_item",id:"minecraft:tripwire_hook",count:1,'
        'components:{"minecraft:custom_name":{text:"Pearl Key",color:"red"}}}}\n'
    )}).complete()  # fmt: skip
    assert run.exit_code == 0
    clear, shown = run.final[f"datapacks/gap/{FN}/a.mcfunction"].splitlines()
    [name] = values(run.final["region/r.0.0.mca"], "custom_name")
    assert name == command_value(clear, "custom_name") != "Pearl Key"
    assert command_value(shown, "minecraft:custom_name") == {"text": name, "color": "red"}
    # 只選一部分時，名稱維持英文，兩邊都一樣
    run.build(1, 2, 3)
    assert run.export()[f"datapacks/gap/{FN}/a.mcfunction"].count("Pearl Key") == 2


# 名稱寫成翻譯鍵（沒有語言檔）和直接寫文字一樣：給的和比對的要一起換
KEY_NAMES = {
    "item": (4440, 'give @s paper[custom_name={translate:"Boss Key"}]\n'
             'execute if items entity @s weapon.mainhand paper[custom_name={translate:"Boss Key"}] run say hi\n'
             'clear @s paper[custom_name={"translate":"Boss Key"}] 1\n'),
    "entity": (4440, 'summon zombie ~ ~ ~ {CustomName:{translate:"Boss Key"}}\n'
               'execute as @e[nbt={CustomName:{translate:"Boss Key"}}] run say hi\nkill @e[name="Boss Key"]\n'),
    "shared": (4440, 'give @s stick[custom_name="Boss Key"]\ngive @s paper[custom_name={translate:"Boss Key"}]\n'
               'clear @s stick[custom_name="Boss Key"] 1\n'),
    "json": (3700, "give @s paper{display:{Name:'{\"translate\":\"Boss Key\"}'}}\n"
             "clear @s paper{display:{Name:'{\"translate\":\"Boss Key\"}'}} 1\n"),
}  # fmt: skip


@pytest.mark.parametrize("case", KEY_NAMES)
def test_names_written_as_translate_keys_change_together(tmp_path, case):
    version, lines = KEY_NAMES[case]
    path = f"data/q/{'functions' if version == 3700 else 'function'}/a.mcfunction"
    run = Run(tmp_path, version=version, data={path: lines}).complete()
    assert run.exit_code == 0 and run.new_issues == []
    after = run.final[f"datapacks/gap/{path}"]
    [name] = {r.translation for r in run.records() if r.raw_text_joined == "Boss Key"}
    assert "Boss Key" not in after and after.count(name) == lines.count("Boss Key")
    # 機關還沒有套用時，兩邊都維持英文
    run.build(1, 2, 3)
    partly = run.export()[f"datapacks/gap/{path}"]
    assert partly.count("Boss Key") == lines.count("Boss Key")
    assert name not in "".join(line for line in partly.splitlines() if line.startswith(("clear", "kill")))


def test_translate_key_names_match_between_chests_and_command_blocks(tmp_path):
    name = '{translate:"Vault Pass"}'
    block = '{id:"minecraft:command_block",x:2,y:1,z:1,Command:"clear @p tripwire_hook[custom_name={translate:\'Vault Pass\'}] 1"}'
    item = f'id:"minecraft:tripwire_hook",components:{{"minecraft:custom_name":{name}}}'
    run = Run(tmp_path, blocks=[*chest(1, item), block]).complete()
    assert run.exit_code == 0
    [shown] = [r.translation for r in run.records() if r.raw_text_joined == "Vault Pass"]
    final = run.final["region/r.0.0.mca"]
    assert list(values(final, "custom_name")) == [{"translate": shown}]
    [command] = values(final, "Command")
    assert "Vault Pass" not in command and shown in command


def test_names_partly_written_as_translate_keys_are_kept(tmp_path):
    """名稱只有一部分是翻譯鍵：無法兩邊一起改，被比對時整個保留原文並列出；沒有被比對的照常翻譯。"""
    boss = '["The ",{translate:"Gate Warden"}]'
    calm = '["The ",{translate:"Calm Ferryman"}]'
    run = Run(tmp_path, data={f"{FN}/a.mcfunction": (
        f"summon zombie ~ ~ ~ {{CustomName:{boss}}}\nsummon pig ~ ~ ~ {{CustomName:{calm}}}\n"
        'kill @e[name="The Gate Warden"]\n'
    )}).complete()  # fmt: skip
    first, second, third = run.final[f"datapacks/gap/{FN}/a.mcfunction"].splitlines()
    assert "Gate Warden" in first and third == 'kill @e[name="The Gate Warden"]'
    assert "Calm Ferryman" not in second
    assert any("Gate Warden" in entry["text"] and "機關" in entry["reason"] for entry in listed(run))


def test_translate_key_names_in_a_language_file_stay(tmp_path):
    """語言檔有這個鍵：名稱由語言檔翻譯，給的和比對的都維持原本的鍵。"""
    lines = 'give @s paper[custom_name={translate:"Boss Key"}]\nclear @s paper[custom_name={translate:"Boss Key"}] 1\n'
    run = Run(
        tmp_path, data={f"{FN}/a.mcfunction": lines}, assets={"assets/q/lang/en_us.json": {"Boss Key": "Key of the Boss"}}
    ).complete()
    assert run.exit_code == 0 and run.final[f"datapacks/gap/{FN}/a.mcfunction"] == lines


def test_storage_fields_are_listed_whatever_they_are_called(tmp_path):
    """storage 的欄位名稱由地圖作者決定，不能因為叫 names、tags 就不列。"""
    texts = ["Rusty Sword", "Old Hermit", "Cheap Stuff", "Shiny Star", "Come back soon", "Hello there friend"]
    fields = '{names:["%s"],author:"%s",tags:["%s"],icon:"%s",comment:"%s",line:"%s",profile:{name:"Marlo_77"},_comment:"For makers only"}'
    run = Run(
        tmp_path,
        data={f"{FN}/a.mcfunction": "data modify storage q:s shop set value %s\n" % (fields % tuple(texts))},
        nbt={"data/command_storage_q.dat": "{DataVersion:4440,data:{contents:{s:%s}}}" % (fields % tuple(f"{t} too" for t in texts))},
    )  # fmt: skip
    run.validate()
    assert sorted(entry["text"] for entry in listed(run)) == sorted([*texts, *(f"{t} too" for t in texts)])


@pytest.mark.parametrize(("route", "kept"), [
    ("$function q:talk/$(name)", ["gatekeeper"]),  # 只有找得到對應函式的名稱才用到
    ("$scoreboard players set $(name) met 1", ["gatekeeper", "ferryman"]),
    ("$tellraw @a \"$(name) says hello\"", []),  # 只是顯示
    ("$function q:talk/$(other)", []),
])  # fmt: skip
def test_names_used_by_macros_are_kept(tmp_path, route, kept):
    run = Run(
        tmp_path,
        entities=[f'{{id:"minecraft:villager",Pos:[1.0d,1.0d,1.0d],CustomName:"{name}"}}' for name in ("gatekeeper", "ferryman", "Old Tom")],
        data={
            f"{FN}/start.mcfunction": (
                "data modify storage q:npc name set from entity @n[type=villager] CustomName\nfunction q:route with storage q:npc\n"
            ),
            f"{FN}/route.mcfunction": f"{route}\n",
            f"{FN}/talk/gatekeeper.mcfunction": 'tellraw @a "The gate is shut tonight"\n',
        },
    ).complete()  # fmt: skip
    names = list(values(run.final["entities/r.0.0.mca"], "CustomName"))
    assert [name for name in names if name.isascii()] == kept


@pytest.mark.parametrize(("entity", "name", "kept"), [
    ("sheep", "jeb_", True), ("pig", "Grumm", True), ("villager", "Toast", False), ("rabbit", "Toast", True), ("pig", "Johnny", False),
])  # fmt: skip
def test_effect_names_depend_on_the_entity(tmp_path, entity, name, kept):
    run = Run(tmp_path, entities=[f'{{id:"minecraft:{entity}",Pos:[1.0d,1.0d,1.0d],CustomName:"{name}"}}'],
              data={f"{FN}/a.mcfunction": f'summon {entity} ~ ~ ~ {{CustomName:"{name}"}}\ngive @s name_tag[custom_name="{name}"]\n'}).complete()  # fmt: skip
    assert ([name] == list(values(run.final["entities/r.0.0.mca"], "CustomName"))) is kept
    summon, give = run.final[f"datapacks/gap/{FN}/a.mcfunction"].splitlines()
    assert (name in summon) is kept
    assert name in give  # 命名牌可以拿來替任何生物取名


# ================================================================ 玩家名稱

PLAYER = "Marlo_77"


def test_player_names_in_new_sources_are_not_recorded(tmp_path):
    head = {"id": "minecraft:player_head", "count": 1, "components": {"minecraft:profile": {"name": PLAYER}}}
    run = Run(
        tmp_path,
        data={
            "data/q/trial_spawner/a.json": {"spawn_potentials": [{"weight": 1, "data": {"entity": {
                "id": "minecraft:zombie", "CustomName": f"Shade of {PLAYER}", "equipment": {"head": head}}}}]},
            "data/q/dialog/a.json": {"type": "minecraft:notice", "title": f"Letter from {PLAYER}", "inputs": [
                {"type": "minecraft:text", "key": "a", "label": "Who are you", "initial": PLAYER}]},
            f"{FN}/a.mcfunction": (
                f"scoreboard objectives setdisplay sidebar board\nscoreboard players set {PLAYER} board 1\n"
                f'$tellraw @a "{PLAYER} gives you $(n) coins"\n'
                f'tellraw @a {{translate:"{PLAYER} built this harbor"}}\n'
                'tellraw @a {text:"See this",hover_event:{action:"show_item",id:"paper",components:{"custom_name":"Badge of %s"}}}\n' % PLAYER
            ),
        },
        assets={"assets/minecraft/texts/credits.json": [{"section": "Harbor Crew", "disciplines": [
            {"discipline": "", "titles": [{"title": "Lead Builder", "names": [PLAYER, "Ilse Marrow"]}]}]}]},
        nbt={"data/map_0.dat": f'{{DataVersion:4440,data:{{banners:[{{pos:[I;1,2,3],name:"Home of {PLAYER}"}}]}}}}'},
    ).complete()  # fmt: skip
    stored = (run.workspace / records.STRINGS).read_text(encoding="utf-8")
    assert PLAYER not in stored and PLAYER not in json.dumps(listed(run), ensure_ascii=False)
    assert "Ilse Marrow" not in stored  # 製作名單的人名不記錄
    assert sum(entry["reason"].startswith("含有玩家名稱") for entry in listed(run)) == 7
    assert PLAYER in dump(run.final)  # 地圖裡維持原樣


# ================================================================ 翻譯鍵與字幕


def test_keys_in_a_language_file_are_left_to_it(tmp_path):
    """直接拿英文當翻譯鍵：語言檔有這個鍵時由語言檔翻譯，鍵不能改；沒有時才換掉鍵。"""
    run = Run(
        tmp_path,
        data={f"{FN}/a.mcfunction": (
            'tellraw @a {translate:"Welcome aboard"}\n'
            'tellraw @a {translate:"%s joins %s crew",with:["One","Two"]}\n'
            'tellraw @a {translate:"quest.start"}\n'
            'tellraw @a {translate:"Sail away",fallback:"Set sail"}\n'
        )},
        assets={"assets/q/lang/en_us.json": {"Welcome aboard": "Welcome aboard, sailor"},
                "assets/q/sounds.json": {"a": {"sounds": [], "subtitle": "Welcome aboard"}, "b": {"sounds": [], "subtitle": "q.sound"},
                                         "c": {"sounds": [], "subtitle": "Sails flap loudly"}}},
    ).complete()  # fmt: skip
    first, second, third, fourth = run.final[f"datapacks/gap/{FN}/a.mcfunction"].splitlines()
    assert first == 'tellraw @a {translate:"Welcome aboard"}'
    key = command_value(second, "translate")
    assert not key.isascii() and key.count("%s") == 2
    assert third == 'tellraw @a {translate:"quest.start"}'
    assert "Sail away" in fourth and "Set sail" not in fourth  # 顯示的是 fallback
    sounds = json.loads(run.final["resources.zip/assets/q/sounds.json"])
    assert sounds["a"]["subtitle"] == "Welcome aboard" and sounds["b"]["subtitle"] == "q.sound"
    assert not sounds["c"]["subtitle"].isascii()
    assert listed(run) == []


def test_end_poem_keeps_the_player_name_placeholder(tmp_path):
    run = Run(tmp_path, assets={"assets/minecraft/texts/end.txt": "§3Sleep now, PLAYERNAME.\r\n\r\n§2The sea is calm\n"}).complete()
    text = run.final["resources.zip/assets/minecraft/texts/end.txt"]
    assert text.count("PLAYERNAME") == 1 and "Sleep" not in text and "calm" not in text
    assert re.fullmatch(r"§3[^\r\n]+\r\n\r\n§2[^\r\n]+\n", text)


def test_score_names_are_listed_only_when_shown(tmp_path):
    """沒有顯示在側邊欄的計時器等不列；可能是玩家的也不列。"""
    run = Run(tmp_path, data={f"{FN}/a.mcfunction": (
        "scoreboard objectives setdisplay sidebar board\n"
        "scoreboard players set Coins board 3\nscoreboard players add Coins board 1\n"
        "scoreboard players set #hidden board 3\nscoreboard players set Timer math 3\n"
        "scoreboard players set Alex_1234 board 3\n"
    )})  # fmt: skip
    run.validate()
    assert [entry["text"] for entry in listed(run)] == ["Coins"]


def test_records_of_new_kinds_survive_a_second_extract(tmp_path):
    run = Run(tmp_path, blocks=chest(1, KEY), data={f"{FN}/a.mcfunction": 'tellraw @a {translate:"Welcome aboard"}\n'}).translate()
    before = run.records()
    from anvill10n.extract import extract

    extract(run.workspace)
    assert run.records() == [replace(record) for record in before]
