"""逐項驗證漏抽與弄壞內容的寫法。每個測試寫的是「正確行為」。

還沒修的列在 expected_failures.py，修好後要從那裡刪掉（strict，修好了沒刪會失敗）。
A：會弄壞內容；B：漏抽；C：自己另外想到的。文字都是自編的。
"""

import json
import re
from dataclasses import dataclass

import pytest

from gapmap import Run, command_value, dump, pack_nbt, same_in_game, values

from anvill10n.cli import main
from anvill10n.textcomp.markup import visible_text
from anvill10n.translate import guardrail, translate
from anvill10n.translate.engines import FakeEngine, Replies, Reply
from anvill10n.workspace import records

FN = "data/q/function"


def folder(tmp_path_factory, name):
    return tmp_path_factory.mktemp(name)


# ================================================================ A1 potion_contents.custom_name


@pytest.fixture(scope="module")
def potions(tmp_path_factory):
    items = ",".join(
        f'{{Slot:{slot}b,id:"minecraft:potion",count:1,components:{{"minecraft:potion_contents":{{custom_name:"{name}"}}}}}}'
        for slot, name in enumerate(["swift_brew", "Swiftness"])
    )
    commands = (
        'give @s potion[potion_contents={custom_name:"swift_brew"}]\n'
        'give @s potion[potion_contents={custom_name:"Swiftness"}]\n'
    )
    return Run(
        folder(tmp_path_factory, "potions"),
        blocks=[f'{{id:"minecraft:chest",x:1,y:1,z:1,Items:[{items}]}}'],
        data={f"{FN}/potion.mcfunction": commands},
    ).complete()


@pytest.mark.parametrize("index, name", [(0, "swift_brew"), (1, "Swiftness")])
def test_a1_potion_suffix_is_not_text_in_chest(potions, index, name):
    contents = list(values(potions.final["region/r.0.0.mca"], "potion_contents"))
    assert contents[index]["custom_name"] == name


@pytest.mark.parametrize("index, name", [(0, "swift_brew"), (1, "Swiftness")])
def test_a1_potion_suffix_is_not_text_in_command(potions, index, name):
    line = potions.final[f"datapacks/gap/{FN}/potion.mcfunction"].splitlines()[index]
    assert command_value(line, "custom_name") == name


# ================================================================ A2 同名物品

PLAIN_NAME, STYLED, NESTED = "Rune Shard", "Moon Token", "Sun Medal"
# 名稱 → 各處的寫法；同一個名稱的寫法在遊戲裡都相等
FORMS = {
    PLAIN_NAME: {
        "chest": '"Rune Shard"', "buy": '{text:"Rune Shard"}', "vault": '"Rune Shard"',
        "give": '{"text":"Rune Shard"}', "block": '"Rune Shard"', "loot": {"text": "Rune Shard"},
    },
    STYLED: {
        "chest": '{text:"Moon Token",color:"gold",italic:0b}', "buy": '{color:"gold",italic:0b,text:"Moon Token"}',
        "vault": '{text:"Moon Token",color:"gold",italic:0b}', "give": '{"text":"Moon Token","color":"gold","italic":false}',
        "block": "{text:'Moon Token',italic:false,color:gold}",
        "loot": {"text": "Moon Token", "color": "gold", "italic": False},
    },
    NESTED: {
        "chest": '{text:"",extra:[{text:"Sun ",color:"red"},{text:"Medal",color:"gold"}]}',
        "buy": '{text:"",extra:[{text:"Sun ",color:"red"},{text:"Medal",color:"gold"}]}',
        "vault": '{extra:[{text:"Sun ",color:"red"},{text:"Medal",color:"gold"}],text:""}',
        "give": '["",{"text":"Sun ","color":"red"},{"text":"Medal","color":"gold"}]',
        "block": '["",{text:"Sun ",color:"red"},{text:"Medal",color:"gold"}]',
        "loot": ["", {"text": "Sun ", "color": "red"}, {"text": "Medal", "color": "gold"}],
    },
}  # fmt: skip


def shared_content():
    order = list(FORMS)

    def item(form, slot=None):
        prefix = "" if slot is None else f"Slot:{slot}b,"
        return f'{{{prefix}id:"minecraft:paper",count:1,components:{{"minecraft:custom_name":{form}}}}}'

    chest = ",".join(item(FORMS[name]["chest"], slot) for slot, name in enumerate(order))
    blocks = [f'{{id:"minecraft:chest",x:1,y:1,z:1,Items:[{chest}]}}']
    for index, name in enumerate(order):
        blocks.append(
            f'{{id:"minecraft:vault",x:{index},y:2,z:1,config:{{key_item:{item(FORMS[name]["vault"])}}},server_data:{{}}}}'
        )
        command = f"give @p paper[custom_name={FORMS[name]['block']}]"
        blocks.append(f'{{id:"minecraft:command_block",x:{index},y:3,z:1,Command:{json.dumps(command)}}}')
    recipes = ",".join(
        f'{{buy:{item(FORMS[name]["buy"])},buyB:{item(FORMS[name]["buy"])},sell:{{id:"minecraft:emerald",count:1}}}}'
        for name in order
    )
    give = "".join(f"give @s paper[custom_name={FORMS[name]['give']}]\n" for name in order)
    loot = {"pools": [{"rolls": 1, "entries": [
        {"type": "minecraft:item", "name": "minecraft:paper",
         "functions": [{"function": "minecraft:set_name", "name": FORMS[name]["loot"], "target": "custom_name"}]}
        for name in order
    ]}]}  # fmt: skip
    return {
        "blocks": blocks,
        "entities": [f'{{id:"minecraft:villager",Pos:[1.5d,1.0d,1.5d],Offers:{{Recipes:[{recipes}]}}}}'],
        "data": {f"{FN}/give.mcfunction": give, "data/q/loot_table/shard.json": loot},
    }


