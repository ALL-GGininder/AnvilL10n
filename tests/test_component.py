"""打包成元件：不需要 numpy，以及打包工具的檢查。執行檔本身由 tools/accept.py A4 驗收。"""

import hashlib
import json
import re
import subprocess
import sys
import tomllib
import zipfile
from pathlib import Path

import pytest
from agents import run, ui
from build_maps import build

from anvill10n import __version__

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "tools"))

import package  # noqa: E402

# 沒有安裝 numpy 的樣子；openpyxl 等套件會自己避開
NO_NUMPY = "import sys; sys.modules['numpy'] = None\n"


def python(code: str, *arguments: object, prepare: str = NO_NUMPY) -> list:
    """在另一個程序執行，回傳它印出的 JSON。"""
    command = [sys.executable, "-X", "utf8", "-c", prepare + code, *map(str, arguments)]
    result = subprocess.run(command, cwd=ROOT, capture_output=True, encoding="utf-8")
    assert result.returncode == 0, result.stderr
    return json.loads(result.stdout.splitlines()[-1])


ARRAYS = """
import io, json
import nbtlib
from nbtlib import ByteArray, Compound, IntArray, parse_nbt
tag = parse_nbt("{a:[B;1b,-2b,127b],b:[I;1,-5,2147483647],c:[L;1l,-9223372036854775808l],d:[I;],e:[5,6]}")
seen = [tag.snbt(), tag.unpack(json=True), repr(IntArray([7])[0]), ByteArray(length=2).snbt()]
for order in ("big", "little"):
    data = io.BytesIO()
    tag.write(data, byteorder=order)
    data.seek(0)
    back = Compound.parse(data, byteorder=order)
    seen += [data.getvalue().hex(), back.snbt(), back["c"][1:].tolist(), [type(item).__name__ for item in back["a"]]]
try:
    ByteArray([200])
except OverflowError:
    seen.append("overflow")
print(json.dumps(seen))
"""


def test_nbt_arrays_are_the_same_without_numpy():
    pytest.importorskip("numpy")
    light = python(ARRAYS, prepare=NO_NUMPY + "import anvill10n.nbtlib_light\n")
    assert light == python(ARRAYS, prepare="")
    assert light[0].startswith("{a: [B; 1B, -2B, 127B]") and light[-1] == "overflow"


def test_everything_runs_without_numpy(tmp_path):
    """元件沒有附 numpy：匯入、翻譯、產生地圖、表格、圖片的模組與伺服器都要能用。"""
    source = build("snbt_1_21_8", tmp_path / "source")
    steps = python(
        """
import json, sys
from pathlib import Path
import anvill10n.serve
from anvill10n.cli import main
from anvill10n.media import mapart, ocr, redraw
source, root = sys.argv[1:]
demo, table = f"{root}/demo", f"{root}/table.xlsx"
steps = [
    ["scan", source, "--name", "demo", "--workspaces", root], ["extract", demo], ["translate", demo, "--engine", "fake"],
    ["glossary", demo, "--lock"], ["build", demo], ["export-table", demo, table], ["import-table", demo, table], ["visual", demo, "--no-images"],
]
results = [main(step) for step in steps]
print(json.dumps([results, sys.modules["numpy"] is None]))
""",
        source, tmp_path / "root",
    )  # fmt: skip
    assert steps == [[0] * 8, True]


def test_loading_nbtlib_leaves_the_real_numpy_alone():
    pytest.importorskip("numpy")
    code = "import json, anvill10n.extract, numpy; print(json.dumps([hasattr(numpy, 'linspace'), numpy.asarray([1, 2]).sum().item()]))"
    assert python(code, prepare="") == python(code, prepare="import numpy\n") == [True, 3]


