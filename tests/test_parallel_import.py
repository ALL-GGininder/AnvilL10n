"""資料夾來源同時處理好幾個檔案；結果、順序與錯誤都要和逐一處理時相同。"""

import json
import shutil
import threading
import time

import pytest
from build_maps import build, zip_folder
from helpers import contents

from anvill10n import workspace as ws
from anvill10n.common.errors import WorkspaceError
from anvill10n.workspace import MANIFEST, scan, sources
from anvill10n.workspace.importing import _Importer


@pytest.fixture
def world(tmp_path):
    """有很多大小不同的檔案，中間夾著資料包。"""
    world = build("snbt_1_21_8", tmp_path / "world")
    for number in range(60):
        path = world / f"extra/{number % 7}/{number:03}.bin"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(bytes([number]) * (number * 9_000))
    zip_folder(world / "datapacks/extras", world / "datapacks/packed.zip")
    return world


def manifest(path) -> dict:
    return json.loads((path / MANIFEST).read_text(encoding="utf-8"))


def test_the_result_is_the_same_as_one_by_one(world, tmp_path, monkeypatch):
    pack = tmp_path / "resources"
    pack.mkdir()
    (pack / "pack.mcmeta").write_text("{}")
    (pack / "texts.txt").write_text("demo")
    together = scan(world, tmp_path / "a", "demo", [pack])
    used = []
    for module in (sources, ws.importing):

        def one_by_one(work, items, module=module):
            used.append(module)
            return map(work, items)

        monkeypatch.setattr(module, "in_order", one_by_one)
    single = scan(world, tmp_path / "b", "demo", [pack])
    assert {*used} == {sources, ws.importing}
    assert json.dumps(manifest(together.path)) == json.dumps(manifest(single.path))  # 欄位的順序也相同
    assert contents(together.path) == contents(single.path)
    assert (together.files, together.warnings) == (single.files, single.warnings)


def test_several_files_are_copied_at_once(world, tmp_path, monkeypatch):
    """沒有同時進行時，第一個檔案等不到第二個。"""
    met = threading.Barrier(2, timeout=20)
    original, first = _Importer._write, []

    def write(container, entry, path):
        if container.kind == "folder" and entry.name.startswith("extra/0/") and len(first) < 2:
            first.append(entry.name)
            met.wait()
        return original(container, entry, path)

    monkeypatch.setattr(_Importer, "_write", staticmethod(write))
    scan(world, tmp_path / "ws", "demo")
    assert len(first) == 2


def test_a_zip_is_read_by_one_thread(world, tmp_path, monkeypatch):
    packed = tmp_path / "world.zip"
    zip_folder(world, packed)
    original, threads = _Importer._write, set()

    def write(container, entry, path):
        threads.add(threading.get_ident())
        return original(container, entry, path)

    monkeypatch.setattr(_Importer, "_write", staticmethod(write))
    scan(packed, tmp_path / "ws", "demo")
    assert threads == {threading.get_ident()}


@pytest.mark.parametrize("early", ["extra/1/001.bin", "datapacks/packed.zip"])
def test_the_first_error_in_the_list_is_reported(early, world, tmp_path, monkeypatch):
    """後面的檔案先失敗，回報的仍然是前面那一個。"""
    original, failed = _Importer._write, threading.Event()

    def write(container, entry, path):
        if entry.name == "extra/2/002.bin":
            failed.set()
            raise WorkspaceError("後面的")
        if entry.name == early:
            failed.wait(0.5)
            time.sleep(0.05)
            raise WorkspaceError("前面的")
        return original(container, entry, path)

    monkeypatch.setattr(_Importer, "_write", staticmethod(write))
    with pytest.raises(WorkspaceError, match="前面的"):
        scan(world, tmp_path / "ws", "demo")
    assert list((tmp_path / "ws").iterdir()) == []


def test_a_full_disk_leaves_nothing_behind(world, tmp_path, monkeypatch):
    """其他執行緒還在寫入時，也要等它們停下來才刪除。"""
    original, writing = _Importer._write, []

    def write(container, entry, path):
        if entry.name == "extra/0/007.bin":
            raise OSError(28, "No space left on device")
        writing.append(entry.name)
        try:
            time.sleep(0.02)
            return original(container, entry, path)
        finally:
            writing.remove(entry.name)

    monkeypatch.setattr(_Importer, "_write", staticmethod(write))
    remove, removed = ws.importing.remove_tree, []

    def checked(path):
        assert writing == []
        removed.append(path)
        remove(path)

    monkeypatch.setattr(ws.importing, "remove_tree", checked)
    with pytest.raises(OSError, match="No space"):
        scan(world, tmp_path / "ws", "demo")
    assert len(removed) == 1
    assert list((tmp_path / "ws").iterdir()) == []


def test_too_much_content_is_refused_before_copying(world, tmp_path, monkeypatch):
    monkeypatch.setattr(sources, "MAX_BYTES", 1_000_000)
    monkeypatch.setattr(_Importer, "_write", staticmethod(lambda *_: pytest.fail("不應該開始複製")))
    with pytest.raises(WorkspaceError, match="超過"):
        scan(world, tmp_path / "ws", "demo")
    assert list((tmp_path / "ws").iterdir()) == []


def test_a_file_that_disappears_is_reported(world, tmp_path, monkeypatch):
    original = sources._Folder.digest

    def digest(self):
        result = original(self)
        shutil.rmtree(world / "extra/3")
        return result

    monkeypatch.setattr(sources._Folder, "digest", digest)
    with pytest.raises(WorkspaceError, match=r"extra/3/003\.bin 無法讀取"):
        scan(world, tmp_path / "ws", "demo")
    assert list((tmp_path / "ws").iterdir()) == []
