"""視覺待辦：預設的問題都要列出，正常的內容不能列。"""

import gzip
import io
import json
from pathlib import Path

import pytest
from build_maps import build, nbt_bytes
from helpers import edit_zip
from PIL import Image, ImageDraw, ImageFont

from anvill10n.cli import main
from anvill10n.extract import Extractor, extract
from anvill10n.media import fonts, mapart, visual
from anvill10n.media.ocr import OcrUnavailable, WindowsOcr, Word, english_lines
from anvill10n.translate import translate
from anvill10n.translate.engines import FakeEngine
from anvill10n.workspace import records, scan

FONT = {"providers": [{"type": "bitmap", "file": "x.png", "ascent": 7, "chars": ["ABC", "abc"]}]}


def png(size=(128, 64), text="", color="#d8c9a0") -> bytes:
    image = Image.new("RGBA", size, color)
    if text:
        font = ImageFont.load_default(size=20)
        ImageDraw.Draw(image).multiline_text((6, 6), text, fill="#301808", font=font)
    buffer = io.BytesIO()
    image.save(buffer, "PNG")
    return buffer.getvalue()


class FakeOcr:
    """圖片左上角的顏色決定認出什麼字，不需要 Windows。"""

    def __init__(self) -> None:
        self.sizes = []

    def read(self, images):
        if self.sizes:
            return [[] for _ in images]  # 之後是針對有英文的圖片再認一次
        self.sizes = [image.size for image in images]
        results = {
            (255, 0, 0): [[Word("Keep", 4, 6, 40, 20), Word("out", 44, 7, 60, 21)], [Word("cf", 4, 30, 20, 40)]],
            (0, 255, 0): [[Word("III", 0, 0, 9, 9), Word("oOo", 9, 9, 18, 18)]],
        }
        return [results.get(image.convert("RGB").getpixel((0, 0)), []) for image in images]


@pytest.fixture
def workspace(tmp_path):
    world = build("snbt_1_21_8", tmp_path / "source")
    red, green = png(color="#ff0000"), png(color="#00ff00")
    strip = Image.new("RGBA", (64, 640), "#ff0000")
    buffer = io.BytesIO()
    strip.save(buffer, "PNG")
    edit_zip(world / "resources.zip", {
        "pack.mcmeta": b'{"pack":{"pack_format":64,"description":"Pack"}}',
        "assets/quest/lang/en_us.json": b'{"a": "OK", "b": "Keep out"}',
        "assets/quest/font/fancy.json": json.dumps(FONT).encode(),
        "assets/quest/font/linked.json": b'{"providers":[{"type":"reference","id":"minecraft:default"}]}',
        "assets/quest/textures/gui/poster.png": red,
        "assets/quest/textures/gui/moving.png": buffer.getvalue(),
        "assets/quest/textures/gui/moving.png.mcmeta": b"{}",
        "assets/quest/textures/gui/pattern.png": green,
        "assets/quest/textures/gui/plain.png": png(),
        "assets/quest/textures/gui/poster_n.png": red,
        "assets/quest/textures/item/tiny.png": png((16, 16), color="#ff0000"),
        "assets/quest/textures/font/ascii.png": red,
        "assets/quest/textures/gui/broken.png": b"not a picture",
        "assets/quest/sounds/voice/mara_01.ogg": b"",
        "assets/quest/sounds/npc/elder-dialogue1.ogg": b"",
        "assets/quest/sounds/ambient/wind.ogg": b"",
        "assets/quest/sounds/invoice.ogg": b"",
    })  # fmt: skip
    target = world / "datapacks/extras/data/a/function/fonts.mcfunction"
    target.parent.mkdir(parents=True)
    target.write_text("\n".join([
        'tellraw @a {text:"Fancy words",font:"quest:fancy"}',
        'tellraw @a {text:"Linked words",font:"quest:linked"}',
        'tellraw @a {text:"a",font:"quest:fancy"}',  # 單一字母多半是圖示
    ]))  # fmt: skip
    colors = mapart.encode(Image.new("RGBA", (128, 128), "#ff0000"), bytes(128 * 128))
    for number, data in {0: colors, 1: bytes(128 * 128)}.items():
        numbers = ",".join(f"{value if value < 128 else value - 256}b" for value in data)
        content = nbt_bytes(f"{{data:{{colors:[B;{numbers}]}},DataVersion:4440}}")
        (world / f"data/map_{number}.dat").write_bytes(gzip.compress(content))
    path = scan(world, tmp_path / "workspaces", "demo").path
    extract(path), translate(path, FakeEngine(), None)
    return path


@pytest.mark.parametrize(("map_id", "read"), [("legacy_1_17_1", {"photo", "real"}), ("snbt_1_21_8", {"real"})])
def test_only_pictures_the_game_can_read_are_checked(tmp_path, map_id, read):
    """副檔名是 .png 的 JPEG：舊版遊戲讀得了，1.21.4 起不讀；WebP 都不讀。"""
    world = build(map_id, tmp_path / "source")

    def picture(kind: str) -> bytes:
        buffer = io.BytesIO()
        Image.new("RGB", (128, 64), "#ff0000").save(buffer, kind)
        return buffer.getvalue()

    edit_zip(world / "resources.zip", {
        "pack.mcmeta": b'{"pack":{"pack_format":7,"description":"Pack"}}',
        "assets/quest/textures/gui/photo.png": picture("JPEG"),
        "assets/quest/textures/gui/web.png": picture("WEBP"),
        "assets/quest/textures/gui/real.png": picture("PNG"),
    })  # fmt: skip
    path = scan(world, tmp_path / "workspaces", "demo").path
    extract(path)
    found = {Path(file).stem for file, *_ in visual._textures(Extractor(path)) if "/quest/" in file}
    assert found == read


