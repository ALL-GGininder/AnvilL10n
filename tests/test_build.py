"""產生成品：同樣的輸入一定得到相同的成品；快照、還原，以及名稱在各處一致。"""

import hashlib
import json
import os
import random
import shutil
import subprocess
import sys
import threading
import time
import zipfile
from pathlib import Path

import pytest
from agents import agent, fake, run, select, ui, work
from build_maps import build, zip_folder
from helpers import built, contents, edit, product, translated_workspace

import driver
import gapmap

from anvill10n import workspace as ws
from anvill10n.build import CheckFailed, not_built, restore, snapshots
from anvill10n.build import build as rebuild
from anvill10n.build.patch import MAX_COMMAND, NAME_DOES_NOT_FIT, NAME_IS_INCOMPLETE, NAME_IS_LOCKED
from anvill10n.cli import main
from anvill10n.common.errors import WorkspaceError
from anvill10n.common.files import remove, write_atomic
from anvill10n.extract import GRAPH, extract
from anvill10n.textcomp.model import flatten
from anvill10n.translate import translate
from anvill10n.translate.engines import FakeEngine
from anvill10n.translate.names import version_of
from anvill10n.translate.progress import Progress
from anvill10n.workspace import export, records, scan

FUNCTION = "map/datapacks/gap/data/q/function/talk.mcfunction"


def small_map(parent: Path, **more) -> Path:
    """很小的地圖：同一把鑰匙出現在箱子、函式、戰利品表與命令方塊，其中一處拿名稱來比對。"""
    item = '{{Slot:{0}b,id:"minecraft:{1}",count:1,components:{{"minecraft:custom_name":"{2}"}}}}'
    content = {
        "blocks": [
            f'{{id:"minecraft:chest",x:1,y:1,z:1,Items:[{item.format(0, "paper", "Amber Key")},{item.format(1, "stick", "Moon Token")}]}}',
            '{id:"minecraft:oak_sign",x:2,y:1,z:1,front_text:{messages:["Keys are inside","","",""]}}',
            '{id:"minecraft:command_block",x:3,y:1,z:1,Command:"give @p stick[custom_name=\\"Moon Token\\"]"}',
        ],
        "data": {
            "data/q/function/talk.mcfunction": (
                'tellraw @a "Bring the Amber Key to me"\ntellraw @a "The night is long"\n'
                'give @s paper[custom_name="Amber Key"]\nclear @s paper[custom_name="Amber Key"] 1\n'
            ),
            "data/q/loot_table/a.json": {"pools": [{"rolls": 1, "entries": [{
                "type": "minecraft:item", "name": "minecraft:stick",
                "functions": [{"function": "minecraft:set_name", "name": "Moon Token", "target": "custom_name"}],
            }]}]},
        },
        "assets": {"assets/q/lang/en_us.json": {"q.hint": "Look behind the well", "q.version": "1.0"}},
    }  # fmt: skip
    return gapmap.build(parent, **{**content, **more})


def prepared(folder: Path, **more) -> Path:
    path = scan(small_map(folder / "source", **more), folder / "workspaces", "demo").path
    extract(path), translate(path, FakeEngine(), None)
    return path


@pytest.fixture(scope="session")
def pristine(tmp_path_factory) -> Path:
    """匯入並翻譯好的小地圖；每個測試用複本。"""
    return prepared(tmp_path_factory.mktemp("small"))


@pytest.fixture
def workspace(pristine, tmp_path) -> Path:
    return Path(shutil.copytree(pristine, tmp_path / "demo"))


def one(path: Path, text: str, **wanted) -> records.Record:
    return next(
        r for r in records.load(path)
        if r.raw_text_joined == text and all(getattr(r, key) == value for key, value in wanted.items())
    )  # fmt: skip


def decide(path: Path, text: str, translation: str, **wanted) -> None:
    """像使用者在介面裡修改一筆。"""
    record = one(path, text, **wanted)
    Progress(path).edit(record.uid, translation, version_of(record))


# ---------------------------------------------------------------- 同樣的輸入，相同的成品

BUILD_STAGES = ["capture", "write:0", "write:2", "check", "ready", "swap"]
RESTORE_STAGES = ["capture", "replace", "strings", "half", *BUILD_STAGES[1:]]


