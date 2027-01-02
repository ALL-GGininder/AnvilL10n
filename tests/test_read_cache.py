"""查詢用的快取：檔案有任何改變都要立刻看得到，也不能被其他操作改到。"""

import json
import os
import shutil
import subprocess
import sys
import threading
from concurrent.futures import ThreadPoolExecutor

import pytest
import tables
from agents import run, select, ui
from helpers import edit, translated_workspace

from anvill10n.common.errors import WorkspaceError
from anvill10n.serve.service import Service
from anvill10n.translate import glossary, table
from anvill10n.translate.progress import Progress
from anvill10n.translate.reading import Reading
from anvill10n.translate.state import STATE, load_state, save_state
from anvill10n.workspace import records

MAP = "snbt_1_21_8"


@pytest.fixture
def path(tmp_path):
    path = translated_workspace(MAP, tmp_path)
    save_state(path, load_state(path))  # 沒有存過進度時，每次讀到的識別碼都不同
    select(path.parent)
    return path


@pytest.fixture
def service(path):
    return Service("ui", path.parent)


def shown(current: Reading) -> dict:
    """所有查詢的結果。"""
    kinds = ("all", "pending", "person", "failed", "translated", "skipped", "hidden")
    return {
        "summary": current.summary(), "texts": [current.texts(kind, limit=10_000) for kind in kinds],
        "names": current.name_list(limit=10_000), "lookup": current.lookup(limit=10_000),
        "entries": [entry.main.uid for entry in current.entries()],
    }  # fmt: skip


def stored(current: Reading) -> dict:
    """物件裡的每一項內容。"""
    return {key: value for key, value in vars(current).items() if key not in ("names", "styles", "hidden_texts", "private")} | {
        "names": current.names, "styles": current.styles, "hidden_texts": current.hidden_texts,
        "private": (current.private._sources, current.private._allowed),
    }  # fmt: skip


def same_look(path, name: str, data: bytes) -> None:
    """換掉內容，但是大小與修改時間不變。"""
    file = path / name
    before = file.stat()
    assert len(data) == before.st_size and data != file.read_bytes()
    file.write_bytes(data)
    os.utime(file, ns=(before.st_atime_ns, before.st_mtime_ns))
    assert (file.stat().st_mtime_ns, file.stat().st_size) == (before.st_mtime_ns, before.st_size)


def test_unchanged_files_are_read_only_once(service, path):
    first = service.read()
    assert service.read() is first
    assert shown(first) == shown(Progress(path))


def test_saving_through_the_service_is_seen_at_once(service, path):
    before = service.read()
    item = next(item for item in before.texts("translated", "text")["items"] if item["type"] == "tellraw")
    service.change(lambda current: current.edit(item["id"], item["translation"] + "。", item["version"]))
    now = service.read()
    assert now is not before and now.revision > before.revision
    assert {i["id"]: i["translation"] for i in now.texts(limit=10_000)["items"]}[item["id"]] == item["translation"] + "。"
    assert shown(now) == shown(Progress(path))


@pytest.mark.parametrize("name", [records.STRINGS, records.STYLES, glossary.GLOSSARY])
def test_edited_files_are_seen_without_a_new_revision(name, service, path):
    """使用者直接改檔案時，版本編號不會增加。"""
    before = service.read()
    file = path / name
    if name == records.STRINGS:
        file.write_bytes(b"\n".join(file.read_bytes().splitlines()[:-1]) + b"\n")
    elif name == records.STYLES:
        file.write_text("{}")
    else:
        file.write_text(json.dumps({"terms": [{"source": "Demo", "target": "示範", "locked": True}]}))
    now = service.read()
    assert now is not before and now.revision == before.revision
    assert shown(now) == shown(Progress(path)) != shown(before)


def test_progress_alone_is_seen(service, path):
    """退回的次數與原因存檔時，版本編號不會增加。"""
    before = service.read()
    state = load_state(path)
    state.reasons["demo"] = "測試"
    save_state(path, state)
    assert service.read().state.reasons == {"demo": "測試"}
    assert service.read().revision == before.revision


def test_the_content_decides_when_time_and_size_are_equal(service, path):
    (path / records.REVISION).write_text("41")
    before = service.read()
    same_look(path, records.REVISION, b"42")
    assert (before.revision, service.read().revision) == (41, 42)
    state = (path / STATE).read_bytes()
    old = service.read().state.id
    same_look(path, STATE, state.replace(old.encode(), old[::-1].encode() if old != old[::-1] else b"00000000"))
    assert service.read().state.id != old