def test_everything_that_needs_attention_is_listed(workspace):
    found = records.load(workspace)
    changes = {"OK": "按這裡確定並且離開", "Keep out": "請勿進入𠮷"}
    for record in found:
        record.translation = changes.get(record.raw_text_joined, record.translation)
        if record.kind == "sign":
            record.translation = "短句"
    records.save(workspace, found)

    todo = visual.find(workspace, FakeOcr())
    assert [(item.kind, item.source) for item in todo.overflow] == [("lang", "OK")]
    assert [item["characters"] for item in todo.missing_characters] == ["𠮷"]
    assert [(item["font"], item["has_chinese"], item["text"]) for item in todo.custom_fonts] == [
        ("quest:fancy", "no", "Fancy words"),
        ("quest:linked", "yes", "Linked words"),
    ]
    pictures = {picture.file.split("/")[-1]: picture for picture in todo.textures}
    assert set(pictures) == {"poster.png", "moving.png"}
    # 認得出英文後，同一張圖其他認不清楚的行也要列出
    assert pictures["poster.png"].texts == [
        {"text": "Keep out", "box": [4, 6, 60, 21]},
        {"text": "cf", "box": [4, 30, 20, 40]},
    ]
    assert [picture.file for picture in todo.maps] == ["data/map_0.dat"]
    assert [name.split("sounds/")[1] for name in todo.sounds] == ["npc/elder-dialogue1.ogg", "voice/mara_01.ogg"]
    saved = json.loads((workspace / visual.TODO).read_text(encoding="utf-8"))
    assert saved["textures"][0]["texts"] and saved["checked_images"] == todo.checked_images


def test_only_useful_pictures_are_examined(workspace):
    ocr = FakeOcr()
    todo = visual.find(workspace, ocr)
    # poster、moving（第一格）、pattern、plain，加上一張地圖畫；空白的地圖畫不檢查
    assert sorted(ocr.sizes) == [(64, 64), (128, 64), (128, 64), (128, 64), (128, 128)]
    assert todo.checked_images == 5


def test_command_line_without_pictures(workspace, capsys):
    assert main(["visual", str(workspace), "--no-images"]) == 0
    assert "檢查了 0 張" in capsys.readouterr().out


@pytest.mark.parametrize(
    ("words", "is_english"),
    [
        (["WANTED"], True),
        (["the", "old"], True),
        (["the"], False),  # 太短的單字常是誤認
        (["III", "ooO"], False),
        (["Wanted!"], True),
        (["UNKNOWN"], True),  # 不在單字表裡，但看起來是單字
        (["xXxXxXx"], False),
        (["lllllll"], False),
        ([], False),
    ],
)
def test_patterns_are_not_mistaken_for_words(words, is_english):
    line = [Word(word, 0, 0, 1, 1) for word in words]
    assert bool(english_lines([line], {"wanted", "the", "old"})) == is_english


# ---------------------------------------------------------------- 字型


def test_characters_the_game_can_show():
    assert fonts.missing_characters("Hello 譯文，「龍」…★") == ""
    assert fonts.missing_characters("a𠮷b") == "𠮷"


@pytest.mark.parametrize(
    ("provider", "result"),
    [
        ({"type": "bitmap", "chars": ["的一是不了人我在有他"]}, True),
        ({"type": "bitmap", "chars": ["abc"]}, False),
        ({"type": "minecraft:unihex"}, True),
        ({"type": "ttf"}, None),
        ({"type": "space"}, False),
        ({"type": "reference", "id": "quest:other"}, True),
        ({"type": "reference", "id": "quest:loop"}, False),
        ("nonsense", False),
    ],
)
def test_fonts_with_chinese(provider, result):
    files = {
        "assets/quest/font/a.json": json.dumps({"providers": [provider]}),
        "assets/quest/font/other.json": '{"providers":[{"type":"reference","id":"minecraft:uniform"}]}',
        "assets/quest/font/loop.json": '{"providers":[{"type":"reference","id":"quest:loop"}]}',
    }
    assert fonts.has_chinese("quest:a", files, files.__getitem__) is result
    assert fonts.has_chinese("quest:missing", files, files.__getitem__) is False


# ---------------------------------------------------------------- 真正的 OCR


def test_windows_ocr_reads_words_and_positions():
    try:
        engine = WindowsOcr()
        found = engine.read([
            Image.open(io.BytesIO(png((256, 128), "WANTED\nDEAD OR ALIVE"))),
            Image.open(io.BytesIO(png((64, 64)))),
        ])  # fmt: skip
    except OcrUnavailable as error:
        pytest.skip(str(error))
    first, second, empty = [*found[0], found[1]]
    assert [word.text for word in first] == ["WANTED"]
    assert [word.text for word in second] == ["DEAD", "OR", "ALIVE"]
    assert empty == []
    [word] = first
    assert abs(word.left - 6) <= 3 and 6 <= word.top <= 16 and 80 <= word.right <= 110 and word.bottom <= 32
    assert second[0].top > word.bottom