class Player:
    """隨機操作一個工作區，並記下每一種輸入得到的成品。"""

    def __init__(self, path: Path, seed: int) -> None:
        self.path, self.random = path, random.Random(seed)
        self.batches = [1, 2, 3, 4]
        self.products: dict[str, list] = {}  # 輸入 → 成品
        self.count = 0

    def key(self, name: str) -> str:
        """這份快照的輸入；直接看內容，不用程式自己算的代號。"""
        snapshot = snapshots.get(self.path, name)
        parts = [json.dumps(snapshot.batches).encode()]
        for file, data in sorted(snapshots.read_all(self.path, snapshot).items()):
            parts += [file.encode(), data]
        return hashlib.sha256(b"\0".join(parts)).hexdigest()

    def finished(self, name: str) -> None:
        current = product(self.path)
        assert self.products.setdefault(self.key(name), current) == current

    # -------------------------------------------------------- 可以做的事

    def edit_text(self) -> None:
        self.count += 1
        text = self.random.choice(["The night is long", "Keys are inside", "Look behind the well", "Bring the Amber Key to me"])
        decide(self.path, text, f"第{self.count}種說法")

    def rename(self) -> None:
        self.count += 1
        decide(self.path, self.random.choice(["Amber Key", "Moon Token"]), self.random.choice(["琥珀鑰匙", "月之幣", f"名稱{self.count}"]))

    def choose(self) -> None:
        self.batches = sorted(self.random.sample([1, 2, 3, 4], self.random.randint(1, 4)))
        self.rerun()

    def rerun(self) -> None:
        self.finished(rebuild(self.path, self.batches).snapshot)

    def restore(self) -> None:
        if not (known := snapshots.list_all(self.path)):
            return
        chosen = self.random.choice(known)
        inputs = self.key(chosen.id)
        restore(self.path, chosen.id)
        self.batches = chosen.batches
        current = product(self.path)
        assert self.products.setdefault(inputs, current) == current
        self.finished(rebuild(self.path, self.batches).snapshot)

    def interrupt(self) -> None:
        def stop():
            raise self.random.choice([KeyboardInterrupt, OSError(28, "No space left on device"), PermissionError(13, "x")])

        old, known = product(self.path), snapshots.list_all(self.path)
        if known and self.random.random() < 0.5:
            stage, action = self.random.choice(RESTORE_STAGES), lambda: restore(self.path, self.random.choice(known).id)
        else:
            stage, action = self.random.choice(BUILD_STAGES), lambda: rebuild(self.path, self.batches)
        with driver.installed(stage, stop):
            try:
                action()
            except (KeyboardInterrupt, WorkspaceError):  # 讀寫失敗一定要說明原因，不能丟出原本的 OSError
                interrupted = True
            else:
                interrupted = False
        ws.tidy(self.path)
        if interrupted:
            assert product(self.path) == old
        with ws.lock(self.path):  # 還原到一半的會先做完，譯文不會新舊混在一起
            assert not (self.path / ws.RESTORING).exists()


@pytest.mark.parametrize("seed", range(200))
def test_same_inputs_give_the_same_files(seed, pristine, workspace, tmp_path):
    """隨機排列改譯文、選批次、改名稱、還原、中斷、重跑；最後和從頭做一次的結果逐檔相同。"""
    player = Player(workspace, seed)
    actions = [player.edit_text, player.choose, player.rename, player.restore, player.interrupt, player.rerun]
    player.random.shuffle(actions)
    for action in [*actions, *player.random.choices(actions, k=3)]:
        action()
    result = rebuild(workspace, player.batches)
    player.finished(result.snapshot)
    assert result.report.new_issues == []

    fresh = Path(shutil.copytree(pristine, tmp_path / "fresh"))
    snapshot = snapshots.get(workspace, result.snapshot)
    for name, data in snapshots.read_all(workspace, snapshot).items():
        (fresh / name).write_bytes(data)
    rebuild(fresh, snapshot.batches)
    assert product(fresh) == product(workspace)
    assert contents(export(fresh)) == contents(export(workspace))


# ---------------------------------------------------------------- 快照與還原


def test_only_the_last_twenty_snapshots_are_kept(workspace):
    for number in range(snapshots.MAX_SNAPSHOTS):
        decide(workspace, "The night is long", f"長夜{number}")
        rebuild(workspace)
    names = [item.id for item in snapshots.list_all(workspace)]
    assert (len(names), names[0], names[-1]) == (20, "0020", "0001")
    data = workspace / "snapshots/data"
    stored = len(list(data.iterdir()))
    decide(workspace, "The night is long", "第二十一夜")
    rebuild(workspace)
    names = [item.id for item in snapshots.list_all(workspace)]
    assert (len(names), names[0], names[-1]) == (20, "0021", "0002")
    assert len(list(data.iterdir())) == stored  # 沒有快照用到的內容一起刪掉
    with pytest.raises(WorkspaceError, match="沒有這份快照"):
        restore(workspace, "0001")


