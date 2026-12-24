"""世界存檔的抽取與回填。抽取結果與手寫清單的比對在 test_extract.py。"""

import gzip
import json
import zlib
from pathlib import Path

import pytest
from build_maps import IDS, build, nbt_bytes, region_bytes
from helpers import built, product, translated_workspace

from anvill10n import records
from anvill10n import extract as extraction
from anvill10n.build import build as rebuild
from anvill10n.cli import main
from anvill10n.common.errors import WorkspaceError
from anvill10n.extract import extract
from anvill10n.nbt import Tag, parse, to_plain
from anvill10n.nbt.container import open_container
from anvill10n.nbt.region import compress
from anvill10n.nbt.tags import COMPOUND, LIST
from anvill10n.validate import validate
from anvill10n.workspace import map_files, read_build, read_original, scan

REGION = "region/r.0.-1.mca"
ENTITIES = "entities/r.0.-1.mca"
PLAYER = "playerdata/00000000-0000-0000-0000-000000000001.dat"


def documents(file: str, data: bytes) -> dict[int, bytes]:
    container = open_container(Path(file).name, data, lambda name: b"")
    result = dict(container.items())
    assert not container.problems
    return result


def leaves(tag: Tag, path: tuple = ()) -> dict[tuple, bytes]:
    """每個值的位置與原始位元組；{"": 值} 的包裝視為不存在，才能比較位置。"""
    if tag.kind == COMPOUND:
        found = {path: b"compound"}
        for name, child in tag.value.items():
            found |= leaves(child, (*path, name.decode()) if name else path)
        return found
    if tag.kind == LIST:
        found = {path: b"list %d" % len(tag.value)}
        for index, child in enumerate(tag.value):
            found |= leaves(child, (*path, index))
        return found
    return {path: bytes((tag.kind,)) + tag.value}


def read(path: Path, file: str, chunk: int = -1):
    data = documents(file, built(path, map_files(path)[file]).read_bytes())
    return to_plain(parse(data[chunk])[1])


def block(path: Path, x: int, file: str = REGION, chunk: int = 0) -> dict:
    [found] = [entry for entry in read(path, file, chunk)["block_entities"] if entry["x"].text == str(x)]
    return found


def translations(path: Path) -> dict[str, str]:
    return {r.raw_text_joined: r.translation for r in records.load(path) if r.translation}


# ---------------------------------------------------------------- 只動文字


@pytest.mark.parametrize("map_id", IDS)
def test_only_the_texts_change(map_id, tmp_path):
    path = translated_workspace(map_id, tmp_path)
    files = map_files(path)
    result = rebuild(path, [3])
    assert result.failed == [] and result.written
    uids = read_build(path)["written"]
    found = [r for r in records.load(path) if r.uid in uids]
    assert len(found) == result.written and {files[r.file] for r in found} == set(result.files)

    for file in {r.file for r in found}:
        before = documents(file, read_original(path, files[file]))
        after = documents(file, built(path, files[file]).read_bytes())
        assert list(before) == list(after)
        for chunk in before:
            allowed = {tuple(p) for r in found if (r.file, r.anchor["chunk"]) == (file, chunk) for p in r.anchor["paths"]}
            old, new = leaves(parse(before[chunk])[1]), leaves(parse(after[chunk])[1])
            changed = {place for place in old.keys() | new.keys() if old.get(place) != new.get(place)}
            assert all(any(place[: len(p)] == p for p in allowed) for place in changed)
            for record in found:  # 每一筆真的有變
                if (record.file, record.anchor["chunk"]) == (file, chunk):
                    targets = [tuple(target) for target in record.anchor["paths"]]
                    assert any(place[: len(target)] == target for place in changed for target in targets)


def test_untouched_files_and_chunks_keep_their_bytes(tmp_path):
    path = translated_workspace("snbt_1_21_8", tmp_path)
    found = records.load(path)
    for record in found:  # 只留下 0 號區塊的一塊告示牌
        if record.raw_text_joined != "[ TALK ]":
            record.status = records.SKIP
    records.save(path, found)
    assert rebuild(path, [3]).files == [f"map/{REGION}"]
    before, after = read_original(path, f"map/{REGION}"), built(path, f"map/{REGION}").read_bytes()
    second = int.from_bytes(before[33 * 4 : 33 * 4 + 4], "big")
    assert before[33 * 4 : 33 * 4 + 4] == after[33 * 4 : 33 * 4 + 4]
    start, size = (second >> 8) * 4096, (second & 255) * 4096
    assert before[start : start + size] == after[start : start + size]


# ---------------------------------------------------------------- 各種內容


