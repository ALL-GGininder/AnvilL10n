"""用遊戲自己的程式載入自編的模組與成品，確認每個鍵顯示的文字（計畫 P4-U5 的 7.4）。

    python tools/check_pack.py                 這台電腦裝了的版本全部試一次
    python tools/check_pack.py 26.1            只試一個版本

不開遊戲。程式來自這台電腦已經安裝的 Minecraft（.minecraft 與 PrismLauncher），只讀不改；沒有裝的版本會略過。
"""

import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(REPO / "tests"))

from build_mods import GEARS, LAMPS, jar, write  # noqa: E402
from test_mods import translate_all  # noqa: E402

from anvill10n.build.pack import build_pack  # noqa: E402
from anvill10n.extract.mods import read_mods  # noqa: E402
from anvill10n.translate import mods as projects  # noqa: E402
from anvill10n.translate.mods import ModProject  # noqa: E402
from anvill10n.workspace import records  # noqa: E402

DATA = Path(os.environ["APPDATA"])
MINECRAFT, PRISM = DATA / ".minecraft", DATA / "PrismLauncher"
JAVA = Path(os.environ["LOCALAPPDATA"]) / "Packages/Microsoft.4297127D64EC6_8wekyb3d8bbwe/LocalCache/Local/runtime"

NAMED = [
    "net.minecraft.client.resources.language.ClientLanguage", "net.minecraft.server.packs.resources.MultiPackResourceManager",
    "net.minecraft.server.packs.FilePackResources", "net.minecraft.server.packs.PackType", "net.minecraft.server.packs.repository.Pack",
    "net.minecraft.server.packs.repository.PackCompatibility", "net.minecraft.SharedConstants",
]  # fmt: skip
FABRIC = [f"net.minecraft.class_{number}" for number in (1078, 6861, 3258, 3264, 3288, 3281, 155)]
FABRIC_START = ("method_36208", "net.minecraft.class_2966", "method_12851")
# 版本 → 類別名稱、讀取自己版本的方法、啟動的類別與方法、Java
VERSIONS = {
    "1.20.1": (NAMED, ("m_142977_", "-", "-"), "java-runtime-gamma"),
    "1.21.7": (FABRIC, FABRIC_START, "java-runtime-delta"),
    "1.21.10": (FABRIC, FABRIC_START, "java-runtime-delta"),
    "26.1": (NAMED, ("tryDetectVersion", "net.minecraft.server.Bootstrap", "bootStrap"), "java-runtime-epsilon"),
}

HALF = {"item.halfway.a": "Amber Rope", "item.halfway.b": "Birch Rope"}
IDLE = {"item.idle.thing": "Idle Thing"}


def libraries(found: dict, roots: list[Path]) -> list[Path]:
    paths = []
    for library in found["libraries"]:
        path = library.get("downloads", {}).get("artifact", {}).get("path")
        if not path:
            group, name, version, *more = library["name"].split(":")
            path = f"{group.replace('.', '/')}/{name}/{version}/{name}-{version}{'-' + more[0] if more else ''}.jar"
        paths += [root / path for root in roots if (root / path).exists()][:1]
    return paths


def game(version: str) -> list[Path]:
    """這個版本的程式與程式庫；沒有裝時是空的。"""
    try:
        if version == "1.20.1":  # Forge 改過的 ClientLanguage
            library, forge = PRISM / "libraries", "net/minecraftforge/forge/1.20.1-47.4.6/forge-1.20.1-47.4.6"
            client = library / "net/minecraft/client/1.20.1-20230612.114412/client-1.20.1-20230612.114412"
            metas = [json.loads((PRISM / "meta" / name).read_text("utf-8")) for name in ("net.minecraftforge/47.4.6.json", "net.minecraft/1.20.1.json")]
            jars = [library / f"{forge}-client.jar", library / f"{forge}-universal.jar", Path(f"{client}-srg.jar"), Path(f"{client}-extra.jar")]
            parts = [p for name in ("fmlcore", "fmlloader", "javafmllanguage") for p in (library / f"net/minecraftforge/{name}/1.20.1-47.4.6").glob("*.jar")]
            return [*jars, *(path for meta in metas for path in libraries(meta, [library])), *parts] if all(p.exists() for p in jars) else []
        meta = json.loads((MINECRAFT / f"versions/{version}/{version}.json").read_text("utf-8"))
        own = [MINECRAFT / f"versions/{version}/{version}.jar"]
        if VERSIONS[version][0] is FABRIC:  # Fabric 改名後的 jar
            own = [path for folder in (MINECRAFT / ".fabric/remappedJars").glob(f"minecraft-{version}-*") for path in folder.glob("*.jar")] + own
            own = own if len(own) > 1 else []
        return own + libraries(meta, [MINECRAFT / "libraries"]) if own and own[0].exists() else []
    except FileNotFoundError:
        return []


