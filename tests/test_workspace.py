import json
import os
import shutil
import subprocess
import sys
import time
import zipfile
from pathlib import Path

import pytest
from build_maps import IDS, build, save_level, zip_folder
from helpers import contents, put_product

from anvill10n import workspace as ws
from anvill10n.cli import main
from anvill10n.common.errors import WorkspaceError, describe
from anvill10n.common.files import remove_tree
from anvill10n.profiles import UnsupportedVersion
from anvill10n.workspace import export, locks, read_manifest, scan, sources
from anvill10n.workspace.exporting import _Exporter
from anvill10n.workspace.importing import MAX_PATH


def snapshot(path: Path) -> dict:
    """檔案內容與修改時間，用來確認原始地圖沒有被動過。"""
    paths = [path, *path.rglob("*")] if path.is_dir() else [path]
    return {p: (p.stat().st_mtime_ns, p.is_file() and p.read_bytes()) for p in paths}


@pytest.fixture
def world(tmp_path):
    return build("snbt_1_21_8", tmp_path / "source")


@pytest.fixture
def workspaces(tmp_path):
    return tmp_path / "workspaces"


def make_zip(path: Path, files: dict[str, bytes], level: str | None = "World/level.dat") -> Path:
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as file:
        if level is not None:
            save_level(path.parent / "level.tmp", "Test", 4440, "1.21.8")
            file.write(path.parent / "level.tmp", level)
        for name, data in files.items():
            info = zipfile.ZipInfo("x")
            info.filename = name  # 避免 zipfile 先把不安全的名稱改掉
            file.writestr(info, data)
    return path


# ---------------------------------------------------------------- 匯入後原樣匯出


@pytest.mark.parametrize("map_id", IDS)
@pytest.mark.parametrize("form", ["folder", "zip", "zip-without-folder"])
def test_round_trip_is_identical(map_id, form, tmp_path, workspaces):
    source = build(map_id, tmp_path / "source")
    if form != "folder":
        (tmp_path / "source" / "READ ME.txt").write_text("outside the world")
        inner = form == "zip-without-folder"
        source = zip_folder(source if inner else tmp_path / "source", tmp_path / "My Map v1.0.zip")
    before = snapshot(source)

    result = scan(source, workspaces)
    exported = export(result.path)

    assert exported.name == source.name
    assert contents(exported) == contents(source)
    assert snapshot(source) == before
    assert result.warnings == []


def test_packs_are_unpacked_and_recorded(world, workspaces):
    result = scan(world, workspaces, "demo")
    assert result.path == workspaces / "demo"
    assert (result.path / "original/map/datapacks/quest.zip/pack.mcmeta").is_file()
    assert (result.path / "original/map/resources.zip/assets/quest/lang/en_us.json").is_file()
    manifest = read_manifest(result.path)
    assert manifest["name"] == "§6The Lost Lantern"
    assert (manifest["profile"], manifest["data_version"]) == ("component_snbt", 4440)
    assert sorted(path.name for path in result.path.iterdir()) == ["l10n", "original"]


def test_the_original_is_read_only(world, workspaces):
    path = scan(world, workspaces, "demo").path
    with pytest.raises(PermissionError):
        (path / "original/map/level.dat").write_bytes(b"x")
    remove_tree(path)  # 刪除工作區時不受影響
    assert not path.exists()


def test_the_product_replaces_and_adds_files(world, workspaces):
    path = scan(world, workspaces, "demo").path
    lang = "map/resources.zip/assets/quest/lang"
    put_product(path, {
        f"{lang}/zh_tw.json": '{"quest.hint": "往北邊的煙走。"}'.encode(), f"{lang}/en_us.json": b"{}", "map/new.txt": b"added",
    })  # fmt: skip

    exported = export(path)
    with zipfile.ZipFile(exported / "resources.zip") as pack:
        assert json.loads(pack.read("assets/quest/lang/zh_tw.json")) == {"quest.hint": "往北邊的煙走。"}
        assert pack.read("assets/quest/lang/en_us.json") == b"{}"
    assert (exported / "new.txt").read_text() == "added"
    assert (exported / "level.dat").read_bytes() == (world / "level.dat").read_bytes()


