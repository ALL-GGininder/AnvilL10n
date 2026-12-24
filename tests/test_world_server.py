"""用真正的伺服器驗證世界存檔的讀寫：伺服器寫的我們能讀，我們寫的伺服器也能讀。"""

import time

import pytest
from helpers import VERSION_OF, generate_world, use_real_server

from anvill10n.build import build as rebuild
from anvill10n.extract import extract
from anvill10n.nbt import parse, write
from anvill10n.nbt.region import Region
from anvill10n.server import check_server
from anvill10n.server.process import Server
from anvill10n.translate import translate
from anvill10n.translate.engines import FakeEngine
from anvill10n.workspace import export_world, records, scan

COMMANDS = {
    "legacy_1_19_3": [
        """setblock 1 100 1 oak_sign{Text2:'{"text":"Silent Archive"}'}""",
        """setblock 2 100 1 chest{Items:[{Slot:0b,id:"stick",Count:1b,tag:{display:{Name:'{"text":"Magic Wand"}'}}}]}""",
        """setblock 3 100 1 chest{Items:[{Slot:0b,id:"written_book",Count:1b,tag:{title:"Log",author:"Tom",pages:['{"text":"Day one"}']}}]}""",
        """summon armor_stand 4.5 100 1.5 {NoGravity:1b,CustomName:'{"text":"Statue"}',Tags:["seen"]}""",
    ],
    "json_1_21_4": [
        """setblock 1 100 1 oak_sign{front_text:{messages:['""','{"text":"Silent Archive","color":"red"}','""','""']}}""",
        """setblock 2 100 1 chest{Items:[{Slot:0b,id:"stick",count:1,components:{"minecraft:custom_name":'{"text":"Magic Wand"}'}}]}""",
        """setblock 3 100 1 chest{Items:[{Slot:0b,id:"writable_book",count:1,components:{"minecraft:writable_book_content":{pages:["Dear diary"]}}}]}""",
        """summon text_display 4.5 100 1.5 {text:'{"text":"Welcome"}',alignment:"center",Tags:["seen"]}""",
    ],
    "snbt_1_21_8": [
        """setblock 1 100 1 oak_sign{front_text:{messages:["",{text:"Silent Archive",color:"red"},"",""]}}""",
        """setblock 2 100 1 chest{Items:[{Slot:0b,id:"stick",count:1,components:{"minecraft:custom_name":{text:"Magic Wand",italic:false}}}]}""",
        """setblock 3 100 1 chest{Items:[{Slot:0b,id:"writable_book",count:1,components:{"minecraft:writable_book_content":{pages:["Dear diary"]}}}]}""",
        """summon text_display 4.5 100 1.5 {text:{text:"Welcome"},Tags:["seen"]}""",
    ],
}  # fmt: skip
COMMANDS["legacy_1_17_1"] = COMMANDS["legacy_1_19_3"]  # 存檔格式相同
TEXTS = {
    "legacy_1_17_1": ["Silent Archive", "Magic Wand", "Day one", "Statue"],
    "legacy_1_19_3": ["Silent Archive", "Magic Wand", "Day one", "Statue"],
    "json_1_21_4": ["Silent Archive", "Magic Wand", "Dear diary", "Welcome"],
    "snbt_1_21_8": ["Silent Archive", "Magic Wand", "Dear diary", "Welcome"],
}
CASES = [(map_id, None) for map_id in VERSION_OF] + [("snbt_1_21_8", "lz4"), ("snbt_1_21_8", "none")]


def entity_data(running: Server) -> str:
    """1.17 起，實體比區塊晚載入；太早問會回答找不到，所以隔一下再問。"""
    for _ in range(60):
        reply = running.ask("data get entity @e[tag=seen,limit=1]", "has the following entity data|No entity was found", 60).text
        if "No entity was found" not in reply:
            return reply
        time.sleep(1)
    raise AssertionError("60 秒內沒有載入實體")


@pytest.mark.server
@pytest.mark.parametrize(("map_id", "compression"), CASES)
def test_server_reads_what_we_write(map_id, compression, tmp_path, monkeypatch):
    use_real_server(monkeypatch, VERSION_OF[map_id])
    properties = {"region-file-compression": compression} if compression else None
    world = generate_world(tmp_path, map_id, COMMANDS[map_id], properties)

    # 伺服器寫的每個區塊都要能無損讀寫
    chunks, kinds = 0, set()
    for file in world.rglob("*.mca"):
        data = file.read_bytes()
        region = Region(data, file.name, lambda name, folder=file.parent: (folder / name).read_bytes())
        for index, content in region.chunks():
            assert write(*parse(content)) == content
            start = (int.from_bytes(data[index * 4 : index * 4 + 4], "big") >> 8) * 4096
            kinds.add(data[start + 4])
            chunks += 1
        assert region.problems == []
    assert chunks and kinds == {{None: 2, "lz4": 4, "none": 3}[compression]}

    path = scan(world, tmp_path / "workspaces", "real").path
    extract(path), translate(path, FakeEngine(), None)
    assert rebuild(path).failed == []
    translated = {r.raw_text_joined.strip(): r.translation.strip() for r in records.load(path) if r.translation}
    wanted = [translated[text] for text in TEXTS[map_id]]

    # 漢化後的世界由伺服器載入，用 data get 讀回來
    folder = tmp_path / "check"
    folder.mkdir()
    export_world(path, folder / "world")
    with Server(folder, VERSION_OF[map_id]) as running:
        running.ask("forceload add 0 0 15 15", "force loaded|No chunks were marked")
        replies = [running.ask(f"data get block {x} 100 1", "has the following block data", 60).text for x in (1, 2, 3)]
        replies.append(entity_data(running))
    for text, reply in zip(wanted, replies, strict=True):
        assert text in reply

    issues, _ = check_server(path)
    assert issues == []