def names_in(world, index):
    """第 index 個名稱在各處的 custom_name，化成標準形式。"""
    region = world["region/r.0.0.mca"][0]["block_entities"]
    [chest] = [b for b in region if b["id"] == "minecraft:chest"]
    vaults = [b for b in region if b["id"] == "minecraft:vault"]
    commands = [b["Command"] for b in region if b["id"] == "minecraft:command_block"]
    recipe = world["entities/r.0.0.mca"][0]["Entities"][0]["Offers"]["Recipes"][index]
    entry = json.loads(world["datapacks/gap/data/q/loot_table/shard.json"])["pools"][0]["entries"][index]
    give = world[f"datapacks/gap/{FN}/give.mcfunction"].splitlines()[index]
    found = {
        "chest": chest["Items"][index]["components"]["minecraft:custom_name"],
        "buy": recipe["buy"]["components"]["minecraft:custom_name"],
        "buyB": recipe["buyB"]["components"]["minecraft:custom_name"],
        "vault": vaults[index]["config"]["key_item"]["components"]["minecraft:custom_name"],
        "give": command_value(give, "custom_name"),
        "loot": entry["functions"][0]["name"],
        "command_block": command_value(commands[index], "custom_name"),
    }
    return {place: same_in_game(value) for place, value in found.items()}


def differing(found):
    groups = {}
    for place, value in found.items():
        groups.setdefault(json.dumps(value, ensure_ascii=False, sort_keys=True), []).append(place)
    return groups


@pytest.fixture(scope="module")
def shared(tmp_path_factory):
    """依序多選一批，記下每一步之後的內容與 validate 的結果。"""
    run = Run(folder(tmp_path_factory, "shared"), **shared_content())
    run.steps = {}
    run.before = run.export()
    run.translate()
    for batch in (1, 2, 3, 4):
        run.build(*range(1, batch + 1))
        code = run.validate()
        run.steps[batch] = {"world": run.export(), "code": code, "issues": run.new_issues}
    return run


class Varied(FakeEngine):
    """每一筆的譯文都不同，像真正的模型；但會遵守 must_use。"""

    def __init__(self):
        self.count = 0

    def translate(self, batches):
        return Replies({
            item["uid"]: Reply(False, self.answer(item["text"], batch.must_use))
            for batch in batches for item in batch.strings
        })  # fmt: skip

    def answer(self, source, must_use):
        text = self.text(source, must_use)
        if visible_text(source).strip() in must_use:
            return text
        self.count += 1
        return text + self._CHARACTERS[self.count % len(self._CHARACTERS)]


@pytest.fixture(scope="module")
def shared_varied(tmp_path_factory):
    run = Run(folder(tmp_path_factory, "varied"), **shared_content())
    translate(run.workspace, Varied(), None)
    return run.build().export()


def test_a2_identical_books_stay_identical(tmp_path):
    """同一本書放在箱子裡，也是村民要收的物品：內文的譯文也要相同，否則交易不成立。"""
    book = ('{%sid:"minecraft:written_book",count:1,components:{"minecraft:written_book_content":'
            '{title:{raw:"Passage Permit"},author:"x",pages:[{raw:"The bearer may cross the bridge"}]}}}')
    run = Run(
        tmp_path,
        blocks=['{id:"minecraft:chest",x:1,y:1,z:1,Items:[%s]}' % (book % "Slot:0b,")],
        entities=['{id:"minecraft:villager",Pos:[1.5d,1.0d,1.5d],Offers:{Recipes:[{buy:%s,'
                  'sell:{id:"minecraft:emerald",count:1}}]}}' % (book % "")],
    )  # fmt: skip
    translate(run.workspace, Varied(), None)
    final = run.build().export()
    [given] = values(final["region/r.0.0.mca"], "written_book_content")
    [wanted] = values(final["entities/r.0.0.mca"], "written_book_content")
    assert given == wanted


@pytest.mark.parametrize("name", FORMS)
def test_a2_the_map_is_consistent_before(shared, name):
    """確認測試地圖本身：原圖各處的名稱在遊戲裡相等。"""
    assert len(differing(names_in(shared.before, list(FORMS).index(name)))) == 1


@pytest.mark.parametrize("name", FORMS)
def test_a2a_all_places_equal_after_all_batches(shared, name):
    found = names_in(shared.steps[4]["world"], list(FORMS).index(name))
    assert name not in dump(found)
    assert len(differing(found)) == 1, differing(found)


@pytest.mark.parametrize("name", FORMS)
def test_a2a_equal_even_if_the_model_never_answers_the_same(shared_varied, name):
    """FakeEngine 的結果是固定的；換成每次回答都不同的引擎，才測得出譯文有沒有共用。"""
    assert len(differing(names_in(shared_varied, list(FORMS).index(name)))) == 1


@pytest.mark.parametrize("batch", [2, 3])
def test_a2b_partial_batches_are_consistent_or_reported(shared, batch):
    """只套用到第 batch 批：名稱要一致，不然 validate 要有警告。"""
    step = shared.steps[batch]
    split = [name for name in FORMS if len(differing(names_in(step["world"], list(FORMS).index(name)))) > 1]
    assert not split or step["issues"], f"不一致但沒有警告：{split}"


@pytest.mark.parametrize("again", ["build", "translate_then_build"])
def test_a2c_editing_one_translation_is_caught(tmp_path, again):
    """依 usage.md 的說明只改一筆譯文，再重新套用。"""
    run = Run(tmp_path, **shared_content()).translate().build()
    found = run.records()
    [record] = [
        r for r in found
        if r.raw_text_joined == PLAIN_NAME and r.source_type == "region" and "Items" in r.anchor["paths"][0]
    ]  # fmt: skip
    record.translation = "符文碎片"
    records.save(run.workspace, found)
    if again == "translate_then_build":
        run.translate()
    run.build()
    code = run.validate()
    groups = differing(names_in(run.export(), 0))
    assert len(groups) == 1 or code != 0, f"不一致但 validate 通過：{groups}"