def test_zip_attributes_are_kept(tmp_path, workspaces):
    source = make_zip(tmp_path / "map.zip", {})
    with zipfile.ZipFile(source, "a") as file:
        file.comment = b"made by someone"
        info = zipfile.ZipInfo("World/run.sh", (2020, 2, 3, 4, 5, 6))
        info.external_attr, info.create_system, info.comment = 0o755 << 16, 3, b"note"
        file.writestr(info, "echo", zipfile.ZIP_STORED)
        file.writestr("World/big.txt", "a" * 5000, zipfile.ZIP_BZIP2)

    def attributes(path):
        with zipfile.ZipFile(path) as file:
            fields = ("filename", "date_time", "external_attr", "create_system", "comment", "compress_type")
            return file.comment, [[getattr(info, name) for name in fields] for info in file.infolist()]

    assert attributes(export(scan(source, workspaces).path)) == attributes(source)


def test_awkward_names_survive(tmp_path, workspaces):
    """Windows 放不下的檔名，匯出後仍與原檔相同。"""
    pack = make_zip(
        tmp_path / "pack.zip",
        {
            "assets/A.png": b"1",
            "assets/a.png": b"2",  # 只差大小寫
            "assets/con.png": b"3",  # Windows 保留名稱
            "assets/what?.png": b"4",
            "assets/dot.": b"5",
            "assets//double.png": b"6",
            "assets/" + "long/" * 60 + "name.png": b"7",
            "assets/file": b"8",
            "assets/file/inside": b"9",  # 同名的檔案與資料夾
            ".git/config": b"10",
            ".gitignore": b"*\n",
            ".gitattributes": b"* text eol=lf\n",
            "assets/crlf.txt": b"a\r\nb\r\n",
            "__raw__/00001": b"11",
        },
        level=None,
    )
    files = {"World/resources.zip": pack.read_bytes(), "World/.git/HEAD": b"x", "World/地圖.txt": b"y"}
    source = make_zip(tmp_path / "map.zip", files)
    result = scan(source, workspaces)
    assert result.warnings == []
    assert contents(export(result.path)) == contents(source)


def test_duplicate_members_are_kept(tmp_path, workspaces):
    source = make_zip(tmp_path / "map.zip", {"World/a.txt": b"first"})
    with zipfile.ZipFile(source, "a") as file, pytest.warns(UserWarning, match="Duplicate"):
        file.writestr("World/a.txt", "second")
    assert contents(export(scan(source, workspaces).path)) == contents(source)


def test_non_utf8_names_keep_their_bytes(tmp_path, workspaces):
    source = make_zip(tmp_path / "map.zip", {"World/XXXX.txt": b"text"})
    raw = source.read_bytes().replace(b"XXXX", "Мир".encode("cp866") + b"!")
    source.write_bytes(raw)
    exported = export(scan(source, workspaces).path)
    assert exported.read_bytes().count("Мир".encode("cp866") + b"!") == 2


def test_backslash_separators_are_accepted(tmp_path, workspaces):
    source = make_zip(tmp_path / "map.zip", {"World\\datapacks\\a.txt": b"text"})
    path = scan(source, workspaces).path
    assert (path / "original/map/datapacks/a.txt").read_bytes() == b"text"


def test_unreadable_pack_is_kept_with_a_warning(world, workspaces):
    broken = b"PK\x03\x04 not really a zip"
    (world / "datapacks/broken.zip").write_bytes(broken)
    with zipfile.ZipFile(world / "resources.zip") as pack:
        start = pack.getinfo("pack.mcmeta").header_offset + 30 + len("pack.mcmeta")
    damaged = bytearray((world / "resources.zip").read_bytes())
    damaged[start : start + 20] = bytes(20)  # 目錄完好，但檔案內容損壞
    (world / "resources.zip").write_bytes(damaged)
    result = scan(world, workspaces)
    assert len(result.warnings) == 2
    assert "datapacks/broken.zip" in result.warnings[0]
    assert "resources.zip" in result.warnings[1]
    exported = export(result.path)
    assert (exported / "datapacks/broken.zip").read_bytes() == broken
    assert (exported / "resources.zip").read_bytes() == damaged


# ---------------------------------------------------------------- 拒絕匯入


def refused(source: Path, workspaces: Path, match: str) -> None:
    before = snapshot(source)
    with pytest.raises((WorkspaceError, UnsupportedVersion), match=match):
        scan(source, workspaces)
    assert not workspaces.exists() or list(workspaces.iterdir()) == []  # 沒有留下半成品
    assert snapshot(source) == before


