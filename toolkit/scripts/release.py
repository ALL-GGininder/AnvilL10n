"""把 npm run pack 的結果壓縮成發佈檔，並寫出兩個發佈檔的 SHA-256。

    npm run release        先做 npm run pack，再執行這支程式

結果在 toolkit/dist/（不進版控）：

    AnvilKit-<版本>-windows-x64.zip   最上層是 AnvilKit/
    SHA256SUMS.txt                    上面這一個和 ../dist/ 的元件 zip

檔案的順序與時間固定，內容相同時 zip 就相同。
"""

import hashlib
import json
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FOLDER = ROOT / "dist/AnvilKit"
TOP = {"anvilkit.exe", "WebView2Loader.dll", "licenses", "讀我.txt"}


def main() -> None:
    lock = json.loads((ROOT / "component.lock.json").read_text(encoding="utf-8"))
    version = json.loads((ROOT / "package.json").read_text(encoding="utf-8"))["version"]
    component = ROOT.parent / "dist" / f"{lock['name']}-component-{lock['version']}.zip"

    found = {path.name for path in FOLDER.iterdir()} if FOLDER.exists() else set()
    if found != TOP:
        sys.exit(f"{FOLDER} 的內容不對，不能發佈。請重新執行 npm run pack。多或少的是：{'、'.join(sorted(found ^ TOP))}")
    if not component.exists() or _sha256(component) != lock["sha256"]:
        sys.exit(f"{component} 和 component.lock.json 不符，不能發佈。請先重新執行 tools/package.py --release。")
    if lock["sha256"].encode() not in (FOLDER / "anvilkit.exe").read_bytes():
        sys.exit("anvilkit.exe 不是用目前的 component.lock.json 建置的。請重新執行 npm run pack。")

    target = ROOT / "dist" / f"AnvilKit-{version}-windows-x64.zip"
    files = {f"AnvilKit/{path.relative_to(FOLDER).as_posix()}": path for path in FOLDER.rglob("*") if path.is_file()}
    with zipfile.ZipFile(target, "w") as file:
        for name in sorted(files):
            info = zipfile.ZipInfo(name, (2026, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED  # 中文檔名由 zipfile 標示成 UTF-8
            file.writestr(info, files[name].read_bytes(), compresslevel=9)

    sums = ROOT / "dist/SHA256SUMS.txt"
    sums.write_text("".join(f"{_sha256(path)}  {path.name}\n" for path in (target, component)), encoding="utf-8", newline="\n")
    for path in (target, component):
        print(f"{path}\n  {path.stat().st_size:,} 位元組  SHA-256 {_sha256(path)}")
    print(f"已寫出 {sums}")


def _sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


if __name__ == "__main__":
    main()
