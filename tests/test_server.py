"""伺服器相關測試。沒有標記 server 的使用模擬伺服器，不需要 Minecraft 或 EULA。"""

import sys
from pathlib import Path

import pytest
from build_maps import build, zip_folder
from helpers import VERSION_OF, built, contents, generate_world, product, translated_workspace, use_real_server
from samples import record
from test_translate import Script

from anvill10n.build import build as rebuild
from anvill10n.cli import main
from anvill10n.extract import extract
from anvill10n.server import check_server, heal, servercheck
from anvill10n.server import process as server
from anvill10n.server.process import EulaNotAccepted, LogEntry, Server, ServerError, require_eula
from anvill10n.server.servercheck import ServerIssue
from anvill10n.translate import translate
from anvill10n.translate.engines import FakeEngine
from anvill10n.workspace import export_world, records, scan

FAKE = Path(__file__).with_name("fake_server.py")
QUEST = "datapacks/quest.zip/data/quest/function"


def fake_command(mode: str = "normal"):
    return lambda version: [sys.executable, "-X", "utf8", str(FAKE), mode]


@pytest.fixture
def eula(tmp_path):
    """只給模擬伺服器用；真正的伺服器測試讀取使用者自己的 server/eula.txt。"""
    path = tmp_path / "fake-eula.txt"
    path.write_text("eula=true\n")
    return path


@pytest.fixture
def fake(monkeypatch, eula):
    monkeypatch.setattr(server, "EULA", eula)
    monkeypatch.setattr(server, "QUIET", 0.3)
    monkeypatch.setattr(Server.__init__, "__kwdefaults__", {"command": fake_command(), "eula": None, "properties": None})


@pytest.fixture
def workspace(tmp_path):
    path = translated_workspace("snbt_1_21_8", tmp_path)
    rebuild(path, [1, 2])
    return path


def world_folder(tmp_path) -> Path:
    folder = tmp_path / "run"
    (folder / "world/datapacks").mkdir(parents=True)
    return folder


# ---------------------------------------------------------------- 執行伺服器


@pytest.mark.parametrize("content", [None, "eula=false", "# eula=true", "eula=truely"])
def test_eula_must_be_accepted_by_the_user(content, tmp_path):
    path = tmp_path / "eula.txt"
    if content is not None:
        path.write_text(content)
    with pytest.raises(EulaNotAccepted, match="自行"):
        require_eula(path)
    folder = world_folder(tmp_path)
    with pytest.raises(EulaNotAccepted):
        Server(folder, "1.21.8", command=fake_command(), eula=path)
    assert not (folder / "eula.txt").exists()


def test_commands_and_log(tmp_path, eula, monkeypatch):
    monkeypatch.setattr(server, "QUIET", 0.3)
    with Server(world_folder(tmp_path), "1.21.8", command=fake_command(), eula=eula) as running:
        assert running.ask("list", "^Ran").message == "Ran list"
        assert running.ask("again", "^Ran").message == "Ran again"
        running.reload()
    assert sum(entry.message.startswith("Loaded 1399") for entry in running.entries) == 2
    assert running.entries[-1].message == "Stopping server"
    assert running._process.returncode == 0


def test_only_reachable_from_this_computer(tmp_path, eula):
    folder = world_folder(tmp_path)
    Server(folder, "1.21.8", command=fake_command(), eula=eula)
    lines = (folder / "server.properties").read_text().splitlines()
    assert {"server-ip=127.0.0.1", "white-list=true", "enforce-whitelist=true"} <= set(lines)


@pytest.mark.parametrize(("mode", "message"), [("crash", "提早結束.*Failed to start"), ("hang", "沒有等到")])
def test_failed_start_is_reported_and_cleaned_up(mode, message, tmp_path, eula, monkeypatch):
    monkeypatch.setattr(server, "START_TIMEOUT", 3)
    running = Server(world_folder(tmp_path), "1.21.8", command=fake_command(mode), eula=eula)
    with pytest.raises(ServerError, match=message), running:
        pass
    assert running._process.poll() is not None


def test_server_dying_midway(tmp_path, eula):
    with pytest.raises(ServerError, match="提早結束"):
        with Server(world_folder(tmp_path), "1.21.8", command=fake_command(), eula=eula) as running:
            running.ask("die", "^never")
    assert running._process.poll() == 3