def test_the_oldest_snapshot_can_be_restored(workspace):
    """還原前會先存一份，剛好擠掉要還原的那一份，也要能還原。"""
    products = {}
    for number in range(snapshots.MAX_SNAPSHOTS):
        decide(workspace, "The night is long", f"長夜{number}")
        name = rebuild(workspace).snapshot
        products[name] = product(workspace)
    decide(workspace, "The night is long", "還沒產生的修改")
    restore(workspace, "0001")
    assert product(workspace) == products["0001"]
    assert one(workspace, "The night is long").translation == "長夜0"
    newest, *others = snapshots.list_all(workspace)
    assert (newest.note, len(others)) == (snapshots.BEFORE_RESTORE, 19)
    restore(workspace, newest.id)
    assert one(workspace, "The night is long").translation == "還沒產生的修改"


def test_building_again_without_changes_adds_no_snapshot(workspace):
    first = rebuild(workspace)
    assert rebuild(workspace).snapshot == first.snapshot
    assert rebuild(workspace, [1]).snapshot != first.snapshot
    [second, first] = snapshots.list_all(workspace)
    assert (first.batches, second.batches, first.note) == ([1, 2, 3, 4], [1], snapshots.BUILT)
    assert first.translated == sum(r.status == "translated" for r in records.load(workspace))


@pytest.mark.parametrize("damage", ["changed", "deleted"])
def test_a_damaged_snapshot_changes_nothing(damage, workspace):
    first = rebuild(workspace)
    decide(workspace, "The night is long", "長夜漫漫")
    rebuild(workspace)
    before = product(workspace), (workspace / records.STRINGS).read_bytes()
    file = workspace / "snapshots/data" / f"{snapshots.get(workspace, first.snapshot).files[records.STRINGS]}.gz"
    file.write_bytes(b"x") if damage == "changed" else file.unlink()
    with pytest.raises(WorkspaceError, match="請選另一份"):
        restore(workspace, first.snapshot)
    assert (product(workspace), (workspace / records.STRINGS).read_bytes()) == before
    assert len(snapshots.list_all(workspace)) == 2


@pytest.mark.parametrize("damage", ["changed", "deleted"])
@pytest.mark.parametrize("step", ["build", "restore", "finish"])
def test_damaged_content_that_did_not_change_is_repaired(step, damage, workspace):
    """每一份快照都用到同一份 graph.json：壞掉時用目前相同的內容補回來，不能擋住所有操作。"""
    first = rebuild(workspace)
    expected = product(workspace)
    if step != "build":
        decide(workspace, "The night is long", "長夜漫漫")
        rebuild(workspace)
    if step == "finish":
        with driver.installed("strings", lambda: (_ for _ in ()).throw(KeyboardInterrupt)), pytest.raises(KeyboardInterrupt):
            restore(workspace, first.snapshot)
    file = workspace / "snapshots/data" / f"{snapshots.get(workspace, first.snapshot).files[GRAPH]}.gz"
    file.write_bytes(b"x") if damage == "changed" else file.unlink()
    if step == "restore":
        restore(workspace, first.snapshot)
    else:
        rebuild(workspace)
    assert product(workspace) == expected
    assert snapshots.read_all(workspace, snapshots.get(workspace, first.snapshot))


@pytest.mark.parametrize("newest", [False, True])
def test_a_damaged_list_entry_does_not_block_anything(newest, workspace):
    names = [rebuild(workspace, [number]).snapshot for number in (1, 2, 3)]
    (workspace / snapshots.FOLDER / f"{names[-1 if newest else 0]}.json").write_bytes(b"")
    kept = names[:-1] if newest else names[1:]
    assert [item.id for item in snapshots.list_all(workspace)] == kept[::-1]
    with pytest.raises(WorkspaceError, match="已損壞"):
        restore(workspace, names[-1 if newest else 0])
    assert rebuild(workspace, [4]).snapshot == "0004"  # 編號不重複使用
    assert [path.stem for path in sorted((workspace / snapshots.FOLDER).glob("*.json"))] == [*kept, "0004"]
    restore(workspace, kept[0])


# ---------------------------------------------------------------- 檢查沒有通過


BLADES = {
    "data": {"data/q/function/talk.mcfunction": 'give @s stick[custom_name="Frost Blade"]\ngive @s stick[custom_name="Ice Blade"]\n'},
    "assets": {"assets/minecraft/items/stick.json": {"model": {
        "type": "minecraft:select", "property": "minecraft:component", "component": "minecraft:custom_name",
        "cases": [
            {"when": "Frost Blade", "model": {"type": "minecraft:model", "model": "q:a"}},
            {"when": "Ice Blade", "model": {"type": "minecraft:model", "model": "q:b"}},
        ],
        "fallback": {"type": "minecraft:model", "model": "q:c"},
    }}},
    "blocks": [],
}  # fmt: skip


