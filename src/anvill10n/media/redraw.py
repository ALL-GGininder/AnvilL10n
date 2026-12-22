"""擦掉圖片裡的英文，在原位畫上中文。

尺寸不變；不透明的圖片維持不透明，透明背景上的字也只用原本出現過的透明度範圍。
"""

from collections.abc import Sequence
from dataclasses import dataclass

import numpy
from PIL import Image, ImageDraw, ImageFont

MIN_FONT = 7
_SPREAD = 200  # 填補底色時的反覆次數


@dataclass(frozen=True)
class Block:
    """圖片中的一段文字。box 是範圍（左、上、右、下），line_height 是原文一行的高度。"""

    box: tuple[int, int, int, int]
    line_height: int
    centered: bool


def redraw(
    image: Image.Image, blocks: Sequence[tuple[Block, str]], font_path: str
) -> tuple[Image.Image, list[int]]:
    """把每一段的文字換成新的內容；另外回傳放不進原本範圍的段落編號。"""
    pixels = numpy.asarray(image.convert("RGBA")).astype(numpy.float32).copy()
    styles = [_erase(pixels, block) for block, _ in blocks]
    canvas = Image.fromarray(pixels.round().astype(numpy.uint8), "RGBA")
    crowded = []
    for index, ((block, text), (color, alpha, transparent)) in enumerate(zip(blocks, styles)):
        mask, fits = _text_mask(canvas.size, block, text, font_path)
        _paint(canvas, mask, color, alpha, transparent)
        if not fits:
            crowded.append(index)
    return canvas, crowded


def _erase(pixels: numpy.ndarray, block: Block) -> tuple[numpy.ndarray, int, bool]:
    """擦掉文字；回傳（文字的顏色, 文字的不透明度, 背景是否透明）。"""
    height, width = pixels.shape[:2]
    pad = max(2, block.line_height // 6)
    left, top, right, bottom = block.box
    left, top, right, bottom = max(0, left - pad), max(0, top - pad), min(width, right + pad), min(height, bottom + pad)
    region = pixels[top:bottom, left:right]
    edge = numpy.concatenate([region[0], region[-1], region[:, 0], region[:, -1]])
    transparent = bool(numpy.median(edge[:, 3]) < 128)
    if transparent:
        inked = region[..., 3] >= 32
    else:
        background = _background(region)
        distance = numpy.abs(region[..., :3] - background).max(axis=2)
        noise = numpy.concatenate([distance[:2].ravel(), distance[-2:].ravel()])
        inked = distance > max(20.0, float(numpy.percentile(noise, 90)) * 1.3)
    if not inked.any():
        return numpy.array([0.0, 0.0, 0.0]), 255, transparent

    # 取和背景差異最大的一群像素當文字顏色，避開邊緣的漸層
    if transparent:
        strong = region[inked & (region[..., 3] >= numpy.percentile(region[inked][:, 3], 60))]
    else:
        strong = region[inked & (distance >= numpy.percentile(distance[inked], 60))]
    color, alpha = numpy.median(strong[:, :3], axis=0), int(strong[:, 3].max())
    grown = _grow(inked, max(1, block.line_height // 14))
    if transparent:
        region[grown] = 0
    else:
        _fill(region, grown)
    return color, alpha, transparent


def _background(region: numpy.ndarray) -> numpy.ndarray:
    """推估文字底下的顏色：由上緣到下緣漸變，左右方向先平滑掉紋理。"""
    height, width = region.shape[:2]
    reach = max(1, width // 12)

    def smooth(row: numpy.ndarray) -> numpy.ndarray:
        padded = numpy.pad(row, ((reach, reach), (0, 0)), mode="edge")
        return numpy.stack([numpy.median(padded[x : x + 2 * reach + 1], axis=0) for x in range(width)])

    top, bottom = smooth(region[:2, :, :3].mean(axis=0)), smooth(region[-2:, :, :3].mean(axis=0))
    weight = numpy.linspace(0, 1, height)[:, None, None]
    return top[None] * (1 - weight) + bottom[None] * weight


def _grow(mask: numpy.ndarray, amount: int) -> numpy.ndarray:
    for _ in range(amount):
        padded = numpy.pad(mask, 1)
        mask = padded[1:-1, 1:-1] | padded[:-2, 1:-1] | padded[2:, 1:-1] | padded[1:-1, :-2] | padded[1:-1, 2:]
    return mask


def _fill(region: numpy.ndarray, mask: numpy.ndarray) -> None:
    """用周圍的顏色填補擦掉的部分。"""
    colors = region[..., :3]
    known = ~mask
    if not known.any():
        return
    colors[mask] = numpy.median(colors[known], axis=0)
    for _ in range(_SPREAD):
        padded = numpy.pad(colors, ((1, 1), (1, 1), (0, 0)), mode="edge")
        average = (padded[:-2, 1:-1] + padded[2:, 1:-1] + padded[1:-1, :-2] + padded[1:-1, 2:]) / 4
        change = numpy.abs(average[mask] - colors[mask]).max()
        colors[mask] = average[mask]
        if change < 0.25:
            break


def _text_mask(size: tuple[int, int], block: Block, text: str, font_path: str) -> tuple[Image.Image, bool]:
    """畫出文字的形狀，以及是否放得進原本的範圍。字級取放得下的最大值，但不比原文大太多。"""
    left, top, right, bottom = block.box
    width, height = right - left, bottom - top
    mask = Image.new("L", size, 0)
    draw = ImageDraw.Draw(mask)
    for points in range(max(MIN_FONT, round(block.line_height * 1.15)), MIN_FONT - 1, -1):
        font = ImageFont.truetype(font_path, points)
        lines = _wrap(text, font, width)
        spacing = round(points * 1.25)
        fits = len(lines) * spacing <= height + spacing - points
        fits = fits and all(font.getlength(line) <= width + points // 2 for line in lines)  # 行尾標點可以稍微超出
        if fits:
            break
    y = top + max(0, (height - len(lines) * spacing + spacing - points) // 2)
    for line in lines:
        x = left + (width - font.getlength(line)) / 2 if block.centered else left
        draw.text((x, y), line, fill=255, font=font, anchor="lt" if len(lines) == 1 else "la")
        y += spacing
    return mask, fits


def _wrap(text: str, font: ImageFont.FreeTypeFont, width: int) -> list[str]:
    """中文每個字都能換行，但標點不放在行首。"""
    lines = []
    for paragraph in text.split("\n"):
        line = ""
        for character in paragraph.strip():
            if line and font.getlength(line + character) > width and character not in "，。、！？：；」』）…—":
                lines.append(line)
                line = ""
            line += character
        lines.append(line)
    return lines


def _paint(canvas: Image.Image, mask: Image.Image, color: numpy.ndarray, alpha: int, transparent: bool) -> None:
    layer = Image.new("RGBA", canvas.size, (*(int(value) for value in color.round()), 255))
    if not transparent:
        opacity = canvas.getchannel("A")
        canvas.paste(layer, (0, 0), mask)
        canvas.putalpha(opacity)
        return
    # 透明背景：文字以外維持透明，文字的不透明度不超過原本的
    shape = mask.point(lambda value: value * alpha // 255)
    base = numpy.asarray(canvas).copy()
    drawn = numpy.asarray(shape)
    base[drawn > 0, :3] = [int(value) for value in color.round()]
    base[..., 3] = numpy.maximum(base[..., 3], drawn)
    canvas.paste(Image.fromarray(base, "RGBA"))
