"""自編的模組：四種載入器、包在裡面的 jar，以及各種壞掉的檔案。文字全部自編，沒有用任何真實的模組。"""

import io
import json
import re
import zipfile
from pathlib import Path

from anvill10n.translate.engines import FakeEngine

LOADERS = ("neoforge", "forge", "fabric", "quilt")


def metadata(loader: str, modid: str, name: str, version: str) -> dict[str, str]:
    toml = f'modLoader="javafml"\n[[mods]]\nmodId="{modid}"\nversion="{version}"\ndisplayName="{name}"\n'
    match loader:
        case "neoforge":
            return {"META-INF/neoforge.mods.toml": toml}
        case "forge":  # 版本寫在 MANIFEST.MF
            return {
                "META-INF/mods.toml": toml.replace(f'"{version}"', '"${file.jarVersion}"'),
                "META-INF/MANIFEST.MF": f"Manifest-Version: 1.0\r\nImplementation-Version: {version}\r\n",
            }
        case "fabric":
            return {"fabric.mod.json": json.dumps({"schemaVersion": 1, "id": modid, "name": name, "version": version})}
        case "quilt":
            loader_part = {"id": modid, "version": version, "metadata": {"name": name}}
            return {"quilt.mod.json": json.dumps({"schema_version": 1, "quilt_loader": loader_part})}
    raise ValueError(loader)


def jar(
    modid: str, english: dict | str | bytes | None = None, chinese: dict | str | bytes | None = None, *,
    name: str | None = None, version: str = "1.0.0", loader: str = "forge", inside: dict[str, bytes] | None = None,
    more: dict[str, str | bytes] | None = None,
) -> bytes:  # fmt: skip
    """一個模組的內容。語言檔給 dict 就轉成 JSON，給文字就照原樣放。inside 是包在裡面的 jar。"""
    files: dict[str, str | bytes] = metadata(loader, modid, name or modid.title(), version)
    for language, content in (("en_us", english), ("zh_tw", chinese)):
        if content is not None:
            text = json.dumps(content, ensure_ascii=False) if isinstance(content, dict) else content
            files[f"assets/{modid}/lang/{language}.json"] = text
    files |= {f"META-INF/jarjar/{path}": data for path, data in (inside or {}).items()} | (more or {})
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w", zipfile.ZIP_DEFLATED) as archive:
        for path, data in files.items():
            # 用現在的時間的話，壓縮後的大小偶爾會差幾個位元組，兩次做的就不會相同
            archive.writestr(zipfile.ZipInfo(path), data, zipfile.ZIP_DEFLATED)
    return buffer.getvalue()


def write(folder: Path, **jars: bytes) -> Path:
    """寫成 <名稱>.jar，回傳資料夾。"""
    folder.mkdir(parents=True, exist_ok=True)
    for name, data in jars.items():
        (folder / f"{name}.jar").write_bytes(data)
    return folder


def nested(depth: int) -> bytes:
    """最外層是 level0，往裡面包 depth 層。"""
    data = jar(f"level{depth}", {f"item.level{depth}.thing": f"Layer {depth} Thing"})
    for level in range(depth - 1, -1, -1):
        data = jar(f"level{level}", {f"item.level{level}.thing": f"Layer {level} Thing"}, inside={f"level{level + 1}.jar": data})
    return data


GEARS = {
    "item.gearbox.copper_gear": "Copper Gear",
    "item.gearbox.copper_gear.tooltip": "Turns at %s rpm",
    "block.gearbox.copper_casing": "Copper Casing",
    "gui.gearbox.speed": "Speed: %d%%",
    "gui.gearbox.lines": "First line\nSecond line with §6gold§r",
}
LAMPS = {
    "item.lampworks.brass_lamp": "Brass Lamp",
    "item.lampworks.oil_can": "Oil Can",
    "gui.lampworks.fuel": "Fuel left: %.2f",
    "gui.lampworks.ok": "OK",
    "gui.lampworks.chance": "50% chance to flicker",
}


def pack(folder: Path) -> Path:
    """一個小的整合包：全英文的 gearbox、翻了一部分的 lampworks、包在裡面的 bolts、還是英文的 copied。"""
    bolts = jar("bolts", {"item.bolts.steel_bolt": "Steel Bolt", "item.bolts.copper_gear": "Copper Gear"}, loader="fabric", name="Bolts & Co")
    mods = write(
        folder / "mods",
        gearbox=jar("gearbox", GEARS, name="Gearbox", version="1.2.0", inside={"bolts.jar": bolts}),
        lampworks=jar("lampworks", LAMPS, {"item.lampworks.brass_lamp": "黃銅燈"}, loader="neoforge", name="Lamp Works", version="2.0"),
        copied=jar("copied", {"item.copied.rope": "Long Rope"}, {"item.copied.rope": "Long Rope"}, loader="quilt", name="Copied"),
    )
    (mods / "switched-off.jar.disabled").write_bytes(jar("off", {"item.off.thing": "Never Read"}))
    return folder


def community(path: Path, texts: dict[str, dict[str, str]]) -> Path:
    """社群的繁中資源包。"""
    with zipfile.ZipFile(path, "w") as archive:
        archive.writestr("pack.mcmeta", '{"pack": {"pack_format": 15, "description": "community"}}')
        for space, content in texts.items():
            archive.writestr(f"assets/{space}/lang/zh_tw.json", json.dumps(content, ensure_ascii=False))
    return path


WORDS = ("Copper Iron Brass Silver Amber Cobalt Birch Crystal Ember Frost Willow Marble".split(), "Gear Plate Rod Casing Lamp Coil Lens Valve Bracket Hinge".split())


def many(mods: int, each: int) -> dict[str, bytes]:
    """量速度用：每個模組 each 筆，一半是名稱。"""
    made = {}
    for number in range(mods):
        texts = {}
        for index in range(each):
            first, second = WORDS[0][(index + number) % len(WORDS[0])], WORDS[1][index % len(WORDS[1])]
            if index % 2:
                texts[f"gui.mod{number}.line{index}"] = f"Place the {first} {second} number {index} next to machine %s"
            else:
                texts[f"item.mod{number}.part{index}"] = f"{first} {second} Mark {number * each + index}"
        made[f"mod{number:03d}"] = jar(f"mod{number}", texts, name=f"Module {number}")
    return made

_KEEP = re.compile(r"(%(?:\d+\$)?[-#+,(0]*[\d.]*[A-Za-z%]|§.|\$\([^)]*\)|\{[^}]*\}|</?\d+/?>)")


def fake(text: str) -> str:
    """固定規則的譯文：英文單字換成中文，參數與記號照留。「50% chance」這種不是參數的 % 也照留。"""
    parts = _KEEP.split(text)
    parts[::2] = [re.sub(r"[A-Za-z]+", lambda m: FakeEngine()._word(m), part) for part in parts[::2]]
    return "".join(parts)