def test_a_product_with_new_problems_does_not_replace_the_old_one(tmp_path, capsys):
    """兩把劍改成同一個譯名後，資源包分不出來：保留上一次的成品，改好再產生就恢復。"""
    path = prepared(tmp_path, **BLADES)
    decide(path, "Frost Blade", "霜之刃")
    decide(path, "Ice Blade", "冰之刃")
    rebuild(path)
    good = product(path)
    decide(path, "Ice Blade", "霜之刃")
    for _ in range(2):  # 再按一次也一樣
        with pytest.raises(CheckFailed, match="沒有換上新的成品，舊的成品沒有變動") as caught:
            rebuild(path)
        assert "霜之刃" in str(caught.value) and [issue.kind for issue in caught.value.report.new_issues] == ["model"]
        assert product(path) == good and not (path / ws.NEW).exists()
    assert main(["build", str(path)]) == 1
    printed = capsys.readouterr()
    assert "霜之刃" in printed.out and "請修改相關的譯文" in printed.err
    decide(path, "Ice Blade", "寒冰之刃")
    rebuild(path)
    assert "寒冰之刃" in built(path, FUNCTION).read_text(encoding="utf-8")


def test_the_ui_is_told_why_the_product_was_not_replaced(tmp_path):
    path = prepared(tmp_path, **BLADES)
    decide(path, "Frost Blade", "霜之刃")
    decide(path, "Ice Blade", "霜之刃")
    select(path.parent)

    async def scenario(person):
        status = await person.job("build")
        assert status["state"] == "failed" and "霜之刃" in status["error"] and "請修改" in status["error"]

    run(scenario, ui(path.parent))


def test_restoring_through_the_ui_rejects_old_batches(tmp_path):
    """Agent 取批後使用者還原，舊批次整批退回，還原的結果不變。"""
    root = tmp_path / "root"
    path = scan(small_map(tmp_path / "source"), root, "demo").path
    extract(path)
    select(root)

    async def scenario(person, helper):
        await work(helper)
        await person("confirm_names", all=True)
        old = await helper("next_batch", max_items=2)
        await helper("submit_translations", batch=old["batch"], translations=[fake(item) for item in old["items"]])
        first = await person.result("build")
        after_build = product(path)
        old = await helper("next_batch", max_items=2)
        assert old["items"]
        [snapshot] = (await person("list_snapshots"))["snapshots"]
        assert set(snapshot) == {"id", "time", "note", "translated"} and snapshot["note"] == snapshots.BUILT

        restored = await person.result("restore", id=snapshot["id"])
        assert (restored["written"], restored["changed_files"]) == (first["written"], first["changed_files"])
        before = records.load(path)
        answer = await helper("submit_translations", batch=old["batch"], translations=[fake(item) for item in old["items"]])
        assert answer["stale"] and set(answer) == {"stale", "message"}
        assert records.load(path) == before and product(path) == after_build
        assert [item["note"] for item in (await person("list_snapshots"))["snapshots"]] == [snapshots.BEFORE_RESTORE, snapshots.BUILT]
        assert "沒有這份快照" in await person.error("restore", id="0099")
        assert (await work(helper))["stage"] == "done"  # 重新取批就能繼續
        for tool in ("list_snapshots", "restore", "build"):
            assert (await helper.client.call_tool(tool, {"id": "0001"})).is_error

    run(scenario, ui(root), agent(root))


# ---------------------------------------------------------------- 名稱


def places(path: Path) -> dict[str, str]:
    """成品裡用到 Moon Token 的每一處，現在叫什麼。"""
    out = export(path, path.parent / f"places-{len(list(path.parent.glob('places-*')))}")
    final = gapmap.read_world(out)
    region = final["region/r.0.0.mca"]
    [chest] = [b for chunk in region for b in chunk["block_entities"] if b["id"] == "minecraft:chest"]
    [block] = [b for chunk in region for b in chunk["block_entities"] if b["id"] == "minecraft:command_block"]
    loot = json.loads(final["datapacks/gap/data/q/loot_table/a.json"])
    return {
        "chest": chest["Items"][1]["components"]["minecraft:custom_name"],
        "command_block": gapmap.command_value(block["Command"], "custom_name"),
        "loot": loot["pools"][0]["entries"][0]["functions"][0]["name"],
    }


def test_a_name_is_the_same_everywhere(workspace):
    decide(workspace, "Moon Token", "月之幣")
    rebuild(workspace)
    assert set(places(workspace).values()) == {"月之幣"}
    term = Progress(workspace).terms["Moon Token"]
    assert (term.target, term.locked, term.count) == ("月之幣", True, 3)


