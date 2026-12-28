"""模組翻譯：讀取、建立專案、勾選，以及模組增加、更新、移除之後（計畫 P4-U5 的 7.1、7.2）。"""

import json
import time
from pathlib import Path

import pytest
from build_mods import GEARS, LAMPS, LOADERS, community, fake, jar, nested, pack, write

from anvill10n.common.errors import WorkspaceError, WorkspaceExists
from anvill10n.extract import mods as reading
from anvill10n.extract.mods import community_texts, read_json, read_mods
from anvill10n.profiles import RELEASES
from anvill10n.translate import mods as projects
from anvill10n.translate.mods import ModProject
from anvill10n.translate.progress import Progress
from anvill10n.translate.names import NOT_CHOSEN, SAME_ENGLISH, version_of
from anvill10n.workspace import lock, read_manifest, records

V1_20 = projects.release_named("1.20.1")


def everything(folder: Path) -> dict[str, tuple[bytes, int]]:
    """資料夾裡每個檔案的內容與修改時間。"""
    return {str(p): (p.read_bytes(), p.stat().st_mtime_ns) for p in sorted(folder.rglob("*")) if p.is_file()}


def make(root: Path, source: Path, texts=None, name: str | None = None) -> Path:
    return projects.create(read_mods([source]), [source], root, V1_20, name, texts)


def translate_all(path: Path, prefix: str = "譯") -> None:
    """每一筆都用固定的規則翻好：保留參數與格式碼。"""
    with lock(path):
        current = ModProject(path)
        for record in current.found:
            if record.status == records.PENDING:
                assert not current.decide(record, prefix + fake(record.markup)), record.markup
        current.save()


def by_key(path: Path) -> dict[str, records.Record]:
    return {r.anchor["key"]: r for r in records.load(path) if "key" in r.anchor}


# ---------------------------------------------------------------- 讀取


@pytest.mark.parametrize("loader", LOADERS)
def test_reads_every_loader(tmp_path, loader):
    data = jar("gearbox", GEARS, {"item.gearbox.copper_gear": "銅齒輪"}, name="Gear Box", version="1.2.3", loader=loader)
    found = read_mods([write(tmp_path / "mods", one=data)])
    [mod] = found.mods
    assert (mod.id, mod.name, mod.version, mod.jar, mod.inside) == ("gearbox", "Gear Box", "1.2.3", "one.jar", [])
    assert (len(mod.english), len(mod.chinese), found.jars, found.warnings) == (5, 1, 1, [])


def test_reads_jars_inside_jars_up_to_four_levels(tmp_path):
    found = read_mods([write(tmp_path / "mods", outer=nested(5))])
    assert [(mod.id, len(mod.inside)) for mod in found.mods] == [(f"level{n}", n) for n in range(5)]
    assert found.mods[4].inside == [f"level{n}.jar" for n in range(1, 5)]
    [warning] = found.warnings
    assert "level5.jar" in warning and "太深" in warning


def test_made_mods_do_not_depend_on_the_clock(monkeypatch):
    """打包後的元件和原始碼各做一次來比較，自編的模組要每次都相同。"""
    now = nested(1)
    monkeypatch.setattr("time.localtime", lambda *_: (2001, 2, 3, 4, 5, 6, 5, 34, 0))
    assert nested(1) == now


def test_the_same_mods_are_found_from_a_folder_or_the_files(tmp_path):
    folder = pack(tmp_path / "My Pack")
    ways = [[folder], [folder / "mods"], sorted((folder / "mods").glob("*.jar"))]
    for deeper in (".minecraft", "minecraft"):
        ways.append([pack(tmp_path / deeper.strip(".") / "Prism" / deeper).parent])
    seen = [[(m.id, m.name, m.version, m.english, m.chinese) for m in read_mods(way).mods] for way in ways]
    assert all(mods == seen[0] for mods in seen)
    assert [mod[0] for mod in seen[0]] == ["bolts", "copied", "gearbox", "lampworks"]  # .disabled 的不讀
    assert {read_mods(way).name for way in ways[:3]} == {"My Pack"}


