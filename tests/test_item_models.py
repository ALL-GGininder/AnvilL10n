"""資源包依物品名稱選擇模型：名稱翻譯後，自訂的外觀不能消失。"""

import json
import zipfile

import pytest
from helpers import contents, edit_zip, translated_workspace

from anvill10n import records
from anvill10n.extract import extract, itemmodel
from anvill10n.extract.jsonfile import parse
from anvill10n.patch import BATCHES, apply, sync_after_rollback
from anvill10n.validate import validate
from anvill10n.workspace import export, rollback

META = b'{"pack":{"pack_format":64,"description":"Pack"}}'
SWORD = "map/resources.zip/assets/quest/items/sword.json"
RUSTY = {"text": "Rusty Sword", "italic": False}  # 和 shop.mcfunction、箱子裡的物品相同


def model(*whens, component="minecraft:custom_name") -> str:
    """外面多包一層，條件不一定在最上層。"""
    cases = [{"when": when, "model": {"type": "minecraft:model", "model": f"quest:item/{index}"}} for index, when in enumerate(whens)]
    select = {"type": "minecraft:select", "property": "minecraft:component", "component": component, "cases": cases}
    return json.dumps({"model": {"type": "minecraft:composite", "models": [select]}}, ensure_ascii=False)


def whens(text: str) -> list:
    return [case["when"] for case in json.loads(text)["model"]["models"][0]["cases"]]


def test_translated_names_are_added_to_the_conditions():
    names = {"Frost Blade": {"冰霜之刃"}, "Old Key": {"舊鑰匙"}}
    text, clashes = itemmodel.add_names(
        model("Frost Blade", ["Old Key", "Key"], {"text": "Frost Blade", "color": "aqua"}, "Untouched"), names, "snbt"
    )
    assert whens(text) == [
        ["Frost Blade", "冰霜之刃"],
        ["Old Key", "Key", "舊鑰匙"],
        [{"text": "Frost Blade", "color": "aqua"}, {"text": "冰霜之刃", "color": "aqua"}],
        "Untouched",
    ]
    assert clashes == []


def test_nothing_else_in_the_file_changes():
    source = "\ufeff" + json.dumps(json.loads(model("Frost Blade", "Other")), indent=4)
    text, _ = itemmodel.add_names(source, {"Frost Blade": {"冰霜之刃"}}, "snbt")
    assert text == source.replace('"Frost Blade"', '["Frost Blade","冰霜之刃"]')
    assert itemmodel.add_names(source, {"Elsewhere": {"別處"}}, "snbt") == (source, [])


def test_two_items_with_the_same_translation_are_reported():
    """同一個值不能出現在兩個條件裡。"""
    names = {"Old Key": {"舊鑰匙"}, "Ancient Key": {"舊鑰匙"}}
    text, [clash] = itemmodel.add_names(model("Old Key", "Ancient Key"), names, "snbt")
    assert whens(text) == [["Old Key", "舊鑰匙"], "Ancient Key"]
    assert (clash.name, clash.other, clash.target) == ("Ancient Key", "Old Key", "舊鑰匙")


def test_conditions_on_other_components():
    lore = parse(model(["Still sharp enough."], component="minecraft:lore"))
    assert [node.plain() for node in itemmodel.other_conditions(lore)] == [["Still sharp enough."]]
    assert list(itemmodel.other_conditions(parse(model("Frost Blade")))) == []


@pytest.fixture
def workspace(tmp_path):
    files = {"pack.mcmeta": META, "assets/quest/items/sword.json": model(RUSTY, "Never Given").encode()}
    return translated_workspace("snbt_1_21_8", tmp_path, lambda world: edit_zip(world / "resources.zip", files))


def translation(path, name: str) -> str:
    [text] = {r.translation for r in records.load(path) if r.raw_text_joined == name and r.kind == "item_name"}
    return text


def test_items_keep_their_model(workspace, tmp_path):
    for batch in BATCHES:
        apply(workspace, batch)
        assert not [i for i in validate(workspace).new_issues if i.kind == "model"]
    expected = [[RUSTY, {**RUSTY, "text": translation(workspace, "Rusty Sword")}], "Never Given"]
    assert whens((workspace / SWORD).read_text(encoding="utf-8")) == expected
    with zipfile.ZipFile(export(workspace) / "resources.zip") as pack:
        assert whens(pack.read("assets/quest/items/sword.json").decode()) == expected
    assert [apply(workspace, batch).files for batch in BATCHES] == [[], [], [], []]


def test_conditions_follow_a_changed_translation_and_a_rollback(workspace, tmp_path):
    for batch in BATCHES:
        apply(workspace, batch)
    found = records.load(workspace)
    for record in found:
        if record.raw_text_joined == "Rusty Sword":
            record.translation = "生鏽的劍"
    records.save(workspace, found)
    apply(workspace, 2), apply(workspace, 3)
    assert whens((workspace / SWORD).read_text(encoding="utf-8"))[0] == [RUSTY, {**RUSTY, "text": "生鏽的劍"}]
    rollback(workspace)
    sync_after_rollback(workspace)
    [source] = (tmp_path / "source").iterdir()
    assert contents(export(workspace)) == contents(source)


def test_validate_reports_a_missing_condition(workspace):
    for batch in BATCHES:
        apply(workspace, batch)
    (workspace / SWORD).write_text(model(RUSTY, "Never Given"), encoding="utf-8")
    [issue] = validate(workspace).new_issues
    assert issue.kind == "model" and translation(workspace, "Rusty Sword") in issue.message


def test_text_used_by_other_conditions_stays_in_english(tmp_path):
    """依說明文字選擇模型的條件不會改寫，所以說明文字也不能翻譯。"""
    files = {
        "pack.mcmeta": META,
        "assets/quest/items/sword.json": model(["Still sharp enough."], component="minecraft:lore").encode(),
    }
    path = translated_workspace("snbt_1_21_8", tmp_path, lambda world: edit_zip(world / "resources.zip", files))
    [lore] = [r for r in records.load(path) if r.raw_text_joined == "Still sharp enough."]
    assert (lore.status, lore.reason) == ("logic_bound", "item_model")
    assert extract(path).references["Still sharp enough."][0]["reason"] == "item_model"
