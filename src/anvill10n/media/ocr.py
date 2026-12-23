"""找出圖片裡的英文。使用 Windows 內建的 OCR，不需要下載模型，圖片也不會離開電腦。"""

import json
import os
import re
import subprocess
import sys
import tempfile
from collections.abc import Collection, Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Protocol

from PIL import Image, ImageOps

SCRIPT = Path(__file__).with_name("ocr.ps1")
MIN_SIDE = 256  # 小圖先放大，像素字才認得出來
MAX_SCALE = 8
MAX_SIDE = 9_000  # Windows OCR 的上限是 10,000
MARGIN = 16  # 文字太靠近邊緣時辨識不到


class OcrUnavailable(Exception):
    """這台電腦不能使用 OCR。"""


@dataclass(frozen=True)
class Word:
    """一個單字與它在原圖中的位置（像素）。"""

    text: str
    left: int
    top: int
    right: int
    bottom: int


Lines = list[list[Word]]


class OcrEngine(Protocol):
    def read(self, images: Sequence[Image.Image]) -> list[Lines]:
        """每張圖片裡的文字，依行排列。"""


class WindowsOcr:
    def __init__(self, language: str = "en-US") -> None:
        if sys.platform != "win32":
            raise OcrUnavailable("目前只支援 Windows 內建的 OCR")
        self.language = language

    def read(self, images: Sequence[Image.Image]) -> list[Lines]:
        if not images:
            return []
        with tempfile.TemporaryDirectory() as folder:
            paths, scales = [], []
            for index, image in enumerate(images):
                prepared, scale = _prepare(image)
                paths.append(str(Path(folder) / f"{index}.png"))
                scales.append(scale)
                prepared.save(paths[-1], compress_level=1)
            listing = Path(folder) / "list.txt"
            listing.write_text("\n".join(paths), encoding="utf-8")
            # 用 scriptblock 執行，不必更動系統的指令碼執行原則
            command = (
                "& ([scriptblock]::Create([IO.File]::ReadAllText($env:OCR_SCRIPT))) $env:OCR_LIST $env:OCR_LANGUAGE"
            )
            environment = {"OCR_SCRIPT": str(SCRIPT), "OCR_LIST": str(listing), "OCR_LANGUAGE": self.language}
            result = subprocess.run(
                ["powershell", "-NoProfile", "-NonInteractive", "-Command", command],
                env={**os.environ, **environment}, stdin=subprocess.DEVNULL, capture_output=True,
            )  # fmt: skip
        output = [line for line in result.stdout.decode("utf-8", "replace").split("\n") if line.strip()]
        if result.returncode or len(output) != len(images):
            reason = result.stderr.decode("utf-8", "replace").strip()[:300]
            raise OcrUnavailable(f"Windows OCR 無法使用（可能沒有安裝英文辨識）：{reason}")
        return [_lines(json.loads(line), scale) for line, scale in zip(output, scales)]