@pytest.mark.parametrize("where, name, content", [
    ("parent", "mmc-pack.json", {"components": [{"uid": "org.lwjgl3", "version": "3"}, {"uid": "net.minecraft", "version": "1.20.1"}]}),
    ("here", "minecraftinstance.json", {"baseModLoader": {"minecraftVersion": "1.20.1"}}),
    ("here", "minecraftinstance.json", {"gameVersion": "1.20.1"}),
    ("here", "modrinth.index.json", {"dependencies": {"minecraft": "1.20.1", "fabric-loader": "0.16"}}),
])  # fmt: skip
def test_finds_the_game_version(tmp_path, where, name, content):
    folder = pack(tmp_path / "Pack" / ".minecraft")
    file = (folder.parent if where == "parent" else folder) / name
    file.write_text(json.dumps(content), encoding="utf-8")
    assert read_mods([folder / "mods"]).version == "1.20.1"
    # 不支援的版本、讀不懂的檔案：由使用者選，不自己猜。
    file.write_text(json.dumps(content).replace("1.20.1", "1.12.2"), encoding="utf-8")
    assert read_mods([folder / "mods"]).version is None
    file.write_text("{", encoding="utf-8")
    assert read_mods([folder / "mods"]).version is None


def test_odd_language_files(tmp_path):
    texts = '{"item.%s.a": "Good Thing"}'
    good = {
        "comments": '\ufeff{ // 註解\n "item.comments.a": "Good // Thing", /* 另一種 */ "item.comments.b": "Two, ]", # 井號\n}',
        "comma": '{"item.comma.a": "Good Thing",}',
        "numbers": '{"item.numbers.a": "Good Thing", "item.numbers.b": 3, "item.numbers.c": ["x"]}',
    }
    bad = {"empty": "", "broken": '{"item.broken.a": "Bad', "listed": "[1]", "latin": texts.encode("utf-16")}
    good["accent"] = '{"item.accent.a": "Good Caf\xe9"}'.encode("latin-1")  # Java 讀檔時換成 U+FFFD，其他照常
    jars = {name: jar(name, text) for name, text in (good | bad).items()} | {"damaged": b"PK\x03\x04 not a zip"}
    found = read_mods([write(tmp_path / "mods", **jars)])
    assert {mod.id: mod.english for mod in found.mods} == {
        "comments": {"item.comments.a": "Good // Thing", "item.comments.b": "Two, ]"},
        "comma": {"item.comma.a": "Good Thing"},
        "numbers": {"item.numbers.a": "Good Thing"},
        "accent": {"item.accent.a": "Good Caf\ufffd"},
    }
    said = "\n".join(found.warnings)
    assert "numbers.jar" in said and "2 筆不是文字" in said
    for name in (*bad, "damaged"):
        assert f"{name}.jar" in said, name
    assert len(found.warnings) == 6
    assert "broken.jar 的 assets/broken/lang/en_us.json 格式錯誤（第 1 行）" in said and "Expecting" not in said


def test_explains_when_there_is_nothing_to_read(tmp_path):
    empty = tmp_path / "empty"
    empty.mkdir()
    (empty / "readme.txt").write_text("hi")
    chinese = write(tmp_path / "zh" / "mods", only=jar("only", None, {"item.only.a": "只有中文"}))
    done = write(tmp_path / "done" / "mods", a=jar("a", {"item.a.b": "Thing"}, {"item.a.b": "東西"}))
    for paths, reason in [
        ([empty], "沒有模組"), ([empty / "readme.txt"], "不是模組"), ([tmp_path / "nowhere"], "找不到"),
        ([chinese], "找不到英文語言檔"), ([], "沒有選模組"),
    ]:  # fmt: skip
        with pytest.raises(WorkspaceError, match=reason):
            read_mods(paths)
    with pytest.raises(WorkspaceError, match="都已經有繁體中文"):
        make(tmp_path / "root", done)