# ---------------------------------------------------------------- 給伺服器的副本


@pytest.mark.parametrize("form", ["folder", "zip"])
def test_world_copies(form, tmp_path):
    source = build("snbt_1_21_8", tmp_path / "source")
    given = source if form == "folder" else zip_folder(tmp_path / "source", tmp_path / "map.zip")
    path = scan(given, tmp_path / "workspaces", "demo").path
    extract(path), translate(path, FakeEngine(), None), rebuild(path, [2])
    export_world(path, tmp_path / "before", original=True)
    export_world(path, tmp_path / "after")
    wanted = [item for item in contents(source) if item[0] != "resources.zip"]
    assert contents(tmp_path / "before") == wanted
    after = contents(tmp_path / "after")
    assert [name for name, _ in after] == [name for name, _ in wanted]
    assert {a[0] for a, b in zip(after, wanted) if a != b} == {
        "datapacks/quest.zip",
        "datapacks/extras/data/extras/function/broken.mcfunction",
        "datapacks/extras/data/extras/function/notes.mcfunction",
    }


# ---------------------------------------------------------------- 比對記錄檔


def damage(path: Path, text: str, translation: str) -> records.Record:
    """把一筆譯文換成遊戲不接受的內容並寫入。"""
    found = records.load(path)
    [target] = [r for r in found if r.raw_text_joined == text]
    target.translation = translation
    records.save(path, found)
    rebuild(path, [1, 2])
    return target


def test_problems_of_the_original_map_are_not_reported(workspace, fake):
    before = product(workspace)
    issues, original = check_server(workspace)
    assert issues == []
    assert original == {"function extras:broken": 2}  # 啟動與 reload 各一次
    assert product(workspace) == before


@pytest.mark.parametrize(
    ("first", "second", "same"),
    [
        ("Couldn't load a:b: Task{display=al@5009e592, x=1}", "Couldn't load a:b: Task{display=al@3f1c0a, x=2}", True),
        ("Failed: Foo$$Lambda$12/0x00000008000c@1a2b", "Failed: Foo$$Lambda$9/0x0000000800ff@99", True),
        ("Failed to load function a:b", "Failed to load function a:c", False),
        ("Couldn't load a:b", "Couldn't load a:c", False),
    ],
)
def test_same_problem_in_two_runs(first, second, same):
    """訊息裡有每次執行都不同的代號時，仍要認得是同一個問題。"""
    keys = {servercheck._key(LogEntry("ERROR", message)) for message in (first, second)}
    assert (len(keys) == 1) == same


def test_new_errors_have_a_file_and_line(workspace, fake):
    damage(workspace, "{selector} has {score} coins.", "<1/> BROKEN <2/>")
    issues, _ = check_server(workspace)
    assert {(issue.file, issue.line) for issue in issues} == {(f"{QUEST}/intro.mcfunction", 9)}
    assert "Whilst parsing command on line 9" in issues[0].message


def test_errors_are_sent_back_and_repaired(workspace, fake):
    target = damage(workspace, "{selector} has {score} coins.", "<1/> BROKEN <2/>")
    engine = Script(lambda item, attempt: "<1/> 有 <2/> 枚硬幣。")
    result = heal(workspace, engine, None)
    assert (result.rounds, result.issues, result.reverted) == (1, [], [])
    [[item]] = [batch.strings for batch in engine.batches]
    # 續行合併後行號少了 1，仍要找到原本第 10 行的那一筆
    assert target.line == 10 and item["uid"] == target.uid
    assert item["previous"] == "<1/> BROKEN <2/>" and "遊戲無法載入" in item["problems"][0]
    assert "枚硬幣" in built(workspace, f"map/{QUEST}/intro.mcfunction").read_text(encoding="utf-8")
    assert {r.status for r in records.load(workspace) if r.uid == target.uid} == {"translated"}


