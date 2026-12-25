"""列出程式無法直接翻譯、需要人工看過的地方，寫成 l10n/visual_todo.json。

包括譯文可能超出版面、字型缺字、自訂字型的英文、貼圖與地圖畫裡的英文，以及可能的配音。
"""

import io
import json
import re
import zipfile
from collections.abc import Callable, Iterator
from concurrent.futures import ThreadPoolExecutor
from dataclasses import asdict, dataclass, field
from pathlib import Path

from PIL import Image

from anvill10n.common.files import write_atomic
from anvill10n.common.game import minecraft_dir
from anvill10n.extract import Extractor
from anvill10n.media import fonts, mapart
from anvill10n.media.ocr import Lines, OcrEngine, english_lines, read_carefully
from anvill10n.nbt import NbtError
from anvill10n.nbt import parse as parse_nbt
from anvill10n.nbt.container import NbtFile
from anvill10n.translate import width
from anvill10n.workspace import records

TODO = "l10n/visual_todo.json"
BATCH = 150  # 一次送進 OCR 的圖片數
WORKERS = 3
MIN_TEXTURE = 32  # 更小的貼圖放不下看得懂的字
MAX_TEXTURE = 4096

# 遊戲讀得了的格式，不看副檔名。1.17.1～1.20.1 照內容判斷；1.21.4 起先檢查是不是 PNG，不是就不讀。
# 中間的版本沒有遊戲檔可以查，照舊的處理。
PNG_ONLY = 4189
FORMATS = ("PNG", "JPEG", "BMP", "GIF", "TGA")

_TEXTURE = re.compile(r"assets/[^/]+/textures/(?!font/|colormap/|environment/).+\.png")
_SURFACE = re.compile(r"_(?:n|s|normal|specular)\.png$")  # 光影用的法線與反光貼圖
_MAP = re.compile(r"data/(?:map_\d+|[^/]+/maps/\d+)\.dat")
_SOUND = re.compile(r"assets/[^/]+/sounds/(.+)\.ogg")
_VOICE = re.compile(r"(?:^|[/_\-])(?:voice|voices|vo|dialog|dialogue|speech|speak|talk|narrat\w*|line|lines)(?=[/_\-\d.]|$)", re.I)
_WORDS = re.compile(r"[A-Za-z]{3,}")


@dataclass
class Picture:
    """含有英文的圖片。box 是文字的範圍（左、上、右、下，像素）。"""

    file: str
    size: tuple[int, int]
    texts: list[dict]


@dataclass
class VisualTodo:
    overflow: list[width.Overflow] = field(default_factory=list)
    missing_characters: list[dict] = field(default_factory=list)
    custom_fonts: list[dict] = field(default_factory=list)
    textures: list[Picture] = field(default_factory=list)
    maps: list[Picture] = field(default_factory=list)
    sounds: list[str] = field(default_factory=list)
    checked_images: int = 0


def find(
    workspace: Path, ocr: OcrEngine | None, progress: Callable[[str], None] = lambda message: None
) -> VisualTodo:
    """ocr 為 None 時不檢查圖片。"""
    extractor = Extractor(workspace)
    found = records.load(workspace)
    todo = VisualTodo()
    for record in found:
        if problem := width.check(record):
            todo.overflow.append(problem)
        if record.translation and (missing := fonts.missing_characters(record.translation)):
            todo.missing_characters.append({"place": record.place, "characters": missing, "text": record.translation})
    todo.custom_fonts = list(_custom_fonts(extractor, found))
    todo.sounds = sorted(
        file for pack in _resource_packs(extractor) for name, file in pack.files.items()
        if (match := _SOUND.fullmatch(name)) and _VOICE.search(match[1])
    )  # fmt: skip
    if ocr is not None:
        vocabulary = _vocabulary(found)
        images = [*_textures(extractor), *_maps(extractor)]
        todo.checked_images = len(images)
        progress(f"檢查 {len(images)} 張圖片裡有沒有英文")
        loaders = {file: load for file, _, load in images}
        hits = [result for result in _read(images, ocr) if english_lines(result[3], vocabulary)]
        again = read_carefully(ocr, [loaders[file]() for file, *_ in hits], [lines for *_, lines in hits])
        for (file, is_map, size, _), lines in zip(hits, again):
            texts = [
                {"text": " ".join(word.text for word in line), "box": _box(line, size)}
                for line in english_lines(lines, vocabulary)
            ]
            (todo.maps if is_map else todo.textures).append(Picture(file, size, texts))
    text = json.dumps(asdict(todo), ensure_ascii=False, indent=1)
    write_atomic(workspace / TODO, f"{text}\n".encode("utf-8", "replace"))
    return todo