def test_the_same_namespace_in_several_jars(tmp_path):
    inner = jar("shared", {"item.shared.a": "Inner Thing", "item.shared.b": "Only Inside"})
    one = jar("shared", {"item.shared.a": "Outer Thing"}, name="Shared Lib", version="2", inside={"old.jar": inner})
    found = read_mods([write(tmp_path / "mods", one=one)])
    [mod] = found.mods
    assert (mod.name, mod.version, mod.inside) == ("Shared Lib", "2", [])
    assert mod.english == {"item.shared.a": "Outer Thing", "item.shared.b": "Only Inside"}
    assert "1 筆英文不同" in found.warnings[0]


def test_reads_the_texts_a_modpack_adds(tmp_path):
    folder = pack(tmp_path / "Pack")
    lang = folder / "kubejs/assets/gearbox/lang/en_us.json"
    lang.parent.mkdir(parents=True)
    lang.write_text('{"item.gearbox.copper_gear": "Renamed Gear", "item.gearbox.extra": "Extra Part"}')
    gearbox = next(mod for mod in read_mods([folder]).mods if mod.id == "gearbox")
    assert (gearbox.name, gearbox.english["item.gearbox.copper_gear"], gearbox.english["item.gearbox.extra"]) == ("Gearbox", "Renamed Gear", "Extra Part")


# ---------------------------------------------------------------- 專案


def test_what_is_missing(tmp_path):
    folder = pack(tmp_path / "My Pack")
    before = everything(folder)
    path = make(tmp_path / "root", folder)
    assert path.name == "my-pack"
    mods = {mod["id"]: mod for mod in projects.load_mods(path)["mods"]}
    counts = {name: [mod[k] for k in ("keys", "own", "same", "missing", "chosen")] for name, mod in mods.items()}
    assert counts == {"gearbox": [5, 0, 0, 5, False], "lampworks": [5, 1, 0, 4, False], "bolts": [2, 0, 0, 2, False], "copied": [1, 0, 1, 0, False]}
    found = by_key(path)
    assert "item.lampworks.brass_lamp" not in found  # 模組自己有
    assert {r.reason for r in found.values()} == {NOT_CHOSEN, SAME_ENGLISH}
    assert ModProject(path).summary()["counts"]["pending"] == 0
    assert found["gui.gearbox.speed"].context_hint == "Gearbox：gui.gearbox.speed"
    assert [found[k].kind for k in ("item.gearbox.copper_gear", "item.gearbox.copper_gear.tooltip")] == ["mod_name", "mod_text"]
    assert everything(folder) == before
    with pytest.raises(WorkspaceExists):
        make(tmp_path / "root", folder)
    with pytest.raises(WorkspaceError, match="不支援 Minecraft 1.12.2"):
        projects.release_named("1.12.2")


def test_broken_language_files_do_not_take_forever():
    since = time.perf_counter()
    for text in ('"\\' * 100_000, "/* " * 100_000, ",/*" * 100_000, "," + " " * 200_000 + "x", '{"a":' * 50_000):
        with pytest.raises((ValueError, RecursionError)):
            read_json(text.encode())
    assert time.perf_counter() - since < 5


def test_a_very_deep_file_in_kubejs_is_only_skipped(tmp_path):
    folder = write(tmp_path / "Pack/mods", one=jar("one", {"item.one.x": "Red Stone"})).parent
    place = folder / "kubejs/assets/deep/lang"
    place.mkdir(parents=True)
    (place / "en_us.json").write_text("[" * 200_000)
    found = read_mods([folder])
    assert [mod.id for mod in found.mods] == ["one"] and any("kubejs" in line and "已略過" in line for line in found.warnings)