def test_a_plain_name_keeps_its_colors_in_the_map(tmp_path):
    """介面上打純文字；成品裡每一段的顏色和原圖相同，沒有多出標記或反斜線。"""
    chest = (
        '{id:"minecraft:chest",x:1,y:1,z:1,Items:[{Slot:0b,id:"minecraft:bell",count:1,components:{"minecraft:custom_name":'
        '[{text:"\ue001 "},{text:"Harbor ",color:"gold",bold:1b},{text:"Bell",color:"#12AB34"}]}}]}'
    )
    path = prepared(tmp_path, blocks=[chest])
    [record] = [r for r in records.load(path) if "Harbor" in r.raw_text_joined]
    result = Progress(path).edit(record.uid, "港灣之鐘", version_of(record))
    assert result["restyled"] and result["item"]["translation_spans"] == [
        {"text": "{icon} "}, {"text": "港灣", "color": "gold", "bold": True}, {"text": "之鐘", "color": "#12AB34"},
    ]  # fmt: skip
    rebuild(path)
    final = gapmap.read_world(export(path, tmp_path / "out"))
    [chest] = [b for chunk in final["region/r.0.0.mca"] for b in chunk["block_entities"] if b["id"] == "minecraft:chest"]
    # NBT 的清單只能放同一種值，所以混用時文字會包成 {"": 文字}
    name = [part.get("", part) for part in chest["Items"][0]["components"]["minecraft:custom_name"]]
    segments = [segment for segment in flatten(name) if segment.text]
    shown = [(segment.text, segment.style.get("color"), bool(segment.style.get("bold"))) for segment in segments]
    assert shown == [("\ue001", None, False), (" ", None, False), ("港灣", "gold", True), ("之鐘", "#12AB34", False)]


def test_agent_names_are_kept_in_the_table(workspace):
    """還沒確認的譯名也記在名稱表，但不鎖定。"""
    term = Progress(workspace).terms["Moon Token"]
    assert term.target and not term.locked
    rebuild(workspace)
    assert set(places(workspace).values()) == {term.target}


def test_a_name_that_fits_everywhere_but_one_place_stays_in_english(tmp_path):
    """命令方塊有長度上限，換成較長的譯名就放不下：所有地方都保留英文，並寫進報告。"""
    start = 'give @p stick[custom_name="Moon Token",custom_data={x:"'
    command = start + "x" * (MAX_COMMAND - len(start) - 4) + '"}]'
    assert len(command) < MAX_COMMAND
    block = f'{{id:"minecraft:command_block",x:3,y:1,z:1,Command:{json.dumps(command)}}}'
    chest = '{id:"minecraft:chest",x:1,y:1,z:1,Items:[{Slot:0b,id:"minecraft:paper",count:1},{Slot:1b,id:"minecraft:stick",count:1,components:{"minecraft:custom_name":"Moon Token"}}]}'
    path = prepared(tmp_path, blocks=[chest, block])
    decide(path, "Moon Token", "比原本的英文名稱還要長的月之幣")
    result = rebuild(path)
    assert set(places(path).values()) == {"Moon Token"}
    assert result.kept_english == [{"name": "Moon Token", "reason": NAME_DOES_NOT_FIT}]
    assert result.report.new_issues == []
    states = {(r.status, r.reason) for r in records.load(path) if r.raw_text_joined == "Moon Token"}
    assert states == {("manual", "rebuild_failed")}
    assert rebuild(path).kept_english == result.kept_english  # 之後的報告也要有

    decide(path, "Moon Token", "月之幣")  # 換成放得下的就恢復
    assert rebuild(path).kept_english == []
    assert set(places(path).values()) == {"月之幣"}


MECHANISM = (
    'bossbar add q:a "Moon Token"\nscoreboard objectives add q dummy "Moon Token"\nteam add q "Moon Token"\n'
    'give @s paper[custom_name="Moon Token"]\nexecute if data storage q:a {n:"Moon Token"} run say hi\n'
)


