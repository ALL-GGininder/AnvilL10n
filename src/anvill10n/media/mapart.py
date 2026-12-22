"""地圖畫（data/map_*.dat）的顏色轉換。

顏色表取自 26.1 client jar 的 MapColor 類別；編號順序從 1.17 起只有往後增加，沒有變動過。
"""

from functools import cache

import numpy
from PIL import Image

SIZE = 128
_BASE = (
    "000000 7fb238 f7e9a3 c7c7c7 ff0000 a0a0ff a7a7a7 007c00 ffffff a4a8b8 976d4d 707070 4040ff 8f7748 fffcf5 d87f33 "
    "b24cd8 6699d8 e5e533 7fcc19 f27fa5 4c4c4c 999999 4c7f99 7f3fb2 334cb2 664c33 667f33 993333 191919 faee4d 5cdbd5 "
    "4a80ff 00d93a 815631 700200 d1b1a1 9f5224 95576c 706c8a ba8524 677535 a04d4e 392923 876b62 575c5c 7a4958 4c3e5c "
    "4c3223 4c522a 8e3c2e 251610 bd3031 943f61 5c191d 167e86 3a8e8c 562c3e 14b485 646464 d8af93 7fa796"
).split()
_SHADES = (180, 220, 255, 135)  # 每個顏色有四種明暗
_FIRST = 4  # 0～3 是透明


@cache
def palette() -> numpy.ndarray:
    """編號 → RGB。"""
    colors = [bytes.fromhex(base) for base in _BASE]
    return numpy.array(
        [[channel * shade // 255 for channel in color] for color in colors for shade in _SHADES], dtype=numpy.uint8
    )


def decode(data: bytes) -> Image.Image:
    """地圖畫的內容 → 128×128 的圖片。"""
    if len(data) != SIZE * SIZE:
        raise ValueError(f"地圖畫的大小不對：{len(data)}")
    index = numpy.frombuffer(data, dtype=numpy.uint8).reshape(SIZE, SIZE)
    known = index < len(palette())
    pixels = numpy.zeros((SIZE, SIZE, 4), dtype=numpy.uint8)
    pixels[..., :3][known] = palette()[index[known]]
    pixels[..., 3] = numpy.where(known & (index >= _FIRST), 255, 0)
    return Image.fromarray(pixels, "RGBA")


def encode(image: Image.Image, original: bytes) -> bytes:
    """圖片 → 地圖畫的內容；沒有改變的像素沿用原本的編號。"""
    if image.size != (SIZE, SIZE):
        raise ValueError("地圖畫必須是 128×128")
    pixels = numpy.asarray(image.convert("RGBA"), dtype=numpy.int32)
    before = numpy.asarray(decode(original), dtype=numpy.int32)
    result = numpy.frombuffer(original, dtype=numpy.uint8).reshape(SIZE, SIZE).copy()
    changed = (pixels != before).any(axis=2)
    if changed.any():
        colors = palette()[_FIRST:].astype(numpy.int32)
        targets = pixels[changed]
        distance = ((targets[:, None, :3] - colors[None]) ** 2).sum(axis=2)
        nearest = distance.argmin(axis=1) + _FIRST
        result[changed] = numpy.where(targets[:, 3] < 128, 0, nearest)
    return result.tobytes()