def test_a2c_editing_every_record_works(tmp_path):
    """避開問題的做法：同名的每一筆都改成相同的譯文。"""
    run = Run(tmp_path, **shared_content()).translate().build()
    found = run.records()
    for record in found:
        if record.raw_text_joined == PLAIN_NAME:
            record.translation = "符文碎片"
    records.save(run.workspace, found)
    run.build()
    assert set(differing(names_in(run.export(), 0))) == {'{"text": "符文碎片"}'}


def pair_after_editing(tmp_path, times):
    """機關用到的名稱（成對改寫）：套用後只改其中一筆譯文，再套用 times 次。回傳各處的名稱。"""
    paper = 'id:"minecraft:paper",count:1,components:{"minecraft:custom_name":"Pearl Key"}'
    run = Run(
        tmp_path,
        blocks=[
            f'{{id:"minecraft:chest",x:1,y:1,z:1,Items:[{{Slot:0b,{paper}}}]}}',
            '{id:"minecraft:oak_sign",x:2,y:1,z:1,front_text:{messages:["Keys are inside","","",""]}}',
        ],
        data={f"{FN}/key.mcfunction": 'give @s paper[custom_name="Pearl Key"]\nclear @s paper[custom_name="Pearl Key"] 1\n'},
    ).translate().build()  # fmt: skip
    found = run.records()
    [record] = [r for r in found if r.source_type == "region" and r.kind == "item_name"]
    assert record.risk == "LOGIC_BOUND"
    record.translation = "珍珠鑰匙"
    records.save(run.workspace, found)
    for _ in range(times):
        run.build()
    run.exit_code, final = run.validate(), run.export()
    give, clear = final[f"datapacks/gap/{FN}/key.mcfunction"].splitlines()
    [chest_name] = values(final["region/r.0.0.mca"], "custom_name")
    return run, {"chest": chest_name, "give": command_value(give, "custom_name"), "clear": command_value(clear, "custom_name")}


@pytest.mark.parametrize("times", [1, 2])
def test_a2c_pair_with_one_edited_translation_still_matches(tmp_path, times):
    run, names = pair_after_editing(tmp_path, times)
    assert len(set(names.values())) == 1 or run.exit_code != 0, f"機關失效但 validate 通過：{names}"


def test_a2c_records_agree_with_the_map(tmp_path):
    """apply 說「保留原文」、紀錄標成 manual 時，地圖裡就應該是原文。"""
    run, names = pair_after_editing(tmp_path, 1)
    states = {r.status for r in run.records() if r.raw_text_joined == "Pearl Key"}
    assert states != {"manual"} or set(names.values()) == {"Pearl Key"}, names


def key_map(extra_data=None, functions="", version=4440):
    """寶庫要求手上物品的名稱剛好是 Pearl Key；取得鑰匙的方式由參數提供。"""
    key = '{id:"minecraft:tripwire_hook",count:1,components:{"minecraft:custom_name":"Pearl Key"}}'
    return {
        "blocks": [f'{{id:"minecraft:vault",x:1,y:2,z:1,config:{{key_item:{key}}}}}'],
        "data": {**({f"{FN}/key.mcfunction": functions} if functions else {}), **(extra_data or {})},
    }


KEY_SOURCES = {
    # 巨集行翻不了；寶庫的名稱必須跟著保留英文
    "macro_give": key_map(functions='$give @s tripwire_hook[custom_name="Pearl Key"] $(count)\n'),
    "inline_loot": key_map(functions=(
        'loot give @s loot {pools:[{rolls:1,entries:[{type:"minecraft:item",name:"minecraft:tripwire_hook",'
        'functions:[{function:"minecraft:set_name",name:"Pearl Key",target:"custom_name"}]}]}]}\n'
    )),
    "trial_spawner": key_map({"data/q/trial_spawner/keeper.json": {"spawn_potentials": [{"weight": 1, "data": {"entity": {
        "id": "minecraft:zombie", "drop_chances": {"mainhand": 2.0},
        "equipment": {"mainhand": {"id": "minecraft:tripwire_hook", "count": 1,
                                   "components": {"minecraft:custom_name": "Pearl Key"}}},
    }}}]}}),
    # 成對改寫：clear 的條件與給予的物品
    "clear_pair": key_map(functions=(
        'give @s tripwire_hook[custom_name="Pearl Key"]\nclear @s tripwire_hook[custom_name="Pearl Key"] 1\n'
    )),
}  # fmt: skip


@pytest.mark.parametrize("source", KEY_SOURCES)
def test_a2d_the_key_still_opens_the_vault(tmp_path, source):
    run = Run(tmp_path, **KEY_SOURCES[source]).complete()
    [vault] = values(run.final["region/r.0.0.mca"], "custom_name")
    others = [text for file, text in run.final.items() if file.startswith("datapacks/") and "/data/" in file]
    given = re.findall(r'(?:custom_name"?|name)"?\s*[=:]\s*"([^"]*)"(?=\s*[\]}},])', " ".join(map(dump, others)))
    given = [name for name in given if not name.startswith("minecraft:")] or re.findall(r"Pearl Key", " ".join(others))
    assert given and set(given) == {vault}, f"寶庫要 {vault}，玩家拿到 {set(given)}"


# ================================================================ A3 簡體字檢查


class Fixed(FakeEngine):
    """不論原文是什麼，都回傳指定的譯文。"""

    def __init__(self, replies):
        self.replies = replies

    def translate(self, batches):
        return Replies({
            item["uid"]: Reply(False, self.replies.get(item["text"]) or FakeEngine.text(self, item["text"], {}))
            for batch in batches for item in batch.strings
        })  # fmt: skip


