"""資料夾之間的相依方向：只能用前面的，不能用後面的。說明在 docs/dev/開發.md。"""

import ast
from pathlib import Path

import pytest

SOURCE = Path(__file__).resolve().parent.parent / "src/anvill10n"
ORDER = [
    "common", "textcomp", "nbt", "profiles", "workspace", "extract", "translate", "media", "build", "server", "serve", "cli", "__main__",
]  # fmt: skip
# 做完上次中斷的還原：不論從哪裡鎖住工作區都要先做，漏掉會留下換到一半的譯文，所以由 lock 自己呼叫
ALLOWED = {("workspace.locks", "build.snapshots")}
ANYWHERE = {"nbtlib_light"}  # 不用專案裡的東西；誰都可以用
OPTIONAL = "optional"  # 選配的引擎，打包時排除；只能用名稱載入，見 translate/engines.py


def sources() -> dict[str, str]:
    """模組名稱（不含 anvill10n）→ 內容。"""
    found = {}
    for path in SOURCE.rglob("*.py"):
        name = ".".join(path.relative_to(SOURCE).with_suffix("").parts)
        found[name.removesuffix("__init__").rstrip(".") if name != "__main__" else name] = path.read_text(encoding="utf-8")
    return found


def imports(name: str, text: str, modules: set[str]) -> tuple[set[str], list[str]]:
    """用到的模組，以及不允許的寫法。"""
    used, problems = set(), []
    for node in ast.walk(ast.parse(text)):
        if isinstance(node, ast.Import):
            used |= {alias.name.partition(".")[2] for alias in node.names if alias.name.startswith("anvill10n.")}
        elif isinstance(node, ast.ImportFrom) and node.level:
            problems.append(f"{name}：第 {node.lineno} 行用了相對匯入")
        elif isinstance(node, ast.ImportFrom) and node.module.partition(".")[0] == "anvill10n":
            package = node.module.partition(".")[2]
            for alias in node.names:
                full = f"{package}.{alias.name}".strip(".")
                used.add(full if full in modules else package)
        elif isinstance(node, ast.Name) and node.id == "TYPE_CHECKING":
            problems.append(f"{name}：第 {node.lineno} 行用了 TYPE_CHECKING")
    return used - {"", name}, problems


def check(files: dict[str, str]) -> list[str]:
    """不符合規則的地方。"""
    modules, problems, graph = set(files), [], {}
    for name, text in files.items():
        if not name:  # 最上層的 __init__ 只有版本
            continue
        used, wrong = imports(name, text, modules)
        problems += wrong
        graph[name] = {other for other in used if (name, other) not in ALLOWED}
        folder = name.partition(".")[0]
        if folder in ANYWHERE:
            problems += [f"{name} 不能用到 {other}" for other in sorted(used)]
            continue
        if folder != OPTIONAL and folder not in ORDER:
            problems.append(f"{name} 不在順序清單裡")
            continue
        limit = ORDER.index("translate" if folder == OPTIONAL else folder)
        for other in sorted(graph[name]):
            target = other.partition(".")[0]
            if target in ANYWHERE or (folder == target == OPTIONAL):
                continue
            if target == OPTIONAL:
                problems.append(f"{name} 直接匯入選配的 {other}")
            elif target not in ORDER or ORDER.index(target) > limit:
                problems.append(f"{name} 不能用到後面的 {other}")
    problems += [f"循環匯入：{' → '.join(loop)}" for loop in loops(graph)]
    for package in modules:
        inside = {name.rpartition(".")[2] for name in modules if name.rpartition(".")[0] == package and package}
        for node in ast.walk(ast.parse(files[package])) if inside else ():
            if isinstance(node, ast.ImportFrom):
                shown = {alias.asname or alias.name for alias in node.names if f"{(node.module or '').partition('.')[2]}.{alias.name}" not in modules}
                problems += [f"{package} 匯出的 {name} 和子模組同名" for name in sorted(shown & inside)]
    return problems


def loops(graph: dict[str, set[str]]) -> list[list[str]]:
    """互相匯入的模組。套件的 __init__ 會用到自己的子模組，子模組只要不回頭用套件就不算。"""
    found, done = [], set()

    def visit(name: str, path: list[str]) -> None:
        if name in path:
            found.append([*path[path.index(name) :], name])
        elif name not in done:
            for other in sorted(graph.get(name, ())):
                visit(other, [*path, name])
            done.add(name)

    for name in sorted(graph):
        visit(name, [])
    return found


def test_folders_only_use_the_ones_before_them():
    assert check(sources()) == []


def test_exceptions_are_still_needed():
    files = sources()
    for name, other in ALLOWED:
        assert other in imports(name, files[name], set(files))[0], f"{name} 已經不用 {other}，請從 ALLOWED 刪掉"


GOOD = {"": "", "common": "", "common.errors": "", "workspace": "", "workspace.locks": "", "build": "", "build.snapshots": ""}


@pytest.mark.parametrize(
    ("name", "text", "problem"),
    [
        ("common.files", "from anvill10n.workspace import lock", "common.files 不能用到後面的 workspace"),
        ("common.files", "from anvill10n.workspace.locks import lock", "不能用到後面的 workspace.locks"),
        ("common.files", "def f():\n    from anvill10n.build import snapshots", "不能用到後面的 build.snapshots"),
        ("common.files", "import anvill10n.build.snapshots", "不能用到後面的 build.snapshots"),
        ("workspace.records", "from anvill10n.build.snapshots import finish_restore", "不能用到後面的 build.snapshots"),
        ("common.files", "from .errors import Busy", "相對匯入"),
        ("common.files", "from typing import TYPE_CHECKING\nif TYPE_CHECKING: pass", "TYPE_CHECKING"),
        ("build.patch", "from anvill10n.optional.gemini import GeminiEngine", "直接匯入選配的"),
        ("optional.gemini", "from anvill10n.build import snapshots", "不能用到後面的 build.snapshots"),
        ("nbtlib_light", "from anvill10n.common.errors import Busy", "nbtlib_light 不能用到 common.errors"),
        ("helpers", "", "不在順序清單裡"),
        ("build", "from anvill10n.build.snapshots import snapshots", "匯出的 snapshots 和子模組同名"),
    ],
)
def test_breaking_the_rules_is_noticed(name, text, problem):
    files = {**GOOD, "optional": "", "optional.gemini": "", name: text}
    assert check(GOOD) == []
    if problem is None:
        assert check(files) == []
    else:
        assert any(problem in found for found in check(files)), check(files)


def test_loops_are_noticed():
    files = {**GOOD, "common.a": "from anvill10n.common.b import x", "common.b": "from anvill10n.common import a"}
    assert check(files) == ["循環匯入：common.a → common.b → common.a"]
