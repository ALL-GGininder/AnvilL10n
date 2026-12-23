"""引用圖譜：哪些文字被機關拿來比對。"""

import json

import pytest
from build_maps import build
from samples import record

from anvill10n import records
from anvill10n.extract import GRAPH, extract
from anvill10n.extract.mcfunction import CommandParser
from anvill10n.profiles import release_for
from anvill10n.refgraph import ReferenceGraph
from anvill10n.workspace import scan

NEW, MIDDLE, OLD = (CommandParser(release_for(version)) for version in (4440, 4189, 3218))


def graph_of(*commands: str, parser: CommandParser = NEW) -> ReferenceGraph:
    graph = ReferenceGraph("snbt" if parser is NEW else "json")
    for number, command in enumerate(commands, 1):
        parser.add_references(command, f"a:{number}", graph)
    return graph


@pytest.mark.parametrize(
    ("command", "reason"),
    [
        ('kill @e[type=pig,name="Old Key"]', "selector_name"),
        ("kill @e[name=!Old_Key]", None),
        ("execute as @a[name='Old Key',limit=1] run say hi", "selector_name"),
        ('execute if entity @e[nbt={CustomName:"Old Key"}] run say hi', "selector_nbt"),
        ('execute if entity @e[nbt={Item:{components:{custom_name:{text:"Old ",extra:["Key"]}}}}] run say hi', "selector_nbt"),
        ('clear @p *[custom_name="Old Key"] 1', "item_predicate"),
        ('clear @p stone[damage=1|custom_name={text:"Old Key",color:"red"}]', "item_predicate"),
        ('execute if items entity @s weapon *[!custom_name="Old Key"] run say hi', "item_predicate"),
        ('execute if block 0 0 0 chest{Items:[{components:{custom_name:"Old Key"}}]} run say hi', "block_predicate"),
        ('fill 0 0 0 1 1 1 air replace chest{CustomName:"Old Key"}', "block_predicate"),
        ('execute if data storage a:b {name:"Old Key"} run say hi', "data_condition"),
        ('execute if data entity @s Items[{components:{"minecraft:custom_name":"Old Key"}}] run say hi', "data_condition"),
        ('data modify storage a:b wanted set value "Old Key"', "string_literal"),
        ('data modify storage a:b x set value {name:"Old Key"}', "string_literal"),
        ('data modify storage a:b x set value \'{"text":"Old Key","color":"red"}\'', "string_literal"),
        ('data modify storage a:b x set value \'["",{"text":"Old Key"}]\'', "string_literal"),
        ('data modify storage a:b x set value {id:"stone",components:{custom_name:"Old Key"}}', None),  # 物品的名稱
        ('tellraw @a {selector:"@e[name=\\"Old Key\\"]"}', "selector_name"),
        ('tellraw @a {text:"x",click_event:{action:"run_command",command:"/clear @s *[custom_name=\'Old Key\']"}}', "item_predicate"),
        ('$execute as @e[tag=$(tag)] if data storage a:b {n:Old Key} run say hi', "unparsed_reference"),
        ('nonsense "Old Key"', "unparsed_reference"),
        ('$data modify storage a:b x set value \'{"n":"Old Key","m":"$(m)"}\'', "unparsed_reference"),
        ('$kill @e[name=$(x)] {"n":"{\\"a\\":\\"Old Key\\"}"}', "unparsed_reference"),
        ('$tellraw @s {"text":"Old Key of $(name)"}', None),  # 只是句子的一部分
        ('$tellraw @s {"text":"Take the Old Key"}', None),
        ('nonsense "Older Old Keys"', None),
        # 只是顯示或給予，不是比對
        ('give @s stone[custom_name="Old Key"]', None),
        ('summon pig ~ ~ ~ {CustomName:"Old Key"}', None),
        ('data modify entity @s CustomName set value "Old Key"', None),
        ('tellraw @a "Old Key"', None),
        ('data modify storage a:b x set value [{text:"Old Key"}]', None),
    ],
)  # fmt: skip
def test_comparisons(command, reason):
    assert graph_of(command).reason_for("Old Key") == reason


@pytest.mark.parametrize(
    ("parser", "command"),
    [
        (MIDDLE, """clear @p *[custom_name='{"text":"Old Key"}']"""),
        (MIDDLE, """execute if data entity @s {CustomName:'"Old Key"'} run say hi"""),
        (OLD, """clear @p stone{display:{Name:'{"text":"Old Key","italic":false}'}}"""),
        (OLD, """execute if entity @e[nbt={CustomName:'{"text":"Old Key"}'}] run say hi"""),
    ],
)
def test_comparisons_in_older_versions(parser, command):
    assert graph_of(command, parser=parser).reason_for("Old Key")


@pytest.mark.parametrize(
    ("condition", "status"),
    [
        # 結構清楚、改得動的可以成對改寫，其餘保留原文
        ({"items": "stone", "components": {"minecraft:custom_name": {"text": "Old Key"}}}, "pending"),
        ({"entity": {"nbt": "{CustomName:\"Old Key\"}"}}, "logic_bound"),
        ({"match": [{"predicates": {"x": {"name": "Old Key"}}}]}, "logic_bound"),
        ({"nbt": "{broken:'Old Key'"}, "logic_bound"),
    ],
)
def test_comparisons_in_json_files(condition, status, tmp_path):
    world = build("snbt_1_21_8", tmp_path / "source")
    files = {
        "function/give.mcfunction": 'give @s stone[custom_name="Old Key"]\ngive @s stone[custom_name="Free"]\n',
        "advancement/a.json": json.dumps({"criteria": {"x": {"trigger": "y", "conditions": condition}}}),
    }
    for name, text in files.items():
        target = world / "datapacks/extras/data/a" / name
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text)
    (world / "datapacks/quest.zip").unlink()
    path = scan(world, tmp_path / "workspaces", "demo").path
    found = {r.raw_text_joined: (r.status, r.risk) for r in extract(path).records if "/data/a/" in r.file}
    assert found == {"Old Key": (status, "LOGIC_BOUND"), "Free": ("pending", "SAFE")}


def test_only_comparable_texts_are_marked():
    """聊天訊息裡剛好有相同的字不受影響：遊戲沒有辦法比對聊天訊息。"""
    graph = graph_of('kill @e[name="Old Key"]')
    found = [
        record("Old Key", kind) for kind in ("tellraw", "title", "bossbar", "item_name", "entity_name", "sign", "book")
    ]
    found.append(record("[ OPEN ]\nOld Key", "sign", line=2))
    found.append(record("Old Key", "item_name", line=3, status=records.SKIP))
    graph.mark(found, lambda record: True, complete=True, wholes={})
    assert [r.status for r in found] == ["pending"] * 3 + ["logic_bound"] * 5 + ["skip"]
    assert {(r.risk, r.reason) for r in found if r.status == "logic_bound"} == {("LOGIC_BOUND", "selector_name")}


def test_reasons_are_saved_with_their_location(tmp_path):
    path = scan(build("snbt_1_21_8", tmp_path / "source"), tmp_path / "workspaces", "demo").path
    extract(path)
    references = json.loads((path / GRAPH).read_text(encoding="utf-8"))["references"]
    shop = "datapacks/quest.zip/data/quest/function/shop.mcfunction"
    assert references["Blacksmith"] == [{"reason": "selector_name", "where": f"{shop}:3"}]
    assert references["Old Key"] == [{"reason": "item_predicate", "where": f"{shop}:4"}]