# 台灣繁體中文會用到、沒有對應的「正體」寫法可以換的句子
TRADITIONAL = {
    "The lock clicks open": "鎖「咔嗒」一聲開了",
    "The iron gate clangs": "鐵門哐噹作響",
    "The floor thuds": "地板嘣的一聲",
    "Footsteps thump upstairs": "樓上傳來噔噔噔的腳步聲",
    "Fire crackles": "火堆噼啪作響",
    "A viper slithers by": "一條蝰蛇溜了過去",
    "The tallow tree leaves turn red": "烏桕的葉子紅了",
    "Sticky rice cakes for sale": "賣糍粑囉",
    "Enzyme sample found": "找到酶的樣本",
    "Peptide serum": "胜肽血清",
}


@pytest.fixture(scope="module")
def guarded(tmp_path_factory):
    lines = "".join(f"tellraw @a {json.dumps(source)}\n" for source in TRADITIONAL)
    run = Run(folder(tmp_path_factory, "guard"), data={f"{FN}/sound.mcfunction": lines})
    translate(run.workspace, Fixed(TRADITIONAL), None)
    return {record.raw_text_joined: record for record in run.records()}


@pytest.mark.parametrize("source", TRADITIONAL)
def test_a3_traditional_text_is_accepted(guarded, source):
    record = guarded[source]
    assert (record.status, record.reason) == ("translated", None)


@pytest.mark.parametrize("text", ["机关已经启动", "请先触发机关", "他的万能钥匙", "与体力无关", "胜者可获几件宝物"])
def test_a3_simplified_sentence_is_rejected(text):
    """真正的簡體句子通常至少有一個字會被擋。"""
    assert any("簡體" in problem for problem in guardrail.check("Some words", text, "tellraw"))


@pytest.mark.parametrize("text", ["体力不足", "听他的", "怀念", "胜利", "后面有虫", "异界之塔", "适合你的价位", "洒了几滴在后台"])
def test_a3_short_simplified_text_is_rejected(text):
    """cp950 也收錄的簡體字（体、几、听、胜、万、后、虫、异、适、价…）單獨出現時會漏掉。"""
    assert any("簡體" in problem for problem in guardrail.check("Some words", text, "title"))


# ================================================================ B、C 漏抽：一張地圖放全部項目


@dataclass(frozen=True)
class Gap:
    id: str
    texts: tuple[str, ...]
    blocks: tuple[str, ...] = ()
    entities: tuple[str, ...] = ()
    data: tuple = ()
    zipped: tuple = ()
    assets: tuple = ()
    nbt: tuple = ()
    function: str = ""
    translatable: bool = True  # False：只要求列在紀錄裡（文件寫明不翻，或無法安全處理）
    sure: bool = True  # False：1.21.8 的格式沒有實際核對


def gap(id, *texts, **fields):
    listed = {key: tuple(value.items()) if isinstance(value, dict) else value for key, value in fields.items()}
    return Gap(id, texts, **listed)


def chest(x, item):
    return (f'{{id:"minecraft:chest",x:{x},y:10,z:1,Items:[{{Slot:0b,count:1,{item}}}]}}',)


JUKEBOX = '{{sound_event:"minecraft:music_disc.cat",description:"{}",length_in_seconds:10.0f,comparator_output:1}}'
HORN = '{{sound_event:"minecraft:item.goat_horn.sound.0",use_duration:7.0f,range:256.0f,description:"{}"}}'
TRIM = (
    '{{material:{{asset_name:"gold",description:"{}"}},'
    'pattern:{{asset_id:"minecraft:coast",description:"{}",decal:0b}}}}'
)
BLESSING = '[{{type:"minecraft:armor",id:"q:a",amount:1.0d,operation:"add_value",display:{{type:"override",value:"{}"}}}}]'
PAINTING = '{{asset_id:"minecraft:kebab",width:1,height:1,title:"{}",author:"{}"}}'
STRUCTURE = (
    '{{DataVersion:4440,size:[1,1,1],palette:[{{Name:"minecraft:barrel"}}],entities:[],'
    'blocks:[{{state:0,pos:[0,0,0],nbt:{{id:"minecraft:barrel",CustomName:"{}"}}}}]}}'
)

CONTROLS = [
    gap("control_chest", "Control Compass", blocks=chest(1, 'id:"minecraft:compass",components:{"minecraft:custom_name":"Control Compass"}')),
    gap("control_entity", "Control Ferryman", entities=('{id:"minecraft:villager",Pos:[1.0d,1.0d,1.0d],CustomName:"Control Ferryman"}',)),
    gap("control_function", "Control tellraw text", function='tellraw @a "Control tellraw text"'),
    gap("control_loot", "Control Trinket", data={"data/q/loot_table/control.json": {"pools": [{"rolls": 1, "entries": [
        {"type": "minecraft:item", "name": "minecraft:paper",
         "functions": [{"function": "minecraft:set_name", "name": "Control Trinket"}]}]}]}}),
    gap("control_lang", "Control language entry", assets={"assets/q/lang/en_us.json": {"q.control": "Control language entry"}}),
    gap("control_data_modify_components", "Control Sabre", function=(
        'data modify entity @s Item set value {id:"minecraft:stick",count:1,components:{"minecraft:custom_name":"Control Sabre"}}')),
    gap("control_nested_item", "Control Pebble", function=(
        'give @s bundle[bundle_contents=[{id:"minecraft:stone",count:1,components:{"minecraft:custom_name":"Control Pebble"}}]]')),
]  # fmt: skip

