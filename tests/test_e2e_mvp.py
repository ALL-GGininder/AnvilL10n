"""從命令列走完整個流程：匯入 → 抽取 → 翻譯 → 寫入 → 檢查 → 匯出 → 還原。"""

import json
import zipfile

import pytest
from build_maps import IDS, build, zip_folder
from helpers import contents, git

from anvill10n.cli import main


@pytest.mark.parametrize("map_id", IDS)
def test_whole_flow(map_id, tmp_path, capsys):
    build(map_id, tmp_path / "source")
    source = zip_folder(tmp_path / "source", tmp_path / "My Map.zip")
    path, out = tmp_path / "workspaces/demo", tmp_path / "out/漢化.zip"

    def run(*arguments):
        assert main([str(argument) for argument in arguments]) == 0, capsys.readouterr().err

    run("scan", source, "--name", "demo", "--workspaces", tmp_path / "workspaces")
    run("extract", path)
    run("glossary", path, "--set", "Ancient Golem", "遠古魔像", "--lock")
    run("translate", path, "--engine", "fake")
    run("apply", path, "--batch", 1)
    run("apply", path, "--batch", 2)
    run("apply", path, "--batch", 3)
    run("validate", path)
    run("export", path, "--out", out)

    before, after = dict(contents(source)), dict(contents(out))
    assert set(before) == set(after)  # 沒有多出或少掉檔案（zip 裡面另外比對）
    changed = {name.split("/", 1)[1] for name in before if before[name] != after[name]}
    world = ("region/", "entities/", "data/", "playerdata/", "generated/", "dimensions/", "level.dat")
    changed = {name for name in changed if not name.startswith(world)}
    packs = {"datapacks/quest.zip", "datapacks/extras/pack.mcmeta", "resources.zip", "resourcepacks/resources.zip"}
    assert changed and all(name in packs or name.startswith("datapacks/extras/data") for name in changed)

    with zipfile.ZipFile(out) as exported:
        [name] = [name for name in exported.namelist() if name.endswith("resources.zip")]
        with exported.open(name) as inner, zipfile.ZipFile(inner) as pack:
            chinese = [json.loads(pack.read(name)) for name in pack.namelist() if name.endswith("/zh_tw.json")]
    assert chinese
    assert not any(character.isascii() and character.isalpha() for texts in chinese for text in texts.values()
                   for character in text.replace("%1$s", "").replace("%2$s", "").replace("%s", ""))  # fmt: skip

    run("rollback", path)
    run("export", path, "--out", tmp_path / "back.zip")
    assert contents(tmp_path / "back.zip") == contents(source)
    subjects = [line.split(":")[0] for line in git(path, "log", "--reverse", "--format=%s").splitlines()]
    assert subjects[:7] == ["baseline", "extract", "glossary", "translate", "apply", "apply", "apply"]
