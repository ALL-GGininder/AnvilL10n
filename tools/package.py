"""把元件打包成資料夾形式的執行檔，以及發佈用的 zip。

    .venv\\Scripts\\python.exe tools\\package.py

結果在 dist/（不進版控）：

    anvill10n-component/                 元件；component.json 列出每個檔案的 SHA-256
    anvill10n-component-<版本>.zip       同樣的內容
    component.lock.json                  zip 的大小與 SHA-256，格式和 toolkit/component.lock.json 相同
    SHA256SUMS.txt                       zip 的 SHA-256，和 zip 一起放到元件的發佈頁

同樣的原始碼與套件，每次做出來的檔案都相同；本專案的文字檔一律用 LF 換行，不受 git 的 autocrlf 影響。
做完會檢查：打包進去的檔案只來自本專案、.venv 與 Python；每個套件都有授權文字；沒有本機的路徑。有一項
不對就失敗。

編進 .pyd 裡的程式庫，授權文字放在 tools/licenses/static/<名稱>.txt，照抄 crates.io 上同一個版本附的檔案。
還缺的會列出來；公開散佈前用 --release 檢查，有缺就失敗。
"""

import argparse
import ast
import hashlib
import json
import marshal
import os
import re
import shutil
import subprocess
import sys
import zipfile
from collections.abc import Iterator
from importlib.metadata import Distribution, distribution, distributions
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
TOOLS = REPO / "tools"
NAME = "anvill10n-component"
MANIFEST = "component.json"
LOCK = "component.lock.json"
SUMS = "SHA256SUMS.txt"
LICENSES = "licenses"
MISSING = "授權文字待補"
TIME = 1_767_225_600  # 2026-01-01；檔案裡的時間固定，結果才會每次相同
OWN = (REPO / "src", TOOLS, REPO / "LICENSE")  # 本專案的檔案；取出時的換行可能被 git 換成 CRLF
STATIC = TOOLS / "licenses/static"
# 只在編譯時執行、不會編進 .pyd 的 Rust 套件
_BUILD_ONLY = re.compile(r"syn|quote|proc-macro2|unicode-ident|heck|synstructure|displaydoc|enum_dispatch|.+[-_](derive|macros?|macros?-(backend|support)|macro-support)")
# 編進 .pyd 的 C 程式庫，套件自己沒有附授權文字的：套件 → （名稱, 授權, 原始碼）
_C_LIBRARIES = {"lz4": ("lz4", "BSD-2-Clause", "https://github.com/lz4/lz4")}
_LICENSE = re.compile(r"LICEN[CS]E|COPYING|NOTICE|AUTHORS", re.I)


class PackageError(Exception):
    """做出來的元件不能用。"""


def system_only() -> dict[str, str]:
    """PATH 只剩系統資料夾，也沒有 Python 相關變數的環境。"""
    system = Path(os.environ["SystemRoot"])
    keep = ("SystemRoot", "SystemDrive", "TEMP", "TMP", "APPDATA", "LOCALAPPDATA", "USERPROFILE", "ComSpec", "PATHEXT")
    folders = (system / "System32", system, system / "System32/Wbem", system / "System32/WindowsPowerShell/v1.0")
    return {key: os.environ[key] for key in keep if key in os.environ} | {"PATH": os.pathsep.join(map(str, folders))}


def build(out: Path, work: Path) -> Path:
    """做出元件資料夾，回傳它的位置。out 裡的舊結果會被取代。"""
    from anvill10n import __version__

    shutil.rmtree(work, ignore_errors=True)
    work.mkdir(parents=True)
    entry, info = work / f"{NAME}.py", work / "version.txt"
    entry.write_text("from anvill10n.cli import main\n\nraise SystemExit(main())\n", encoding="utf-8")
    info.write_text(_version_info(__version__), encoding="utf-8")
    # PATH 留著其他軟體時，PyInstaller 會從那裡收進多餘的 DLL
    environment = system_only() | {
        "ANVILL10N_ENTRY": str(entry), "ANVILL10N_VERSION_INFO": str(info), "PYINSTALLER_CONFIG_DIR": str(work / "cache"),
        "SOURCE_DATE_EPOCH": str(TIME), "PYTHONHASHSEED": "1",
    }  # fmt: skip
    folder = out / NAME
    _discard(folder)
    command = [sys.executable, "-m", "PyInstaller", "--noconfirm", "--distpath", out, "--workpath", work / "work", TOOLS / "component.spec"]
    log = work / "build.log"
    with log.open("wb") as file:
        result = subprocess.run(command, cwd=work, env=environment, stdout=file, stderr=subprocess.STDOUT)
    if result.returncode:
        raise PackageError(f"PyInstaller 失敗，記錄在 {log}")

    _tidy(folder)
    for path in (folder / "_internal/anvill10n").rglob("*"):
        if path.is_file():
            path.write_bytes(_unix(path.read_bytes()))
    _licenses(folder, _sources(work / "work/component", work))
    (folder / MANIFEST).write_text(json.dumps(manifest(folder), ensure_ascii=False, indent=1) + "\n", encoding="utf-8", newline="\n")
    if found := local_paths(folder):
        raise PackageError("有本機的路徑：" + "、".join(found))
    return folder