def check(version: str, out: Path) -> list[str]:
    """回傳不對的地方。"""
    folder = write(
        out / "mods",
        gearbox=jar("gearbox", GEARS), lampworks=jar("lampworks", LAMPS, {"item.lampworks.brass_lamp": "模組的黃銅燈"}),
        halfway=jar("halfway", HALF), idle=jar("idle", IDLE),
    )  # fmt: skip
    path = projects.create(read_mods([folder]), [folder], out / "work", projects.release_named(version), "demo")
    ModProject(path).choose(None, ["gearbox", "lampworks"])
    translate_all(path)
    ModProject(path).choose(None, ["gearbox", "lampworks", "halfway"])  # halfway 還沒翻
    target = out / "成品.zip"
    build_pack(records.load(path), projects.release_named(version), "Demo", {}, target)

    ours = {r.anchor["key"]: r.translation for r in records.load(path) if r.status == records.TRANSLATED and "key" in r.anchor}
    english = GEARS | LAMPS | HALF | IDLE
    expected = english | ours | {"item.lampworks.brass_lamp": "模組的黃銅燈"}
    assert len(ours) == len(GEARS) + len(LAMPS) - 1 and set(HALF).isdisjoint(ours)
    keys = out / "keys.txt"
    keys.write_text("\n".join(expected), "utf-8")

    names, start, runtime = VERSIONS[version]
    java = next((JAVA / runtime).rglob("java.exe"))
    # 模組自己的語言檔也是資源包；載入器會幫沒有 pack.mcmeta 的補上，這裡直接當成 zip 載入。
    words = [
        "-cp", ";".join(map(str, dict.fromkeys(game(version)))), str(REPO / "tools/LoadPack.java"),
        str(target), str(keys), *names, *start, *map(str, sorted(folder.glob("*.jar"))),
    ]  # fmt: skip
    argfile = out / "java.txt"
    # Java 用 Windows 的字碼頁讀這個檔案。
    argfile.write_text("\n".join(f'"{word}"'.replace("\\", "\\\\") for word in words), "mbcs")
    ran = subprocess.run([java, "-Dfile.encoding=UTF-8", "-Dstdout.encoding=UTF-8", f"@{argfile}"], cwd=out, capture_output=True, text=True, encoding="utf-8", errors="replace")
    # 遊戲自己的記錄也在裡面，只看這兩種。
    lines = [line.split("\t", 2) for line in ran.stdout.splitlines()]
    shown = {line[1]: line[2] for line in lines if line[0] == "key" and len(line) == 3}
    fits = next((line[1] for line in lines if line[0] == "compatibility"), None)
    if not shown:
        return [f"沒有結果：{ran.stderr[-2000:]}"]
    wrong = [f"{key}：顯示「{shown.get(key)}」，應該是「{text}」" for key, text in expected.items() if not same(shown.get(key), text)]
    return wrong + ([] if fits == "yes" else [f"遊戲說資源包不相容（{fits}）"])


def same(shown: str | None, text: str) -> bool:
    """遊戲讀取時會把 %d、%.2f 換成 %s。"""
    plain = text.replace("\n", "\\n").replace("%d", "%s").replace("%.2f", "%s")
    return shown == plain


def main() -> int:
    chosen = sys.argv[1:] or list(VERSIONS)
    failed = tried = 0
    for version in chosen:
        if not game(version):
            print(f"{version}：這台電腦沒有裝，略過")
            continue
        tried += 1
        with tempfile.TemporaryDirectory(prefix="檢查 資源包-") as folder:
            wrong = check(version, Path(folder))
        print(f"{version}：{'全部正確' if not wrong else '有問題'}")
        for line in wrong:
            print(f"  {line}")
        failed += bool(wrong)
    return 1 if failed or not tried else 0


if __name__ == "__main__":
    sys.exit(main())