def test_language_files_that_are_too_big_together(tmp_path, monkeypatch):
    monkeypatch.setattr(reading, "MAX_LANGS", 200)
    folder = write(tmp_path / "mods", **{f"m{n}": jar(f"m{n}", {f"item.m{n}.x": "Red Stone " * 5}) for n in range(9)})
    with pytest.raises(WorkspaceError, match="合起來超過"):
        read_mods([folder])


def test_a_mod_with_only_english_ends_up_fully_translated(tmp_path):
    path = make(tmp_path / "root", write(tmp_path / "mods", gearbox=jar("gearbox", GEARS)), name="one")
    assert ModProject(path).choose(None, every=True)["missing"] == 5
    translate_all(path)
    assert {key for key, r in by_key(path).items() if r.status == records.TRANSLATED} == set(GEARS)
    assert ModProject(path).stage() == "done"


def test_choosing(tmp_path):
    path = make(tmp_path / "root", pack(tmp_path / "Pack"))

    def pending():
        return {space for r in records.load(path) if r.status == records.PENDING for space in projects.spaces(r)}

    before = {file: file.read_bytes() for file in (path / "l10n").iterdir()}
    seen = ModProject(path).choose(None, top=1, preview=True)
    assert {file: file.read_bytes() for file in (path / "l10n").iterdir()} == before
    assert ModProject(path).choose(None, top=1) == seen
    assert (len(seen["chosen"]), seen["missing"], seen["new_terms"]) == (1, 5, 0)
    assert pending() == {"gearbox"}
    ModProject(path).choose(None, ["bolts", "lampworks"])
    assert pending() == {"bolts", "lampworks"}
    # 還是英文的，勾選之後才列入。
    assert len(ModProject(path).choose(None, every=True)["chosen"]) == 3
    seen = ModProject(path).choose(None, every=True, include_same=True)
    assert (len(seen["chosen"]), seen["missing"], seen["new_terms"]) == (4, 12, 0)
    assert "copied" in pending()
    ModProject(path).choose(None, [], include_same=False)
    assert pending() == set()
    with pytest.raises(WorkspaceError, match="沒有這個模組"):
        ModProject(path).choose(None, ["nope"])


def test_unchoosing_keeps_what_is_translated(tmp_path):
    path = make(tmp_path / "root", pack(tmp_path / "Pack"))
    ModProject(path).choose(None, ["gearbox"])
    translate_all(path)
    ModProject(path).choose(None, [])
    assert sum(r.status == records.TRANSLATED for r in records.load(path)) == 5  # 名稱相同的 bolts 沒有勾選，不套用


def test_the_community_pack_only_leaves_keys_behind(tmp_path):
    folder = pack(tmp_path / "Pack")
    texts = {"gearbox": {"item.gearbox.copper_gear": "社群銅齒輪", "gui.gearbox.speed": GEARS["gui.gearbox.speed"]}, "other": {"a": "社群別的"}}
    source = community(tmp_path / "community.zip", texts)
    path = make(tmp_path / "root", folder, community_texts(source))
    [gearbox] = [mod for mod in projects.load_mods(path)["mods"] if mod["id"] == "gearbox"]
    assert (gearbox["community"], gearbox["missing"]) == (1, 4)  # 內容還是英文的不算
    assert "item.gearbox.copper_gear" not in by_key(path)
    for file in path.rglob("*"):
        if file.is_file():
            assert "社群" not in file.read_text(encoding="utf-8", errors="ignore"), file
    # 之後重新讀取時沒有再給一次，也記得哪些有人翻好。
    ModProject(path).reload(read_mods([folder]), [folder], V1_20, None)
    assert "item.gearbox.copper_gear" not in by_key(path)
    (tmp_path / "bad.zip").write_bytes(b"no")
    with pytest.raises(WorkspaceError, match="資源包打不開"):
        community_texts(tmp_path / "bad.zip")
    with pytest.raises(WorkspaceError, match="不是有繁體中文的資源包"):
        community_texts(community(tmp_path / "none.zip", {}))