def manifest(folder: Path) -> dict:
    """component.json 的內容；名稱、版本與協定版本和 component_info 是同一個來源。"""
    from anvill10n import __version__
    from anvill10n.serve import NAME as SERVER
    from anvill10n.serve import PROTOCOL

    files = {path.relative_to(folder).as_posix(): path for path in sorted(folder.rglob("*")) if path.is_file()}
    return {
        "name": SERVER, "version": __version__, "protocol": PROTOCOL, "entry": f"{NAME}.exe",
        "files": {name: hashlib.sha256(path.read_bytes()).hexdigest() for name, path in files.items()},
    }  # fmt: skip


def _discard(folder: Path) -> None:
    """刪除舊的元件。先改名：有檔案正在使用時改名會失敗，資料夾維持完整。"""
    old = folder.with_name(f"{folder.name}.old")
    shutil.rmtree(old, ignore_errors=True)
    if folder.exists():
        try:
            folder.rename(old)
        except OSError as error:
            raise PackageError(f"舊的元件正在使用中，沒有變動。請先關閉正在執行的元件再試：{folder}") from error
        shutil.rmtree(old)


def pack(folder: Path) -> Path:
    """壓縮成發佈用的 zip，並寫出 component.lock.json 與 SHA256SUMS.txt。"""
    manifest = json.loads((folder / MANIFEST).read_text(encoding="utf-8"))
    path = folder.with_name(f"{folder.name}-{manifest['version']}.zip")
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as file:
        for name in (MANIFEST, *manifest["files"]):
            info = zipfile.ZipInfo(name, (2026, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            file.writestr(info, (folder / name).read_bytes(), compresslevel=9)
    data = path.read_bytes()
    lock = {key: manifest[key] for key in ("name", "version", "protocol")}
    lock |= {"url": "", "sha256": hashlib.sha256(data).hexdigest(), "size": len(data)}
    folder.with_name(LOCK).write_text(json.dumps(lock, indent=2) + "\n", encoding="utf-8", newline="\n")
    folder.with_name(SUMS).write_text(f"{lock['sha256']}  {path.name}\n", encoding="utf-8", newline="\n")
    return path


# ---------------------------------------------------------------- 內容


def _version_info(version: str) -> str:
    """檔案內容視窗看得到的說明；沒有說明的執行檔更容易被當成可疑程式。"""
    numbers = (*map(int, version.split(".")), 0)
    texts = {"FileDescription": "AnvilL10n 地圖翻譯元件", "FileVersion": version, "ProductName": "AnvilL10n", "ProductVersion": version}
    strings = ", ".join(f"StringStruct({key!r}, {value!r})" for key, value in texts.items())
    return (
        f"VSVersionInfo(ffi=FixedFileInfo(filevers={numbers}, prodvers={numbers}), kids=["
        f"StringFileInfo([StringTable('040404B0', [{strings}])]), VarFileInfo([VarStruct('Translation', [0x0404, 1200])])])\n"
    )


def _tidy(folder: Path) -> None:
    """套件的安裝紀錄只留執行時會讀的；授權文字另外放。"""
    for info in folder.rglob("*.dist-info"):
        for path in sorted(info.rglob("*"), reverse=True):
            if path.is_dir():
                path.rmdir()
            elif path.name not in ("METADATA", "entry_points.txt"):
                path.unlink()


def _sources(work: Path, own: Path) -> set[Path]:
    """打包進去的每個檔案原本在哪裡；來源不對就失敗。"""
    allowed = [REPO / "src", own, Path(sys.prefix), Path(sys.base_prefix)]
    found = set()
    for name in ("PYZ-00.toc", "COLLECT-00.toc", "PKG-00.toc"):
        for _, source, kind in _entries(ast.literal_eval((work / name).read_text(encoding="utf-8"))):
            if not source or source == "-" or kind == "OPTION":
                continue
            path = Path(source)
            if not any(path.is_relative_to(folder) for folder in allowed):
                raise PackageError(f"收進了不該有的檔案：{path}")
            found.add(path)
    return found


def _entries(value) -> Iterator[tuple]:
    """toc 檔裡的（名稱, 來源, 種類）；外層的結構每種檔案不同。"""
    if isinstance(value, tuple) and len(value) == 3 and all(isinstance(part, str) for part in value):
        yield value
    elif isinstance(value, (tuple, list)):
        for part in value:
            yield from _entries(part)


def _licenses(folder: Path, sources: set[Path]) -> None:
    """放進每個套件的授權文字，並列出清單。"""
    owners = {Path(str(dist.locate_file(file))).resolve(): dist for dist in distributions() for file in dist.files or ()}
    site = Path(sys.prefix) / "Lib/site-packages"
    pyinstaller = distribution("pyinstaller")  # 執行檔的啟動程式
    used: dict[str, Distribution] = {pyinstaller.name: pyinstaller}
    packages = set()  # 用到的最上層資料夾；pywin32 等一個套件裝了好幾個資料夾，授權文字也放在裡面
    for path in sources:
        if dist := owners.get(path.resolve()):
            used[dist.name] = dist
            packages.add(path.relative_to(site).parts[0])
        elif path.is_relative_to(site):
            raise PackageError(f"不知道這個檔案屬於哪個套件：{path}")

    target = folder / LICENSES
    lines = [
        "AnvilL10n 地圖翻譯元件以 GNU AGPL 第 3 版授權（AGPL-3.0-only），不提供任何擔保，全文在 AnvilL10n/LICENSE。",
        "原始碼：https://github.com/ALL-GGininder/AnvilL10n", "",
        "元件包含以下第三方程式，都沒有修改過，授權全文在同一個資料夾。",
        "Python 套件的原始碼可以在 https://pypi.org/project/<名稱>/<版本>/ 取得。", "",
    ]  # fmt: skip
    lines += [f"Python {sys.version.split()[0]}：PSF License（Python/，包含內建的 OpenSSL、expat、libffi、zlib 等）"]
    _copy(REPO / "LICENSE", target / "AnvilL10n/LICENSE")
    _copy(Path(sys.base_prefix) / "LICENSE.txt", target / "Python/LICENSE.txt")
    _copy(TOOLS / "licenses/Python-incorporated-software.txt", target / "Python/incorporated-software.txt")
    for name, dist in sorted(used.items(), key=lambda item: item[0].lower()):
        texts = [
            Path(str(dist.locate_file(file))) for file in dist.files or ()
            if _LICENSE.search(file.name) and file.suffix not in (".py", ".pyc")
            and (file.parts[0] in packages or file.parts[0].endswith(".dist-info"))
        ]  # fmt: skip
        if not texts:
            raise PackageError(f"{name} 沒有授權文字")
        for path in texts:
            info = next((parent for parent in path.parents if parent.name.endswith(".dist-info")), site)
            relative = path.relative_to(info)
            _copy(path, target / name / (Path(*relative.parts[1:]) if relative.parts[0] == "licenses" else relative))
        get = dist.metadata.get
        classifiers = [value.split(" :: ")[-1] for value in dist.metadata.get_all("Classifier", []) if value.startswith("License ::")]
        stated = get("License-Expression") or get("License", "").strip().split("\n")[0] or "、".join(classifiers)
        lines.append(f"{name} {dist.version}：{stated or '見授權文字'}（{name}/）")
    for path in (REPO / "src/anvill10n/licenses").iterdir():
        _copy(path, target / "OpenCC" / path.name)
    lines.append("OpenCC 的字典（簡體字對照表）：Apache-2.0（OpenCC/）")
    lines += _static(target / "static", used)
    (target / "README.txt").write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")


def _static(target: Path, used: dict[str, Distribution]) -> list[str]:
    """編進 .pyd 裡的程式庫：放進授權文字，回傳清單。Rust 的部分依套件附的 SBOM。"""
    lines = ["", "以下程式庫已經編進套件的 .pyd，沒有修改過，授權文字在 static/。有多種授權可選時，採用列出的那一種。"]
    parts = {(name, None, stated, source, owner) for owner, (name, stated, source) in _C_LIBRARIES.items() if owner in used}
    for owner, dist in used.items():
        for file in dist.files or ():
            if file.parent.name != "sboms" or not file.name.endswith(".cyclonedx.json"):
                continue
            bill = json.loads(Path(str(dist.locate_file(file))).read_text(encoding="utf-8"))
            parts |= {
                (item["name"], item["version"], item["licenses"][0]["expression"], f"https://crates.io/crates/{item['name']}/{item['version']}", owner)
                for item in bill["components"]
                if item.get("scope") != "excluded" and not _BUILD_ONLY.fullmatch(item["name"])
            }
    for name, version, stated, source, owner in sorted(parts, key=lambda part: (part[4].lower(), part[0], part[1] or "")):
        options = stated.split(" OR ")
        # 選 Apache-2.0 只需要附上授權全文；其他授權要附上各自的著作權聲明
        chosen = next((one for one in ("Apache-2.0", "Unicode-3.0") if one in options), None)
        text = STATIC / f"{chosen or name}.txt"
        if text.is_file():
            _copy(text, target / text.name)
        note = f"static/{text.name}" if text.is_file() else MISSING
        lines.append(f"{owner} 內的 {' '.join(filter(None, (name, version)))}：{chosen or stated}（{note}），{source}")
    if any(version for _, version, *_ in parts):
        lines.append("Rust 標準函式庫：Apache-2.0，其中 compiler-builtins 另有 LLVM 例外條款（static/Apache-2.0.txt、static/LLVM-exception.txt）")
        for name in ("Apache-2.0.txt", "LLVM-exception.txt"):
            _copy(STATIC / name, target / name)
    if "cryptography" in used:
        lines.append("cryptography 內的 OpenSSL：Apache-2.0（static/Apache-2.0.txt）")
    return lines


def missing_licenses(folder: Path) -> list[str]:
    """還沒有附上授權文字的程式庫。"""
    lines = (folder / LICENSES / "README.txt").read_text(encoding="utf-8").splitlines()
    return [line for line in lines if MISSING in line]


def _copy(source: Path, target: Path) -> None:
    data = source.read_bytes()
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_bytes(_unix(data) if any(map(source.is_relative_to, OWN)) else data)


def _unix(data: bytes) -> bytes:
    """本專案的文字檔換成 LF，和 git 裡的內容相同；二進位檔不變。"""
    return data if b"\0" in data else data.replace(b"\r\n", b"\n")


# ---------------------------------------------------------------- 本機路徑


def local_paths(folder: Path) -> list[str]:
    """含有本機路徑或使用者名稱的檔案，包括執行檔裡壓縮過的模組。"""
    texts = {str(path) for path in (Path.home(), REPO, REPO.parent, Path(sys.prefix), Path(sys.base_prefix))}
    texts |= {text.replace("\\", "/") for text in texts} | {text.replace("\\", "\\\\") for text in texts}
    if len(Path.home().name) >= 4:  # 太短的名稱會剛好和別的內容相同
        texts.add(Path.home().name)
    wanted = [text.lower().encode(code) for text in texts for code in ("utf-8", "utf-16-le")]
    return [name for name, data in _contents(folder) if any(text in data.lower() for text in wanted)]


def _contents(folder: Path) -> Iterator[tuple[str, bytes]]:
    from PyInstaller.archive.readers import CArchiveReader

    for path in sorted(folder.rglob("*")):
        if not path.is_file():
            continue
        name = path.relative_to(folder).as_posix()
        yield name, path.read_bytes()
        if path.suffix == ".zip":
            with zipfile.ZipFile(path) as file:
                yield from ((f"{name}/{inner}", file.read(inner)) for inner in file.namelist())
        if path.name == f"{NAME}.exe":
            archive = CArchiveReader(str(path))
            for inner, entry in archive.toc.items():
                if entry[-1] != "z":
                    yield f"{name}/{inner}", archive.extract(inner)
                    continue
                modules = archive.open_embedded_archive(inner)
                for module in modules.toc:
                    yield f"{name}/{module}", marshal.dumps(modules.extract(module))


def total(folder: Path) -> tuple[int, int]:
    """檔案數與大小。"""
    sizes = [path.stat().st_size for path in folder.rglob("*") if path.is_file()]
    return len(sizes), sum(sizes)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out", type=Path, default=REPO / "dist", help="產物的資料夾；預設是 %(default)s")
    parser.add_argument("--work", type=Path, default=REPO / "cache/package", help="中間檔；預設是 %(default)s")
    parser.add_argument("--release", action="store_true", help="公開散佈用；授權文字有缺就失敗，不產生 zip")
    arguments = parser.parse_args()
    try:
        folder = build(arguments.out.resolve(), arguments.work.resolve())
        missing = missing_licenses(folder)
        if missing:
            print(f"有 {len(missing)} 個程式庫的授權文字待補，補齊前不能公開散佈：", *missing, sep="\n  ", file=sys.stderr)
            if arguments.release:
                raise PackageError(f"請把授權文字放到 {STATIC}（檔名是 <名稱>.txt）再試")
    except PackageError as error:
        print(f"錯誤：{error}", file=sys.stderr)
        return 1
    package = pack(folder)
    files, size = total(folder)
    print(f"資料夾：{folder}（{files} 個檔案，{size:,} 位元組）")
    print(f"zip：{package}（{package.stat().st_size:,} 位元組）")
    print(f"SHA-256：{json.loads(package.with_name(LOCK).read_text(encoding='utf-8'))['sha256']}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
