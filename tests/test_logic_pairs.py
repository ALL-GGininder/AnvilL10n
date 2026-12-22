"""M11：命令方塊的文字，以及機關名稱的成對改寫。"""

import json
import re
from pathlib import Path

import pytest
from build_maps import build
from helpers import contents, generate_world, git, translated_workspace, use_real_server
from test_world import block, read, translations

from anvill10n import pairs, records
from anvill10n.engines import FakeEngine
from anvill10n.extract import GRAPH, extract
from anvill10n.patch import BATCHES, MAX_COMMAND, apply, sync_after_rollback
from anvill10n.server import Server
from anvill10n.textcomp import ComponentError
from anvill10n.translate import translate
from anvill10n.validate import validate
from anvill10n.workspace import export, export_world, rollback, scan

SHOP = "map/datapacks/quest.zip/data/quest/function/shop.mcfunction"


# ---------------------------------------------------------------- 只替換名稱


@pytest.mark.parametrize(
    ("container", "source", "result"),
    [
        ("snbt", '"Old Key"', '"鑰匙"'),
        ("snbt", "'Old Key'", "'鑰匙'"),
        ("snbt", "{ text : 'Old Key' , italic:false }", "{ text : '鑰匙' , italic:false }"),
        ("snbt", '["",{"text":"Old Key"}]', '["",{"text":"鑰匙"}]'),
        # 1.20.4 以前逐字比對，JSON 裡的空格與跳脫寫法都要保留
        ("snbt", """'{"text": "Old Key",  "italic":false}'""", """'{"text": "鑰匙",  "italic":false}'"""),
        ("snbt", '"{\\"text\\":\\"Old Key\\"}"', '"{\\"text\\":\\"鑰匙\\"}"'),
        ("json", '{ "text": "Old Key" }', '{ "text": "鑰匙" }'),
        ("json", '"{\\"text\\":\\"Old Key\\"}"', '"{\\"text\\":\\"鑰匙\\"}"'),
        (pairs.SELECTOR, '"Old Key"', '"鑰匙"'),
    ],
)
def test_only_the_name_changes(container, source, result):
    assert pairs.swap(container, source, "Old Key", "鑰匙") == result


def test_unquoted_names_gain_quotes():
    assert pairs.swap(pairs.SELECTOR, "Tom", "Tom", "湯姆") == '"湯姆"'
    assert pairs.swap("snbt", "{text:Tom}", "Tom", "湯姆") == '{text:"湯姆"}'


def test_quotes_in_the_new_name_are_escaped():
    assert pairs.swap("snbt", "'Tom'", "Tom", "湯'姆\\") == "'湯\\'姆\\\\'"
    assert pairs.swap(pairs.SELECTOR, "Tom", "Tom", '湯"姆') == '"湯\\"姆"'


@pytest.mark.parametrize(
    "source",
    ['{text:"red",color:"red"}', '"other"', '["red","red"]', '{text:"r",extra:["ed"]}'],
)
def test_ambiguous_names_are_refused(source):
    with pytest.raises(ComponentError, match="剛好出現一次"):
        pairs.swap("snbt", source, "red", "紅")


def test_values_from_the_world():
    assert pairs.swap_value({"text": "Old Key", "x": [1]}, "Old Key", "鑰匙") == {"text": "鑰匙", "x": [1]}
    assert pairs.swap_value('{"text": "Old Key"}', "Old Key", "鑰匙") == '{"text": "鑰匙"}'
    assert pairs.swap_value("Old Key", "Old Key", "鑰匙") == "鑰匙"
    with pytest.raises(ComponentError):
        pairs.swap_value(["Old Key", "Old Key"], "Old Key", "鑰匙")


# ---------------------------------------------------------------- 測試地圖


@pytest.fixture
def patched(tmp_path):
    path = translated_workspace("snbt_1_21_8", tmp_path)
    for batch in BATCHES:
        assert apply(path, batch).failed == []
    return path


