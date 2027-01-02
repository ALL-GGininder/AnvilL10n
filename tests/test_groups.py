"""筆數很多時，每決定一筆不能掃過全部的紀錄；分組之後的結果要和逐筆比對相同。"""

import json
import random
from pathlib import Path

import pytest
import tables
from samples import record

from anvill10n.translate.names import NOT_CHOSEN, SAME_ENGLISH, UNUSABLE, is_kept, is_translatable
from anvill10n.translate.progress import Progress
from anvill10n.translate.table import NAMES, export_table, import_table
from anvill10n.workspace import FORMAT, records
from anvill10n.workspace.records import NAME_KINDS, SHARED_KINDS

ROWS = 120
ENOUGH = 25  # 掃過全部的次數；和筆數無關


class Counted(list):
    """數一數從頭掃過幾次。"""

    passes = 0

    def __iter__(self):
        self.passes += 1
        return super().__iter__()


def counted(path: Path) -> Progress:
    progress = Progress(path)
    progress.found = Counted(progress.found)
    return progress


def make(path: Path, found, kind: str = "map") -> Path:
    (path / "l10n").mkdir(parents=True)
    (path / "l10n/map.json").write_text(json.dumps({"format": FORMAT, "data_version": 4440, "kind": kind}))
    records.save(path, found)
    return path


def filled(path: Path, translate) -> Path:
    file = path.parent / "table.xlsx"
    export_table(Progress(path), file)
    tables.fill(file, translate)
    return file


def digits(text: str) -> str:
    return "".join(filter(str.isdigit, text))


@pytest.mark.parametrize("kind", ["item_name", "mod_name", "item_lore", "book"])
def test_a_large_table_does_not_scan_everything_for_each_row(tmp_path, kind):
    found = [record(f"Amber Key {n}", kind, line=n) for n in range(ROWS)]
    path = make(tmp_path / "demo", found, "mods" if kind == "mod_name" else "map")
    file = filled(path, lambda text: f"琥珀鑰匙 {digits(text)}")
    progress = counted(path)
    assert len(import_table(progress, file, True)["changes"]) == ROWS
    assert progress.found.passes < ENOUGH
    assert {r.translation for r in records.load(path)} == {f"琥珀鑰匙 {n}" for n in range(ROWS)}


def test_renaming_many_names_does_not_scan_the_sentences_for_each(tmp_path):
    names = [record(f"Amber Key {n}", "item_name", line=n) for n in range(ROWS)]
    texts = [record(f"Find the Amber Key {n}!", line=n, file="b.mcfunction") for n in range(ROWS)]
    path = make(tmp_path / "demo", names + texts)
    import_table(Progress(path), filled(path, lambda text: f"琥珀鑰匙 {digits(text)}"), True)
    import_table(Progress(path), filled(path, lambda text: f"去找琥珀鑰匙 {digits(text)}！" if "!" in text else None), True)
    assert Progress(path).stage() == "done"

    file = tmp_path / "table.xlsx"
    export_table(Progress(path), file)

    def rename(book):
        for row in book[NAMES].iter_rows(min_row=2):
            tables.put(row[3], f"琥珀之鑰 {digits(row[2].value)}")

    tables.change(file, rename)
    progress = counted(path)
    assert len(import_table(progress, file, True)["changes"]) == ROWS
    assert progress.found.passes < ENOUGH
    after = [r for r in records.load(path) if r.kind == "tellraw"]
    assert {(r.status, r.reason) for r in after} == {("translated", "name_changed")}  # 人填的，留給人決定


@pytest.mark.parametrize("action", ["confirm", "skip", "release"])
def test_choosing_many_names_does_not_scan_everything_for_each(tmp_path, action):
    found = [
        record(f"Amber Key {n}", "item_name", line=n, status="translated", translation=f"琥珀鑰匙 {n}", by="agent")
        for n in range(ROWS)
    ]
    progress = counted(make(tmp_path / "demo", found))
    assert progress.set_status([r.uid for r in found], action) == ROWS
    assert progress.found.passes < ENOUGH


def same_name(found, record):
    unusable = record.reason in UNUSABLE
    return [
        r for r in found
        if r.kind in NAME_KINDS and r.name == record.name
        and (is_translatable(r) or (unusable and r.reason in UNUSABLE))
        and (r.status != records.SKIP or is_kept(r) or record.status == records.SKIP)
    ]  # fmt: skip


def group(found, record):
    if record.kind in NAME_KINDS:
        return same_name(found, record)
    if record.kind in SHARED_KINDS:
        return [
            r for r in found
            if (r.kind, r.markup, r.name) == (record.kind, record.markup, record.name) and is_translatable(r)
            and r.reason not in (NOT_CHOSEN, SAME_ENGLISH)
        ]  # fmt: skip
    return [record]


def uids(found) -> list[str]:
    return [r.uid for r in found]


@pytest.mark.parametrize("seed", range(8))
def test_groups_follow_every_change(tmp_path, seed):
    """分開、併回、決定、退回和不翻譯，隨機做一輪；每一步的分組都和逐筆比對相同。"""
    rng = random.Random(seed)
    kinds = ["item_name", "entity_name", "item_lore", "book", "tellraw", "mod_name"]
    texts = ["Amber Key", "Moon Gate", " Amber Key ", {"text": "Amber Key", "color": "red"}, "Bring the Amber Key"]
    found = [record(rng.choice(texts), rng.choice(kinds), line=n) for n in range(60)]
    progress = Progress(make(tmp_path / "demo", found))
    for _ in range(40):
        chosen = rng.choice(progress.found)
        action = rng.choice(["separate", "join", "skip", "unskip", "release", "confirm", "decide"])
        if action == "decide":
            progress.decide(chosen, chosen.markup.replace("Amber Key", rng.choice(["琥珀鑰匙", "琥珀之鑰"])))
        elif action not in ("separate", "join") or chosen.kind in NAME_KINDS | {"mod_name"}:
            progress.set_status([chosen.uid], action)
        for r in progress.found:
            assert uids(progress._group(r)) == uids(group(progress.found, r))
            assert uids(progress._same_name(r)) == uids(same_name(progress.found, r))


def test_groups_follow_a_name_that_is_shown_again(tmp_path):
    """因為玩家名稱遮住的文字，放行之後原文會改變。"""
    hidden = record("Mara", "entity_name", line=1)
    masked = record("（已遮住）", "entity_name", line=1, uid=hidden.uid, status="skip", reason="player_name")
    path = make(tmp_path / "demo", [masked, record("Mara", "item_name", line=2)])
    content = {key: getattr(hidden, key) for key in records.SHOWN_AGAIN}
    (path / records.HIDDEN_TEXTS).write_text(json.dumps({hidden.uid: content}), encoding="utf-8")
    progress = Progress(path)
    other = progress.found[1]
    assert uids(progress._group(other)) == [other.uid]
    progress.release([hidden.uid], allow_names=True)
    assert uids(progress._group(other)) == [hidden.uid, other.uid]