@pytest.mark.parametrize(
    "name",
    [
        "../evil.txt",
        "World/../../evil.txt",
        "/etc/evil.txt",
        "C:/evil.txt",
        "C:evil.txt",
        "..\\evil.txt",
        "World\\..\\..\\evil.txt",
        "\\\\server\\share\\evil.txt",
    ],
)
@pytest.mark.parametrize("nested", [False, True], ids=["map", "pack"])
def test_unsafe_paths_are_refused(name, nested, tmp_path, workspaces):
    if nested:
        pack = make_zip(tmp_path / "pack.zip", {name: b"evil"}, level=None)
        source = make_zip(tmp_path / "map.zip", {"World/datapacks/pack.zip": pack.read_bytes()})
    else:
        source = make_zip(tmp_path / "map.zip", {name: b"evil"})
    refused(source, workspaces, "不安全的路徑")
    assert not list(tmp_path.rglob("evil.txt"))


@pytest.mark.parametrize("nested", [False, True], ids=["map", "pack"])
def test_zip_bomb_is_refused(nested, tmp_path, workspaces, monkeypatch):
    monkeypatch.setattr(sources, "MAX_BYTES", 1_000_000)
    files = {"World/zeros": bytes(2_000_000)}
    if nested:
        pack = make_zip(tmp_path / "pack.zip", files, level=None)
        files = {"World/resources.zip": pack.read_bytes()}
    refused(make_zip(tmp_path / "map.zip", files), workspaces, "拒絕匯入")


def test_too_many_files_are_refused(tmp_path, workspaces, monkeypatch):
    monkeypatch.setattr(sources, "MAX_FILES", 10)
    source = make_zip(tmp_path / "map.zip", {f"World/{number}": b"" for number in range(20)})
    refused(source, workspaces, "拒絕匯入")


def test_low_disk_space_is_refused(world, workspaces, monkeypatch):
    size = sum(path.stat().st_size for path in world.rglob("*") if path.is_file())
    usage = type("Usage", (), {"free": size * 3 - 1})
    monkeypatch.setattr(shutil, "disk_usage", lambda _path: usage)
    refused(world, workspaces, "空間不足")


def test_write_errors_are_not_mistaken_for_a_broken_pack(world, workspaces, monkeypatch):
    original = Path.open

    def full_disk(self, mode="r", *arguments, **options):
        if mode == "wb" and self.name == "en_us.json":
            raise OSError(28, "No space left on device")
        return original(self, mode, *arguments, **options)

    monkeypatch.setattr(Path, "open", full_disk)
    with pytest.raises(OSError, match="No space left"):
        scan(world, workspaces)
    assert list(workspaces.iterdir()) == []


def test_map_open_in_the_game_is_refused(world, workspaces):
    if os.name == "nt":
        hold = "import msvcrt; msvcrt.locking(f.fileno(), msvcrt.LK_NBLCK, 1)"
    else:
        hold = "import fcntl; fcntl.lockf(f, fcntl.LOCK_EX | fcntl.LOCK_NB)"
    code = f"import sys; f = open(sys.argv[1], 'r+b'); {hold}; print('locked', flush=True); input()"
    game = subprocess.Popen(
        [sys.executable, "-c", code, world / "session.lock"],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
    )
    try:
        assert game.stdout.readline().strip() == "locked"
        with pytest.raises(WorkspaceError, match="正被 Minecraft 開啟"):
            scan(world, workspaces)
        assert not workspaces.exists()
    finally:
        game.communicate("\n")
    scan(world, workspaces)  # 關閉遊戲後就可以匯入


def test_checking_at_the_same_time_is_not_the_game(world, workspaces, monkeypatch):
    """另一個程序正在檢查同一張地圖：session.lock 只會鎖住一下子。"""
    locked, asked = iter([OSError(13, "locked"), OSError(13, "locked"), None]), []
    monkeypatch.setattr(sources, "_locked", lambda path: asked.append(path) or next(locked))
    scan(world, workspaces)
    assert len(asked) == 3