def test_a_name_locked_by_a_mechanism_stays_in_english_everywhere(tmp_path):
    """storage 的比對條件不能一起改，所以物品要保留英文；同名的 Boss 條、記分項目與隊伍也不能自己變成中文。"""
    chest = '{id:"minecraft:chest",x:1,y:1,z:1,Items:[{Slot:0b,id:"minecraft:paper",count:1,components:{"minecraft:custom_name":"Moon Token"}}]}'
    path = prepared(tmp_path, data={"data/q/function/talk.mcfunction": MECHANISM}, blocks=[chest])
    found = [r for r in records.load(path) if r.raw_text_joined == "Moon Token"]
    assert {(r.kind, r.status) for r in found} == {
        ("item_name", "logic_bound"), ("bossbar", "translated"), ("objective", "translated"), ("team", "translated"),
    }  # fmt: skip
    for batches in ([2], [4], None):
        result = rebuild(path, batches)
        assert result.kept_english == [{"name": "Moon Token", "reason": NAME_IS_LOCKED}]
        assert built(path, FUNCTION).read_text(encoding="utf-8").count("Moon Token") == 5
        assert result.report.new_issues == []

    chosen = one(path, "Moon Token", kind="bossbar").uid  # 確定意思不同時，標成例外就能單獨翻譯
    assert Progress(path).set_status([chosen], "separate") == 1
    decide(path, "Moon Token", "月之戰", kind="bossbar")
    assert rebuild(path).kept_english == [{"name": "Moon Token", "reason": NAME_IS_LOCKED}]
    text = built(path, FUNCTION).read_text(encoding="utf-8")
    assert "月之戰" in text.splitlines()[0] and text.count("Moon Token") == 4


def test_names_that_differ_because_of_missing_batches_are_mentioned(tmp_path):
    villager = '{id:"minecraft:villager",Pos:[1.5d,1.0d,1.5d],CustomName:"Old Miner"}'
    path = prepared(
        tmp_path, blocks=[], entities=[villager],
        data={"data/q/function/talk.mcfunction": 'summon villager ~ ~ ~ {CustomName:"Old Miner"}\n'},
    )  # fmt: skip
    notices = rebuild(path, [2]).report.notices
    assert any("第 3 批還沒寫入，有 1 個名稱各處不一致" in notice for notice in notices), notices
    assert rebuild(path).report.notices == []


def test_two_compared_names_with_the_same_translation_are_mentioned(tmp_path):
    function = "".join(
        f'give @s paper[custom_name="{name}"]\nexecute if items entity @s weapon *[custom_name="{name}"] run say hi\n'
        for name in ("Red Key", "Blue Key")
    )
    path = prepared(tmp_path, blocks=[], data={"data/q/function/talk.mcfunction": function})
    decide(path, "Red Key", "鑰匙")
    decide(path, "Blue Key", "鑰匙")
    [notice] = rebuild(path).report.notices
    assert "「Blue Key」、「Red Key」都翻成「鑰匙」" in notice
    decide(path, "Blue Key", "藍鑰匙")
    assert rebuild(path).report.notices == []


def test_a_name_with_an_untranslated_place_stays_in_english(tmp_path):
    """樣式分成兩段的名稱不能直接套用譯名，要另外翻；還沒翻好之前，其他地方也不能先換。"""
    function = 'give @s stick[custom_name="Moon Token"]\ngive @s stick[custom_name=["",{text:"Moon ",color:"red"},{text:"Token"}]]\n'
    path = prepared(tmp_path, data={"data/q/function/talk.mcfunction": function}, blocks=[])

    def undo(record):
        if record.raw_text_joined == "Moon Token" and "<" in record.markup:
            record.status, record.translation = records.PENDING, None
            return True

    assert edit(path, undo)
    result = rebuild(path)
    assert result.kept_english == [{"name": "Moon Token", "reason": NAME_IS_INCOMPLETE}]
    assert FUNCTION not in result.files
    translate(path, FakeEngine(), None)
    result = rebuild(path)
    assert result.kept_english == [] and "Token" not in built(path, FUNCTION).read_text(encoding="utf-8")


def test_a_name_with_another_meaning_can_be_separate(workspace):
    """同名但意思不同的地方標成例外，各自有譯名；併回去之後又和其他地方相同。"""
    decide(workspace, "Moon Token", "月之幣")
    chosen = one(workspace, "Moon Token", source_type="loot_table").uid
    assert Progress(workspace).set_status([chosen], "separate") == 1
    decide(workspace, "Moon Token", "月光憑證", source_type="loot_table")
    result = rebuild(workspace)
    assert places(workspace) == {"chest": "月之幣", "command_block": "月之幣", "loot": "月光憑證"}
    assert result.kept_english == [] and result.report.new_issues == []
    decide(workspace, "Moon Token", "月亮代幣", source_type="region", separate=False)
    rebuild(workspace)
    assert places(workspace) == {"chest": "月亮代幣", "command_block": "月亮代幣", "loot": "月光憑證"}
    extract(workspace)  # 重新抽取後仍是例外
    assert one(workspace, "Moon Token", source_type="loot_table").separate
    assert Progress(workspace).set_status([chosen], "join") == 1
    rebuild(workspace)
    assert set(places(workspace).values()) == {"月亮代幣"}