def test_both_sides_change_together(patched):
    texts = translations(patched)
    smith, key = texts["Blacksmith"], texts["Old Key"]
    lines = (patched / SHOP).read_text(encoding="utf-8").splitlines()
    assert lines[1] == f'summon villager ~ ~ ~ {{CustomName: "{smith}", Tags: ["smith"]}}'
    assert f'@e[type=villager, name="{smith}"]' in lines[2]
    assert f'*[custom_name={{text: "{key}"}}]' in lines[3]
    assert lines[4] == f'give @p tripwire_hook[custom_name={{text: "{key}"}}]'


def test_command_blocks_and_locks(patched):
    texts = translations(patched)
    assert block(patched, 5)["Items"][1]["components"]["minecraft:custom_name"] == texts["Silver Coin"]
    assert block(patched, 21, chunk=33)["Command"] == f'/clear @p *[custom_name="{texts["Silver Coin"]}"] 1'
    assert block(patched, 22, chunk=33)["Command"] == f'tellraw @a "{texts["The gate opens"]}"'
    barrel = block(patched, 23, chunk=33)
    assert barrel["lock"]["components"]["minecraft:custom_name"] == texts["Vault Key"]
    assert barrel["Items"][0]["components"]["minecraft:custom_name"] == texts["Vault Key"]


def test_names_also_seen_in_a_macro_stay_in_english(patched):
    guard = patched / "map/datapacks/quest.zip/data/quest/function/guard.mcfunction"
    assert guard.read_text(encoding="utf-8").count("Town Guard") == 3
    [found] = [r for r in records.load(patched) if r.raw_text_joined == "Town Guard"]
    assert (found.status, found.reason) == ("logic_bound", "selector_name")


def test_old_container_locks(tmp_path):
    path = translated_workspace("legacy_1_19_3", tmp_path)
    for batch in BATCHES:
        apply(path, batch)
    chest, name = block(path, 2), translations(path)["Well Key"]
    assert chest["Lock"] == name
    assert chest["Items"][2]["tag"]["display"]["Name"] == json.dumps({"text": name}, ensure_ascii=False, separators=(",", ":"))


def test_validate_repeat_and_rollback(patched, tmp_path):
    assert validate(patched).new_issues == []
    before = contents(patched / "map")
    assert [apply(patched, batch).files for batch in BATCHES] == [[], [], [], []]
    assert contents(patched / "map") == before
    rollback(patched)
    sync_after_rollback(patched)
    [source] = (tmp_path / "source").iterdir()
    assert contents(export(patched)) == contents(source)


def test_validate_finds_a_half_changed_pair(patched):
    name = translations(patched)["Old Key"]
    text = (patched / SHOP).read_text(encoding="utf-8")
    (patched / SHOP).write_text(text.replace(name, "Old Key", 1), encoding="utf-8", newline="\n")
    issues = [issue for issue in validate(patched).new_issues if issue.kind == "pair"]
    assert issues and all("Old Key" in issue.message for issue in issues)


def test_batches_before_the_last_leave_mechanisms_alone(tmp_path):
    path = translated_workspace("snbt_1_21_8", tmp_path)
    for batch in (1, 2, 3):
        apply(path, batch)
    shop = (path / SHOP).read_text(encoding="utf-8")
    assert shop.count("Blacksmith") == 2 and shop.count("Old Key") == 2
    assert validate(path).new_issues == []
    commit = git(path, "rev-parse", "HEAD")
    apply(path, 4)
    changed = git(path, "diff", "--name-only", commit, "--", "map").splitlines()
    assert SHOP in changed  # 顯示與比對在同一個 commit 裡一起改
    # 之後重做前面的批次，成對的名稱不會被改回去
    assert apply(path, 2).files == [] and apply(path, 3).files == []


def test_a_name_without_translation_changes_nowhere(tmp_path):
    path = translated_workspace("snbt_1_21_8", tmp_path)
    found = records.load(path)
    [record] = [r for r in found if r.raw_text_joined == "Blacksmith"]
    record.status, record.translation, record.reason = records.GUARD_FAILED, None, "x"
    records.save(path, found)
    apply(path, 4)
    shop = (path / SHOP).read_text(encoding="utf-8")
    assert shop.count("Blacksmith") == 2 and "Old Key" not in shop


