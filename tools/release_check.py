"""CI 與發佈流程的核對。只用標準函式庫，不需要 .venv，任何系統都能執行。

    python tools/release_check.py versions                    主程式各處的版本是否相同，元件的網址是否正確
    python tools/release_check.py bumped                      元件的內容改變時，版本有沒有跟著升
    python tools/release_check.py fetch                       把 component.lock.json 指定的元件下載到 dist/，並核對
    python tools/release_check.py ready app 4.0.0             可不可以做發佈草稿；元件是 ready component 1.2.3
    python tools/release_check.py notes app <檔案的資料夾>    印出發佈說明的草稿，填好版本、大小和 SHA-256
    python tools/release_check.py draft app <release.json> <檔案的資料夾>    公開之前，核對草稿
    python tools/release_check.py latest 4.0.0                這一版要不要標成 Latest（true 或 false）

主程式的測試版寫成 4.0.0-rc.1：發佈成 Pre-release，不會變成 Latest，README 和使用說明照樣指到正式版。

--root 可以指定另一份原始碼，例如從 v3.0.2 開的修正分支：那裡沒有這支程式。流程的說明在 docs/dev/開發.md。
"""

import argparse
import hashlib
import json
import re
import subprocess
import sys
import tomllib
import urllib.request
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
RELEASES = "https://github.com/ALL-GGininder/AnvilL10n/releases"
SUMS = "SHA256SUMS.txt"
TODO = "（待填"
STABLE = r"\d+\.\d+\.\d+"
VERSION = STABLE + r"(?:-rc\.[1-9]\d*)?"  # 測試版只有主程式有
# 會放進元件的檔案。requirements.lock 另外比，因為裡面也有只給測試用的套件
CONTENT = ("src", "LICENSE", "tools/component.spec", "tools/licenses")
TAG = {"app": "v{}", "component": "component-v{}"}
TEST_VERSION = "測試版"  # 測試版的 讀我.txt 要寫，正式版不能留著
ZIP = {"app": "AnvilKit-{}-windows-x64.zip", "component": "anvill10n-component-{}.zip"}


class Problems(Exception):
    """核對沒有通過；每一項是一個原因。"""


def _stop_if(problems: list[str]) -> None:
    if problems:
        raise Problems(*problems)


def _git(root: Path, *arguments: str) -> str:
    return subprocess.run(["git", "-C", root, *arguments], check=True, capture_output=True, encoding="utf-8").stdout


def _text(root: Path, name: str) -> str:
    return (root / name).read_text(encoding="utf-8")


def _number(version: str) -> tuple[int, ...]:
    return tuple(map(int, version.split(".")))


def is_test(version: str) -> bool:
    return "-" in version


def _final(version: str) -> str:
    """測試版之後要發佈的正式版；測試紀錄用它的名稱。"""
    return version.partition("-")[0]


# ---------------------------------------------------------------- 版本


def app_version(root: Path) -> str:
    return json.loads(_text(root, "toolkit/package.json"))["version"]


def component_version(root: Path) -> str:
    return re.search(r'^__version__ = "(.+)"$', _text(root, "src/anvill10n/__init__.py"), re.M)[1]


def component_lock(root: Path) -> dict:
    return json.loads(_text(root, "toolkit/component.lock.json"))


