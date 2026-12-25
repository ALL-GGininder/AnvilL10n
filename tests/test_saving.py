"""名稱表和譯文要一起存：只換到一半的話，下次就看不出名稱改過，用舊譯名的句子不會重翻。"""

import json

import pytest
from samples import record

from anvill10n.translate.names import version_of
from anvill10n.translate.progress import Progress
from anvill10n.translate.state import State, save_state
from anvill10n.workspace import FORMAT, lock, records, switching

SENTENCES = 6


@pytest.fixture
def workspace(tmp_path):
    path = tmp_path / "demo"
    (path / "l10n").mkdir(parents=True)
    (path / "l10n/map.json").write_text(json.dumps({"format": FORMAT, "data_version": 4440}))
    done = {"status": records.TRANSLATED, "by": "agent"}
    records.save(path, [
        record("Amber Key", "item_name", translation="琥珀鑰匙", **done),
        *(record(f"Bring the Amber Key {n}", line=n, translation=f"把琥珀鑰匙帶來 {n}", **done) for n in range(SENTENCES)),
    ])  # fmt: skip
    save_state(path, State(id="aaaaaaaa"))
    Progress(path).confirm_names()
    return path


def contents(path):
    return {p.name: p.read_bytes() for p in (path / "l10n").iterdir()}


def rename(path):
    with lock(path):
        progress = Progress(path)
        name = next(r for r in progress.found if r.kind == "item_name")
        progress.edit(name.uid, "琥珀之鑰", version_of(name))


def waiting(path):
    with lock(path):
        progress = Progress(path)
    assert progress.terms["Amber Key"].target == "琥珀之鑰"
    return sum(r.status == records.PENDING for r in progress.found)


def test_a_file_in_use_changes_nothing(workspace, monkeypatch):
    before = contents(workspace)

    def busy(*_arguments, **_options):
        raise PermissionError("strings.jsonl")

    monkeypatch.setattr(switching, "rename", busy)
    with pytest.raises(PermissionError):
        rename(workspace)
    monkeypatch.undo()
    assert contents(workspace) == before and not (workspace / "switching.json").exists()
    rename(workspace)
    assert waiting(workspace) == SENTENCES


@pytest.mark.parametrize("error", [PermissionError, KeyboardInterrupt])
@pytest.mark.parametrize("count", [1, 2, 3])
def test_stopping_halfway_is_finished_next_time(workspace, monkeypatch, count, error):
    """error 是第幾個檔案換不上去，或在那裡被強制結束。"""
    real, done = switching.rename, []

    def stop(*arguments, **options):
        if len(done) == count:
            raise error
        real(*arguments, **options)
        done.append(arguments)

    monkeypatch.setattr(switching, "rename", stop)
    with pytest.raises(error):
        rename(workspace)
    monkeypatch.undo()
    assert waiting(workspace) == SENTENCES