def _resource_packs(extractor: Extractor):
    return [pack for pack in extractor.packs if not pack.is_data]


def _box(line, size: tuple[int, int]) -> list[int]:
    return [
        max(0, min(word.left for word in line)), max(0, min(word.top for word in line)),
        min(size[0], max(word.right for word in line)), min(size[1], max(word.bottom for word in line)),
    ]  # fmt: skip


def _custom_fonts(extractor: Extractor, found: list[records.Record]) -> Iterator[dict]:
    """使用自訂字型而沒有送翻的文字，以及那個字型能不能顯示中文。"""
    files = {name: file for pack in _resource_packs(extractor) for name, file in pack.files.items()}
    known: dict[str, bool | None] = {}
    for record in found:
        for font, text in record.anchor.get("fonts", ()):
            if not fonts.is_readable(text):
                continue
            if font not in known:
                known[font] = fonts.has_chinese(font, files, lambda name: extractor.read(files[name]))
            state = {True: "yes", False: "no", None: "unknown"}[known[font]]
            yield {"place": record.place, "font": font, "has_chinese": state, "text": text}


# ---------------------------------------------------------------- 圖片


def _textures(extractor: Extractor) -> Iterator[tuple[str, bool, Callable[[], Image.Image]]]:
    vanilla = _vanilla_textures(extractor.release.name)
    formats = FORMATS[:1] if extractor.release.data_version >= PNG_ONLY else FORMATS
    for pack in _resource_packs(extractor):
        for name, file in sorted(pack.files.items()):
            if not _TEXTURE.fullmatch(name) or _SURFACE.search(name):
                continue
            data = extractor.read_bytes(file)
            try:
                size = Image.open(io.BytesIO(data), formats=formats).size
            except (OSError, ValueError, Image.DecompressionBombError):
                continue  # 遊戲也讀不了的圖片
            if min(size) < MIN_TEXTURE or max(size) > MAX_TEXTURE or vanilla(name) == data:
                continue
            animated = f"{name}.mcmeta" in pack.files
            yield file, False, lambda data=data, animated=animated: open_texture(data, animated)


def open_texture(data: bytes, animated: bool) -> Image.Image:
    """動畫貼圖的影格由上往下排列，只看第一格。"""
    image = Image.open(io.BytesIO(data)).convert("RGBA")
    if animated and image.height > image.width:
        return image.crop((0, 0, image.width, image.width))
    return image


def _vanilla_textures(version: str) -> Callable[[str], bytes | None]:
    """原版的貼圖；和原版相同的不必檢查。"""
    try:
        jar = zipfile.ZipFile(minecraft_dir() / f"versions/{version}/{version}.jar")
    except (OSError, zipfile.BadZipFile):
        return lambda name: None
    names = set(jar.namelist())
    return lambda name: jar.read(name) if name in names else None


def map_colors(data: bytes) -> bytes | None:
    """地圖畫檔案裡的像素。"""
    try:
        [(_, content)] = NbtFile(data).items()
        colors = parse_nbt(content)[1].get("data").get("colors")
    except (NbtError, ValueError, AttributeError):
        return None
    return colors.value if colors and len(colors.value) == mapart.SIZE**2 else None


def _maps(extractor: Extractor) -> Iterator[tuple[str, bool, Callable[[], Image.Image]]]:
    for file in sorted(extractor.files):
        if _MAP.fullmatch(file) and (colors := map_colors(extractor.read_bytes(file))) and any(colors):
            yield file, True, lambda colors=colors: mapart.decode(colors)


def _read(images: list, ocr: OcrEngine) -> Iterator[tuple[str, bool, tuple[int, int], Lines]]:
    def work(batch: list) -> list:
        opened = [load() for _, _, load in batch]
        return [
            (file, is_map, image.size, lines)
            for (file, is_map, _), image, lines in zip(batch, opened, ocr.read(opened), strict=True)
        ]

    batches = [images[start : start + BATCH] for start in range(0, len(images), BATCH)]
    with ThreadPoolExecutor(WORKERS) as pool:
        for result in pool.map(work, batches):
            yield from result


def _vocabulary(found: list[records.Record]) -> set[str]:
    """認得的英文單字：遊戲語言檔與這張地圖的文字。"""
    words = {word.lower() for record in found for word in _WORDS.findall(record.raw_text_joined)}
    for jar in sorted((minecraft_dir() / "versions").glob("*/*.jar"), reverse=True):
        try:
            with zipfile.ZipFile(jar) as file:
                texts = json.loads(file.read("assets/minecraft/lang/en_us.json")).values()
        except (OSError, KeyError, ValueError, zipfile.BadZipFile):
            continue
        return words | {word.lower() for text in texts for word in _WORDS.findall(text)}
    return words