def test_only_names_outside_mechanisms_can_be_separate(workspace):
    progress = Progress(workspace)
    with pytest.raises(WorkspaceError, match="機關會比對"):
        progress.set_status([one(workspace, "Amber Key").uid], "separate")
    with pytest.raises(WorkspaceError, match="只有名稱"):
        progress.set_status([one(workspace, "The night is long").uid], "separate")


def test_renaming_reopens_sentences_that_used_the_old_name(workspace):
    """Agent 翻的退回待翻；人確認過的保留，標成待人確認。成品要等重新處理之後才會寫入。"""
    decide(workspace, "Amber Key", "琥珀鑰匙")
    decide(workspace, "Bring the Amber Key to me", "把琥珀鑰匙帶來給我")
    decide(workspace, "Amber Key", "蜜蠟鑰匙")
    sentence = one(workspace, "Bring the Amber Key to me")
    assert (sentence.status, sentence.reason, sentence.translation) == ("translated", records.NAME_CHANGED, "把琥珀鑰匙帶來給我")

    def by_agent(record):
        if record.uid == sentence.uid:
            record.by, record.confirmed, record.reason, record.translation = records.AGENT, False, None, "把蜜蠟鑰匙帶來給我"
            return True

    edit(workspace, by_agent)
    decide(workspace, "Amber Key", "琥珀鑰匙")
    sentence = one(workspace, "Bring the Amber Key to me")
    assert (sentence.status, sentence.translation) == ("pending", None)
    rebuild(workspace)
    text = built(workspace, FUNCTION).read_text(encoding="utf-8")
    assert "Bring the Amber Key to me" in text and text.count("琥珀鑰匙") == 2


# ---------------------------------------------------------------- 不需要 Git

WITHOUT_GIT = """
import os, sys

def watch(event, arguments):
    if event in ("subprocess.Popen", "os.system", "os.exec", "os.posix_spawn", "os.startfile"):
        if "git" in str(arguments).lower():
            print("呼叫了 Git：", arguments, file=sys.stderr, flush=True)
            os._exit(77)

sys.addaudithook(watch)
from anvill10n.cli import main
raise SystemExit(main(sys.argv[1:]))
"""


def test_the_whole_flow_works_without_git(tmp_path):
    source = zip_folder(build("snbt_1_21_8", tmp_path / "source"), tmp_path / "map.zip")
    folders = os.environ["PATH"].split(os.pathsep)
    path_without_git = os.pathsep.join(f for f in folders if f and not shutil.which("git", path=f))
    assert shutil.which("git", path=path_without_git) is None
    environment = {**{k: v for k, v in os.environ.items() if not k.startswith("GIT_")}, "PATH": path_without_git}

    def cli(*arguments) -> subprocess.CompletedProcess:
        result = subprocess.run(
            [sys.executable, "-X", "utf8", "-c", WITHOUT_GIT, *map(str, arguments)],
            env=environment, capture_output=True, encoding="utf-8", timeout=120,
        )  # fmt: skip
        assert result.returncode == 0, result.stdout + result.stderr
        return result

    path = tmp_path / "workspaces/demo"
    cli("scan", source, "--name", "demo", "--workspaces", tmp_path / "workspaces")
    cli("extract", path)
    cli("translate", path, "--engine", "fake")
    cli("build", path)
    cli("validate", path)
    cli("export", path, "--out", tmp_path / "first.zip")
    cli("build", path, "--batches", "1")
    cli("snapshots", path)
    cli("restore", path, "0001")
    cli("export", path, "--out", tmp_path / "second.zip")
    assert contents(tmp_path / "first.zip") == contents(tmp_path / "second.zip")
    with zipfile.ZipFile(tmp_path / "first.zip") as file:
        assert any(name.endswith("resources.zip") for name in file.namelist())
    assert not list(path.rglob(".git"))


def test_the_git_watcher_really_works(tmp_path):
    """確認上面的攔截有效：真的呼叫 git 就會失敗。"""
    code = WITHOUT_GIT.split("from anvill10n")[0] + "import subprocess\nsubprocess.run(['git', '--version'])"
    assert subprocess.run([sys.executable, "-c", code], capture_output=True).returncode == 77


# ---------------------------------------------------------------- 其他


def test_texts_that_are_not_built_are_counted(workspace):
    total = sum(r.status == "translated" for r in records.load(workspace))
    assert not_built(workspace) == total
    rebuild(workspace, [1])
    assert 0 < not_built(workspace) < total
    rebuild(workspace)
    assert not_built(workspace) == 0
    decide(workspace, "The night is long", "長夜漫漫")
    assert not_built(workspace) == 1