@pytest.mark.parametrize("code", ["utf-8", "utf-16-le"])
def test_local_paths_are_found(tmp_path, monkeypatch, code):
    # runneradmin 是官方檔案裡本來就有的名稱；在 GitHub 上執行時，這台電腦的使用者剛好也叫這個
    monkeypatch.setenv("USERPROFILE", r"C:\Users\someone")
    (tmp_path / "clean.txt").write_text(r"C:\Windows\System32 與 C:\Users\runneradmin\x", encoding="utf-8")
    assert package.local_paths(tmp_path) == []
    data = b"\0\1" + str(Path.home() / "x.py").upper().encode(code)
    (tmp_path / "program.dll").write_bytes(data)
    with zipfile.ZipFile(tmp_path / "library.zip", "w", zipfile.ZIP_DEFLATED) as file:
        file.writestr("module.pyc", data)
        file.writestr("other.pyc", str(ROOT).replace("\\", "/"))
    # 壓縮過的內容要解開才看得到
    assert package.local_paths(tmp_path) == ["library.zip/module.pyc", "library.zip/other.pyc", "program.dll"]


def test_libraries_inside_packages_have_licenses(tmp_path, monkeypatch):
    """編進 .pyd 的程式庫：有文字的要附上，沒有的要列出來，不能當作齊全。"""
    used = {name: package.distribution(name) for name in ("cryptography", "pydantic_core", "rpds-py", "lz4")}
    folder = tmp_path / package.LICENSES
    lines = package._static(folder / "static", used)
    folder.mkdir(exist_ok=True)
    (folder / "README.txt").write_text("\n".join(lines), encoding="utf-8")
    named = {match for line in lines for match in re.findall(r"static/[\w.-]+\.txt", line)}
    assert named == {path.relative_to(folder).as_posix() for path in folder.glob("static/*")}
    assert any("asn1 " in line and "BSD-3-Clause" in line for line in lines)
    assert any("foldhash" in line and "static/foldhash.txt" in line for line in lines)
    assert not any(" syn " in line or "pyo3-macros" in line for line in lines)  # 不會編進去
    assert package.missing_licenses(tmp_path) == []  # 公開散佈前必須齊全
    # 通用的全文沒有個別的著作權聲明；zmij 附的 MIT 授權檔原本就沒有寫
    for name in named - {"static/Apache-2.0.txt", "static/LLVM-exception.txt", "static/zmij.txt"}:
        assert "Copyright" in (folder / name).read_text(encoding="utf-8"), name  # 各自的著作權聲明

    monkeypatch.setattr(package, "STATIC", tmp_path / "empty")
    (tmp_path / "empty").mkdir()
    for name in ("Apache-2.0.txt", "LLVM-exception.txt"):
        (tmp_path / "empty" / name).write_text("x")
    lines = package._static(folder / "static", used)
    (folder / "README.txt").write_text("\n".join(lines), encoding="utf-8")
    missing = package.missing_licenses(tmp_path)
    assert missing and any("asn1 " in line for line in missing) and any("lz4 內的 lz4：" in line for line in missing)


def test_version_has_one_source(tmp_path):
    """component_info、component.json、執行檔的說明與 pyproject.toml 都是同一個版本。"""
    (tmp_path / "a.txt").write_text("x")
    manifest = package.manifest(tmp_path)

    async def scenario(call):
        return await call("component_info")

    info = run(scenario, ui(tmp_path))
    assert {key: info[key] for key in ("name", "version", "protocol")} == {key: manifest[key] for key in ("name", "version", "protocol")}
    assert info["version"] == __version__ == "1.2.3"
    assert f"'FileVersion', '{__version__}'" in package._version_info(__version__)
    project = tomllib.loads((ROOT / "pyproject.toml").read_text(encoding="utf-8"))
    assert "version" not in project["project"] and "version" in project["project"]["dynamic"]
    assert project["tool"]["setuptools"]["dynamic"]["version"] == {"attr": "anvill10n.__version__"}


