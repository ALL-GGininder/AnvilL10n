"""圖片文字的重畫與確認流程。"""

import gzip
import io
import json
import os
import re
import zipfile
from pathlib import Path

import numpy
import pytest
from build_maps import build, nbt_bytes
from helpers import built, edit_zip, product
from PIL import Image, ImageDraw, ImageFont
from test_translate import Script

from anvill10n import records, snapshots, visual
from anvill10n.build import restore
from anvill10n.build import build as rebuild
from anvill10n.cli import main
from anvill10n.common.errors import WorkspaceError
from anvill10n.engines import FakeEngine
from anvill10n.extract import extract
from anvill10n.media import mapart, pictures
from anvill10n.media.ocr import OcrUnavailable, WindowsOcr
from anvill10n.media.redraw import Block, redraw
from anvill10n.nbt import parse
from anvill10n.nbt.container import NbtFile
from anvill10n.translate import translate
from anvill10n.visual import map_colors
from anvill10n.workspace import map_files, scan

FONT = "C:/Windows/Fonts/msjhbd.ttc"
POSTER = "resources.zip/assets/quest/textures/gui/poster.png"
GHOST = "resources.zip/assets/quest/textures/gui/ghost.png"
MOVING = "resources.zip/assets/quest/textures/gui/moving.png"
MAP = "data/map_0.dat"

pytestmark = pytest.mark.skipif(not Path(FONT).is_file(), reason="沒有測試用的中文字型")


def picture(text: str, size=(256, 96), background="#c8b48c", ink="#301808", points=26) -> Image.Image:
    image = Image.new("RGBA", size, background)
    ImageDraw.Draw(image).multiline_text((14, 12), text, fill=ink, font=ImageFont.load_default(size=points))
    return image


def png(image: Image.Image) -> bytes:
    buffer = io.BytesIO()
    image.save(buffer, "PNG")
    return buffer.getvalue()


def alpha_range(image: Image.Image) -> tuple[int, int]:
    return image.getchannel("A").getextrema()


# ---------------------------------------------------------------- 重畫


def box_of(image: Image.Image, background) -> tuple[int, int, int, int]:
    """和背景不同的範圍。"""
    pixels = numpy.asarray(image.convert("RGBA")).astype(int)
    different = (numpy.abs(pixels - numpy.array(background)).max(axis=2) > 30).nonzero()
    top, left, bottom, right = different[0].min(), different[1].min(), different[0].max() + 1, different[1].max() + 1
    return int(left), int(top), int(right), int(bottom)


def test_text_is_replaced_in_place():
    before = picture("KEEP OUT")
    background = (0xC8, 0xB4, 0x8C, 255)
    box = box_of(before, background)
    after, crowded = redraw(before, [(Block(box, box[3] - box[1], True), "請勿進入")], FONT)
    assert crowded == []
    assert after.size == before.size and alpha_range(after) == alpha_range(before) == (255, 255)
    new = box_of(after, background)
    assert new[0] >= box[0] - 14 and new[2] <= box[2] + 14 and abs(new[1] - box[1]) < 12
    # 文字以外的地方完全不變
    a, b = numpy.asarray(before), numpy.asarray(after)
    assert (a[: box[1] - 14] == b[: box[1] - 14]).all() and (a[box[3] + 14 :] == b[box[3] + 14 :]).all()
    # 換成空白時，原本的字要擦乾淨
    erased, _ = redraw(before, [(Block(box, box[3] - box[1], True), " ")], FONT)
    assert numpy.abs(numpy.asarray(erased).astype(int) - background).max() <= 12


def test_transparent_pictures_stay_transparent():
    before = picture("GHOST", background=(0, 0, 0, 0), ink=(240, 240, 255, 180))
    box = before.getbbox()
    after, _ = redraw(before, [(Block(box, box[3] - box[1], True), "幽靈")], FONT)
    assert after.size == before.size
    low, high = alpha_range(after)
    assert low == 0 and high <= alpha_range(before)[1]
    corners = [after.getpixel(point)[3] for point in ((0, 0), (255, 0), (0, 95), (255, 95))]
    assert corners == [0, 0, 0, 0]
    ink = numpy.asarray(after)[numpy.asarray(after)[..., 3] > 120]
    assert len(ink) and numpy.abs(ink[:, :3].astype(int) - (240, 240, 255)).max() <= 12