def versions(root: Path) -> None:
    """改版本號要一起改的地方。清單和 CLAUDE.md 的「改主程式的版本號」相同。"""
    version, problems = app_version(root), []
    if not re.fullmatch(VERSION, version):
        raise Problems(f"toolkit/package.json 的版本要是三個數字，測試版後面加 -rc.1：{version}")
    package = json.loads(_text(root, "toolkit/package-lock.json"))
    cargo = tomllib.loads(_text(root, "toolkit/Cargo.toml"))
    guide = _text(root, "toolkit/讀我.txt")
    found = {
        "toolkit/package-lock.json 最上面": package["version"],
        "toolkit/package-lock.json 的 packages": package["packages"][""]["version"],
        "toolkit/Cargo.toml": cargo["workspace"]["package"]["version"],
        "toolkit/讀我.txt 的第一行": guide.partition("\n")[0].removeprefix("AnvilKit "),
    }
    # 沒有 source 的就是 repo 自己的 crate
    crates = [item for item in tomllib.loads(_text(root, "toolkit/Cargo.lock"))["package"] if "source" not in item]
    found |= {f"toolkit/Cargo.lock 的 {item['name']}": item["version"] for item in crates}
    problems += [f"{place}是 {value}，toolkit/package.json 是 {version}" for place, value in found.items() if value != version]

    lock = component_lock(root)
    url = f"{RELEASES}/download/{TAG['component']}/{ZIP['component']}".format(lock["version"], lock["version"])
    if lock["url"] != url:
        problems.append(f"component.lock.json 的 url 應該是 {url}")
    problems += _links(root, ["toolkit/讀我.txt"], version, lock["version"])
    current = component_version(root)
    if _number(current) < _number(lock["version"]):
        problems.append(f"元件的版本是 {current}，比 component.lock.json 的 {lock['version']} 舊")
    _stop_if(problems)
    print(f"主程式 {version}，{len(found) + 1} 處相同；使用元件 {lock['version']}，原始碼是元件 {current}")


def _links(root: Path, names: list[str], version: str, component: str) -> list[str]:
    """文件裡的發佈頁網址和檔名，指到別的版本的。"""
    patterns = {
        rf"releases/tag/v({VERSION})": version, rf"AnvilKit-({VERSION})-windows": version,
        rf"acceptance/v({VERSION})\.md": version, rf"component-v({VERSION})": component, rf"anvill10n-component-({VERSION})\.zip": component,
    }  # fmt: skip
    return [
        f"{name} 第 {number} 行寫的是 {match[0]}，應該是 {expected}"
        for name in names
        for number, line in enumerate(_text(root, name).splitlines(), 1)
        for pattern, expected in patterns.items()
        for match in re.finditer(pattern, line)
        if match[1] != expected
    ]


# ---------------------------------------------------------------- 元件


def _tagged(root: Path, tag: str) -> str | None:
    """tag 指到的 commit；沒有這個 tag 就是 None。"""
    done = subprocess.run(["git", "-C", root, "rev-parse", "-q", "--verify", f"refs/tags/{tag}^{{commit}}"], capture_output=True, encoding="utf-8")
    return done.stdout.strip() or None


def _locked(text: str, project: str) -> set[str]:
    """requirements.lock 的套件，不含 pyproject.toml 裡只給測試用的。"""
    only_tests = {item.partition("==")[0] for item in tomllib.loads(project)["project"]["optional-dependencies"]["dev"]}
    return {line for line in text.splitlines() if line and not line.startswith("#") and line.partition("==")[0] not in only_tests}


def bumped(root: Path) -> None:
    """已經裝過的人只看版本：內容改了、版本沒升，他們就不會更新。"""
    version = component_version(root)
    tag = TAG["component"].format(version)
    if not _tagged(root, tag):
        print(f"元件 {version} 還沒發佈，不用比較")
        return
    changed = _git(root, "-c", "core.quotePath=false", "diff", "--name-only", tag, "--", *CONTENT).split("\n")[:-1]
    old, new = (_locked(text, project) for text, project in (
        (_git(root, "show", f"{tag}:requirements.lock"), _git(root, "show", f"{tag}:pyproject.toml")),
        (_text(root, "requirements.lock"), _text(root, "pyproject.toml")),
    ))  # fmt: skip
    changed += [f"requirements.lock 的 {line}" for line in sorted(old ^ new)]
    _stop_if([f"元件 {version} 已經發佈，內容又改了，要升 src/anvill10n/__init__.py 的版本。改到的是：", *changed] if changed else [])
    print(f"內容和已發佈的元件 {version} 相同")


