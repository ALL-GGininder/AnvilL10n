"""模組翻譯的成品：資源包（計畫 P4-U5 的 7.4）。"""

import json
import os
import stat
import zipfile
from pathlib import Path

import pytest
from build_mods import GEARS, jar, pack, write
from test_mods import make, translate_all

from anvill10n.build.pack import README, build_pack, pack_meta
from anvill10n.common.errors import WorkspaceError
from anvill10n.profiles import RELEASES
from anvill10n.translate import mods as projects
from anvill10n.translate.mods import ModProject
from anvill10n.workspace import lock, records

V1_20 = projects.release_named("1.20.1")


def packed(path: Path, target: Path, **more) -> dict[str, bytes]:
    done = build_pack(records.load(path), V1_20, "Pack", {"gearbox": "Gearbox"}, target, **more)
    with zipfile.ZipFile(target) as archive:
        files = {name: archive.read(name) for name in archive.namelist()}
    assert done.mods == len(files) - 2
    return files


@pytest.fixture
def path(tmp_path) -> Path:
    path = make(tmp_path / "root", pack(tmp_path / "Pack"))
    ModProject(path).choose(None, ["gearbox"])
    translate_all(path)
    ModProject(path).choose(None, ["gearbox", "lampworks"])
    return path


def test_only_translated_keys_and_no_english(tmp_path, path):
    files = packed(path, tmp_path / "out.zip")
    assert set(files) == {"pack.mcmeta", README, "assets/gearbox/lang/zh_tw.json"}
    texts = json.loads(files["assets/gearbox/lang/zh_tw.json"])
    assert set(texts) == set(GEARS) and list(texts) == sorted(texts)
    everything = b"\n".join(files.values()).decode()
    for english in GEARS.values():
        assert english not in everything, english
    assert "Lamp Works" not in everything and "黃銅燈" not in everything
    assert "作者" in files[README].decode("utf-8-sig")
    assert texts["gui.gearbox.speed"].endswith("%d%%") and texts["gui.gearbox.lines"].count("\n") == 1


def test_one_key_is_written_for_every_mod_that_has_it(tmp_path):
    one = {"gui.same": "Accept Now", "item.a.x": "Red Stone"}, {"gui.same": "Accept Now", "item.b.y": "Blue Stone"}
    path = make(tmp_path / "root", write(tmp_path / "mods", a=jar("a", one[0]), b=jar("b", one[1])), name="two")
    ModProject(path).choose(None, every=True)
    translate_all(path)
    files = packed(path, tmp_path / "out.zip")
    first, second = (json.loads(files[f"assets/{mod}/lang/zh_tw.json"]) for mod in "ab")
    assert (set(first), set(second)) == ({"gui.same", "item.a.x"}, {"gui.same", "item.b.y"})
    assert first["gui.same"] == second["gui.same"]


def test_text_that_looks_like_marks_comes_out_unchanged(tmp_path):
    odd = {"gui.odd.a": "Use <1> or \\<2/> here", "gui.odd.b": 'Say "hi" \\ bye\n\tnow', "gui.odd.c": "Half \ud83d emoji"}
    path = make(tmp_path / "root", write(tmp_path / "mods", odd=jar("odd", json.dumps(odd))), name="odd")
    with lock(path):
        project = ModProject(path)
        project.choose(None, every=True)
        for record in project.found:
            assert not project.decide(record, "中" + record.markup), record.markup
        project.save()
    texts = json.loads(packed(path, tmp_path / "out.zip")["assets/odd/lang/zh_tw.json"])
    assert texts == {key: f"中{value}" for key, value in odd.items()}


# 遊戲自己的程式判定相容的寫法，見 docs/spikes.md。
@pytest.mark.parametrize("release", RELEASES, ids=lambda release: release.name)
def test_every_version_gets_a_format_the_game_accepts(release):
    pack = pack_meta(release)["pack"]
    assert "supported_formats" not in pack
    is_new = release.name.startswith("26.") or release.name in ("1.21.9", "1.21.10", "1.21.11")
    assert {key: pack[key] for key in pack if key != "description"} == (
        dict.fromkeys(("pack_format", "min_format", "max_format"), release.resource_format[0]) if is_new else {"pack_format": release.resource_format[0]}
    )


def test_known_formats():
    known = {"1.17.1": 7, "1.19.2": 9, "1.20.1": 15, "1.21.1": 34, "1.21.8": 64, "1.21.10": 69, "26.1": 84}
    assert {name: pack_meta(projects.release_named(name))["pack"]["pack_format"] for name in known} == known


def test_the_same_translations_give_the_same_bytes(tmp_path, path):
    packed(path, tmp_path / "one.zip")
    packed(path, tmp_path / "two.zip")
    assert (tmp_path / "one.zip").read_bytes() == (tmp_path / "two.zip").read_bytes()


def test_nothing_translated_makes_no_pack(tmp_path):
    path = make(tmp_path / "root", pack(tmp_path / "Pack"))
    with pytest.raises(WorkspaceError, match="還沒有翻好的文字"):
        packed(path, tmp_path / "out.zip")
    assert not (tmp_path / "out.zip").exists()


def test_a_place_that_cannot_be_written(tmp_path, path):
    target = tmp_path / "out.zip"
    target.write_bytes(b"old")
    with pytest.raises(WorkspaceError, match="已經有東西"):
        packed(path, target)
    if os.name == "nt":
        import msvcrt

        with target.open("rb+") as held:  # 遊戲正在使用
            msvcrt.locking(held.fileno(), msvcrt.LK_NBLCK, 1)
            with pytest.raises(WorkspaceError, match="原來的檔案沒有改變.*停用"):
                packed(path, target, replace=True)
            held.seek(0)
            msvcrt.locking(held.fileno(), msvcrt.LK_UNLCK, 1)
        target.chmod(stat.S_IREAD)
        with pytest.raises(WorkspaceError, match="原來的檔案沒有改變"):
            packed(path, target, replace=True)
        target.chmod(stat.S_IWRITE)
    assert target.read_bytes() == b"old"
    assert [p.name for p in tmp_path.glob("*.tmp")] == []
    for wrong in (tmp_path / "nowhere/out.zip", tmp_path / "out.jar", Path("out.zip")):
        with pytest.raises(WorkspaceError):
            packed(path, wrong)
    assert packed(path, target, replace=True)