def test_texts_that_do_not_fit_are_reported():
    before = picture("Hi", size=(64, 40), points=16)
    _, crowded = redraw(before, [(Block((14, 12, 34, 28), 16, True), "這一段實在是太長了放不下" * 3)], FONT)
    assert crowded == [0]


# ---------------------------------------------------------------- 分段


def line(text: str, *box: int) -> dict:
    return {"text": text, "box": list(box)}


@pytest.mark.parametrize("size", [(64, 1), (64, 2), (1, 16), (1, 1)])
def test_very_small_pictures(size):
    """只有一列或一欄時，沒有第二列可以算背景。"""
    after, _ = redraw(Image.new("RGB", size, "#808080"), [(Block((0, 0, *size), 1, True), "請勿進入")], FONT)
    assert after.size == size and alpha_range(after) == (255, 255)


def test_neighbouring_lines_become_one_paragraph():
    found = pictures.group_lines([
        line("a king ordered", 20, 40, 180, 60),
        line("Long ago", 60, 10, 140, 30),
        line("Shop", 300, 12, 360, 32),  # 在旁邊，不是同一段
        line("FAR BELOW", 20, 200, 180, 220),
    ])  # fmt: skip
    assert [(text.source, text.box, text.line_height, text.centered) for text in found] == [
        ("Long ago a king ordered", [20, 10, 180, 60], 20, True),
        ("Shop", [300, 12, 360, 32], 20, True),
        ("FAR BELOW", [20, 200, 180, 220], 20, True),
    ]
    [aligned] = pictures.group_lines([line("one", 10, 10, 60, 30), line("longer line", 10, 35, 160, 55)])
    assert not aligned.centered


# ---------------------------------------------------------------- 地圖畫


def test_map_colors_round_trip():
    data = bytes(index % (len(mapart.palette()) + 4) for index in range(128 * 128))
    image = mapart.decode(data)
    assert mapart.encode(image, data) == data  # 沒有修改就完全相同，包括透明與未知的編號
    changed = image.copy()
    changed.putpixel((5, 0), (250, 5, 5, 255))
    after = mapart.encode(changed, data)
    assert [index for index in range(len(data)) if after[index] != data[index]] == [5]
    assert after[5] // 4 == 4  # 最接近的是紅色
    with pytest.raises(ValueError):
        mapart.decode(b"short")


def test_map_colors_match_the_game():
    """直接讀取遊戲的 MapColor 類別核對顏色表。"""
    jar = Path(os.environ.get("APPDATA", "")) / ".minecraft/versions/26.1/26.1.jar"
    if not jar.is_file():
        pytest.skip("沒有安裝 26.1")
    data = zipfile.ZipFile(jar).read("net/minecraft/world/level/material/MapColor.class")
    for base in mapart._BASE:
        value = int(base, 16)
        if value > 0x7FFF:  # 較小的數字直接寫在程式碼裡，不在常數表
            assert b"\x03" + value.to_bytes(4, "big") in data


# ---------------------------------------------------------------- 整個流程


@pytest.fixture
def workspace(tmp_path):
    world = build("snbt_1_21_8", tmp_path / "source")
    frames = Image.new("RGBA", (256, 512), "#c8b48c")
    frames.paste(picture("WANTED", size=(256, 256)), (0, 0))
    edit_zip(world / "resources.zip", {
        "pack.mcmeta": b'{"pack":{"pack_format":64,"description":"Pack"}}',
        "assets/quest/textures/gui/poster.png": png(picture("KEEP OUT\nDANGER HERE", size=(256, 128))),
        "assets/quest/textures/gui/ghost.png": png(picture("WELCOME", background=(0, 0, 0, 0), ink="#ffffff")),
        "assets/quest/textures/gui/moving.png": png(frames),
        "assets/quest/textures/gui/moving.png.mcmeta": b'{"animation":{}}',
        "assets/quest/textures/gui/plain.png": png(Image.new("RGBA", (128, 128), "#336699")),
    })  # fmt: skip
    colors = mapart.encode(picture("TREASURE", size=(128, 128), points=20), bytes(range(4)) * 4096)
    numbers = ",".join(f"{value if value < 128 else value - 256}b" for value in colors)
    content = nbt_bytes(f'{{data:{{scale:1b,dimension:"minecraft:overworld",colors:[B;{numbers}]}},DataVersion:4440}}')
    (world / MAP).write_bytes(gzip.compress(content))
    path = scan(world, tmp_path / "workspaces", "demo").path
    extract(path)
    try:
        visual.find(path, WindowsOcr())
    except OcrUnavailable as error:
        pytest.skip(str(error))
    pictures.prepare(path)
    return path