def test_a_pair_that_cannot_be_written_stays_whole(tmp_path):
    """其中一處改不動時，整組都保留原文，其他名稱照常。"""
    path = translated_workspace("snbt_1_21_8", tmp_path)
    found = records.load(path)
    [record] = [r for r in found if r.raw_text_joined == "Blacksmith"]
    record.translation = "鐵\n匠"
    records.save(path, found)
    result = apply(path, 4)
    assert [r.raw_text_joined for r in result.failed] == ["Blacksmith"]
    shop = (path / SHOP).read_text(encoding="utf-8")
    assert shop.count("Blacksmith") == 2 and "Old Key" not in shop
    [record] = [r for r in records.load(path) if r.raw_text_joined == "Blacksmith"]
    assert (record.status, record.reason) == ("manual", "rebuild_failed")


def test_command_length_limit(tmp_path):
    path = translated_workspace("snbt_1_21_8", tmp_path)
    found = records.load(path)
    [record] = [r for r in found if r.raw_text_joined == "The gate opens"]
    record.translation = "門" * MAX_COMMAND
    records.save(path, found)
    assert [r.raw_text_joined for r in apply(path, 4).failed] == ["The gate opens"]
    assert block(path, 22, chunk=33)["Command"] == 'tellraw @a "The gate opens"'


# ---------------------------------------------------------------- 什麼時候可以成對改寫


@pytest.mark.parametrize(
    ("lines", "paired"),
    [
        (['give @p stone[custom_name="Gem"]', 'clear @p *[custom_name="Gem"]'], True),
        (['give @p stone[custom_name="Gem"]', "kill @e[name=Gem]", "kill @e[name=!'Gem',limit=1]"], True),
        (['summon pig ~ ~ ~ {CustomName:"Gem"}', 'execute if entity @e[nbt={CustomName:"Gem"}] run say hi'], True),
        (['give @p stone[custom_name="Gem"]', 'execute if data entity @s Items[{components:{"minecraft:custom_name":"Gem"}}] run say hi'], True),
        # 比對的位置改不動
        (['give @p stone[custom_name="Gem"]', "$clear @p *[custom_name=\"Gem\",count=$(n)]"], False),
        (['give @p stone[custom_name="Gem"]', 'tellraw @a {selector:"@e[name=Gem]"}'], False),
        (['give @p stone[custom_name="Gem"]', "say @e[name=Gem]"], False),
        (['give @p stone[custom_name="Gem"]', 'data modify storage a:b want set value "Gem"'], False),
        (['give @p stone[custom_name="Gem"]', 'execute if data storage a:b {want:"Gem"} run say hi'], False),
        (['give @p stone[custom_name="Gem"]', 'tellraw @a {text:"x",click_event:{action:"run_command",command:"/clear @s *[custom_name=Gem]"}}'], False),
        # 顯示的一邊不能只替換名稱
        (['give @p stone[custom_name={text:"G",extra:["em"]}]', "kill @e[name=Gem]"], False),
        (['give @p stone[custom_name=["",{text:"Gem"},{text:" ",bold:true}]]', "kill @e[name=Gem]"], False),
    ],
)  # fmt: skip
def test_when_names_can_change_together(lines, paired, tmp_path):
    world = build("snbt_1_21_8", tmp_path / "source")
    target = world / "datapacks/extras/data/a/function/x.mcfunction"
    target.parent.mkdir(parents=True)
    target.write_text("\n".join(lines))
    path = scan(world, tmp_path / "workspaces", "demo").path
    found = [r for r in extract(path).records if r.kind in ("item_name", "entity_name") and "/a/" in r.file]
    names = json.loads((path / GRAPH).read_text(encoding="utf-8"))["pairs"]
    assert ("Gem" in names) == paired
    assert {r.status for r in found} == {"pending" if paired else "logic_bound"}


def test_unreadable_content_blocks_every_pair(tmp_path):
    """有讀不到的區塊時，無法確定比對條件都找齊了。"""
    world = build("snbt_1_21_8", tmp_path / "source")
    (world / "datapacks/extras/data/extras/function/notes.mcfunction").write_bytes(b"say \xff")
    path = scan(world, tmp_path / "workspaces", "demo").path
    extract(path)
    assert json.loads((path / GRAPH).read_text(encoding="utf-8"))["pairs"] == {}