def test_maps_are_not_mixed_up(service, path):
    other = translated_workspace(MAP, path.parent.parent / "second")
    other = other.rename(path.parent / "other")
    edit(other, lambda record: record.status == "translated" and record.kind == "tellraw" and not setattr(record, "translation", "另一張"))
    found = {}
    for name in ("demo", "other", "demo", "other"):
        select(path.parent, name)
        current = service.read()
        assert current.workspace.name == name
        assert found.setdefault(name, shown(current)) == shown(current) == shown(Progress(path.parent / name))
    assert found["demo"]["texts"] != found["other"]["texts"]


def test_copied_maps_are_not_mixed_up(service, path):
    """整個資料夾複製過去時，檔案的時間、大小與版本編號都相同。"""
    shutil.copytree(path, path.parent / "copy")
    for name in ("demo", "copy", "demo"):
        select(path.parent, name)
        assert service.read().summary()["workspace"] == name


def test_previewing_a_table_does_not_change_what_is_shown(service, path, tmp_path):
    sheet = tmp_path / "table.xlsx"
    service.change(lambda current: {"confirmed": current.confirm_names(None)})
    service.change(lambda current: table.export_table(current, sheet))

    def rewrite(book):
        for part in book:
            for row in part.iter_rows(min_row=2):
                tables.put(row[3], "換過的" + str(row[3].value))

    tables.change(sheet, rewrite)
    before = service.read()
    expected, inside = shown(before), stored(Reading(path))

    async def preview(call):
        listed = await call("list_texts", limit=500)
        assert (await call("import_table", path=str(sheet)))["changes"]
        assert await call("list_texts", limit=500) == listed

    run(preview, ui(path.parent))
    assert service.read() is before
    assert shown(before) == expected and stored(before) == inside


def test_queries_do_not_change_the_shared_object(service, path):
    current = service.read()
    shown(current)
    current.texts(query="a", offset=3, limit=7)
    assert stored(current) == stored(Reading(path))


WRITER = """
import sys
from pathlib import Path
from anvill10n.workspace import lock, records
path, enough = map(Path, sys.argv[1:])
print("ready", flush=True)
sys.stdin.readline()
number = 0
while number < 60 or not enough.exists():
    number += 1
    with lock(path, 30):
        found = records.load(path)
        found[0].translation = f"第 {number} 次"
        records.save(path, found)
print(number, flush=True)
"""


def test_queries_are_never_older_than_their_revision(service, path, tmp_path):
    """另一個程序連續寫入時，8 個執行緒同時查詢。至少寫 60 次，並寫到查詢看過 6 個版本為止。"""
    enough = tmp_path / "enough"
    first = records.revision(path)
    writer = subprocess.Popen([sys.executable, "-X", "utf8", "-c", WRITER, str(path), str(enough)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    finished, seen, versions = threading.Event(), [], set()

    def query() -> None:
        while not finished.is_set():
            current = service.read()
            text = current.found[0].translation or ""
            number = int(text.split()[1]) if text.startswith("第 ") else 0
            seen.append((current.revision - first, number))
            versions.add(current.revision - first)
            if len(versions) > 5:
                enough.touch()

    try:
        assert writer.stdout.readline() == "ready\n"
        with ThreadPoolExecutor(8) as pool:
            tasks = [pool.submit(query) for _ in range(8)]
            writer.stdin.write("go\n")
            writer.stdin.flush()
            try:
                assert writer.wait(120) == 0
            finally:
                finished.set()
            for task in tasks:
                task.result()
        last = int(writer.stdout.readline())
    finally:
        writer.kill()
        writer.communicate()
    assert all(number >= written for written, number in seen), [pair for pair in seen if pair[1] < pair[0]][:5]
    assert len(versions) > 5  # 真的在寫入時查詢過
    assert last >= 60 and service.read().found[0].translation == f"第 {last} 次"
    assert shown(service.read()) == shown(Progress(path))


@pytest.mark.parametrize("name", [records.STRINGS, glossary.GLOSSARY, records.REVISION, STATE])
@pytest.mark.parametrize("data", [None, b"{", b"\xff\xfe"], ids=["missing", "damaged", "not text"])
def test_missing_or_damaged_files_give_the_same_error(name, data, service, path):
    before = shown(service.read())
    file = path / name
    good = file.read_bytes()
    file.unlink() if data is None else file.write_bytes(data)
    results = []
    for read in (lambda: Progress(path), service.read, service.read):
        try:
            result = shown(read())
        except (WorkspaceError, ValueError) as error:
            result = type(error), str(error)
        results.append(result)
    assert results[0] == results[1] == results[2]
    file.write_bytes(good)
    assert shown(service.read()) == before