def test_one_key_in_several_mods_is_translated_once(tmp_path):
    first, second = {"gui.shared.ok": "Accept Now", "item.a.x": "Red Stone"}, {"gui.shared.ok": "Accept It", "item.b.y": "Blue Stone"}
    done = jar("c", {"gui.done": "Finish Up"}, {"gui.done": "完成"}), jar("d", {"gui.done": "Finish Up"})
    path = make(tmp_path / "root", write(tmp_path / "mods", a=jar("a", first), b=jar("b", second), c=done[0], d=done[1]), name="keys")
    found = by_key(path)
    assert found["gui.shared.ok"].anchor["spaces"] == ["a", "b"]
    assert "gui.done" not in found, "有一個模組已經有繁中，遊戲就會顯示它"
    assert any("1 個鍵" in line for line in read_manifest(path)["warnings"])
    ModProject(path).choose(None, ["b"])
    assert by_key(path)["gui.shared.ok"].status == records.PENDING


# ---------------------------------------------------------------- 增加、更新、移除


def started(tmp_path) -> tuple[Path, Path]:
    """已經翻完 gearbox 和 lampworks 的專案。"""
    folder = pack(tmp_path / "Pack")
    path = make(tmp_path / "root", folder)
    ModProject(path).choose(None, ["gearbox", "lampworks"])
    translate_all(path)
    return folder, path


def reload(path: Path, folder: Path, version: str = "1.20.1", texts=None) -> dict:
    with lock(path):
        return ModProject(path).reload(read_mods([folder]), [folder], projects.release_named(version), None, texts)


def test_adding_a_mod_changes_nothing_else(tmp_path):
    folder, path = started(tmp_path)
    before = {key: (r.status, r.translation, r.by) for key, r in by_key(path).items()}
    assert not projects.outdated(path)
    write(folder / "mods", newcomer=jar("newcomer", {"item.newcomer.a": "Fresh Thing", "item.newcomer.gear": "Copper Gear"}))
    assert projects.outdated(path)
    result = reload(path, folder)
    assert {k: result[k] for k in ("added", "changed", "removed", "restored", "provided")} == dict(added=2, changed=0, removed=0, restored=0, provided=0)
    after = by_key(path)
    assert {key: (after[key].status, after[key].translation, after[key].by) for key in before} == before
    assert after["item.newcomer.a"].reason == NOT_CHOSEN
    assert not projects.outdated(path)
    # 勾選新模組：英文相同的名稱直接沿用，只剩一筆要翻。
    assert ModProject(path).choose(None, ["newcomer"])["missing"] == 1
    assert by_key(path)["item.newcomer.gear"].translation == before["item.gearbox.copper_gear"][1]


def test_updating_a_mod_only_returns_what_changed(tmp_path):
    folder, path = started(tmp_path)
    old = by_key(path)["gui.gearbox.speed"].translation
    before = {key: r.translation for key, r in by_key(path).items()}
    changed = GEARS | {"gui.gearbox.speed": "Rotation: %d%%", "item.gearbox.copper_gear.tooltip": "  Turns at %s rpm "}
    (folder / "mods/gearbox.jar").unlink()
    write(folder / "mods", **{"gearbox-1.3": jar("gearbox", dict(reversed(changed.items())), name="Gearbox Reborn", version="1.3")})
    result = reload(path, folder)
    assert (result["changed"], result["added"], result["removed"]) == (1, 0, 0)
    after = by_key(path)
    assert (after["gui.gearbox.speed"].status, old in after["gui.gearbox.speed"].reason) == (records.PENDING, True)
    assert after["item.gearbox.copper_gear.tooltip"].translation == f"  {before['item.gearbox.copper_gear.tooltip'].strip()} "
    for key in set(GEARS) - {"gui.gearbox.speed", "item.gearbox.copper_gear.tooltip"}:
        assert after[key].translation == before[key], key
    mod = next(m for m in projects.load_mods(path)["mods"] if m["id"] == "gearbox")
    assert (mod["name"], mod["version"], mod["jar"], mod["chosen"]) == ("Gearbox Reborn", "1.3", "gearbox-1.3.jar", True)
    # 取消勾選再勾回來，仍然看得到之前的譯文。
    ModProject(path).choose(None, [])
    ModProject(path).choose(None, ["gearbox"])
    assert old in by_key(path)["gui.gearbox.speed"].reason


