"""M0 技術試驗。結論寫在 docs/spikes.md。

S1：mecha 的節點位置能否精確切出原始碼中的文字元件。
S2：能否用本機的 client jar 啟動專用伺服器（只到 EULA 提示，不同意 EULA）。
"""

import subprocess
import time

import pytest
from beet import Function
from mecha import AstNode, DiagnosticError, Mecha

from anvill10n.common.game import MinecraftNotFound, minecraft_dir
from anvill10n.server.process import server_command

# ---------------------------------------------------------------- S1

DISPLAY_COMMANDS = {"tellraw", "title", "bossbar", "scoreboard", "team"}


def components(source: str, version: str) -> list[str]:
    """解析 source，回傳每個顯示指令的文字元件在原始碼中的片段。"""
    found = []

    def visit(node: AstNode) -> None:
        identifier = getattr(node, "identifier", "")
        if identifier.split(":")[0] in DISPLAY_COMMANDS:
            component = node.arguments[-1]
            found.append(source[component.location.pos : component.end_location.pos])
        for child in node:
            visit(child)

    visit(Mecha(version=version).parse(Function(source)))
    return found


@pytest.mark.parametrize(
    ("version", "prefix", "component"),
    [
        pytest.param("1.21.8", "tellraw @a ", '{"text":"Hi"}', id="json-style"),
        pytest.param("1.21.8", "tellraw @a ", "[{text:'Click ',color:gray},{text:\"here\"}]", id="snbt"),
        pytest.param(
            "1.21.8",
            "execute as @a[tag=q] at @s if score @s q matches 1.. run tellraw @s ",
            '{"text":"Hello \\u00e9 \\"friend\\" 😀","color":"gold"}',
            id="nested-execute-escape-emoji",
        ),
        pytest.param("1.21.8", 'title @a actionbar ', '"Plain string"', id="title"),
        pytest.param("1.21.8", "bossbar add my:bar ", '{"text":"Boss HP"}', id="bossbar"),
        pytest.param("1.21.8", "scoreboard objectives add kills dummy ", '"Kills Count"', id="objective"),
        pytest.param("1.21.8", "team modify red prefix ", '{"text":"[Red] "}', id="team"),
        pytest.param("1.21.8", "tellraw @a ", '{"text":"split \\\n    line"}', id="continuation"),
        pytest.param(
            "1.21.4", "tellraw @a ", '["",{"text":"A\\u00e9","clickEvent":{"action":"run_command","value":"/x"}}]',
            id="1.21.4-json",
        ),
        pytest.param("1.19.3", "execute as @a run tellraw @s ", '{"text":"A"}', id="1.19.3-json"),
    ],
)
@pytest.mark.parametrize("newline", ["\n", "\r\n"], ids=["lf", "crlf"])
def test_s1_locates_component(version, prefix, component, newline):
    component = component.replace("\n", newline)
    # 前後放其他行，確認位置是相對於整個檔案，且能連續定位多筆
    source = newline.join(["# 註解 😀", 'tellraw @a "first"', prefix + component, 'tellraw @a "last"', ""])
    assert components(source, version) == ['"first"', component, '"last"']


def test_s1_splicing_changes_only_the_target():
    source = 'execute as @a run tellraw @s {"text":"Hello 😀","color":"gold"} \r\nsay  unchanged\r\n'
    [component] = components(source, "1.21.8")
    translated = '{"text":"你好 😀","color":"gold"}'
    start = source.index(component)
    patched = source[:start] + translated + source[start + len(component) :]
    assert patched == 'execute as @a run tellraw @s {"text":"你好 😀","color":"gold"} \r\nsay  unchanged\r\n'
    assert components(patched, "1.21.8") == [translated]


def test_s1_limit_one_bad_line_rejects_the_whole_file():
    """限制：一行有錯就整檔解析失敗，所以 M3 必須逐行解析。"""
    lines = ['tellraw @a "good"', 'notacommand "bad"', 'tellraw @a "also good"']
    with pytest.raises(DiagnosticError):
        components("\n".join(lines), "1.21.8")

    results = []
    for line in lines:
        try:
            results.append(components(line, "1.21.8"))
        except DiagnosticError:
            results.append("unparsed")
    assert results == [['"good"'], "unparsed", ['"also good"']]


def test_s1_limit_bom_must_be_removed_first():
    """限制：檔案開頭的 BOM 會讓第一行解析失敗。"""
    source = '\ufefftellraw @a "hi"'
    with pytest.raises(DiagnosticError):
        components(source, "1.21.8")
    assert components(source.removeprefix("\ufeff"), "1.21.8") == ['"hi"']


def test_s1_limit_macro_line_is_opaque():
    """限制：巨集行只分成文字與變數，沒有文字元件的結構。"""
    source = '$tellraw @s {"text":"Hi $(name)"}'
    [line] = Mecha(version="1.21.8").parse(Function(source)).commands
    assert [type(node).__name__ for node in line.arguments] == [
        "AstMacroLineText",
        "AstMacroLineVariable",
        "AstMacroLineText",
    ]


# ---------------------------------------------------------------- S2

SERVER_VERSIONS = ["1.17.1", "1.19.3", "1.21.4", "1.21.8"]


@pytest.fixture(scope="module")
def server_runs(tmp_path_factory):
    """同時啟動各版本伺服器，等它們停在 EULA 提示並自行結束。"""
    runs = {}
    started = time.time()
    try:
        for version in SERVER_VERSIONS:
            try:
                command = server_command(version, max_memory="1G")
            except MinecraftNotFound as error:
                runs[version] = error
                continue
            folder = tmp_path_factory.mktemp(f"server-{version}")
            process = subprocess.Popen(
                command, cwd=folder, stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            )
            runs[version] = (process, folder)
        for version, run in runs.items():
            if not isinstance(run, MinecraftNotFound):
                process, folder = run
                output = process.communicate(timeout=90)[0].decode("utf-8", "replace")
                runs[version] = (process, folder, output)
        yield runs, started
    finally:
        for run in runs.values():
            if not isinstance(run, MinecraftNotFound) and run[0].poll() is None:
                run[0].kill()


@pytest.mark.parametrize("version", SERVER_VERSIONS)
def test_s2_client_jar_starts_server_until_eula(server_runs, version):
    run = server_runs[0][version]
    if isinstance(run, MinecraftNotFound):
        pytest.skip(str(run))
    process, folder, output = run
    assert process.returncode == 0, output
    assert "You need to agree to the EULA" in output
    assert "eula=false" in (folder / "eula.txt").read_text(encoding="utf-8")
    assert not (folder / "world").exists()


def test_s2_leaves_game_folder_untouched(server_runs):
    runs, started = server_runs
    if all(isinstance(run, MinecraftNotFound) for run in runs.values()):
        pytest.skip("本機沒有可用的 Minecraft")
    game = minecraft_dir()
    changed = [
        path
        for folder in ("libraries", *(f"versions/{version}" for version in SERVER_VERSIONS))
        for path in (game / folder).rglob("*")
        if path.stat().st_mtime >= started
    ]
    assert changed == []


def test_s2_missing_version_is_reported():
    with pytest.raises(MinecraftNotFound, match="0.0.0"):
        server_command("0.0.0")
