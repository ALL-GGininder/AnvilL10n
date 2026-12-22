"""S0 介面風格樣張產生器。

用法：python -I make_samples.py [--game .minecraft 路徑] [--version 26.4.1] [--only 1A100,3B125]
需要：Python 3.12 以上、Pillow、fontTools、Microsoft Edge。

執行時讀取本機遊戲的材質和字型。build/ 和 out/ 含官方素材，只能留在本機，不可放進 repo 或公開。
"""
import argparse, base64, concurrent.futures as cf, hashlib, io, json, os, re, shutil, subprocess, sys, tempfile, time, zipfile
from pathlib import Path
from PIL import Image, ImageDraw
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTFont

sys.stdout.reconfigure(encoding="utf-8")
HERE = Path(__file__).resolve().parent
BUILD, OUT = HERE / "build", HERE / "out"
EDGE = Path(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe")
TEX = "assets/minecraft/textures/"
PAGE_W, PAGE_H = 1280, 720          # 樣張大小，實體像素
MIN_W, MIN_H = 960, 540             # 最小視窗

# 樣式名稱 → 原版材質（3.5 的元件對照）
SPRITES = {
    "tab": "widget/tab", "tab-on": "widget/tab_selected",
    "btn": "widget/button", "btn-hi": "widget/button_highlighted", "btn-off": "widget/button_disabled",
    "sld": "widget/slider", "sld-h": "widget/slider_handle",
    "fld": "widget/text_field", "fld-hi": "widget/text_field_highlighted",
    "chk": "widget/checkbox", "chk-on": "widget/checkbox_selected",
    "ench": "container/enchanting_table/enchantment_slot", "ench-hi": "container/enchanting_table/enchantment_slot_highlighted",
    "ench-off": "container/enchanting_table/enchantment_slot_disabled",
    "slot": "container/slot", "slot-b": "container/slot_highlight_back", "slot-f": "container/slot_highlight_front",
    "tip-bg": "tooltip/background", "tip-fr": "tooltip/frame",
    "scr": "widget/scroller", "scr-bg": "widget/scroller_background",
    "xp-bg": "hud/experience_bar_background", "xp": "hud/experience_bar_progress",
    "toast": "toast/system", "pop": "popup/background",
}
# 自製的小圖示（不取自遊戲）
ICONS = {
    "warn": ("#ffd83d", ["....#....", "...###...", "...#.#...", "..##.##..", "..##.##..", ".###.###.", ".#######.", "####.####", "#########"]),
    "warnink": ("#231a08", ["....#....", "...###...", "...#y#...", "..##y##..", "..##y##..", ".###y###.", ".#######.", "####y####", "#########"]),
    "error": ("#ff5555", ["..#####..", ".#######.", "##.###.##", "###.#.###", "####.####", "###.#.###", "##.###.##", ".#######.", "..#####.."]),
    "ok": ("#55ff55", [".........", "........#", ".......##", "......##.", "#....##..", "##..##...", ".####....", "..##.....", "........."]),
}


class Game:
    def __init__(self, root, version):
        self.root, self.version = Path(root), version
        self.jar = zipfile.ZipFile(self.root / f"versions/{version}/{version}.jar")
        self.names = set(self.jar.namelist())
        index = json.loads((self.root / f"versions/{version}/{version}.json").read_text(encoding="utf-8"))["assetIndex"]["id"]
        self.objects = json.loads((self.root / f"assets/indexes/{index}.json").read_text(encoding="utf-8"))["objects"]

    def tex(self, name): return self.jar.read(f"{TEX}{name}.png")
    def img(self, name): return Image.open(io.BytesIO(self.tex(name))).convert("RGBA")

    def scaling(self, name):
        meta = f"{TEX}{name}.png.mcmeta"
        return json.loads(self.jar.read(meta)).get("gui", {}).get("scaling") if meta in self.names else None

    def obj(self, key):
        h = self.objects[key]["hash"]
        return (self.root / "assets/objects" / h[:2] / h).read_bytes()


# ---------- 字型 ----------
def rects(px):
    """把點陣合併成矩形：先合併同一列相鄰的點，再合併上下相鄰且左右範圍相同的段落。"""
    if not px: return []
    opened, done = {}, []
    for y in range(min(y for _, y in px), max(y for _, y in px) + 2):
        row = []
        for x in sorted(x for x, yy in px if yy == y):
            if row and row[-1][1] == x: row[-1][1] = x + 1
            else: row.append([x, x + 1])
        cur = {(a, b): opened.pop((a, b), y) for a, b in row}
        done += [(a, top, b, y) for (a, b), top in opened.items()]
        opened = cur
    return done


def pixel_font(name, glyphs, path):
    """glyphs：字元 → (點的集合, 前進寬度)，單位是半個 GUI 像素；8 個 GUI 像素高，基線在第 7 個。"""
    u, order, cmap, outl, hm = 64, [".notdef"], {}, {".notdef": TTGlyphPen(None).glyph()}, {".notdef": (512, 0)}
    for ch, (px, adv) in sorted(glyphs.items()):
        g = f"u{ord(ch):05X}"; order.append(g); cmap[ord(ch)] = g; pen = TTGlyphPen(None)
        for x0, y0, x1, y1 in rects(px):
            l, r, t, b = x0 * u, x1 * u, (14 - y0) * u, (14 - y1) * u
            pen.moveTo((l, b)); pen.lineTo((l, t)); pen.lineTo((r, t)); pen.lineTo((r, b)); pen.closePath()
        outl[g] = pen.glyph(); hm[g] = (adv * u, min((x for x, _ in px), default=0) * u)
    fb = FontBuilder(16 * u, isTTF=True)
    fb.setupGlyphOrder(order); fb.setupCharacterMap(cmap); fb.setupGlyf(outl); fb.setupHorizontalMetrics(hm)
    fb.setupHorizontalHeader(ascent=14 * u, descent=-2 * u)
    fb.setupNameTable({"familyName": name, "styleName": "Regular"})
    fb.setupOS2(sTypoAscender=14 * u, sTypoDescender=-2 * u, sTypoLineGap=0, usWinAscent=14 * u, usWinDescent=2 * u)
    fb.setupPost(); fb.font["head"].created = fb.font["head"].modified = 0; fb.font.recalcTimestamp = False
    fb.save(path)


def game_glyphs(game, chars):
    """依遊戲規則取字：英數用 ascii.png，其他用 Unifont（一半大小，並套用語言檔的左右範圍）。"""
    conf = json.loads(game.obj("minecraft/font/include/unifont.json"))["providers"]
    conf = next(p for p in conf if p["hex_file"].endswith("unifont.zip"))
    hexes = {}
    z = zipfile.ZipFile(io.BytesIO(game.obj("minecraft/font/unifont.zip")))
    for n in z.namelist():
        if n.endswith(".hex"):
            for line in z.read(n).decode().split():
                k, v = line.split(":"); hexes[int(k, 16)] = v
    asc = game.img("font/ascii"); mc, uni, missing = {}, {}, []
    for ch in sorted(chars):
        o = ord(ch)
        if ch == " ": mc[ch], uni[ch] = (set(), 8), (set(), 8); continue
        if o in hexes:
            h = hexes[o]; w = len(h) // 4
            px = {(x, y) for y in range(16) for x in range(w) if int(h[y * w // 4:(y + 1) * w // 4], 16) >> (w - 1 - x) & 1}
            rng = next(((r["left"], r["right"]) for r in conf["size_overrides"] if ord(r["from"]) <= o <= ord(r["to"])), None)
            left, right = rng or (min(x for x, _ in px), max(x for x, _ in px))
            uni[ch] = ({(x - left, y) for x, y in px}, (right - left + 1) // 2 * 2 + 2)
        elif o > 126: missing.append(ch)
        if o < 127:
            ox, oy = o % 16 * 8, o // 16 * 8
            p = [(x, y) for x in range(8) for y in range(8) if asc.getpixel((ox + x, oy + y))[3]]
            mc[ch] = ({(2 * x + i, 2 * y + j) for x, y in p for i in (0, 1) for j in (0, 1)}, 2 * (max(x for x, _ in p) + 2))
        elif ch in uni: mc[ch] = uni[ch]
    return mc, uni, missing


# ---------- 內建風格：全部由程式從頭畫，不取自遊戲 ----------
IRON = dict(ink="#11141b", deep="#1b202a", dark="#323b4b", base="#4a566c", lite="#7f8fab", pale="#c3cad6", ember="#ffa63d")

def slab(w, h, base, lite, dark, ink, foot=2):
    im = Image.new("RGBA", (w, h), ink); d = ImageDraw.Draw(im)
    d.rectangle((1, 1, w - 2, h - 2), fill=base); d.line((1, 1, w - 2, 1), fill=lite)
    if foot: d.rectangle((1, h - 1 - foot, w - 2, h - 2), fill=dark)
    for x, y in ((0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)): im.putpixel((x, y), (0, 0, 0, 0))
    return im

def builtin():
    c, S = IRON, {}
    nine = lambda im, b: (im, {"type": "nine_slice", "width": im.width, "height": im.height, "border": b})
    S["btn"] = nine(slab(16, 20, c["base"], c["lite"], c["dark"], c["ink"]), 4)
    S["btn-hi"] = nine(slab(16, 20, "#5a6985", "#a9b8d3", c["dark"], c["ember"]), 4)
    S["btn-off"] = nine(slab(16, 20, "#262c38", "#262c38", "#262c38", c["ink"], 0), 4)
    S["fld"] = nine(slab(16, 20, c["ink"], c["ink"], c["ink"], "#66748f", 0), 3)
    S["fld-hi"] = nine(slab(16, 20, c["ink"], c["ink"], c["ink"], c["ember"], 0), 3)
    S["sld"] = nine(slab(16, 20, c["deep"], c["ink"], c["deep"], "#66748f", 0), 3)
    S["sld-h"] = nine(slab(8, 20, c["ember"], "#ffd08f", "#b8691a", c["ink"]), {"left": 3, "top": 3, "right": 3, "bottom": 4})
    for k, on in (("chk", 0), ("chk-on", 1)):
        im = slab(20, 20, c["ink"], c["ink"], c["ink"], "#66748f", 0)
        if on:
            for x, y in ((5, 10), (6, 11), (7, 12), (8, 13), (9, 12), (10, 11), (11, 10), (12, 9), (13, 8), (14, 7)):
                for dy in (0, 1): im.putpixel((x, y + dy - 1), tuple(int(c["ember"][i:i + 2], 16) for i in (1, 3, 5)) + (255,))
        S[k] = (im, None)
    for k, base, top in (("tab", c["deep"], c["dark"]), ("tab-on", c["dark"], c["ember"])):
        im = slab(16, 24, base, top, base, c["ink"], 0); ImageDraw.Draw(im).rectangle((1, 22, 14, 23), fill=base); S[k] = nine(im, {"left": 3, "top": 3, "right": 3, "bottom": 0})
    S["ench"] = (slab(108, 19, "#a5aebd", c["pale"], "#7f899b", "#5d6779", 1), None)
    S["ench-hi"] = (slab(108, 19, "#ffc680", "#ffe3bf", "#d88f38", "#5d6779", 1), None)
    S["ench-off"] = (slab(108, 19, "#5d6779", "#5d6779", "#5d6779", "#3c4454", 0), None)
    S["slot"] = (slab(18, 18, "#8d97a8", "#5d6779", "#8d97a8", "#5d6779", 0), None)
    S["slot-b"] = nine(slab(24, 24, "#ffc680", "#ffc680", "#ffc680", c["ember"], 0), 4)
    S["slot-f"] = (Image.new("RGBA", (24, 24)), None)
    S["tip-bg"] = nine(slab(100, 100, "#0d1017", "#0d1017", "#0d1017", "#0d1017", 0), 9)
    fr = Image.new("RGBA", (100, 100)); ImageDraw.Draw(fr).rectangle((9, 9, 90, 90), outline=c["ember"]); S["tip-fr"] = (fr, {"type": "nine_slice", "width": 100, "height": 100, "border": 10, "stretch_inner": True})
    bg = Image.new("RGBA", (100, 100)); ImageDraw.Draw(bg).rectangle((8, 8, 91, 91), fill="#0d1017"); S["tip-bg"] = nine(bg, 9)
    S["scr"] = nine(slab(6, 32, c["lite"], c["pale"], c["base"], c["ink"], 1), 2)
    S["scr-bg"] = nine(slab(6, 32, c["ink"], c["ink"], c["ink"], c["ink"], 0), 1)
    S["xp-bg"] = (slab(182, 5, c["deep"], c["ink"], c["deep"], c["ink"], 0), None)
    S["xp"] = (slab(182, 5, c["ember"], "#ffd08f", "#d88f38", c["ink"], 0), None)
    S["toast"] = nine(slab(32, 32, c["deep"], c["dark"], c["deep"], c["ember"], 0), 4)
    S["pop"] = nine(slab(32, 32, c["deep"], c["dark"], c["ink"], "#66748f", 2), 6)
    return S


# ---------- 樣式表 ----------
def uri(png): return "url(data:image/png;base64," + base64.b64encode(png).decode() + ")"
def png(im): b = io.BytesIO(); im.save(b, "PNG"); return b.getvalue()

def rule(sel, data, scale):
    if not scale or scale.get("type") != "nine_slice": return f"{sel}::before{{background:{uri(data)} 0 0/100% 100% no-repeat}}\n"
    b = scale["border"]; b = [b] * 4 if isinstance(b, int) else [b["top"], b["right"], b["bottom"], b["left"]]
    w = " ".join(f"calc({v}*var(--g))" for v in b)
    return (f"{sel}::before{{border-style:solid;border-width:{w};border-image:{uri(data)} {' '.join(map(str, b))} fill/{w} "
            f"{'stretch' if scale.get('stretch_inner') else 'repeat'}}}\n")

def tile(name, data): return f".x-{name}{{background:{uri(data)} 0 0/calc({Image.open(io.BytesIO(data)).width}*var(--g)) auto}}\n"

def build(game):
    shutil.rmtree(BUILD, ignore_errors=True); BUILD.mkdir(); OUT.mkdir(exist_ok=True)
    lost = [v for v in SPRITES.values() if f"{TEX}gui/sprites/{v}.png" not in game.names]
    ours, css = builtin(), {"vanilla": "", "builtin": ""}
    for k, v in SPRITES.items():
        css["vanilla"] += rule(f".s-{k}", game.tex(f"gui/sprites/{v}"), game.scaling(f"gui/sprites/{v}")) if v not in lost else rule(f".s-{k}", png(ours[k][0]), ours[k][1])
        css["builtin"] += rule(f".s-{k}", png(ours[k][0]), ours[k][1])
    # 容器面板：四個角取自背包畫面，中間補上面板的底色
    inv = game.img("gui/container/inventory"); pan = Image.new("RGBA", (16, 16), inv.getpixel((5, 5)))
    for sx, dx in ((0, 0), (168, 8)):
        for sy, dy in ((0, 0), (158, 8)):
            part = inv.crop((sx, sy, sx + 8, sy + 8)); keep = part.crop((0 if dx == 0 else 4, 0 if dy == 0 else 4, 4 if dx == 0 else 8, 4 if dy == 0 else 8))
            pan.paste(keep, (0 if dx == 0 else 12, 0 if dy == 0 else 12))
    for i in range(4, 12):
        for j in range(4):
            pan.putpixel((i, j), inv.getpixel((20, j))); pan.putpixel((i, 12 + j), inv.getpixel((20, 162 + j)))
            pan.putpixel((j, i), inv.getpixel((j, 20))); pan.putpixel((12 + j, i), inv.getpixel((172 + j, 20)))
    css["vanilla"] += rule(".s-pan", png(pan), {"type": "nine_slice", "border": 4})
    css["builtin"] += rule(".s-pan", png(slab(16, 16, IRON["pale"], "#e6eaf0", "#8e98aa", IRON["ink"], 1)), {"type": "nine_slice", "border": 4})
    for n, t in (("head", "gui/header_separator"), ("foot", "gui/footer_separator"), ("list", "gui/menu_list_background"), ("deepslate", "block/deepslate_bricks"), ("dirt", "block/dirt")):
        css["vanilla"] += tile(n, game.tex(t))
    line = Image.new("RGBA", (2, 2), IRON["ink"]); line.putpixel((0, 0), (102, 116, 143, 255)); line.putpixel((1, 0), (102, 116, 143, 255))
    plate = Image.new("RGBA", (32, 32), IRON["dark"]); d = ImageDraw.Draw(plate); d.line((0, 0, 31, 0), fill="#3d4759"); d.line((0, 0, 0, 31), fill="#3d4759"); d.line((0, 31, 31, 31), fill="#28303d"); d.line((31, 0, 31, 31), fill="#28303d")
    for x, y in ((3, 3), (28, 3), (3, 28), (28, 28)): plate.putpixel((x, y), (74, 86, 108, 255)); plate.putpixel((x, y + 1 if y < 31 else y), (33, 40, 52, 255))
    css["builtin"] += tile("head", png(line)) + tile("foot", png(line)) + tile("list", png(Image.new("RGBA", (16, 16), (17, 20, 27, 150)))) + tile("deepslate", png(plate))
    # 物品與小圖示
    box = slab(16, 16, "#66748f", "#93a2bd", "#4a566c", IRON["ink"])
    for x, y in ((6, 4), (7, 3), (8, 3), (9, 4), (9, 5), (8, 6), (7, 7), (7, 8), (7, 10)): box.putpixel((x, y), (255, 255, 255, 255)); box.putpixel((x + 1, y + 1), (33, 40, 52, 255)) if (x + 1, y + 1) not in ((8, 3), (9, 4), (9, 5), (8, 6), (7, 7), (7, 8)) else None
    # 自製書本圖示：沒有遊戲時使用
    own_book = Image.new("RGBA", (16, 16)); d = ImageDraw.Draw(own_book)
    d.rectangle((3, 2, 12, 13), fill=IRON["ink"]); d.rectangle((4, 3, 11, 10), fill="#b8691a"); d.rectangle((4, 3, 5, 12), fill="#7d4610"); d.rectangle((6, 11, 11, 12), fill="#e6eaf0"); d.rectangle((7, 5, 10, 6), fill="#ffd08f")
    common = ""
    for n, data in (("sword", game.tex("item/iron_sword")), ("book", game.tex("item/enchanted_book")), ("none", png(box)), ("ownbook", png(own_book))): common += f".i-{n}{{background:{uri(data)} 0 0/100% 100%;--m:{uri(data)}}}\n"
    common += f".glint::before{{background-image:{uri(game.tex('misc/enchanted_glint_item'))}}}\n"
    for n, (col, rows) in ICONS.items():
        im = Image.new("RGBA", (9, 9)); rgb = tuple(int(col[i:i + 2], 16) for i in (1, 3, 5)) + (255,)
        for y, r in enumerate(rows):
            for x, ch in enumerate(r):
                if ch != ".": im.putpixel((x, y), rgb if ch == "#" else (255, 216, 61, 255))
        common += f".i-{n}{{background:{uri(png(im))} 0 0/100% 100%}}\n"
    # 「20g」＝20 個 GUI 像素
    src = (HERE / "page.html").read_text(encoding="utf-8")
    (BUILD / "page.html").write_text(re.sub(r"(?<![\w#.\-])(-?\d+(?:\.\d+)?)g\b", r"calc(\1*var(--g))", src), encoding="utf-8")
    chars = {c for c in src if c.isprintable()} | set(map(chr, range(32, 127)))
    mc, uni, missing = game_glyphs(game, chars)
    # 文字標準圖：不經瀏覽器，直接依遊戲規則畫點
    ref = Image.new("RGB", (900, 250), (111, 111, 111)); tests = re.search(r"const TESTS = (\[\[.*?\]\]);", src).group(1)
    for n, (s, col, shade) in enumerate(re.findall(r"\['(.*?)', '(#[0-9a-f]{6})', (\d)\]", tests)):
        c, x, pts = tuple(int(col[k:k + 2], 16) for k in (1, 3, 5)), 20, []
        for ch in s:
            px, adv = mc[ch]; pts += [(x + a, 20 + 32 * n + b, 2 if ord(ch) < 128 else 1) for a, b in px]; x += adv
        for a, b, o in pts if shade == "1" else []: ref.putpixel((a + o, b + o), tuple(v // 4 for v in c))
        for a, b, _ in pts: ref.putpixel((a, b), c)
    ref.save(BUILD / "ref_text.png")
    pixel_font("Game", mc, BUILD / "game.ttf"); pixel_font("Uni", uni, BUILD / "uni.ttf")
    cubic = HERE / "fonts/Cubic_11.woff"; have = TTFont(cubic).getBestCmap()
    face = lambda n, p, k: f"@font-face{{font-family:{n};src:url(data:font/{k};base64,{base64.b64encode(p.read_bytes()).decode()})}}\n"
    common += face("Game", BUILD / "game.ttf", "ttf") + face("Uni", BUILD / "uni.ttf", "ttf") + face("Cubic", cubic, "woff")
    for n in css: (BUILD / f"{n}.css").write_text(common + css[n], encoding="utf-8")
    return {"原版缺少的材質": lost, "遊戲字型缺字": missing, "俐方體缺字": sorted(c for c in chars if ord(c) not in have and c != " ")}


# ---------- 擷取 ----------
def edge(url, scale, w, h, shot):
    """擷取畫面，裁成 w×h 存檔，並讀回頁面寫在範圍外的檢查結果。"""
    prof = tempfile.mkdtemp(prefix="s0edge"); tmp = Path(prof) / "s.png"
    try:
        subprocess.run([str(EDGE), "--headless=new", "--disable-gpu", "--no-first-run", "--hide-scrollbars", f"--user-data-dir={prof}", f"--force-device-scale-factor={scale / 100}",
                        f"--window-size={w * 100 // scale + 80},{h * 100 // scale + 160}", "--virtual-time-budget=4000", f"--screenshot={tmp}", url], capture_output=True, timeout=90)
        for _ in range(100):
            if tmp.exists() and tmp.stat().st_size: break
            time.sleep(.1)
        time.sleep(.2); im = Image.open(tmp).convert("RGB"); im.crop((0, 0, w, h)).save(shot)
        raw = im.crop((0, h + 8, 600, h + 14)).tobytes()[0::3].rstrip(b"\0")
        return json.loads(raw) if raw else {"bad": ["讀不到檢查結果"]}
    finally: shutil.rmtree(prof, ignore_errors=True)

def url(w=PAGE_W, h=PAGE_H, **q):
    q |= dict(w=w, h=h)
    return (BUILD / "page.html").as_uri() + "?" + "&".join(f"{k}={v}" for k, v in q.items())

NAMES = {"1": "主畫面", "2": "附魔彈窗", "3": "譯文表格", "4": "沒有遊戲"}

def compare():
    """把要由使用者選擇的項目拼成對照圖。"""
    from PIL import ImageFont
    font = ImageFont.truetype(r"C:\Windows\Fonts\msjh.ttc", 22); load = lambda n: Image.open(OUT / f"{n}.png")
    def sheet(name, cells, cols):
        w, h = max(im.width for _, im in cells), max(im.height for _, im in cells); rows = -(-len(cells) // cols)
        im = Image.new("RGB", (cols * (w + 16) + 16, rows * (h + 56) + 16), "#e9ecf1"); d = ImageDraw.Draw(im)
        for i, (label, c) in enumerate(cells): x, y = 16 + i % cols * (w + 16), 12 + i // cols * (h + 56); d.text((x, y), label, font=font, fill="#1b202a"); im.paste(c, (x, y + 36))
        im.save(OUT / f"對照-{name}.png")
    tbl = (250, 112, 1280, 512)
    sheet("字型", [("A 遊戲字型：主畫面", load("1-主畫面-A-125").crop((0, 56, 1030, 456))), ("A 遊戲字型：譯文表格", load("3-譯文表格-A-125").crop(tbl)),
                  ("B 俐方體 11 號：主畫面", load("1-主畫面-B-125").crop((0, 56, 1030, 456))), ("B 俐方體 11 號：譯文表格", load("3-譯文表格-B-125").crop(tbl)),
                  ("譯文表格改用系統字型（A、B 都可搭配）", load("3-譯文表格-A-系統字型").crop(tbl))], 2)
    sheet("背景", [(n, load(f"x-背景-{k}").crop((0, 0, 960, 540))) for n, k in (("深板岩磚", "deepslate"), ("泥土", "dirt"), ("純深色", "plain"))], 2)
    sheet("附魔清單", [(n, load(f"x-附魔-{k}").crop((880, 56, 1280, 630))) for n, k in (("附魔台樣式", "row"), ("深色清單", "dark"))], 2)


def main():
    ap = argparse.ArgumentParser(); ap.add_argument("--game", default=str(Path(os.environ["APPDATA"]) / ".minecraft")); ap.add_argument("--version", default="26.4.1"); ap.add_argument("--only", default=""); ap.add_argument("--check", action="store_true", help="重新產生一次，並檢查驗收條件")
    a = ap.parse_args(); t0 = time.time(); game = Game(a.game, a.version)
    print(json.dumps(build(game), ensure_ascii=False))
    jobs = {f"{s}-{NAMES[s]}-{f}-{z}": (url(s=s, f=f), z, PAGE_W, PAGE_H) for s in "1234" for f in "AB" for z in (100, 125, 150)}
    jobs |= {f"1-主畫面-{f}-最小視窗": (url(MIN_W, MIN_H, s=1, f=f), 125, MIN_W, MIN_H) for f in "AB"}
    jobs |= {f"3-譯文表格-{f}-系統字型": (url(s=3, f=f, sys=1), 125, PAGE_W, PAGE_H) for f in "AB"}
    jobs |= {"x-背景-" + b: (url(s=1, f="A", bg=b), 125, PAGE_W, PAGE_H) for b in ("deepslate", "dirt", "plain")}
    jobs |= {"x-附魔-" + e: (url(s=1, f="A", en=e), 125, PAGE_W, PAGE_H) for e in ("row", "dark")}
    jobs |= {f"5-元件總表-{n}": (url(s=5, f="A", th=t), 125, PAGE_W, PAGE_H) for t, n in (("vanilla", "原版風格"), ("builtin", "內建風格"))}
    if a.only: keep = a.only.split(","); jobs = {k: v for k, v in jobs.items() if any(all(p in k for p in o.split("+")) for o in keep)}
    with cf.ThreadPoolExecutor(8) as ex: reports = dict(zip(jobs, ex.map(lambda kv: edge(*kv[1], shot=OUT / f"{kv[0]}.png"), jobs.items())))
    if not a.only: compare()
    old = json.loads((OUT / "hashes.json").read_text(encoding="utf-8")) if (OUT / "hashes.json").exists() else {}
    sums = {k: hashlib.sha256(Image.open(OUT / f"{k}.png").tobytes()).hexdigest()[:16] for k in jobs}
    (OUT / "hashes.json").write_text(json.dumps(sums, ensure_ascii=False, indent=1), encoding="utf-8")
    print(f"產生 {len(jobs)} 張，{time.time() - t0:.0f} 秒")
    if a.check: check(game, reports, old, sums)


def check(game, reports, old, sums):
    from PIL import ImageChops
    ref = Image.open(BUILD / "ref_text.png"); shots = [BUILD / f"text-{z}.png" for z in (100, 125, 150, 200)]
    with cf.ThreadPoolExecutor(4) as ex: list(ex.map(lambda z, p: edge(url(900, 250, s=6), z, 900, 250, p), (100, 125, 150, 200), shots))
    worst = [max(ImageChops.difference(ref, Image.open(p).convert("RGB")).tobytes()) for p in shots]
    ok = lambda good, text: print(("通過" if good else "不通過"), text)
    ok(max(worst) <= 2, f"文字和標準圖逐像素比對（100%、125%、150%、200%）：每個色版最大差 {worst}")
    end = Image.open(OUT / "1-主畫面-A-125.png").crop((1090, 676, 1150, 704)).tobytes()
    ok(any(end) and all(end[i] == end[i + 1] == end[i + 2] for i in range(0, len(end), 3)), "指令列結尾的「…」沒有彩色毛邊")
    diff = [k for k in sums if old.get(k) != sums[k]]
    ok(not diff, f"重跑後 {len(sums)} 張樣張完全相同" + (f"；不同：{diff}" if diff else ""))
    for s in "1234":
        for f in "AB":
            im = [Image.open(OUT / f"{s}-{NAMES[s]}-{f}-{z}.png") for z in (100, 125, 150)]; n = []
            for other in im[1:]:
                px = ImageChops.difference(im[0], other).tobytes(); n.append((sum(any(px[i:i + 3]) for i in range(0, len(px), 3)), max(px)))
            ok(all(c == 0 for c, _ in n), f"{NAMES[s]} {f}：125%、150% 和 100% 比，不同像素 {[c for c, _ in n]}，最大差 {[m for _, m in n]}")
    bad = {k: r["bad"] for k, r in reports.items() if r["bad"]}
    ok(not bad, f"{len(reports)} 張樣張的文字都沒有被切掉或超出範圍" + (f"；有問題：{bad}" if bad else ""))
    lum = lambda c: sum(w * (x / 12.92 if x <= .04045 else ((x + .055) / 1.055) ** 2.4) for w, x in zip((.2126, .7152, .0722), [v / 255 for v in c[:3]]))
    ratio = lambda a, b: (max(lum(a), lum(b)) + .05) / (min(lum(a), lum(b)) + .05)
    rgb = lambda h: tuple(int(h[i:i + 2], 16) for i in (1, 3, 5))
    main_color = lambda im: max(im.crop((im.width // 2 - 4, 4, im.width // 2 + 4, im.height - 4)).getcolors(9999))[1]
    ours = builtin(); van = lambda k: main_color(game.img("gui/sprites/" + SPRITES[k])); own = lambda k: main_color(ours[k][0])
    rows = [("按鈕", "#ffffff", "btn"), ("滑過的按鈕", "#ffffff", "btn-hi"), ("文字欄", "#d0d0d0", "fld"), ("頁籤（未選）", "#d0d0d0", "tab")]
    for theme, get, ink, pan in (("原版", van, "#231a08", (198, 198, 198)), ("內建", own, "#11141b", rgb(IRON["pale"]))):
        for n, c, k in rows + [("附魔列", ink, "ench"), ("已套用的附魔", ink, "ench-hi")]:
            v = ratio(rgb(c), get(k)); ok(v >= 4.5, f"{theme}風格 {n} 對比 {v:.1f}")
        v = ratio(rgb("#404040" if theme == "原版" else "#1b202a"), pan); ok(v >= 4.5, f"{theme}風格 面板標題 對比 {v:.1f}")

if __name__ == "__main__": main()