def test_building_before_extracting_is_explained(tmp_path):
    path = scan(small_map(tmp_path / "source"), tmp_path / "workspaces", "demo").path
    with pytest.raises(WorkspaceError, match="請先執行 extract"):
        rebuild(path)
    assert product(path) == []


def test_nothing_is_written_to_the_original(tmp_path):
    path = translated_workspace("snbt_1_21_8", tmp_path)
    before = contents(path / "original")
    first = rebuild(path)
    rebuild(path, [1])
    restore(path, first.snapshot)
    assert contents(path / "original") == before


# ---------------------------------------------------------------- 其他程序正在讀取


def _busy(path: Path, seconds: float = 0.3) -> threading.Thread:
    """另一個程序（例如 Agent 正在查進度）開著這個檔案一下子；Windows 上這時不能刪除。"""
    opened = threading.Event()

    def read():
        with path.open("rb"):
            opened.set()
            time.sleep(seconds)

    reader = threading.Thread(target=read)
    reader.start()
    opened.wait()
    return reader


@pytest.mark.parametrize("marker", [ws.RESTORING, ws.RESTORED])
def test_restoring_while_someone_reads_the_marker(marker, workspace, monkeypatch):
    """Agent 查進度時會打開還原的記號；還原不能因此回報沒有完成。"""
    first = rebuild(workspace, [1])
    before = product(workspace)
    rebuild(workspace)
    readers = []
    write = write_atomic

    def opened_right_after(path, data):
        write(path, data)
        if path.name == marker:
            readers.append(_busy(path))

    for module in (records, snapshots):
        monkeypatch.setattr(module, "write_atomic", opened_right_after)
    # 建立很快，記號還在被讀的時候就要刪除
    restore(workspace, first.snapshot)
    assert len(readers) == 1
    readers[0].join()
    assert product(workspace) == before
    assert not (workspace / ws.RESTORING).exists() and not (workspace / ws.RESTORED).exists()


def test_removing_a_file_that_is_being_read(tmp_path):
    path = tmp_path / "marker"
    path.write_bytes(b"x")
    reader = _busy(path)
    remove(path)
    assert not path.exists()
    remove(path)  # 已經沒有了也可以
    reader.join()


def test_two_programs_writing_the_same_file(tmp_path, monkeypatch):
    """兩邊同時換地圖：都要成功，而且不會換上對方寫到一半的內容。"""
    path = tmp_path / "selected.json"
    replace, other = os.replace, iter([b"theirs"])

    def meanwhile(source, target):
        for data in other:
            write_atomic(path, data)  # 自己換上去之前，另一邊從頭寫完了
            assert path.read_bytes() == b"theirs"
        replace(source, target)

    monkeypatch.setattr(os, "replace", meanwhile)
    write_atomic(path, b"mine")
    assert path.read_bytes() == b"mine"
    assert list(tmp_path.iterdir()) == [path]


def test_a_failed_write_leaves_the_old_file_only(tmp_path, monkeypatch):
    path = tmp_path / "selected.json"
    write_atomic(path, b"old")

    def full(source, target):
        raise OSError(28, "No space left on device")

    monkeypatch.setattr(os, "replace", full)
    with pytest.raises(OSError):
        write_atomic(path, b"new")
    assert path.read_bytes() == b"old" and list(tmp_path.iterdir()) == [path]


# ---------------------------------------------------------------- 紀錄損壞


@pytest.mark.parametrize("name", ["l10n/strings.jsonl", "l10n/graph.json", "l10n/glossary.json", "l10n/progress.json"])
def test_damaged_records_can_be_restored(name, workspace):
    """磁碟或其他程式弄壞紀錄時，說明下一步，而且真的能還原。"""
    result = rebuild(workspace)
    before = product(workspace)
    good = (workspace / name).read_bytes() if (workspace / name).exists() else b'{"id": "x"}'
    (workspace / name).write_bytes(good[: len(good) * 6 // 10])
    if name != "l10n/progress.json":  # 進度的次數不重要，直接重新計算
        with pytest.raises(WorkspaceError, match="已損壞.*還原"):
            Progress(workspace).next_batch(10, None)
            rebuild(workspace)
    restore(workspace, result.snapshot)
    assert product(workspace) == before
    Progress(workspace).summary()
    Progress(workspace).next_batch(10, None)


def test_a_damaged_list_of_files_says_to_import_again(workspace):
    manifest = workspace / ws.MANIFEST
    manifest.write_bytes(manifest.read_bytes()[:-20])
    with pytest.raises(WorkspaceError, match="重新匯入地圖"):
        rebuild(workspace)