def test_project_license_is_the_same_everywhere():
    """授權全文和各個設定檔標示的相同；全文不能改字。"""
    text = (ROOT / "LICENSE").read_bytes().replace(b"\r\n", b"\n")
    assert hashlib.sha256(text).hexdigest() == "0d96a4ff68ad6d4b6f1f30f713b18d5184912ba8dd389f86aa7710db079abcb0"
    stated = [
        tomllib.loads((ROOT / "pyproject.toml").read_text(encoding="utf-8"))["project"]["license"],
        tomllib.loads((ROOT / "toolkit/Cargo.toml").read_text(encoding="utf-8"))["workspace"]["package"]["license"],
        json.loads((ROOT / "toolkit/package.json").read_text(encoding="utf-8"))["license"],
    ]
    assert stated == ["AGPL-3.0-only"] * 3


def test_line_endings_of_the_checkout_do_not_matter(tmp_path, monkeypatch):
    """git 在 Windows 可能把文字檔取出成 CRLF；元件的內容仍然要相同。"""
    results = []
    for name, ending in (("lf", b"\n"), ("crlf", b"\r\n")):
        repo = tmp_path / name
        for folder in ("src/anvill10n/licenses", "tools/licenses/static"):
            (repo / folder).mkdir(parents=True)
        text = ending.join([b"Copyright", b"", b"All rights reserved", b""])
        for file in ("src/anvill10n/licenses/OpenCC.txt", "tools/licenses/static/lz4.txt"):
            (repo / file).write_bytes(text)
        monkeypatch.setattr(package, "OWN", (repo / "src", repo / "tools"))
        out = tmp_path / f"out-{name}"
        package._copy(repo / "src/anvill10n/licenses/OpenCC.txt", out / "a.txt")
        package._copy(repo / "tools/licenses/static/lz4.txt", out / "b.txt")
        results.append([(out / file).read_bytes() for file in ("a.txt", "b.txt")])
    assert results[0] == results[1] and b"\r" not in results[1][0]
    # 別人的檔案原樣保留；二進位檔裡剛好有 CRLF 也不能動
    (tmp_path / "other.txt").write_bytes(b"a\r\nb")
    package._copy(tmp_path / "other.txt", tmp_path / "copy.txt")
    assert (tmp_path / "copy.txt").read_bytes() == b"a\r\nb"
    assert package._unix(b"\0\r\n") == b"\0\r\n"


def test_release_needs_every_license(tmp_path, monkeypatch, capsys):
    def build(out, work):
        (out / package.LICENSES).mkdir(parents=True, exist_ok=True)
        (out / package.LICENSES / "README.txt").write_text(f"甲 內的 乙：MIT（{package.MISSING}）\n", encoding="utf-8")
        return out

    monkeypatch.setattr(package, "build", build)
    monkeypatch.setattr(package, "pack", lambda folder: pytest.fail("授權不齊時不能產生 zip"))
    monkeypatch.setattr(sys, "argv", ["package.py", "--out", str(tmp_path), "--release"])
    assert package.main() == 1
    assert "甲 內的 乙" in capsys.readouterr().err


def test_old_component_in_use_is_left_complete(tmp_path):
    folder = tmp_path / package.NAME
    (folder / "a").mkdir(parents=True)
    for name in ("a/1.txt", "b.pyd", "c.txt"):
        (folder / name).write_bytes(b"x")
    with (folder / "b.pyd").open("rb"), pytest.raises(package.PackageError, match="沒有變動"):
        package._discard(folder)
    assert package.total(folder) == (3, 3)
    package._discard(folder)
    assert list(tmp_path.iterdir()) == []


def test_environment_for_building_has_only_system_folders(monkeypatch):
    monkeypatch.setenv("PYTHONPATH", "somewhere")
    environment = package.system_only()
    assert not [name for name in environment if name.upper().startswith("PYTHON")]
    windows = Path(environment["SystemRoot"])
    assert all(Path(folder).is_relative_to(windows) for folder in environment["PATH"].split(";"))