def test_hopeless_texts_go_back_to_the_original(workspace, fake):
    target = damage(workspace, "The blacksmith nods.", "BROKEN 鐵匠")
    result = heal(workspace, Script(lambda item, attempt: "還是 BROKEN 不行"), None)
    assert result.issues == [] and [r.uid for r in result.reverted] == [target.uid]
    [after] = [r for r in records.load(workspace) if r.uid == target.uid]
    assert (after.status, after.reason) == ("manual", "server_error")
    shop = built(workspace, f"map/{QUEST}/shop.mcfunction").read_text(encoding="utf-8")
    assert 'run tellraw @p {"text": "The blacksmith nods."}' in shop
    assert "The door opens" not in shop  # 同檔案的其他譯文不受影響


def test_errors_without_a_translation_are_only_reported(workspace, fake):
    path = workspace / f"built/map/{QUEST}/macro.mcfunction"
    path.write_text("say BROKEN\n")
    result = heal(workspace, FakeEngine(), None)
    assert result.rounds == 0 and {issue.file for issue in result.issues} == {f"{QUEST}/macro.mcfunction"}


@pytest.mark.parametrize(
    ("message", "file"),
    [
        ("Couldn't parse data file 'quest:chest' from 'quest:loot_table/chest.json': Not a string", "loot_table/chest.json"),
        ("Couldn't parse element loot_tables:quest:chest", "loot_table/chest.json"),
        ("Parsing error loading custom advancement quest:first_light: Unknown item", "advancement/first_light.json"),
        ("Something else entirely", None),
    ],
)  # fmt: skip
def test_locating_json_files(message, file, tmp_path):
    locate = servercheck._Locator(translated_workspace("snbt_1_21_8", tmp_path))
    found = locate(LogEntry("ERROR", message)).file
    assert found == (file and f"datapacks/quest.zip/data/quest/{file}")


def test_command_line(workspace, fake, capsys):
    assert main(["validate", str(workspace), "--server"]) == 0
    assert "伺服器新增的錯誤：0" in capsys.readouterr().out
    damage(workspace, "The blacksmith nods.", "BROKEN 鐵匠")
    assert main(["validate", str(workspace), "--server"]) == 1
    assert "shop.mcfunction:3：Failed to load function quest:shop" in capsys.readouterr().out
    assert main(["validate", str(workspace), "--server", "--fix", "--engine", "fake"]) == 0


# ---------------------------------------------------------------- 真正的伺服器

@pytest.fixture
def real_map(tmp_path, monkeypatch, request):
    """由伺服器產生的世界，加上測試地圖的資料包；翻譯並寫入。"""
    use_real_server(monkeypatch, VERSION_OF[request.param])
    world = generate_world(tmp_path, request.param)
    path = scan(world, tmp_path / "workspaces", "real").path
    extract(path), translate(path, FakeEngine(), None)
    rebuild(path)
    return path


@pytest.mark.server
@pytest.mark.parametrize("real_map", VERSION_OF, indirect=True)
def test_real_server_accepts_the_translated_map(real_map):
    issues, before = check_server(real_map)
    assert issues == []
    if "component_snbt" in {r.profile for r in records.load(real_map)}:
        assert before["function extras:broken"] == 2  # 證明真的有載入資料包


@pytest.mark.server
def test_text_from_the_map_is_never_executed(tmp_path, monkeypatch):
    """1.17.1 附的 log4j 有 CVE-2021-44228；用無害的 ${java:version} 確認已經關閉。"""
    use_real_server(monkeypatch, "1.17.1")
    with Server(tmp_path, "1.17.1") as running:
        assert "probe ${java:version} end" in running.ask("say probe ${java:version} end", "probe").message


@pytest.mark.server
@pytest.mark.parametrize("real_map", ["snbt_1_21_8"], indirect=True)
def test_real_server_finds_and_repairs_a_broken_function(real_map):
    file = built(real_map, f"map/{QUEST}/shop.mcfunction")
    [target] = [r for r in records.load(real_map) if r.raw_text_joined == "The blacksmith nods."]
    good = file.read_bytes()

    # 直接弄壞檔案：伺服器要指出正確的檔案與行號
    file.write_bytes(good.replace(b"run tellraw @p ", b"run tellraw @p {"))
    issues, before = check_server(real_map)
    assert {(issue.file, issue.line) for issue in issues} == {(f"{QUEST}/shop.mcfunction", target.line)}
    file.write_bytes(good)
    assert check_server(real_map, before)[0] == []


def test_records_helper_matches_the_format():
    assert record("Hi").status == records.PENDING
    assert ServerIssue("x").file is None