@pytest.fixture
def patched(tmp_path):
    path = translated_workspace("snbt_1_21_8", tmp_path)
    found = records.load(path)
    chosen = {
        "Silent Archive\nof Tides": "潮汐的\n寂靜檔案館",
        "[ TALK ]": "[ 交談 ]",
        "Fisher's\nHut": "漁夫小屋",
        "Dear diary,\nthe well ran dry.": "親愛的日記，\n井乾了。",
    }
    for record in found:
        record.translation = chosen.get(record.raw_text_joined, record.translation)
    records.save(path, found)
    assert rebuild(path, [1, 2, 3]).failed == []
    return path


def test_signs(patched):
    assert block(patched, 3)["front_text"]["messages"] == ["", "潮汐的", "寂靜檔案館", ""]
    assert block(patched, 3)["back_text"]["messages"] == ["", "", "", ""]
    messages = block(patched, 4)["front_text"]["messages"]
    assert messages[0] == " " and messages[3] == ""
    texts = translations(patched)
    assert messages[1]["text"] == "[ 交談 ]" and messages[1]["click_event"]["command"] == f"/say {texts['hi']}"
    # 沒有文字的行也可能藏著點擊後顯示的對話
    event = {"action": "run_command", "command": f"/say {texts['two']}"}
    assert messages[2] == {"text": "", "click_event": event}
    hut = read(patched, "generated/minecraft/structures/hut.nbt")
    assert hut["blocks"][0]["nbt"]["front_text"]["messages"] == ["漁夫小屋", "", "", ""]


def test_books_keep_their_author(patched):
    pages = block(patched, 6)["Book"]["components"]["minecraft:writable_book_content"]["pages"]
    assert pages == [{"raw": "親愛的日記，\n井乾了。"}, {"raw": ""}]
    book = block(patched, 7)["Book"]["components"]["minecraft:written_book_content"]
    texts = translations(patched)
    assert book["author"] == "Mara Quill"
    assert book["title"] == {"raw": texts["Old Tales"]}
    assert book["pages"] == [{"raw": {"text": texts["Once upon a time"]}}]


def test_same_item_has_the_same_name_everywhere(patched):
    """資料包給的、箱子裡的、玩家身上的同名物品，漢化後要完全相同才能堆疊。"""
    name = translations(patched)["Rusty Sword"]
    chest = block(patched, 5)["Items"][0]["components"]["minecraft:custom_name"]
    carried = read(patched, PLAYER)["Inventory"][0]["components"]["minecraft:custom_name"]
    shop = built(patched, "map/datapacks/quest.zip/data/quest/function/shop.mcfunction").read_text(encoding="utf-8")
    assert chest == carried
    assert chest["text"] == name and chest["italic"].text == "0b"
    assert f'custom_name={{"text":"{name}","italic":false}}' in shop


def test_names_used_by_mechanisms_wait_for_the_last_batch(patched):
    """命令方塊與容器鎖拿名稱來比對；第 3 批還不能動它們，只翻一邊會讓機關失效。"""
    assert block(patched, 5)["Items"][1]["components"]["minecraft:custom_name"] == "Silver Coin"
    barrel = block(patched, 23, chunk=33)
    assert barrel["lock"]["components"]["minecraft:custom_name"] == "Vault Key"
    assert barrel["Items"][0]["components"]["minecraft:custom_name"] == "Vault Key"
    assert "Silver Coin" in block(patched, 21, chunk=33)["Command"]


def test_entities_spawners_and_nested_items(patched):
    texts = translations(patched)
    villager, display, pig = read(patched, ENTITIES, 0)["Entities"]
    assert villager["CustomName"] == texts["Trader Joe"]
    assert villager["Offers"]["Recipes"][0]["sell"]["components"]["minecraft:custom_name"] == texts["Brisk Tonic"]
    assert display["text"] == {"text": texts["Welcome to town"], "color": "gold"}
    assert pig["text"] == "not shown"
    spawner = block(patched, 20, chunk=33)
    assert spawner["SpawnData"]["entity"]["CustomName"] == texts["Tomb Keeper"]
    assert spawner["SpawnPotentials"][0]["data"]["entity"]["CustomName"] == texts["Tomb Keeper"]
    box = block(patched, 5)["Items"][2]["components"]["minecraft:container"][0]["item"]
    assert box["components"]["minecraft:item_name"] == texts["Deep Stone"]
    assert block(patched, 5)["Items"][0]["components"]["minecraft:custom_data"] == {"custom_name": "internal id"}


