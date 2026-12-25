import json
from types import SimpleNamespace

import pytest
from build_maps import build
from samples import record

from anvill10n.cli import main
from anvill10n.common.game import MinecraftNotFound
from anvill10n.extract import extract
from anvill10n.profiles import release_for
from anvill10n.serve.agent_tools import official_for
from anvill10n.translate import glossary
from anvill10n.translate.estimating import Estimator
from anvill10n.translate.glossary import OfficialTerms, Term, candidates, occurs, official_terms
from anvill10n.workspace import FORMAT, records, scan

SMALL = OfficialTerms(
    {
        "Diamond": ["鑽石"],
        "Diamond Sword": ["鑽石劍"],
        "Stone": ["石頭"],
        "Shulker Box": ["界伏盒"],
        "Wolf": ["狼"],
        "Enderman": ["終界使者"],
        "Potato": ["馬鈴薯"],
        "Berry": ["莓果"],
        "Wither": ["凋零", "凋零怪"],
    },
    "test",
)


@pytest.fixture(scope="module", params=["1.19.3", "1.21.4", "1.21.8"])
def official(request):
    release = next(r for r in glossary.RELEASES if r.name == request.param)
    try:
        return official_terms(release)
    except MinecraftNotFound as error:
        pytest.skip(str(error))


@pytest.mark.parametrize(
    ("source", "target"),
    [
        ("Creeper", "苦力怕"),
        ("Enderman", "終界使者"),
        ("Shulker Box", "界伏盒"),
        ("Redstone Dust", "紅石粉"),
        ("creepers", "苦力怕"),
    ],
)
def test_official_translations(official, source, target):
    assert official.lookup(source) == [target]


def test_nearest_installed_version_is_used(monkeypatch):
    installed = {"1.20.4": ({"item.minecraft.a": "A"}, {"item.minecraft.a": "甲"})}

    def files(version):
        if version not in installed:
            raise FileNotFoundError
        return installed[version]

    monkeypatch.setattr(glossary, "_language_files", files)
    assert official_terms(release_for(4440)).version == "1.20.4"
    installed["1.21.10"] = installed["1.20.4"]
    assert official_terms(release_for(4440)).version == "1.21.10"
    installed.clear()
    with pytest.raises(MinecraftNotFound):
        official_terms(release_for(4440))


def test_a_version_installed_later_is_found(monkeypatch, tmp_path):
    """元件開著的時候才裝遊戲，不必重開；沒有改變時不重讀。"""
    (tmp_path / "work/l10n").mkdir(parents=True)
    (tmp_path / "work/l10n/map.json").write_text(json.dumps({"format": FORMAT, "data_version": 4440}))
    monkeypatch.setenv("ANVILL10N_MINECRAFT", str(tmp_path / "game"))
    installed = {}
    reads = []

    def files(version):
        reads.append(version)
        if version not in installed:
            raise FileNotFoundError
        return {"item.minecraft.a": "A"}, {"item.minecraft.a": installed[version]}

    def install(version, target):
        installed[version] = target
        jar = tmp_path / f"game/versions/{version}/{version}.jar"
        jar.parent.mkdir(parents=True)
        jar.touch()

    monkeypatch.setattr(glossary, "_language_files", files)
    workspace = tmp_path / "work"
    assert official_for(workspace) is None
    for version, target in (("1.20.4", "甲"), ("1.21.8", "乙")):  # 第二次裝的才是這張地圖的版本
        install(version, target)
        found = official_for(workspace)
        assert (found.version, found.lookup("A")) == (version, [target])
        reads.clear()
        assert official_for(workspace) is found and not reads


def test_a_version_that_is_still_being_installed(monkeypatch, tmp_path):
    """啟動器先下載主程式，語言檔比較晚；裝到一半時問過，裝好之後也要換成新的。"""
    (tmp_path / "work/l10n").mkdir(parents=True)
    (tmp_path / "work/l10n/map.json").write_text(json.dumps({"format": FORMAT, "data_version": 4440}))
    monkeypatch.setenv("ANVILL10N_MINECRAFT", str(tmp_path / "game"))
    ready, reads = {"1.20.1"}, []

    def files(version):
        reads.append(version)
        if version not in ready:
            raise FileNotFoundError
        return {"item.minecraft.a": "A"}, {"item.minecraft.a": version}

    monkeypatch.setattr(glossary, "_language_files", files)
    for version in ("1.20.1", "1.21.8"):
        jar = tmp_path / f"game/versions/{version}/{version}.jar"
        jar.parent.mkdir(parents=True)
        jar.touch()
    workspace = tmp_path / "work"
    first = official_for(workspace)
    assert first.version == "1.20.1"
    reads.clear()
    assert official_for(workspace) is first and reads == ["1.21.8"]  # 只再試還沒裝好的
    ready.add("1.21.8")
    assert official_for(workspace).version == "1.21.8"


