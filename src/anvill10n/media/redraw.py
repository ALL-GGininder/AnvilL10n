"""擦掉圖片裡的英文，在原位畫上中文。

尺寸不變；不透明的圖片維持不透明，透明背景上的字也只用原本出現過的透明度範圍。
"""

from array import array
from bisect import bisect_left, insort
from collections.abc import Iterable, Sequence
from dataclasses import dataclass
from math import inf, nextafter
from statistics import median

from PIL import Image, ImageChops, ImageDraw, ImageFont, ImageMath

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
    canvas = image.convert("RGBA")
    bands = [band.convert("F") for band in canvas.split()]
    styles = [_erase(bands, block) for block, _ in blocks]
    # 轉回整數時會捨去小數，先加 0.5 才是四捨五入
    canvas = Image.merge("RGBA", [band.point(lambda value: value * 1 + 0.5).convert("L") for band in bands])
    crowded = []
    for index, ((block, text), (color, alpha, transparent)) in enumerate(zip(blocks, styles)):
        mask, fits = _text_mask(canvas.size, block, text, font_path)
        _paint(canvas, mask, color, alpha, transparent)
        if not fits:
            crowded.append(index)
    return canvas, crowded


def _erase(bands: list[Image.Image], block: Block) -> tuple[tuple[int, ...], int, bool]:
    """擦掉文字；回傳（文字的顏色, 文字的不透明度, 背景是否透明）。bands 是四個浮點數的色版。"""
    pad = max(2, block.line_height // 6)
    left, top, right, bottom = block.box
    box = max(0, left - pad), max(0, top - pad), min(bands[0].width, right + pad), min(bands[0].height, bottom + pad)
    region = [band.crop(box) for band in bands]
    width, height = region[0].size
    red, green, blue, alpha = channels = [_values(band) for band in region]
    edge = [*alpha[:width], *alpha[-width:], *alpha[::width], *alpha[width - 1 :: width]]
    transparent = median(edge) < 128
    if transparent:
        strength, enough = alpha, 32.0
    else:
        strength = _distance(channels[:3], width, height)
        noise = [*strength[: 2 * width], *strength[-2 * width :]]
        enough = nextafter(max(20.0, _percentile(noise, 90) * 1.3), inf)  # 要大於，不含等於
    inked = [value >= enough for value in strength]
    if not any(inked):
        return (0, 0, 0), 255, transparent

    # 取和背景差異最大的一群像素當文字顏色，避開邊緣的漸層
    limit = _percentile([value for value, ink in zip(strength, inked) if ink], 60)
    strong = [index for index, value in enumerate(strength) if inked[index] and value >= limit]
    color = tuple(round(median([channel[index] for index in strong])) for channel in (red, green, blue))
    opacity = int(max(alpha[index] for index in strong))
    mask = Image.frombytes("L", (width, height), bytes(255 * ink for ink in inked))
    grown = _grow(mask, max(1, block.line_height // 14))
    if transparent:
        for band in region:
            band.paste(0, None, grown)
    else:
        region[:3] = _fill(region[:3], grown)
    for band, part in zip(bands, region):
        band.paste(part, box)
    return color, opacity, transparent


def _values(band: Image.Image) -> array:
    """浮點數色版的內容，由左到右、由上到下。"""
    return array("f", band.tobytes())


def _percentile(values: Iterable[float], percent: int) -> float:
    ordered = sorted(values)
    place, part = divmod((len(ordered) - 1) * percent, 100)
    return ordered[place] + (ordered[min(place + 1, len(ordered) - 1)] - ordered[place]) * part / 100


def _distance(channels: Sequence[array], width: int, height: int) -> list[float]:
    """每個像素和背景相差多少，取差最多的顏色。

    背景是文字底下的顏色：由上緣到下緣漸變，左右方向先平滑掉紋理。
    """
    result = [0.0] * (width * height)
    for channel in channels:
        above, below = channel[: 2 * width], channel[-2 * width :]  # 只有一列時，兩列都是它
        upper = _smooth([(a + b) / 2 for a, b in zip(above, above[width:] or above)])
        lower = _smooth([(a + b) / 2 for a, b in zip(below, below[width:] or below)])
        for y in range(height):
            weight, start = y / max(1, height - 1), y * width
            row = channel[start : start + width]
            background = [a + (b - a) * weight for a, b in zip(upper, lower)]
            result[start : start + width] = [
                max(old, abs(value - behind)) for old, value, behind in zip(result[start : start + width], row, background)
            ]
    return result


def _smooth(row: list[float]) -> list[float]:
    """每一點換成左右一段範圍的中位數；超出邊緣的用邊緣的值補上。"""
    reach = max(1, len(row) // 12)
    padded = [row[0]] * reach + row + [row[-1]] * reach
    window = sorted(padded[: 2 * reach + 1])  # 隨著範圍移動，保持排好的順序
    result = [window[reach]]
    for old, new in zip(padded, padded[2 * reach + 1 :]):
        del window[bisect_left(window, old)]
        insort(window, new)
        result.append(window[reach])
    return result


def _shifted(band: Image.Image, padding: int | None = None) -> list[Image.Image]:
    """往上下左右各移一格的四張圖；空出來的一排填 padding，省略時沿用邊緣的值。"""
    width, height = band.size
    wide = Image.new(band.mode, (width + 2, height + 2), padding or 0)
    if padding is None:
        for x, y in ((0, 1), (2, 1), (1, 0), (1, 2)):
            wide.paste(band, (x, y))
    wide.paste(band, (1, 1))
    return [wide.crop((x, y, x + width, y + height)) for x, y in ((1, 0), (1, 2), (0, 1), (2, 1))]


def _grow(mask: Image.Image, amount: int) -> Image.Image:
    for _ in range(amount):
        for moved in _shifted(mask, 0):
            mask = ImageChops.lighter(mask, moved)
    return mask


def _fill(bands: Sequence[Image.Image], mask: Image.Image) -> Sequence[Image.Image]:
    """用周圍的顏色填補擦掉的部分。"""
    hidden = mask.tobytes()
    if all(hidden):
        return bands
    for band in bands:
        band.paste(median([value for value, inside in zip(_values(band), hidden) if not inside]), None, mask)
    for _ in range(_SPREAD):
        results, change = [], 0.0
        for band in bands:
            around = dict(zip("abcd", _shifted(band)))
            average = ImageMath.lambda_eval(lambda x: (x["a"] + x["b"] + x["c"] + x["d"]) / 4, **around)
            result = band.copy()
            result.paste(average, None, mask)
            low, high = ImageMath.lambda_eval(lambda x: x["new"] - x["old"], new=result, old=band).getextrema()
            results.append(result)
            change = max(change, -low, high)
        bands = results
        if change < 0.25:
            break
    return bands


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


def _paint(canvas: Image.Image, mask: Image.Image, color: tuple[int, ...], alpha: int, transparent: bool) -> None:
    layer = Image.new("RGBA", canvas.size, (*color, 255))
    opacity = canvas.getchannel("A")
    if transparent:
        # 文字以外維持透明，文字的不透明度不超過原本的
        shape = mask.point(lambda value: value * alpha // 255)
        opacity = ImageChops.lighter(opacity, shape)
        mask = shape.point(lambda value: 255 if value else 0)
    canvas.paste(layer, (0, 0), mask)
    canvas.putalpha(opacity)