def fetch(root: Path, folder: Path) -> Path:
    """下載 lock 指定的元件。抓不到就是還沒發佈，使用者也會抓不到。"""
    lock = component_lock(root)
    path = folder / ZIP["component"].format(lock["version"])
    if not path.is_file():
        try:
            with urllib.request.urlopen(lock["url"], timeout=60) as answer:
                data = answer.read()
        except OSError as error:
            raise Problems(f"下載不到元件 {lock['version']}（{error}）。要先發佈元件，再發佈主程式：{lock['url']}") from error
        folder.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
    if (size := path.stat().st_size, digest := _sha256(path)) != (lock["size"], lock["sha256"]):
        raise Problems(f"{path} 是 {size} 位元組、SHA-256 {digest}，和 component.lock.json 不同")
    print(f"元件 {lock['version']} 和 component.lock.json 相同：{path}")
    return path


def _sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


# ---------------------------------------------------------------- 發佈


def ready(root: Path, kind: str, version: str) -> None:
    """花時間建置之前，先確認文件和版本都準備好了。"""
    problems = []
    current = {"app": app_version, "component": component_version}[kind](root)
    if version != current:
        problems.append(f"輸入的版本是 {version}，原始碼是 {current}")
    if _tagged(root, tag := TAG[kind].format(current)):
        problems.append(f"{tag} 已經發佈過。發佈過的版本號不能重用，檔案也不能換")
    if kind == "app":
        versions(root)
        lock = component_lock(root)
        if component_version(root) != lock["version"]:
            problems.append(f"原始碼的元件是 {component_version(root)}，component.lock.json 還是 {lock['version']}：先發佈元件，再更新 lock")
        final, guide = _final(current), _text(root, "toolkit/讀我.txt")
        record = f"docs/acceptance/v{final}.md"
        has_record = (root / record).is_file()
        if not has_record:
            problems.append(f"沒有測試紀錄 {record}")
        if is_test(current):
            # 一般使用者還是用正式版，所以 README 和使用說明先不改
            if _tagged(root, TAG["app"].format(final)):
                problems.append(f"正式版 {final} 已經發佈過，不能再發佈它的測試版")
            if TEST_VERSION not in guide:
                problems.append(f"讀我.txt 沒有寫這是{TEST_VERSION}")
        else:
            pages = ["README.md", "docs/usage.md", *(path.relative_to(root).as_posix() for path in sorted((root / "docs/guide").glob("*.md")))]
            problems += _links(root, pages, current, lock["version"])
            pages += [record] * has_record
            problems += [f"{name} 還寫著「還沒發佈」" for name in pages if "還沒發佈" in _text(root, name)]
            if TEST_VERSION in guide:
                problems.append(f"讀我.txt 還寫著這是{TEST_VERSION}")
    _stop_if(problems)
    print(f"可以做 {tag} 的草稿")


def notes(root: Path, kind: str, folder: Path, templates: Path) -> str:
    """範本在 .github/release/。要由人寫的地方留著「（待填…）」，沒填完不能公開。"""
    version = {"app": app_version, "component": component_version}[kind](root)
    path = folder / ZIP[kind].format(version)
    values = {
        "version": version, "tag": TAG[kind].format(version), "record": f"v{_final(version)}.md",
        "notice": _notice(version) if is_test(version) else "", "component": component_lock(root)["version"],
        "file": path.name, "size": f"{path.stat().st_size:,}", "sha256": _sha256(path),
    }  # fmt: skip
    return re.sub(r"\{\{(\w+)\}\}", lambda match: values[match[1]], (templates / f"{kind}.md").read_text(encoding="utf-8"))


def _notice(version: str) -> str:
    return (
        f"> **這是 {_final(version)} 的測試版，不是正式版。**給願意幫忙測試的人；一般使用請下載[最新的正式版]({RELEASES}/latest)。\n"
        "> 用之前先備份要留的地圖、譯文和世界，伺服器請先開新的世界來試。\n\n"
    )