GAPS_B = [
    gap("trial_spawner_entity", "Ember Jailer", data={"data/q/trial_spawner/a.json": {"spawn_potentials": [
        {"weight": 1, "data": {"entity": {"id": "minecraft:zombie", "CustomName": "Ember Jailer"}}}]}}),
    gap("trial_spawner_equipment", "Ashen Halberd", data={"data/q/trial_spawner/b.json": {"spawn_potentials": [
        {"weight": 1, "data": {"entity": {"id": "minecraft:zombie", "equipment": {"mainhand": {
            "id": "minecraft:iron_axe", "count": 1, "components": {"minecraft:custom_name": "Ashen Halberd"}}}}}}]}}),
    gap("processor_block_entity_modifier", "Dusty Strongbox", data={"data/q/worldgen/processor_list/a.json": {"processors": [
        {"processor_type": "minecraft:rule", "rules": [{
            "input_predicate": {"predicate_type": "minecraft:block_match", "block": "minecraft:barrel"},
            "location_predicate": {"predicate_type": "minecraft:always_true"},
            "output_state": {"Name": "minecraft:barrel"},
            "block_entity_modifier": {"type": "minecraft:append_static", "data": {"CustomName": "Dusty Strongbox"}}}]}]}}),
    gap("structure_in_folder_pack", "Folder Barrel", data={"data/q/structure/hut.nbt": pack_nbt(STRUCTURE.format("Folder Barrel"))}),
    gap("structure_in_zip_pack", "Zipped Barrel", zipped={"data/q/structure/hut.nbt": pack_nbt(STRUCTURE.format("Zipped Barrel"))}),
    gap("map_banner_name", "Lone Watchtower", nbt={"data/map_1.dat": (
        '{DataVersion:4440,data:{dimension:"minecraft:overworld",xCenter:0,zCenter:0,scale:0b,'
        'banners:[{pos:[I;5,60,5],color:"white",name:"Lone Watchtower"}],frames:[]}}')}),
    gap("splashes", "Now with extra lanterns", assets={"assets/minecraft/texts/splashes.txt": "Now with extra lanterns\n"}),
    gap("end_poem", "The lantern keeper sleeps at last", assets={
        "assets/minecraft/texts/end.txt": "§3The lantern keeper sleeps at last, PLAYERNAME.\n"}),
    gap("credits", "Lantern Builders Guild", assets={"assets/minecraft/texts/credits.json": [
        {"section": "Lantern Builders Guild", "disciplines": [{"discipline": "", "titles": [{"title": "Level Design", "names": ["Someone"]}]}]}]}),
    gap("sounds_subtitle", "Gears grind slowly", assets={"assets/q/sounds.json": {
        "gears": {"subtitle": "Gears grind slowly", "sounds": ["q:gears"]}}}),
    gap("painting_entity_variant", "Harbor at Dusk", "Ilse Marrow", sure=False, entities=(
        '{id:"minecraft:painting",Pos:[3.0d,1.0d,1.0d],facing:0b,variant:' + PAINTING.format("Harbor at Dusk", "Ilse Marrow") + "}",)),
    gap("item_jukebox_playable", "Waltz of Tides", blocks=chest(
        2, 'id:"minecraft:music_disc_cat",components:{"minecraft:jukebox_playable":' + JUKEBOX.format("Waltz of Tides") + "}")),
    gap("item_instrument", "Horn of the Dawn", blocks=chest(
        3, 'id:"minecraft:goat_horn",components:{"minecraft:instrument":' + HORN.format("Horn of the Dawn") + "}")),
    gap("item_trim", "Gilded Seafoam", "Tidewalker Etching", blocks=chest(
        4, 'id:"minecraft:iron_chestplate",components:{"minecraft:trim":' + TRIM.format("Gilded Seafoam", "Tidewalker Etching") + "}")),
    gap("item_attribute_display", "Blessed by the tide", blocks=chest(
        5, 'id:"minecraft:iron_sword",components:{"minecraft:attribute_modifiers":' + BLESSING.format("Blessed by the tide") + "}")),
    gap("book_filtered", "Filtered page text", "Filtered Title", blocks=chest(
        6, 'id:"minecraft:written_book",components:{"minecraft:written_book_content":{author:"x",'
           'title:{raw:"Raw Title",filtered:"Filtered Title"},pages:[{raw:"Raw page text",filtered:"Filtered page text"}]}}')),
    gap("loot_inline_table", "Inline Loot Relic", function=(
        'loot give @s loot {pools:[{rolls:1,entries:[{type:"minecraft:item",name:"minecraft:paper",'
        'functions:[{function:"minecraft:set_name",name:"Inline Loot Relic"}]}]}]}')),
    gap("give_jukebox_playable", "Ballad of Salt", function="give @s music_disc_cat[jukebox_playable=" + JUKEBOX.format("Ballad of Salt") + "]"),
    gap("give_instrument", "Horn of the Marsh", function="give @s goat_horn[instrument=" + HORN.format("Horn of the Marsh") + "]"),
    gap("give_attribute_display", "Heavier than it looks", function="give @s iron_sword[attribute_modifiers=" + BLESSING.format("Heavier than it looks") + "]"),
    gap("item_replace_trim", "Copper Gleam", "Marsh Etching", function=(
        "item replace entity @s armor.chest with iron_chestplate[trim=" + TRIM.format("Copper Gleam", "Marsh Etching") + "]")),
    gap("summon_painting", "Harbor at Dawn", "Odo Fenwick", sure=False, function="summon painting ~ ~ ~ {variant:" + PAINTING.format("Harbor at Dawn", "Odo Fenwick") + "}"),
    gap("setblock_jukebox_item", "Song of the Quarry", function=(
        'setblock ~ ~ ~ jukebox{RecordItem:{id:"minecraft:music_disc_cat",count:1,components:{"minecraft:jukebox_playable":'
        + JUKEBOX.format("Song of the Quarry") + "}}}")),
    gap("data_merge_attribute_display", "Glows near water", function=(
        'data merge block ~ ~ ~ {Items:[{Slot:0b,id:"minecraft:iron_sword",count:1,components:{"minecraft:attribute_modifiers":'
        + BLESSING.format("Glows near water") + "}}]}")),
    gap("hover_show_item_name", "Torn Ledger", translatable=False, function=(
        'tellraw @a {text:"Look at this item",hover_event:{action:"show_item",id:"minecraft:paper",count:1,'
        'components:{"minecraft:custom_name":"Torn Ledger"}}}')),
    gap("hover_show_item_lore", "Pages are missing here", function=(
        'tellraw @a {text:"Look at that item",hover_event:{action:"show_item",id:"minecraft:paper",count:1,'
        'components:{"minecraft:lore":["Pages are missing here"]}}}')),
    gap("translate_key_is_english", "Welcome to the sunken keep", function='tellraw @a {"translate":"Welcome to the sunken keep"}'),
    gap("translate_key_is_english_sign", "Ferry leaves at dawn", blocks=(
        '{id:"minecraft:oak_sign",x:7,y:10,z:1,front_text:{messages:[{translate:"Ferry leaves at dawn"},{text:""},{text:""},{text:""}]}}',)),
    gap("fake_player_scoreboard", "Relics Found:", nbt={"data/scoreboard.dat": (
        '{DataVersion:4440,data:{Objectives:[{Name:"side",CriteriaName:"dummy",DisplayName:"Sidebar Title Here",'
        'format:{type:"minecraft:fixed",value:"Objective fixed text"}}],DisplaySlots:{sidebar:"side"},'
        'PlayerScores:[{Name:"Relics Found:",Objective:"side",Score:3},'
        '{Name:"#a",Objective:"side",Score:2,display:"Gates opened so far"},'
        '{Name:"#b",Objective:"side",Score:1,format:{type:"minecraft:fixed",value:"Score fixed text"}}]}}')},
        translatable=False),
    gap("fake_player_command", "Relics_Remaining:", function="scoreboard players set Relics_Remaining: side 3", translatable=False),
    gap("score_display_dat", "Gates opened so far"),
    gap("score_display_command", "Shards left to find", function='scoreboard players display name #c side "Shards left to find"'),
    # 巨集：變數只在文字中，或整行的文字裡沒有變數
    gap("macro_tellraw", "Welcome back $(name), hero", translatable=False, function='$tellraw @a {"text":"Welcome back $(name), hero"}'),
    gap("macro_tellraw_list", "You have earned", "for your trouble", translatable=False, function=(
        '$tellraw @a ["You have earned $(count) coins ",{"text":"for your trouble"}]')),
    gap("macro_tellraw_plain_list", "The baker owes", "silver by morning", translatable=False, function=(
        '$tellraw @a ["The baker owes $(count) ","silver by morning"]')),
    gap("macro_lore", "Forged in the marsh", translatable=False, function='$give @s stick[lore=["Forged in the marsh","Level $(level)"]]'),
    gap("macro_storage", "The bridge is out", translatable=False, function='$data modify storage q:macro line$(n) set value "The bridge is out"'),
    gap("macro_sign", "Dock number", translatable=False, function='$data merge block ~ ~ ~ {front_text:{messages:["Dock number $(n)","","",""]}}'),
]  # fmt: skip