def test_scoreboard_keeps_internal_names(patched):
    texts, data = translations(patched), read(patched, "data/scoreboard.dat")["data"]
    assert (data["Objectives"][0]["Name"], data["Objectives"][0]["DisplayName"]) == ("coins", texts["Gold Coins"])
    team = data["Teams"][0]
    assert team["Name"] == "guards" and team["MemberNamePrefix"] == texts["[Guard] "]
    assert read(patched, "data/command_storage_quest.dat")["data"]["contents"]["text"]["id"] == "hint_1"
    assert read(patched, "level.dat")["Data"]["LevelName"] == texts["§6The Lost Lantern"]


def test_chunks_from_older_versions_keep_their_format(tmp_path):
    path = translated_workspace("json_1_21_4", tmp_path)
    found = records.load(path)
    for record in found:
        if record.raw_text_joined == "Very\nold sign":
            record.translation = "很舊的\n牌子"
    records.save(path, found)
    rebuild(path, [3])
    old = read(path, REGION, 1)["Level"]
    sign = old["TileEntities"][0]
    assert [sign[f"Text{number}"] for number in range(1, 5)] == ['"很舊的"', '"牌子"', '{"text":""}', '{"text":""}']
    display = old["Entities"][0]["HandItems"][0]["tag"]["display"]
    assert json.loads(display["Name"]) == {"text": translations(path)["Old Wand"]}


# ---------------------------------------------------------------- 特殊的檔案


def world_with(tmp_path: Path, files: dict[str, bytes]) -> Path:
    world = build("snbt_1_21_8", tmp_path / "source")
    for name, data in files.items():
        (world / name).parent.mkdir(parents=True, exist_ok=True)
        (world / name).write_bytes(data)
    return scan(world, tmp_path / "workspaces", "demo").path


def sign_chunk(x: int, text: str, version: int = 4440, extra: str = "") -> bytes:
    return nbt_bytes(
        f'{{DataVersion:{version},{extra}block_entities:[{{id:"oak_sign",x:{x},y:1,z:1,'
        f'front_text:{{messages:["{text}","","",""]}}}}]}}'
    )


def translate_all(path: Path) -> None:
    found = extract(path).records
    for record in found:
        if record.status == records.PENDING:
            record.status, record.translation = records.TRANSLATED, "譯文"
    records.save(path, found)


@pytest.mark.parametrize("compression", [1, 2, 3, 4])
def test_every_compression_is_kept(compression, tmp_path):
    chunk = compress(compression, sign_chunk(1, "Hello"))
    path = world_with(tmp_path, {"region/r.5.5.mca": region_bytes({7: chunk}, compression)})
    translate_all(path)
    rebuild(path, [3])
    data = built(path, "map/region/r.5.5.mca").read_bytes()
    assert data[2 * 4096 + 4] == compression
    assert block(path, 1, "region/r.5.5.mca", 7)["front_text"]["messages"][0] == "譯文"


def test_damaged_chunks_are_listed_and_left_alone(tmp_path):
    good, bad = zlib.compress(sign_chunk(1, "Hello")), b"\x78\x9cgarbage"
    path = world_with(tmp_path, {"region/r.5.5.mca": region_bytes({0: good, 1: bad}), "region/r.6.6.mca": b""})
    translate_all(path)
    [damaged] = [r for r in records.load(path) if r.reason == "damaged_chunk"]
    assert (damaged.status, damaged.file, damaged.anchor["chunk"]) == ("unparsed", "region/r.5.5.mca", 1)
    rebuild(path, [3])
    assert bad in built(path, "map/region/r.5.5.mca").read_bytes()
    assert built(path, "map/region/r.6.6.mca").read_bytes() == b""
    report = validate(path)
    assert report.new_issues == [] and any(i.kind == "nbt" and i.existing for i in report.issues)


def test_chunks_in_separate_files(tmp_path):
    filler = ",".join(f"{number * 7919 % 100003}" for number in range(400))
    chunk = zlib.compress(sign_chunk(1, "Hello", extra=f"filler:[I;{filler}],"))
    data = bytearray(region_bytes({0: b""}))
    data[8192 + 4] = 2 | 128
    path = world_with(tmp_path, {"region/r.5.-5.mca": bytes(data), "region/c.160.-160.mcc": chunk})
    translate_all(path)
    rebuild(path, [3])
    assert block(path, 1, "region/r.5.-5.mca")["front_text"]["messages"][0] == "譯文"