def draft(root: Path, kind: str, release: dict, folder: Path) -> None:
    """release 是 GitHub 的回答；folder 是從草稿下載的檔案；root 是草稿指定的 commit。"""
    version = {"app": app_version, "component": component_version}[kind](root)
    tag, name, problems = TAG[kind].format(version), ZIP[kind].format(version), []
    commit = _git(root, "rev-parse", "HEAD").strip()
    if not release["draft"]:
        problems.append("這一版已經公開了")
    if release["prerelease"] != is_test(version):
        problems.append(f"{version} {'要' if is_test(version) else '不能'}標成 Pre-release")
    if release["tag_name"] != tag:
        problems.append(f"草稿的 tag 是 {release['tag_name']}，原始碼是 {tag}")
    if release["target_commitish"] != commit:
        problems.append(f"草稿指定的是 {release['target_commitish']}，不是完整的 commit {commit}")
    if (existing := _tagged(root, tag)) not in (None, commit):
        problems.append(f"{tag} 已經指到別的 commit：{existing}")
    if TODO in release["body"]:
        problems.append(f"說明裡還有「{TODO}…）」沒有寫")

    files = {path.name for path in folder.iterdir()}
    if files != {name, SUMS}:
        raise Problems(*problems, f"草稿的檔案應該是 {name} 和 {SUMS}，現在是 {'、'.join(sorted(files)) or '沒有'}")
    digest = _sha256(folder / name)
    if (folder / SUMS).read_text(encoding="utf-8") != f"{digest}  {name}\n":
        problems.append(f"{SUMS} 和 {name} 不符")
    if digest not in release["body"]:
        problems.append(f"說明裡沒有這個檔案的 SHA-256：{digest}")
    problems += {"app": _inside_app, "component": _inside_component}[kind](root, folder / name, version)
    _stop_if(problems)
    print(f"{tag} 的草稿核對過了：{name}，SHA-256 {digest}")


def _inside_app(root: Path, path: Path, version: str) -> list[str]:
    lock = component_lock(root)
    with zipfile.ZipFile(path) as file:
        guide = file.read("AnvilKit/讀我.txt").decode("utf-8-sig")
        program = file.read("AnvilKit/anvilkit.exe")
    problems = [] if guide.startswith(f"AnvilKit {version}\r\n") else ["zip 裡的 讀我.txt 是別的版本"]
    if lock["sha256"].encode() not in program:
        problems.append("anvilkit.exe 裡的元件雜湊和 component.lock.json 不同，發佈後會裝不了元件")
    return problems


def _inside_component(root: Path, path: Path, version: str) -> list[str]:
    with zipfile.ZipFile(path) as file:
        manifest = json.loads(file.read("component.json"))
    return [] if manifest["version"] == version else [f"zip 裡的元件是 {manifest['version']}"]


def latest(root: Path, version: str) -> bool:
    """修正舊版（例如 4.0.0 之後的 3.0.3）時，Latest 要留給比較新的版本；測試版一律不是。"""
    if is_test(version):
        return False
    tags = _git(root, "tag", "--list", "v*").split()
    return all(_number(version) >= _number(tag[1:]) for tag in tags if re.fullmatch(rf"v{STABLE}", tag))


def main() -> int:
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8")
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", type=Path, default=HERE, help="原始碼的位置；預設是這個 repo")
    steps = parser.add_subparsers(dest="step", required=True)
    steps.add_parser("versions")
    steps.add_parser("bumped")
    steps.add_parser("fetch")
    for name, extra in (("ready", ["version"]), ("notes", ["folder"]), ("draft", ["release", "folder"])):
        step = steps.add_parser(name)
        step.add_argument("kind", choices=TAG)
        for argument in extra:
            step.add_argument(argument, type=str if argument == "version" else Path)
    steps.add_parser("latest").add_argument("version")
    arguments = parser.parse_args()
    root = arguments.root.resolve()
    try:
        match arguments.step:
            case "versions":
                versions(root)
            case "bumped":
                bumped(root)
            case "fetch":
                fetch(root, root / "dist")
            case "ready":
                ready(root, arguments.kind, arguments.version)
            case "notes":
                print(notes(root, arguments.kind, arguments.folder, HERE / ".github/release"), end="")
            case "draft":
                draft(root, arguments.kind, json.loads(arguments.release.read_text(encoding="utf-8")), arguments.folder)
            case "latest":
                print("true" if latest(root, arguments.version) else "false")
    except Problems as error:
        print(*error.args, sep="\n", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