# ---------------------------------------------------------------- 真正的伺服器

QUEST = """\
scoreboard objectives add result dummy
forceload add 0 0
summon villager 1.5 200 1.5 {CustomName: "Elder Rowan", NoAI: 1b, NoGravity: 1b}
setblock 2 200 1 chest{Items:[{Slot:0b,id:"minecraft:stick",count:1,components:{"minecraft:custom_name":{text:"Moon Shard",italic:false}}}]}
"""
CHECK = """\
execute if entity @e[type=villager,name="Elder Rowan"] run scoreboard players add #npc result 1
execute unless entity @e[type=villager,name="Nobody"] run scoreboard players add #npc result 10
execute if items block 2 200 1 container.* *[custom_name={text:"Moon Shard",italic:false}] run scoreboard players add #item result 1
execute if items block 2 200 1 container.* *[custom_name="Moon Shard"] run scoreboard players add #item result 100
execute if block 3 200 1 barrel run say the barrel exists
"""
MACRO = '$kill @e[name="Elder Rowan",tag=$(tag)]\n'


def run_quest(world_of, folder: Path) -> dict[str, int]:
    """在伺服器上執行任務，回傳記分板的結果。"""
    folder.mkdir()
    world_of(folder / "world")
    with Server(folder, "1.21.8") as running:
        running.send("function pair:setup")
        running.ask("list", "players online", 60)
        running.send("function pair:check")
        scores = {}
        for name in ("#npc", "#item"):
            reply = running.ask(f"scoreboard players get {name} result", rf"{name} has|Can't get value").message
            scores[name] = int(match[1]) if (match := re.search(r"has (-?\d+)", reply)) else 0
    assert not [entry for entry in running.entries if "Failed to load function pair" in entry.message]
    return scores


@pytest.mark.server
@pytest.mark.parametrize("macro", [False, True], ids=["paired", "blocked"])
def test_quests_give_the_same_result(macro, tmp_path, monkeypatch):
    use_real_server(monkeypatch, "1.21.8")
    world = generate_world(tmp_path, "snbt_1_21_8")
    functions = world / "datapacks/extras/data/pair/function"
    functions.mkdir(parents=True)
    (functions / "setup.mcfunction").write_text(QUEST)
    (functions / "check.mcfunction").write_text(CHECK)
    if macro:
        (functions / "macro.mcfunction").write_text(MACRO)

    path = scan(world, tmp_path / "workspaces", "real").path
    extract(path), translate(path, FakeEngine(), None)
    for batch in BATCHES:
        assert apply(path, batch).failed == []
    assert validate(path).new_issues == []

    setup = (path / "map/datapacks/extras/data/pair/function/setup.mcfunction").read_text(encoding="utf-8")
    assert "Moon Shard" not in setup
    assert ("Elder Rowan" in setup) == macro  # 有一處無法改寫時，整組保持英文

    before = run_quest(lambda target: export_world(path, target, original=True), tmp_path / "before")
    after = run_quest(lambda target: export_world(path, target), tmp_path / "after")
    assert before == after == {"#npc": 11, "#item": 1}  # 樣式不同的條件，兩邊都不成立


def test_player_data_is_part_of_the_pair(tmp_path):
    """玩家身上的同名物品也要一起改，不然帶在身上的鑰匙會失效。"""
    from build_maps import nbt_bytes

    world = build("snbt_1_21_8", tmp_path / "source")
    data = nbt_bytes(
        '{DataVersion:4440,Inventory:[{Slot:0b,id:"minecraft:tripwire_hook",count:1,'
        'components:{"minecraft:custom_name":{text:"Old Key"}}}]}'
    )
    player = "playerdata/00000000-0000-0000-0000-000000000002.dat"
    (world / player).write_bytes(data)
    path = scan(world, tmp_path / "workspaces", "demo").path
    extract(path), translate(path, FakeEngine(), None)
    for batch in BATCHES:
        apply(path, batch)
    item = read(path, player)["Inventory"][0]
    assert item["components"]["minecraft:custom_name"] == {"text": translations(path)["Old Key"]}