def test_removing_a_mod_and_putting_it_back(tmp_path):
    folder, path = started(tmp_path)
    before = {key: r.translation for key, r in by_key(path).items() if "gearbox" in key}
    data = (folder / "mods/gearbox.jar").read_bytes()
    (folder / "mods/gearbox.jar").unlink()
    result = reload(path, folder)
    assert (result["removed"], result["restored"], result["dropped"]) == (5, 0, 2)  # bolts 包在裡面，還沒翻
    assert not any("gearbox" in key for key in by_key(path))
    (folder / "mods/gearbox.jar").write_bytes(data)
    result = reload(path, folder)
    assert (result["removed"], result["restored"], result["added"]) == (0, 5, 2)
    assert {key: r.translation for key, r in by_key(path).items() if "gearbox" in key} == before
    assert (path / projects.REMOVED).read_bytes() == b""


@pytest.mark.parametrize("between", ["nothing", "another", "translated"])
def test_going_back_to_an_older_mod_keeps_the_translation(tmp_path, between):
    """更新之後又換回舊版：英文相同，之前的譯文還能用。中間更新過幾次、重翻過都一樣。"""
    folder, release = tmp_path / "mods", projects.release_named("1.21.8")

    def update(english):
        write(folder, a=jar("aa", {"item.aa.gear": english, "item.aa.rod": "Tin Rod"}))
        return ModProject(path).reload(read_mods([folder]), [folder], release, None)

    def translate(text):
        progress = Progress(path)
        progress.edit((gear := by_key(path)["item.aa.gear"]).uid, text, version_of(gear))

    write(folder, a=jar("aa", {"item.aa.gear": "Copper Gear", "item.aa.rod": "Tin Rod"}))
    path = projects.create(read_mods([folder]), [folder], tmp_path / "root", release)
    ModProject(path).choose(None, every=True)
    translate("銅齒輪")
    assert update("Copper Cog")["changed"] == 1
    if between == "another":
        update("Copper Wheel")
    if between == "translated":
        translate("銅嵌齒輪")
    else:
        assert "銅齒輪" in by_key(path)["item.aa.gear"].reason
    assert update("Copper Gear")["restored"] == 1
    gear = by_key(path)["item.aa.gear"]
    assert (gear.status, gear.translation, gear.by, gear.reason) == (records.TRANSLATED, "銅齒輪", "person", None)