def test_the_estimate_follows_the_official_names():
    """官方譯名會附在每一批裡，換了版本就要重算。"""
    names = [f"Sword {first}{second}" for first in "ABCDEFGHIJ" for second in "abcdefghij"]
    texts = [record(f"Bring the {name} to me", line=n) for n, name in enumerate(names)]
    versions = [None, *(OfficialTerms({name: ["劍" * size] for name in names}, str(size)) for size in (2, 200))]
    current = SimpleNamespace(found=texts, names={})
    shared = Estimator()
    expected = [Estimator().batches(current, official) for official in versions]
    assert [shared.batches(current, official) for official in versions] == expected
    assert expected[0] < expected[2]


@pytest.mark.parametrize(
    ("name", "found"),
    [
        ("diamond sword", ["鑽石劍"]),
        ("Wolves", ["狼"]),
        ("Endermen", ["終界使者"]),
        ("Potatoes", ["馬鈴薯"]),
        ("berries", ["莓果"]),
        ("Wither", ["凋零", "凋零怪"]),
        ("Nothing", []),
    ],
)
def test_lookup_accepts_plurals(name, found):
    assert SMALL.lookup(name) == found


def test_longest_name_wins_and_plain_words_are_ignored():
    text = "Bring two Diamond Swords, a Diamond and a stone to the shulker box"
    assert SMALL.found_in(text) == {"Diamond Swords": ["鑽石劍"], "Diamond": ["鑽石"], "shulker box": ["界伏盒"]}


def test_candidates():
    found = [
        record("Mara: Bring the Sun Shard to Oakvale."),
        record("Old Tom: The Sun Shard is gone. Hurry!", line=2),
        record("You reached Oakvale. Hurry back.", line=3),
        record("Click the Diamond Sword. Diamond Sword!", line=4),
        record("Temple of the Moon", "bossbar", line=5),
        record("We saw Somebody once", line=6),
        record("Mara: 略過", line=7, status=records.SKIP),
    ]
    assert candidates(found, SMALL) == {"Oakvale": 2, "Sun Shard": 2, "Mara": 1, "Old Tom": 1, "Temple of the Moon": 1}


@pytest.mark.parametrize(
    ("text", "result"),
    [
        ("Mara's lantern", True),
        ("the Maras", True),
        ("Ask Mara.", True),
        ("Maraschino", False),
        ("mara", False),
        ("Tamara", False),
    ],
)
def test_occurs_as_a_whole_word(text, result):
    assert occurs("Mara", text) == result


# ---------------------------------------------------------------- 名詞表檔案


@pytest.fixture
def workspace(tmp_path):
    path = scan(build("snbt_1_21_8", tmp_path / "source"), tmp_path / "workspaces", "demo").path
    extract(path)
    return path


def test_update_keeps_what_the_user_entered(workspace):
    terms = {term.source: term for term in glossary.update(workspace, SMALL)}
    assert terms["Elder"].count == 3 and terms["Elder"].target is None
    terms["Elder"].target, terms["Elder"].locked = "長老", True
    glossary.save(workspace, [*terms.values(), Term("My Own", "自訂", True), Term("Unused")])

    again = {term.source: term for term in glossary.update(workspace, SMALL)}
    assert again["Elder"] == Term("Elder", "長老", True, 3)
    assert again["My Own"].target == "自訂"
    assert "Unused" not in again
    assert glossary.locked(again.values()) == {"Elder": "長老", "My Own": "自訂"}


def test_command_line(workspace, capsys):
    assert main(["glossary", str(workspace), "--set", "Elder", "長老", "--set", "Night Fair", "夜市"]) == 0
    assert "Elder → 長老（未確認）" in capsys.readouterr().out
    assert glossary.locked(glossary.load(workspace)) == {}
    assert main(["glossary", str(workspace), "--lock"]) == 0
    assert "Elder → 長老（已鎖定）" in capsys.readouterr().out
    assert glossary.locked(glossary.load(workspace)) == {"Elder": "長老", "Night Fair": "夜市"}