DIALOG = {
    "type": "minecraft:multi_action", "title": "Harbor Office",
    "body": [{"type": "minecraft:plain_message", "contents": {
        "text": "Read the board", "click_event": {"action": "run_command", "command": "tellraw @s \"Body click answer\""}}}],
    "inputs": [
        {"type": "minecraft:single_option", "key": "a", "label": "Choose a berth",
         "options": [{"id": "x", "display": "Northern berth"}, "southern"]},
        {"type": "minecraft:number_range", "key": "b", "label": "Cargo weight", "start": 0, "end": 5, "label_format": "%s is now %s tons"},
        {"type": "minecraft:text", "key": "c", "label": "Captain name", "initial": "Write it here"},
    ],
    "actions": [
        {"label": "Ask about ships", "action": {"type": "minecraft:run_command", "command": "tellraw @s \"Button click answer\""}},
        {"label": "See the ledger", "action": {"type": "minecraft:show_dialog", "dialog": {
            "type": "minecraft:notice", "title": "Inner ledger title"}}},
        {"label": "Say a macro", "action": {"type": "minecraft:dynamic/run_command", "template": "tellraw @s \"Macro answer for $(c)\""}},
    ],
}  # fmt: skip

GAPS_C = [
    gap("objective_number_format", "Objective fixed text"),
    gap("score_number_format", "Score fixed text"),
    gap("click_show_dialog", "Harbor notice title", "No fires on the pier", function=(
        'tellraw @a {text:"Open the notice",click_event:{action:"show_dialog",dialog:{type:"minecraft:notice",'
        'title:"Harbor notice title",body:{type:"minecraft:plain_message",contents:"No fires on the pier"}}}}')),
    gap("dialog_basic", "Harbor Office", "Choose a berth", "Northern berth", "Ask about ships", data={"data/q/dialog/menu.json": DIALOG}),
    gap("dialog_body_click", "Body click answer"),
    gap("dialog_button_run_command", "Button click answer"),
    gap("dialog_button_show_dialog", "Inner ledger title"),
    gap("dialog_button_template", "Macro answer for", translatable=False),
    gap("dialog_label_format", "is now"),
    gap("dialog_text_initial", "Write it here", translatable=False),
    gap("dialog_list_inline", "First inline dialog", sure=False, data={"data/q/dialog/list.json": {
        "type": "minecraft:dialog_list", "title": "All notices",
        "dialogs": [{"type": "minecraft:notice", "title": "First inline dialog"}]}}),
    gap("storage_single_words", "Blacksmith", "Innkeeper", translatable=False, function=(
        'data modify storage q:s names set value ["Blacksmith","Innkeeper"]')),
    gap("storage_dat_single_word", "Lighthouse", translatable=False, nbt={"data/command_storage_q.dat": (
        '{DataVersion:4440,data:{contents:{places:{home:"Lighthouse",note:"Bring rope and oil"}}}}')}),
    gap("storage_nested_dialogue", "Who goes there now", "Answer him politely", function=(
        'data modify storage q:s tree set value {text:"Who goes there now",options:[{text:"Answer him politely",next:2}]}')),
    gap("summon_passenger_text", "Floating sign text", function=(
        'summon block_display ~ ~ ~ {Passengers:[{id:"minecraft:text_display",text:"Floating sign text"}]}')),
    gap("macro_argument_single_word", "Victory!", translatable=False, function='function q:say {msg:"Victory!"}'),
    gap("chat_type_text", "whispers from beyond", sure=False, data={"data/q/chat_type/ghost.json": {
        "chat": {"translation_key": "%s whispers from beyond: %s", "parameters": ["sender", "content"]},
        "narration": {"translation_key": "chat.type.text.narrate", "parameters": ["sender", "content"]}}}),
    gap("loot_attribute_display", "Warm to the touch", data={"data/q/loot_table/warm.json": {"pools": [{"rolls": 1, "entries": [
        {"type": "minecraft:item", "name": "minecraft:stick", "functions": [{"function": "minecraft:set_components", "components": {
            "minecraft:attribute_modifiers": [{"type": "minecraft:armor", "id": "q:a", "amount": 1, "operation": "add_value",
                                               "display": {"type": "override", "value": "Warm to the touch"}}]}}]}]}]}}),
    gap("other_english_locale", "British harbour entry", translatable=False, assets={"assets/gb/lang/en_gb.json": {"gb.x": "British harbour entry"}}),
    gap("advancement_and_enchant", "Night Fisher", "Tidebound Edge", data={
        "data/q/advancement/fisher.json": {"display": {"icon": {"id": "minecraft:cod"}, "title": "Night Fisher", "description": ""},
                                           "criteria": {"a": {"trigger": "minecraft:impossible"}}},
        "data/q/enchantment/edge.json": {"description": "Tidebound Edge", "supported_items": "minecraft:stick", "weight": 1, "max_level": 1,
                                         "min_cost": {"base": 1, "per_level_above_first": 0}, "max_cost": {"base": 1, "per_level_above_first": 0},
                                         "anvil_cost": 1, "slots": ["any"]}}),
]  # fmt: skip

