import hashlib
import io
import json
import os
import subprocess
import sys
import zipfile
from pathlib import Path

import pytest
from build_maps import IDS, build, save_level, zip_folder

from anvill10n import workspace as ws
from anvill10n.cli import main
from anvill10n.profiles import UnsupportedVersion
from anvill10n.workspace import WorkspaceError, commit, export, read_manifest, rollback, scan


def contents(source: Path | bytes) -> list[tuple]:
    """列出每個檔案的名稱與 SHA-256；zip 依序比對內容成員，包括裡面的 zip。"""
    if isinstance(source, Path) and source.is_dir():
        paths = sorted(source.rglob("*"))
        items = [(p.relative_to(source).as_posix(), None if p.is_dir() else p.read_bytes()) for p in paths]
    else:
        with zipfile.ZipFile(io.BytesIO(source) if isinstance(source, bytes) else source) as file:
            items = [(info.filename, file.read(info)) for info in file.infolist()]
    result = []
    for name, data in items:
        if data and name.endswith(".zip") and zipfile.is_zipfile(io.BytesIO(data)):
            result.append((name, contents(data)))
        else:
            result.append((name, None if data is None else hashlib.sha256(data).hexdigest()))
    return result


def snapshot(path: Path) -> dict:
    """檔案內容與修改時間，用來確認原始地圖沒有被動過。"""
    paths = [path, *path.rglob("*")] if path.is_dir() else [path]
    return {p: (p.stat().st_mtime_ns, p.is_file() and p.read_bytes()) for p in paths}


def git(workspace: Path, *arguments: str) -> str:
    return subprocess.run(
        ["git", *arguments], cwd=workspace, check=True, capture_output=True, encoding="utf-8"
    ).stdout.strip()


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
    assert (result.path / "map/datapacks/quest.zip/pack.mcmeta").is_file()
    assert (result.path / "map/resources.zip/assets/quest/lang/en_us.json").is_file()
    manifest = read_manifest(result.path)
    assert manifest["name"] == "§6The Lost Lantern"
    assert (manifest["profile"], manifest["data_version"]) == ("component_snbt", 4440)
    assert git(result.path, "log", "--format=%s") == "baseline: 匯入原始地圖"
    assert git(result.path, "status", "--porcelain") == ""
    assert git(result.path, "tag") == "baseline"


def test_edits_additions_and_deletions_are_exported(world, workspaces):
    path = scan(world, workspaces, "demo").path
    lang = path / "map/resources.zip/assets/quest/lang"
    (lang / "zh_tw.json").write_text('{"quest.hint": "往北邊的煙走。"}', encoding="utf-8")
    (lang / "en_us.json").write_text("{}")
    (path / "map/new.txt").write_text("added")
    (path / "map/datapacks/extras/pack.mcmeta").unlink()

    exported = export(path)
    with zipfile.ZipFile(exported / "resources.zip") as pack:
        assert json.loads(pack.read("assets/quest/lang/zh_tw.json")) == {"quest.hint": "往北邊的煙走。"}
        assert pack.read("assets/quest/lang/en_us.json") == b"{}"
    assert (exported / "new.txt").read_text() == "added"
    assert not (exported / "datapacks/extras/pack.mcmeta").exists()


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
    """Windows 或 git 放不下的檔名，匯出後仍與原檔相同。"""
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
    assert git(result.path, "status", "--porcelain", "--ignored") == ""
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
    assert (path / "map/datapacks/a.txt").read_bytes() == b"text"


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
    monkeypatch.setattr(ws, "MAX_BYTES", 1_000_000)
    files = {"World/zeros": bytes(2_000_000)}
    if nested:
        pack = make_zip(tmp_path / "pack.zip", files, level=None)
        files = {"World/resources.zip": pack.read_bytes()}
    refused(make_zip(tmp_path / "map.zip", files), workspaces, "拒絕匯入")


def test_too_many_files_are_refused(tmp_path, workspaces, monkeypatch):
    monkeypatch.setattr(ws, "MAX_FILES", 10)
    source = make_zip(tmp_path / "map.zip", {f"World/{number}": b"" for number in range(20)})
    refused(source, workspaces, "拒絕匯入")