def test_paths_that_are_too_long_are_explained(world, tmp_path):
    room = MAX_PATH - len(str(tmp_path.resolve())) - 60  # 留給檔案的長度很短
    deep = tmp_path / "/".join(["a" * 30] * (room // 31))
    result = scan(world, deep, name="demo")
    assert any("路徑太長" in warning and "較短" in warning for warning in result.warnings)
    assert "路徑太長" in describe(FileNotFoundError(2, "No such file", "C:/" + "a" * 260))
    assert "確認磁碟" in describe(FileNotFoundError(2, "No such file", "C:/a"))


@pytest.mark.parametrize(
    ("levels", "match"),
    [([], "找不到 level.dat"), (["One/level.dat", "Two/level.dat"], "2 個世界")],
)
def test_wrong_number_of_worlds_is_refused(levels, match, tmp_path, workspaces):
    save_level(tmp_path / "level.dat", "Test", 4440)
    data = (tmp_path / "level.dat").read_bytes()
    files = {"readme.txt": b"hi", **dict.fromkeys(levels, data)}
    refused(make_zip(tmp_path / "map.zip", files, level=None), workspaces, match)


def test_backup_inside_the_world_is_not_another_world(tmp_path, workspaces):
    source = make_zip(tmp_path / "map.zip", {"World/backup/level.dat": b"old"})
    assert read_manifest(scan(source, workspaces).path)["source"]["root"] == "World/"


def test_parent_folder_is_refused_with_a_hint(world, workspaces):
    refused(world.parent, workspaces, "Lost Lantern")


def test_unsupported_version_is_refused(world, workspaces):
    save_level(world / "level.dat", "Old", 2586, "1.16.5")
    refused(world, workspaces, "太舊")


def test_encrypted_and_broken_zips_are_refused(tmp_path, workspaces):
    source = make_zip(tmp_path / "map.zip", {})
    data = bytearray(source.read_bytes())
    data[data.index(b"PK\x01\x02") + 8] |= 1  # 目錄中的加密旗標
    source.write_bytes(data)
    refused(source, workspaces, "密碼")
    source.write_bytes(b"this is not a zip")
    refused(source, workspaces, "無法開啟")


def test_links_are_refused(world, workspaces, tmp_path):
    (tmp_path / "elsewhere").mkdir()
    link = world / "linked"
    if os.name == "nt":
        subprocess.run(["cmd", "/c", "mklink", "/J", link, tmp_path / "elsewhere"], check=True, capture_output=True)
    else:
        link.symlink_to(tmp_path / "elsewhere")
    with pytest.raises(WorkspaceError, match="連結"):
        scan(world, workspaces)


# ---------------------------------------------------------------- 名稱與覆蓋


@pytest.mark.parametrize(
    ("file", "expected"),
    [
        ("The Lost Lantern – Part 2 v1.01.zip", "the-lost-lantern-part-2-v1-01"),
        ("失落的燈籠.zip", None),
        ("CON.zip", None),
    ],
)
def test_workspace_name_is_plain_ascii(file, expected, tmp_path, workspaces):
    path = scan(make_zip(tmp_path / file, {}), workspaces).path
    assert path.name == expected or (expected is None and path.name.startswith("map-"))
    assert path.name.isascii()


@pytest.mark.parametrize("name", ["../x", "a b", "名稱", "", "nul", "-x"])
def test_bad_workspace_name_is_refused(name, world, workspaces):
    with pytest.raises(WorkspaceError, match="名稱"):
        scan(world, workspaces, name)


def test_nothing_is_overwritten(world, workspaces):
    path = scan(world, workspaces, "demo").path
    before = snapshot(path / "original")
    with pytest.raises(WorkspaceError, match="已經存在"):
        scan(world, workspaces, "demo")
    assert snapshot(path / "original") == before
    export(path)
    with pytest.raises(WorkspaceError, match="已經有東西"):
        export(path)
    with pytest.raises(WorkspaceError, match="已經有東西"):
        export(path, world)


# ---------------------------------------------------------------- 核對原圖


@pytest.mark.parametrize("damage", ["edited", "deleted"])
def test_a_changed_original_is_noticed(damage, world, workspaces):
    path = scan(world, workspaces, "demo").path
    assert ws.verify_original(path) == sum(f.stat().st_size for f in (path / "original").rglob("*") if f.is_file()) > 0
    level = path / "original/map/level.dat"
    level.chmod(0o600)
    level.write_bytes(b"edited") if damage == "edited" else level.unlink()
    with pytest.raises(WorkspaceError, match="1 個檔案，例如 map/level.dat.*重新匯入"):
        ws.verify_original(path)


def test_workspaces_of_older_versions_are_refused(world, workspaces):
    path = scan(world, workspaces, "demo").path
    manifest = json.loads((path / ws.MANIFEST).read_text(encoding="utf-8"))
    (path / ws.MANIFEST).write_text(json.dumps({**manifest, "format": 1}), encoding="utf-8")
    with pytest.raises(WorkspaceError, match="舊版.*重新匯入"):
        export(path)


# ---------------------------------------------------------------- 命令列


def test_command_line(world, workspaces, tmp_path, capsys):
    assert main(["scan", str(world), "--name", "demo", "--workspaces", str(workspaces)]) == 0
    output = capsys.readouterr().out
    assert "The Lost Lantern" in output and "1.21.8" in output and "component_snbt" in output
    assert main(["export", str(workspaces / "demo"), "--out", str(tmp_path / "result")]) == 0
    assert contents(tmp_path / "result") == contents(world)
    capsys.readouterr()
    assert main(["export", str(tmp_path)]) == 1
    assert "這不是工作區" in capsys.readouterr().err


def test_only_our_own_leftovers_are_removed(tmp_path):
    """地圖資料夾由使用者選；名稱像暫存、但不是這個工具建立的，都不能動。"""
    long_ago = time.time() - 3 * 24 * 3600
    ours, recent = tmp_path / ".tmp-0123456789ab", tmp_path / ".tmp-ba9876543210"
    others = [tmp_path / name for name in (".tmp-mine", ".tmp-0123456789AB-old", ".tmp-0123456789abc", ".tmp-")]
    for folder in (ours, recent, *others):
        folder.mkdir()
        (folder / "重要.txt").write_text("x", encoding="utf-8")
    file = tmp_path / ".tmp-aaaaaaaaaaaa"
    file.write_text("x")
    for path in (ours, file, *others):
        os.utime(path, (long_ago, long_ago))
    ws.remove_abandoned(tmp_path)
    assert not ours.exists()
    assert recent.exists() and file.exists() and all((folder / "重要.txt").exists() for folder in others)


def test_leftovers_in_use_do_not_stop_the_start(tmp_path, monkeypatch):
    folder = tmp_path / ".tmp-0123456789ab"
    folder.mkdir()
    os.utime(folder, (0, 0))

    def busy(path):
        raise PermissionError(13, "使用中")

    monkeypatch.setattr(locks, "remove_tree", busy)
    ws.remove_abandoned(tmp_path)


def test_replacing_a_zip_after_the_person_agrees(tmp_path, workspaces):
    source = zip_folder(build("snbt_1_21_8", tmp_path / "source"), tmp_path / "map.zip")
    path = scan(source, workspaces, "demo").path
    put_product(path, {"map/extra.txt": b"x"})
    target = tmp_path / "out.zip"
    export(path, target)
    first = target.read_bytes()
    target.write_bytes(b"old")
    with pytest.raises(WorkspaceError, match="已經有東西"):
        export(path, target)
    assert target.read_bytes() == b"old"
    export(path, target, replace=True)
    assert target.read_bytes() == first
    # 原始地圖絕對不能取代，複製到別處的也一樣
    copy = Path(shutil.copy(source, tmp_path / "copy.zip"))
    for original in (source, copy):
        before = original.read_bytes()
        with pytest.raises(WorkspaceError, match="和原始地圖相同"):
            export(path, original, replace=True)
        assert original.read_bytes() == before
    folder = tmp_path / "folder.zip"
    folder.mkdir()
    with pytest.raises(WorkspaceError, match="已經有東西"):
        export(path, folder, replace=True)
    assert not list(tmp_path.glob(".tmp-*"))


def test_a_failed_replacement_keeps_the_old_file(tmp_path, workspaces, monkeypatch):
    source = zip_folder(build("snbt_1_21_8", tmp_path / "source"), tmp_path / "map.zip")
    path = scan(source, workspaces, "demo").path
    target = tmp_path / "out.zip"
    target.write_bytes(b"old")

    def full(*_):
        raise OSError(28, "No space left on device")

    with monkeypatch.context() as patch:
        patch.setattr(_Exporter, "write_zip", full)
        with pytest.raises(OSError):
            export(path, target, replace=True)
    assert target.read_bytes() == b"old" and not list(tmp_path.glob(".tmp-*"))


def test_exporting_again_next_to_the_same_resource_pack(tmp_path, workspaces):
    """另外附的材質包內容相同時留著；不同就不動它，也不取代地圖。"""
    source = zip_folder(build("snbt_1_21_8", tmp_path / "source"), tmp_path / "map.zip")
    pack = tmp_path / "extra.zip"
    with zipfile.ZipFile(pack, "w") as file:
        file.writestr("pack.mcmeta", '{"pack": {"pack_format": 64, "description": ""}}')
    path = scan(source, workspaces, "demo", [pack]).path
    put_product(path, {"map/extra.txt": b"x"})
    target = tmp_path / "out/map.zip"
    export(path, target)
    export(path, target, replace=True)
    (tmp_path / "out/extra.zip").write_bytes(b"other")
    target.write_bytes(b"old")
    with pytest.raises(WorkspaceError, match="extra.zip"):
        export(path, target, replace=True)
    assert target.read_bytes() == b"old" and (tmp_path / "out/extra.zip").read_bytes() == b"other"


def test_exporting_again_after_changing_the_resource_pack(tmp_path, workspaces):
    """改過資源包的譯文再匯出：之前匯出的可以換掉，原本的和使用者自己的不能。"""
    source = zip_folder(build("snbt_1_21_8", tmp_path / "source"), tmp_path / "map.zip")
    pack, name = tmp_path / "extra.zip", "assets/a/lang/zh_tw.json"
    with zipfile.ZipFile(pack, "w") as file:
        file.writestr("pack.mcmeta", '{"pack": {"pack_format": 64, "description": ""}}')
    original = pack.read_bytes()
    path = scan(source, workspaces, "demo", [pack]).path
    target, made = tmp_path / "out/map.zip", tmp_path / "out/extra.zip"
    for text in ("{}", '{"a": "1"}', '{"a": "2"}'):
        put_product(path, {"map/extra.txt": b"x", f"packs/extra.zip/{name}": text.encode()})
        export(path, target, replace=True)
        with zipfile.ZipFile(made) as file:
            assert file.read(name).decode() == text
    put_product(path, {"map/extra.txt": b"x", f"packs/extra.zip/{name}": b"{}"})
    with pytest.raises(WorkspaceError, match="extra.zip"):  # 沒有同意取代
        target.unlink()
        export(path, target)
    made.write_bytes(original)
    with pytest.raises(WorkspaceError, match="extra.zip"):
        export(path, target, replace=True)
    assert made.read_bytes() == original


def test_an_unchanged_pack_does_not_allow_replacing_the_original(tmp_path, workspaces):
    source = zip_folder(build("snbt_1_21_8", tmp_path / "source"), tmp_path / "map.zip")
    pack = tmp_path / "extra.zip"
    with zipfile.ZipFile(pack, "w") as file:
        file.writestr("pack.mcmeta", '{"pack": {"pack_format": 64, "description": ""}}')
    path = scan(source, workspaces, "demo", [pack]).path
    put_product(path, {"map/extra.txt": b"x"})
    export(path, tmp_path / "out/map.zip")
    copy = tmp_path / "own/extra.zip"
    copy.parent.mkdir()
    copy.write_bytes((tmp_path / "out/extra.zip").read_bytes())
    (tmp_path / "own/map.zip").write_bytes(b"old")
    put_product(path, {"map/extra.txt": b"x", "packs/extra.zip/new.txt": b"x"})
    with pytest.raises(WorkspaceError, match="extra.zip"):
        export(path, tmp_path / "own/map.zip", replace=True)
    assert copy.read_bytes() == (tmp_path / "out/extra.zip").read_bytes()


def test_exporting_into_a_world_is_refused(tmp_path, workspaces):
    world = build("snbt_1_21_8", tmp_path / "source")
    path = scan(world, workspaces, "demo").path
    before = sorted(world.rglob("*"))
    with pytest.raises(WorkspaceError, match="世界存檔的資料夾裡面"):
        export(path, world / "datapacks/中文版")
    assert sorted(world.rglob("*")) == before