def by_file(path: Path) -> dict[str, pictures.PictureItem]:
    return {item.file: item for item in pictures.load(path)}


def image_at(path: Path, file: str) -> Image.Image:
    data = built(path, map_files(path)[file]).read_bytes()
    return mapart.decode(map_colors(data)) if file == MAP else Image.open(io.BytesIO(data)).convert("RGBA")


def test_english_is_located(workspace):
    found = by_file(workspace)
    assert set(found) == {POSTER, GHOST, MOVING, MAP}
    [text] = found[POSTER].texts
    assert text.source == "KEEP OUT DANGER HERE"
    left, top, right, bottom = text.box
    assert abs(left - 14) <= 6 and 8 <= top <= 26 and 170 <= right <= 215 and 58 <= bottom <= 82
    assert found[MAP].is_map and found[MAP].texts[0].source == "TREASURE"
    assert "動畫" in found[MOVING].note


def written(result) -> set[str]:
    """這次成品裡改過的圖片。"""
    return {name for name in result.files if name.endswith((".png", "map_0.dat"))}


def test_only_confirmed_pictures_are_written(workspace):
    assert pictures.translate(workspace, Script(lambda item, attempt: "危險，請勿進入"), None) == 3
    rendered = {item.file: item for item in pictures.render(workspace, FONT)}
    assert set(rendered) == {POSTER, GHOST, MAP}  # 動畫貼圖不自動處理
    for item in rendered.values():
        assert (workspace / pictures.FOLDER / f"{item.id}.preview.png").is_file()
    assert written(rebuild(workspace)) == set()  # 還沒有人確認過

    originals = {file: image_at(workspace, file) for file in (POSTER, GHOST, MAP)}
    pictures.approve(workspace, [rendered[POSTER].id, rendered[MAP].id])
    assert written(rebuild(workspace)) == {map_files(workspace)[file] for file in (POSTER, MAP)}
    for file in (POSTER, MAP):
        after = image_at(workspace, file)
        assert after.size == originals[file].size
        assert alpha_range(after) == alpha_range(originals[file])
        assert after.tobytes() != originals[file].tobytes()
    assert image_at(workspace, GHOST).tobytes() == originals[GHOST].tobytes()

    # 地圖畫只有像素變了，其他資料都還在
    [(_, content)] = NbtFile(built(workspace, map_files(workspace)[MAP]).read_bytes()).items()
    data = parse(content)[1].get("data")
    assert data.get("dimension").text == "minecraft:overworld" and set(data.value) == {b"scale", b"dimension", b"colors"}

    [lines] = WindowsOcr().read([image_at(workspace, POSTER)])
    assert not re.search("KEEP|DANGER", " ".join(word.text for line in lines for word in line))


def test_confirmed_pictures_survive_a_rebuild(workspace):
    """之後改了譯文、換了批次再重建，確認過的圖片仍在。"""
    pictures.translate(workspace, FakeEngine(), None)
    pictures.render(workspace, FONT)
    pictures.approve(workspace, [by_file(workspace)[POSTER].id])
    rebuild(workspace)
    image = image_at(workspace, POSTER).tobytes()
    translate(workspace, FakeEngine(), None)
    for batches in ([1], [2, 3], [1, 2, 3, 4]):
        result = rebuild(workspace, batches)
        assert result.written and written(result) == {map_files(workspace)[POSTER]}
        assert image_at(workspace, POSTER).tobytes() == image


