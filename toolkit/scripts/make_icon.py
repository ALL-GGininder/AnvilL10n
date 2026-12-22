"""畫程式圖示：16×16 的自製像素圖（鐵砧上方一個對話框），整數倍放大，不使用任何遊戲素材。

用法（需要 Pillow）：python toolkit/scripts/make_icon.py
"""

from pathlib import Path

from PIL import Image

PALETTE = {
    ".": (0, 0, 0, 0),
    "k": (24, 26, 32, 255),
    "d": (74, 82, 98, 255),
    "m": (112, 122, 142, 255),
    "l": (164, 174, 194, 255),
    "o": (232, 140, 46, 255),
    "y": (255, 206, 104, 255),
}

PIXELS = """
..kkkkkkkkkk....
.kyyyyyyyyyyk...
.kyokokokoyyk...
.kyyyyyyyyyyk...
.kooooooooook...
..kkkookkkkk....
....kok.........
kkkkkkkkkkkkkkk.
klllllllllllllmk
.kkmmmmmmmmmmdk.
...kdmmmmmmdkk..
....kdmmmmdk....
....kdmmmmdk....
..kkdmmmmmmdkk..
.kmmmmmmmmmmddk.
.kkkkkkkkkkkkkk.
""".split()

SIZES = [16, 32, 48, 64, 128, 256]


def main() -> None:
    icon = Image.new("RGBA", (16, 16))
    icon.putdata([PALETTE[c] for row in PIXELS for c in row])
    scaled = [icon.resize((size, size), Image.Resampling.NEAREST) for size in SIZES]
    folder = Path(__file__).resolve().parent.parent / "src-tauri" / "icons"
    scaled[-1].save(folder / "icon.png")
    # 每個尺寸都用自己的整數倍圖，不讓 Pillow 用平滑縮放。
    scaled[-1].save(folder / "icon.ico", sizes=[(s, s) for s in SIZES], append_images=scaled[:-1])


if __name__ == "__main__":
    main()