def test_a_mod_that_comes_back_is_still_chosen(tmp_path):
    """jar 只下載到一半時重新讀取，也像是移除過一次；勾選和「不翻譯」都要留著。"""
    folder, release = tmp_path / "mods", projects.release_named("1.21.8")
    b = jar("bb", {"item.bb.gear": "Copper Gear", "item.bb.name": "Tin Rod"})
    write(folder, a=jar("aa", {"item.aa.x": "Zinc Rod"}), b=b, c=jar("cc", {"item.cc.x": "Lead Rod"}))
    path = projects.create(read_mods([folder]), [folder], tmp_path / "root", release)
    ModProject(path).choose(None, ["aa", "bb"])
    Progress(path).set_status([by_key(path)["item.bb.name"].uid], "skip")
    (folder / "b.jar").write_bytes(b[: len(b) // 2])
    ModProject(path).reload(read_mods([folder]), [folder], release, None)
    assert "bb" not in {mod["id"] for mod in ModProject(path).mods}
    ModProject(path).choose(None, ["aa"])
    (folder / "b.jar").write_bytes(b)
    ModProject(path).reload(read_mods([folder]), [folder], release, None)
    assert {mod["id"] for mod in ModProject(path).mods if mod["chosen"]} == {"aa", "bb"}
    found = by_key(path)
    assert (found["item.bb.gear"].status, found["item.bb.name"].status) == (records.PENDING, records.SKIP)
    assert found["item.bb.name"].reason == records.PERSON_SKIP
    assert ModProject(path).away == []


def test_a_folder_with_the_game_itself(tmp_path):
    """有的啟動器把遊戲本體的 jar 放在 mods 旁邊。"""
    write(tmp_path / "1.20.1-Forge", game=jar("minecraft", {"item.minecraft.a": "Stone"}))
    write(tmp_path / "1.20.1-Forge/mods", a=jar("aa", {"item.aa.gear": "Copper Gear"}))
    assert [mod.id for mod in read_mods([tmp_path / "1.20.1-Forge"]).mods] == ["aa"]


def test_texts_added_to_the_modpack_later_are_noticed(tmp_path):
    folder = tmp_path / "Pack"
    write(folder / "mods", a=jar("aa", {"item.aa.gear": "Copper Gear"}))
    path = projects.create(read_mods([folder]), [folder], tmp_path / "root", projects.release_named("1.21.8"))
    assert not projects.outdated(path)
    lang = folder / "kubejs/assets/aa/lang/en_us.json"
    lang.parent.mkdir(parents=True)
    lang.write_text('{"item.aa.extra": "Extra Part"}')
    assert projects.outdated(path)
    ModProject(path).reload(read_mods([folder]), [folder], projects.release_named("1.21.8"), None)
    assert not projects.outdated(path)
    lang.unlink()
    assert projects.outdated(path)


@pytest.mark.parametrize(("mine", "theirs", "expected"), [
    ("person", "person", "紅銅齒輪"),  # 移除的期間改過的，比較新
    ("person", "agent", "銅齒輪"),  # 人決定的比 AI 翻的優先
    ("agent", "agent", "紅銅齒輪"),
])  # fmt: skip
def test_the_same_name_agrees_after_putting_a_mod_back(tmp_path, mine, theirs, expected):
    folder, release = tmp_path / "mods", projects.release_named("1.21.8")
    write(folder, a=jar("aa", {"item.aa.gear": "Copper Gear"}), b=jar("bb", {"item.bb.gear": "Copper Gear"}))
    path = projects.create(read_mods([folder]), [folder], tmp_path / "root", release)
    ModProject(path).choose(None, every=True)

    def decide(text, by):
        progress = Progress(path)
        for record in progress.found:
            if record.kind == "mod_name":
                record.status, record.translation, record.by = records.TRANSLATED, text, by
        progress.save()

    decide("銅齒輪", mine)
    data = (folder / "b.jar").read_bytes()
    (folder / "b.jar").unlink()
    ModProject(path).reload(read_mods([folder]), [folder], release, None)
    decide("紅銅齒輪", theirs)
    (folder / "b.jar").write_bytes(data)
    assert ModProject(path).reload(read_mods([folder]), [folder], release, None)["restored"] == 1
    assert {key: r.translation for key, r in by_key(path).items()} == {"item.aa.gear": expected, "item.bb.gear": expected}


def test_a_mod_that_now_has_its_own_chinese(tmp_path):
    folder, path = started(tmp_path)
    write(folder / "mods", lampworks=jar("lampworks", LAMPS, {"item.lampworks.oil_can": "油罐", "item.lampworks.brass_lamp": "黃銅燈"}))
    result = reload(path, folder)
    assert (result["provided"], result["removed"]) == (1, 0)
    assert "item.lampworks.oil_can" not in by_key(path)


def test_changing_the_game_version_keeps_every_translation(tmp_path):
    folder, path = started(tmp_path)
    before = [r for r in records.load(path)]
    reload(path, folder, "1.21.10")
    assert records.load(path) == before
    assert read_manifest(path)["version"] == "1.21.10"


def test_every_supported_version_can_be_chosen():
    assert all(projects.release_named(release.name) is release for release in RELEASES)