ALL = [*CONTROLS, *GAPS_B, *GAPS_C]


@pytest.fixture(scope="module")
def everything(tmp_path_factory):
    content = {"blocks": [], "entities": [], "data": {}, "zipped": {}, "assets": {}, "nbt": {}}
    for item in ALL:
        content["blocks"] += item.blocks
        content["entities"] += item.entities
        for key in ("data", "zipped", "assets", "nbt"):
            content[key] |= dict(getattr(item, key))
        if item.function:
            content["data"][f"{FN}/{item.id}.mcfunction"] = item.function + "\n"
    return Run(folder(tmp_path_factory, "everything"), **content).complete()


def recorded(run, text):
    """這段文字的紀錄；沒有就是空清單。"""
    return [r for r in run.records() if text in r.raw_text_joined or text in r.markup or text == r.anchor.get("key")]


def left_in(run, text):
    """匯出後仍有這段英文的檔案；en_us.json 本來就保留原文。"""
    escaped = json.dumps(text)[1:-1]
    return [name for name, value in run.final.items()
            if not name.endswith("en_us.json") and (text in dump(value) or escaped in dump(value))]  # fmt: skip


def ids(item):
    return item.id + ("" if item.sure else "-format_unverified")


@pytest.mark.parametrize("item", ALL, ids=ids)
def test_bc_text_is_listed(everything, item):
    """玩家看得到的文字，在 strings.jsonl 裡至少要有一筆紀錄（任何狀態都可以）。"""
    missing = [text for text in item.texts if not recorded(everything, text)]
    assert not missing


@pytest.mark.parametrize("item", [item for item in ALL if item.translatable], ids=ids)
def test_bc_text_is_translated(everything, item):
    """跑完全部四批後，匯出的地圖不再有這段英文。"""
    assert {text: files for text in item.texts if (files := left_in(everything, text))} == {}


def test_bc_validate_passes(everything):
    assert everything.exit_code == 0, everything.new_issues


# 1.19.4 以前的 processor 用 output_nbt
def test_b_processor_output_nbt_before_1_20(tmp_path):
    rule = {"input_predicate": {"predicate_type": "minecraft:always_true"},
            "location_predicate": {"predicate_type": "minecraft:always_true"},
            "output_state": {"Name": "minecraft:barrel"},
            "output_nbt": {"CustomName": '{"text":"Old Reliquary"}'}}  # fmt: skip
    run = Run(tmp_path, version=3218, data={"data/q/worldgen/processor_list/a.json": {
        "processors": [{"processor_type": "minecraft:rule", "rules": [rule]}]}})  # fmt: skip
    assert recorded(run, "Old Reliquary")


# ================================================================ C 會弄壞內容的寫法