def test_pictures_are_part_of_the_snapshot(workspace):
    """圖片也會還原：包括候選圖與確認的紀錄。"""
    pictures.translate(workspace, FakeEngine(), None)
    pictures.render(workspace, FONT)
    item = by_file(workspace)[POSTER]
    pictures.approve(workspace, [item.id])
    first = rebuild(workspace)
    before, candidate = product(workspace), workspace / pictures.FOLDER / f"{item.id}.png"
    old = candidate.read_bytes()

    candidate.write_bytes(png(picture("drawn by hand", size=(256, 128))))
    pictures.approve(workspace, [item.id])
    rebuild(workspace)
    later = product(workspace)
    assert later != before
    restore(workspace, first.snapshot)
    assert product(workspace) == before and candidate.read_bytes() == old
    restore(workspace, snapshots.list_all(workspace)[0].id)
    assert product(workspace) == later and candidate.read_bytes() != old


def test_confirmation_is_for_one_exact_picture(workspace):
    pictures.translate(workspace, FakeEngine(), None)
    pictures.render(workspace, FONT)
    item = by_file(workspace)[POSTER]
    pictures.approve(workspace, [item.id])

    items = pictures.load(workspace)
    next(i for i in items if i.file == POSTER).texts[0].translation = "換一個譯文"
    pictures.save(workspace, items)
    pictures.render(workspace, FONT)
    assert not by_file(workspace)[POSTER].is_approved
    assert written(rebuild(workspace)) == set()  # 重新產生過，要再確認一次

    pictures.approve(workspace, [item.id])
    candidate = workspace / pictures.FOLDER / f"{item.id}.png"
    candidate.write_bytes(png(picture("changed later", size=(256, 128))))
    with pytest.raises(WorkspaceError, match="重新確認"):
        rebuild(workspace)
    pictures.approve(workspace, [item.id])  # 使用者自己修過的圖，確認後可以使用
    assert len(written(rebuild(workspace))) == 1
    before = product(workspace)
    candidate.write_bytes(png(picture("x", size=(100, 100))))
    pictures.approve(workspace, [item.id])
    with pytest.raises(WorkspaceError, match="尺寸"):
        rebuild(workspace)
    assert product(workspace) == before


def test_corrections_are_kept(workspace):
    items = pictures.load(workspace)
    next(item for item in items if item.file == POSTER).texts[0].source = "KEEP OUT! DANGER HERE!"
    pictures.save(workspace, items)
    pictures.prepare(workspace)
    assert by_file(workspace)[POSTER].texts[0].source == "KEEP OUT! DANGER HERE!"

    engine = Script(lambda item, attempt: "請勿進入")
    pictures.translate(workspace, engine, None)
    sent = {item["text"] for batch in engine.batches for item in batch.strings}
    assert "KEEP OUT! DANGER HERE!" in sent
    assert {item["kind"] for batch in engine.batches for item in batch.strings} == {"picture"}


def test_boxes_outside_the_picture_are_explained(workspace):
    items = pictures.load(workspace)
    text = next(item for item in items if item.file == POSTER).texts[0]
    text.translation, text.box = "請勿進入", [0, -20, 50, -5]
    pictures.save(workspace, items)
    with pytest.raises(WorkspaceError, match="不在圖片裡"):
        pictures.render(workspace, FONT)


def test_missing_steps_are_explained(tmp_path):
    path = scan(build("json_1_21_4", tmp_path / "source"), tmp_path / "workspaces", "demo").path
    extract(path)
    with pytest.raises(WorkspaceError, match="visual"):
        pictures.prepare(path)
    with pytest.raises(WorkspaceError, match="media prepare"):
        pictures.load(path)
    assert records.load(path)


def test_command_line(workspace, capsys, monkeypatch):
    monkeypatch.chdir(Path(__file__).resolve().parent.parent)
    name = by_file(workspace)[POSTER].id

    def run(*arguments) -> int:
        return main(["media", str(workspace), *arguments])

    assert run("prepare") == run("translate", "--engine", "fake") == run("render") == 0
    assert f"{name}.preview.png" in capsys.readouterr().out
    assert run("approve") == 1 and "請列出" in capsys.readouterr().err
    assert run("approve", "all") == 1 and "沒有這些候選圖" in capsys.readouterr().err
    assert run("approve", name) == 0
    assert "已確認 1 張" in capsys.readouterr().out
    assert main(["build", str(workspace)]) == 0
    saved = json.loads((workspace / pictures.LIST).read_text(encoding="utf-8"))
    assert sum(item["approved"] is not None for item in saved) == 1