def test_low_disk_space_is_refused(world, workspaces, monkeypatch):
    size = sum(path.stat().st_size for path in world.rglob("*") if path.is_file())
    usage = type("Usage", (), {"free": size * 3 - 1})
    monkeypatch.setattr(ws.shutil, "disk_usage", lambda _path: usage)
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
    before = snapshot(path / "map")
    with pytest.raises(WorkspaceError, match="已經存在"):
        scan(world, workspaces, "demo")
    assert snapshot(path / "map") == before
    export(path)
    with pytest.raises(WorkspaceError, match="已經有東西"):
        export(path)
    with pytest.raises(WorkspaceError, match="已經有東西"):
        export(path, world)


# ---------------------------------------------------------------- 還原


def test_rollback_restores_the_map_and_keeps_history(world, workspaces):
    path = scan(world, workspaces, "demo").path
    lang = path / "map/resources.zip/assets/quest/lang"
    (lang / "zh_tw.json").write_text("{}")
    (path / "l10n/strings.jsonl").write_text("translated\n")
    first = commit(path, "第 1 批")
    (lang / "en_us.json").unlink()
    (path / "map/level.dat").write_bytes(b"broken")  # 尚未 commit 的變更

    assert rollback(path) is not None
    assert contents(export(path)) == contents(world)
    assert (path / "l10n/strings.jsonl").read_text() == "translated\n"  # 只還原地圖
    assert git(path, "log", "--format=%s").splitlines() == [
        "rollback: 還原到 baseline",
        "rollback 前自動保存",
        "第 1 批",
        "baseline: 匯入原始地圖",
    ]
    assert git(path, "show", "HEAD~1:map/level.dat") == "broken"
    assert rollback(path) is None  # 已經相同

    rollback(path, first)
    assert (lang / "zh_tw.json").exists() and (lang / "en_us.json").exists()


@pytest.mark.parametrize("revision", ["no-such-tag", "--hard", ""])
def test_rollback_to_unknown_revision_changes_nothing(revision, world, workspaces):
    path = scan(world, workspaces, "demo").path
    (path / "map/level.dat").write_bytes(b"edited")
    with pytest.raises(WorkspaceError, match="找不到這個版本"):
        rollback(path, revision)
    assert (path / "map/level.dat").read_bytes() == b"edited"


def test_git_never_touches_a_repository_outside_the_workspace(world, tmp_path, monkeypatch):
    """工作區位於另一個 repo 裡面；工作區的 .git 不見時要失敗，不能改到外層。"""
    git(tmp_path, "init", "--quiet")
    path = scan(world, tmp_path / "workspaces", "demo").path
    ws.remove_tree(path / ".git")
    with pytest.raises(WorkspaceError, match="git"):
        commit(path, "x")
    assert git(tmp_path, "status", "--porcelain", "--untracked-files=no") == ""


def test_user_git_settings_do_not_change_files(world, workspaces, tmp_path, monkeypatch):
    config = tmp_path / "gitconfig"
    (tmp_path / "ignore").write_text("*.json\n*.dat\n")
    excludes = (tmp_path / "ignore").as_posix()
    config.write_text(f"[core]\n\tautocrlf = true\n\texcludesFile = {excludes}\n[commit]\n\tgpgSign = true\n")
    monkeypatch.setenv("GIT_CONFIG_GLOBAL", str(config))
    monkeypatch.setenv("GIT_DIR", str(tmp_path / "nowhere"))
    path = scan(world, workspaces, "demo").path
    monkeypatch.delenv("GIT_DIR")
    assert "map/level.dat" in git(path, "ls-files").splitlines()
    (path / "map/level.dat").unlink()
    (path / "map/datapacks/extras/data/extras/function/notes.mcfunction").unlink()
    rollback(path)
    assert contents(export(path)) == contents(world)


# ---------------------------------------------------------------- 命令列


def test_command_line(world, workspaces, tmp_path, capsys):
    assert main(["scan", str(world), "--name", "demo", "--workspaces", str(workspaces)]) == 0
    output = capsys.readouterr().out
    assert "The Lost Lantern" in output and "1.21.8" in output and "component_snbt" in output
    assert main(["export", str(workspaces / "demo"), "--out", str(tmp_path / "result")]) == 0
    assert contents(tmp_path / "result") == contents(world)
    assert main(["rollback", str(workspaces / "demo")]) == 0
    capsys.readouterr()
    assert main(["export", str(tmp_path)]) == 1
    assert "這不是工作區" in capsys.readouterr().err