@pytest.fixture(scope="module")
def fragile(tmp_path_factory):
    lines = '[{text:"Halt there traveler"},{text:"State your business"},{text:"Then be gone"}]'
    options = '[{text:"Open the gate",cmd:"function q:open"},{text:"Leave right now",cmd:"function q:leave"}]'
    blade = 'components:{"minecraft:custom_name":"Frost Blade","minecraft:item_model":"q:blade"}'
    return Run(
        folder(tmp_path_factory, "fragile"),
        blocks=[
            *chest(1, f'id:"minecraft:iron_sword",{blade}'),
            '{id:"minecraft:white_banner",x:5,y:60,z:5,CustomName:"North Watchtower"}',
        ],
        entities=[
            '{id:"minecraft:sheep",Pos:[1.0d,1.0d,1.0d],CustomName:"jeb_"}',
            '{id:"minecraft:zombie",Pos:[1.0d,1.0d,1.0d],CustomName:"Dinnerbone"}',
            '{id:"minecraft:vindicator",Pos:[1.0d,1.0d,1.0d],CustomName:"Johnny"}',
            '{id:"minecraft:rabbit",Pos:[1.0d,1.0d,1.0d],CustomName:"Toast"}',
        ],
        data={
            f"{FN}/lines.mcfunction": (
                f"data modify storage q:dlg lines set value {lines}\n"
                f"data modify storage q:dlg options set value {options}\n"
                'data modify storage q:dlg one set value {text:"Only one line here",color:"red"}\n'
                "tellraw @a {storage:\"q:dlg\",nbt:\"lines[0]\",interpret:true}\n"
            ),
        },
        assets={"assets/q/items/blade.json": {"model": {
            "type": "minecraft:select", "property": "minecraft:component", "component": "minecraft:custom_name",
            "cases": [{"when": "Frost Blade", "model": {"type": "minecraft:model", "model": "q:item/frost"}}],
            "fallback": {"type": "minecraft:model", "model": "minecraft:item/iron_sword"}}}},
        nbt={
            "data/command_storage_q.dat": f"{{DataVersion:4440,data:{{contents:{{dlg:{{lines:{lines},options:{options}}}}}}}}}",
            "data/map_0.dat": (
                '{DataVersion:4440,data:{dimension:"minecraft:overworld",xCenter:0,zCenter:0,scale:0b,'
                'banners:[{pos:[I;5,60,5],color:"white",name:"North Watchtower"}],frames:[]}}'
            ),
        },
    ).complete()  # fmt: skip


@pytest.mark.parametrize("key, size", [("lines", 3), ("options", 2)])
def test_c_storage_list_keeps_its_length_in_dat(fragile, key, size):
    """對話系統用 lines[0]、options[1] 逐句取用；清單不能被合併或位移。"""
    value = fragile.final["data/command_storage_q.dat"]["data"]["contents"]["dlg"][key]
    assert isinstance(value, list) and len(value) == size, value


@pytest.mark.parametrize("row, size", [(0, 3), (1, 2)])
def test_c_storage_list_keeps_its_length_in_command(fragile, row, size):
    line = fragile.final[f"datapacks/gap/{FN}/lines.mcfunction"].splitlines()[row]
    value = command_value(line.replace("set value ", "zz:"), "zz")
    assert isinstance(value, list) and len(value) == size, value


def test_c_item_model_case_matches_the_item_name(fragile):
    """資源包依 custom_name 選模型（1.21.5 起）：名稱翻了，條件也要一起改，否則自訂外觀消失。"""
    [name] = values(fragile.final["region/r.0.0.mca"], "custom_name")
    model = json.loads(fragile.final["resources.zip/assets/q/items/blade.json"])["model"]
    when = model["cases"][0]["when"]
    assert name in (when if isinstance(when, list) else [when])


def test_c_name_used_as_macro_variable_is_kept(tmp_path):
    """用實體名稱決定要執行哪個函式：名稱翻了，$function q:talk/$(name) 就找不到函式。"""
    run = Run(
        tmp_path,
        entities=['{id:"minecraft:villager",Pos:[1.0d,1.0d,1.0d],CustomName:"gatekeeper"}'],
        data={
            f"{FN}/start.mcfunction": (
                "data modify storage q:npc name set from entity @n[type=villager] CustomName\n"
                "function q:route with storage q:npc\n"
            ),
            f"{FN}/route.mcfunction": "$function q:talk/$(name)\n",
            f"{FN}/talk/gatekeeper.mcfunction": 'tellraw @a "The gate is shut tonight"\n',
        },
    ).complete()  # fmt: skip
    assert list(values(run.final["entities/r.0.0.mca"], "CustomName")) == ["gatekeeper"]


@pytest.mark.parametrize("name", ["jeb_", "Dinnerbone", "Johnny", "Toast"])
def test_c_names_with_built_in_effects_are_kept(fragile, name):
    """遊戲寫死的名稱：彩虹羊、上下顛倒、攻擊所有生物、特殊兔子。"""
    names = list(values(fragile.final["entities/r.0.0.mca"], "CustomName"))
    assert name in names


def test_c_map_marker_matches_the_banner(fragile):
    """地圖上的旗幟標記要和旗幟方塊的名稱相同，否則遊戲更新地圖時會移除標記。"""
    [banner] = values(fragile.final["region/r.0.0.mca"], "CustomName")
    [marker] = values(fragile.final["data/map_0.dat"], "banners")
    assert marker[0]["name"] == banner


def test_c_validate_passes(fragile):
    """上面這些容易弄壞的地方都保持正確，validate 沒有新問題。"""
    assert fragile.exit_code == 0, fragile.new_issues


@pytest.mark.parametrize("side", ["map", "region"])
def test_c_validate_notices_the_broken_content(tmp_path, side, capsys):
    """程式不再自己弄壞這些地方，所以由人把一邊標成例外、改用另一個譯名；validate 要指出標記會消失。"""
    run = Run(
        tmp_path,
        blocks=['{id:"minecraft:white_banner",x:5,y:60,z:5,CustomName:"North Watchtower"}'],
        nbt={"data/map_0.dat": '{DataVersion:4440,data:{banners:[{pos:[I;5,60,5],color:"white",name:"North Watchtower"}]}}'},
    ).translate()
    found = run.records()
    [record] = [record for record in found if record.source_type == side and record.raw_text_joined == "North Watchtower"]
    record.separate, record.translation = True, "另一個名稱"
    records.save(run.workspace, found)
    capsys.readouterr()
    assert main(["build", str(run.workspace)]) != 0
    assert "標記會消失" in "".join(capsys.readouterr())