def _prepare(image: Image.Image) -> tuple[Image.Image, int]:
    """去掉透明、放大並加上邊界，回傳處理後的圖與放大倍數。"""
    image = image.convert("RGBA")
    scale = min(MAX_SCALE, -(-MIN_SIDE // max(1, min(image.size))), MAX_SIDE // max(image.size))
    scale = max(1, scale)
    flat = Image.new("RGBA", image.size, _background(image))
    flat.alpha_composite(image)
    enlarged = flat.convert("RGB").resize((image.width * scale, image.height * scale), Image.Resampling.BICUBIC)
    framed = Image.new("RGB", (enlarged.width + 2 * MARGIN, enlarged.height + 2 * MARGIN), _background(image)[:3])
    framed.paste(enlarged, (MARGIN, MARGIN))
    return framed, scale


def _background(image: Image.Image) -> tuple[int, int, int, int]:
    """透明部分要填的顏色：和不透明部分的明暗相反，文字才看得見。"""
    visible = image.getchannel("A").point(lambda alpha: 255 if alpha > 127 else 0)
    counts = image.convert("L").histogram(visible)
    dark = sum(grey * count for grey, count in enumerate(counts)) < 128 * max(1, sum(counts))
    return (255, 255, 255, 255) if dark else (0, 0, 0, 255)


def _lines(result: dict, scale: int) -> Lines:
    def word(item: dict) -> Word:
        left, top = (item["x"] - MARGIN) / scale, (item["y"] - MARGIN) / scale
        return Word(
            item["t"], int(left), int(top), -int(-(left + item["w"] / scale) // 1), -int(-(top + item["h"] / scale) // 1)
        )

    return [[word(item) for item in line] for line in result["lines"] or [] if line]


def read_carefully(engine: OcrEngine, images: Sequence[Image.Image], first: Sequence[Lines]) -> list[Lines]:
    """已知有英文的圖片，換幾種處理方式再認一次，補上漏掉的行。"""
    results = [list(lines) for lines in first]
    for change in (_contrast, _inverted, _upper_half, _lower_half):
        changed = [change(image) for image in images]
        for lines, found, (_, top) in zip(results, engine.read([image for image, _ in changed]), changed):
            for line in found:
                moved = [Word(w.text, w.left, w.top + top, w.right, w.bottom + top) for w in line]
                if not any(_overlaps(moved, known) for known in lines):
                    lines.append(moved)
    return [sorted(lines, key=lambda line: line[0].top) for lines in results]


def _contrast(image: Image.Image) -> tuple[Image.Image, int]:
    return ImageOps.autocontrast(image.convert("RGB"), cutoff=2).convert("L").convert("RGB"), 0


def _inverted(image: Image.Image) -> tuple[Image.Image, int]:
    return ImageOps.invert(image.convert("RGB")), 0


def _upper_half(image: Image.Image) -> tuple[Image.Image, int]:
    return image.crop((0, 0, image.width, max(1, image.height * 5 // 9))), 0


def _lower_half(image: Image.Image) -> tuple[Image.Image, int]:
    top = image.height * 4 // 9
    return image.crop((0, top, image.width, image.height)), top


def _overlaps(line: list[Word], other: list[Word]) -> bool:
    """兩行的高度範圍是否重疊一半以上，而且左右也有交集。"""
    top, bottom = min(w.top for w in line), max(w.bottom for w in line)
    other_top, other_bottom = min(w.top for w in other), max(w.bottom for w in other)
    shared = min(bottom, other_bottom) - max(top, other_top)
    beside = min(line[-1].right, other[-1].right) - max(line[0].left, other[0].left)
    return beside > 0 and shared > 0.5 * min(bottom - top, other_bottom - other_top)


def _looks_like_word(text: str) -> bool:
    """不在單字表裡、但不像是花紋的長單字，例如 WANTED。"""
    word = text.strip(".,!?:;\"'()-")
    regular = word.isupper() or word.islower() or word.istitle()
    return len(word) >= 6 and word.isascii() and word.isalpha() and regular and len(set(word.lower()) & set("aeiouy")) >= 2


def english_lines(lines: Lines, vocabulary: Collection[str]) -> Lines:
    """圖片裡的英文；沒有的話回傳空清單。

    花紋常被誤認成字母，所以至少要有一行出現認得的英文單字。確定有英文之後，其他行就算認得
    不清楚（例如手寫風格的字型）也一起列出，讓使用者校正。
    """

    def is_english(line: list[Word]) -> bool:
        if any(_looks_like_word(word.text) for word in line):
            return True
        words = [re.sub(r"[^A-Za-z]", "", word.text).lower() for word in line]
        known = [word for word in words if word in vocabulary]
        return any(len(word) >= 4 for word in known) or sum(len(word) >= 3 for word in known) >= 2

    if not any(map(is_english, lines)):
        return []
    return [line for line in lines if re.search(r"[A-Za-z]{2}", " ".join(word.text for word in line))]