def test_only_structures_used_by_this_version(tmp_path):
    def structure(text: str) -> bytes:
        return gzip.compress(nbt_bytes(
            f'{{DataVersion:4440,blocks:[{{nbt:{{id:"oak_sign",front_text:{{messages:["{text}","","",""]}}}}}}]}}'
        ))  # fmt: skip

    path = world_with(tmp_path, {
        "datapacks/extras/data/a/structure/new.nbt": structure("Used"),
        "datapacks/extras/data/a/structures/old.nbt": structure("Unused"),
    })  # fmt: skip
    result = extract(path)
    texts = {r.raw_text_joined for r in result.records if r.source_type == "structure"}
    assert "Used" in texts and "Unused" not in texts
    assert "datapacks/extras/data/a/structures/old.nbt" in result.ignored


def test_odd_values_do_not_stop_the_extraction(tmp_path):
    book = "written_book_content"
    chunks = {
        0: f'{{DataVersion:1.5f,block_entities:[{{id:"chest",x:1,y:1,z:1,Items:[{{components:{{{book}:{{title:{{x:1}},pages:3}}}}}}]}}]}}',
        1: '{DataVersion:"new",block_entities:[{id:"oak_sign",x:2,y:1,z:1,front_text:{messages:["Hello","","",""]}}]}',
        2: '{block_entities:[{id:5,x:3,y:1,z:1,CustomName:[I;1,2],Items:"none"}]}',
    }
    data = {index: zlib.compress(nbt_bytes(text)) for index, text in chunks.items()}
    path = world_with(tmp_path, {"region/r.5.5.mca": region_bytes(data)})
    found = {(r.status, r.raw_text_joined) for r in extract(path).records if r.file == "region/r.5.5.mca"}
    assert ("pending", "Hello") in found


def test_unreadable_texts_are_listed(tmp_path):
    chunk = nbt_bytes('{DataVersion:4189,block_entities:[{id:"chest",x:1,y:1,z:1,CustomName:"not json"}]}')
    path = world_with(tmp_path, {"region/r.5.5.mca": region_bytes({0: zlib.compress(chunk)})})
    [found] = [r for r in extract(path).records if r.file == "region/r.5.5.mca"]
    assert (found.status, found.raw_text_joined, found.anchor["at"]) == ("unparsed", "not json", "chest（1 1 1）")


# ---------------------------------------------------------------- 整體流程


@pytest.mark.parametrize("map_id", IDS)
def test_repeat_and_validate(map_id, tmp_path):
    path = translated_workspace(map_id, tmp_path)
    rebuild(path, [1, 2, 3])
    assert validate(path).new_issues == []
    before = product(path)
    assert rebuild(path, [1, 2, 3]).files and product(path) == before


def test_validate_finds_a_broken_world_file(patched):
    target = built(patched, f"map/{REGION}")
    data = bytearray(target.read_bytes())
    data[2 * 4096 + 20 : 2 * 4096 + 60] = bytes(40)
    target.write_bytes(data)
    issues = [(i.kind, i.file) for i in validate(patched).new_issues]
    assert issues == [("edited", f"map/{REGION}"), ("nbt", REGION)]


def test_validate_reads_every_changed_chunk(tmp_path):
    """解壓得開、但內容壞掉的區塊：改壞的是新問題，原圖就有的不算。"""
    chunks = {n: zlib.compress(data) for n, data in enumerate([sign_chunk(1, "Hello"), sign_chunk(2, "Bye"), b"\x0a\x00\x00\x09"])}
    name = "region/r.5.5.mca"
    path = world_with(tmp_path, {name: region_bytes(chunks)})
    translate_all(path)
    rebuild(path, [3])
    assert validate(path).new_issues == []
    target = built(path, f"map/{name}")
    target.write_bytes(region_bytes({**chunks, 1: zlib.compress(sign_chunk(2, "Bye")[:-9])}))
    broken = [i for i in validate(path).new_issues if i.kind == "nbt"]
    assert [(i.file, i.message.split("：")[0]) for i in broken] == [(name, "區塊 1")]


def test_command_line(tmp_path, capsys):
    path = scan(build("snbt_1_21_8", tmp_path / "source"), tmp_path / "workspaces", "demo").path
    assert main(["extract", str(path)]) == 0
    assert main(["translate", str(path), "--engine", "fake"]) == 0
    assert main(["build", str(path), "--batches", "3"]) == 0
    assert "寫入 23 筆譯文，更新 7 個檔案" in capsys.readouterr().out


def test_many_huge_chunks_are_refused(tmp_path, monkeypatch):
    """每個區塊都在上限內，合起來卻要讀好幾分鐘的壓縮炸彈。"""
    monkeypatch.setattr(extraction, "_HUGE_CHUNK", 100)
    monkeypatch.setattr(extraction, "_MAX_HUGE", 1000)
    path = scan(build("snbt_1_21_8", tmp_path / "source"), tmp_path / "workspaces", "demo").path
    with pytest.raises(WorkspaceError, match="拒絕匯入"):
        extract(path)
