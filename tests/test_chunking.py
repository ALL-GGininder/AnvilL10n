from collections import Counter

import pytest
from build_maps import build
from hypothesis import given, settings
from hypothesis import strategies as st
from samples import record

from anvill10n.extract import extract
from anvill10n.translate import chunking
from anvill10n.translate.chunking import MAX_CHARS, chunk, load_calls
from anvill10n.workspace import records, scan


def texts(chunks) -> list[list[str]]:
    return [[task.text for task in part.tasks] for part in chunks]


def test_dialogue_chain_stays_together_and_in_order(tmp_path, monkeypatch):
    path = scan(build("snbt_1_21_8", tmp_path / "source"), tmp_path / "workspaces", "demo").path
    extract(path)
    monkeypatch.setattr(chunking, "TARGET_CHARS", 1)  # 不合併，每個場景自成一批
    chunks, _ = chunk(records.load(path), load_calls(path))
    [scene] = [part for part in texts(chunks) if "<1>Elder</1>: You finally came." in part]
    assert scene == [
        "<1>Elder</1>: You finally came.",
        "<1>Elder</1>: The lantern chose you.",
        "<1>Elder</1>: Go before dawn, and beware the Ancient Golem.",
    ]


def test_order_follows_the_calls_not_the_file_names(monkeypatch):
    monkeypatch.setattr(chunking, "TARGET_CHARS", 1)
    found = [record(name, file=name) for name in ("a", "b", "c", "d", "shared")]
    calls = {"d": ["silent"], "silent": ["b", "shared"], "b": ["a"], "c": ["shared"], "a": ["a"]}
    assert texts(chunk(found, calls)[0]) == [["d", "b", "a"], ["c"], ["shared"]]


def test_loops_and_hubs(monkeypatch):
    monkeypatch.setattr(chunking, "TARGET_CHARS", 1)
    found = [record(name, file=name) for name in ("a", "b", "x1", "x2")]
    calls = {"a": ["b"], "b": ["a"], "tick": [f"x{number}" for number in range(20)]}
    assert texts(chunk(found, calls)[0]) == [["a", "b"], ["x1"], ["x2"]]


def test_small_scenes_are_merged():
    found = [record(f"text {number}", file=str(number)) for number in range(5)]
    assert len(chunk(found, {})[0]) == 1


def test_same_name_is_translated_once_everywhere():
    found = [
        record("Old Key", "item_name", "a"),
        record("Old Key", "item_name", "b"),
        record("Old Key", "entity_name", "c"),
        record(["", {"text": "Old", "color": "red"}, " Key"], "item_name", "d"),
        record("Other", "item_name", "e"),
    ]
    chunks, _ = chunk(found, {})
    tasks = {task.text: task for part in chunks for task in part.tasks}
    assert set(tasks) == {"Old Key", "<1>Old</1> Key", "Other"}
    assert tasks["Old Key"].uids == [record.uid for record in found[:3]]
    assert tasks["<1>Old</1> Key"].same_as == tasks["Old Key"].uid
    assert tasks["Old Key"].same_as is None


def test_item_descriptions_are_shared_across_the_map():
    found = [
        record("Heals you.", "item_lore", "a"),
        record("Heals you.", "item_lore", "b"),
        record("Heals you.", "item_name", "c"),
        record(["", {"text": "Heals", "color": "red"}, " you."], "item_lore", "d"),
    ]
    chunks, _ = chunk(found, {})
    tasks = [(task.kind, task.text, len(task.uids), task.same_as) for part in chunks for task in part.tasks]
    assert tasks == [
        ("item_lore", "Heals you.", 2, None),
        ("item_name", "Heals you.", 1, None),
        ("item_lore", "Heals<1> you.</1>", 1, None),
    ]


def test_same_sentence_is_shared_only_within_a_scene(monkeypatch):
    monkeypatch.setattr(chunking, "TARGET_CHARS", 1)
    found = [
        record("Right", file="a", line=1),
        record("Right", file="a", line=2),
        record("Right", "title", "a", line=3),
        record("Right", file="b"),
    ]
    chunks, _ = chunk(found, {})
    assert [[(task.kind, len(task.uids)) for task in part.tasks] for part in chunks] == [
        [("tellraw", 2), ("title", 1)],
        [("tellraw", 1)],
    ]


def test_long_scenes_are_split_and_oversized_texts_reported():
    found = [record(f"{number} " + "word " * 1000, file="a", line=number) for number in range(10)]
    huge = record("x " * MAX_CHARS, file="a", line=99)
    chunks, too_long = chunk([*found, huge], {})
    assert len(chunks) > 1
    assert too_long == [huge]


def test_ids_depend_only_on_the_content():
    found = [record("One"), record("Two", line=2)]
    [first], [again] = chunk(found, {})[0], chunk(found, {})[0]
    assert first.id == again.id
    assert first.id != chunk(found[:1], {})[0][0].id


@settings(max_examples=200, deadline=None)
@given(
    st.lists(
        st.tuples(
            st.sampled_from("abcdef"),
            st.sampled_from(["tellraw", "title", "item_name", "bossbar"]),
            st.sampled_from(["One", "Two", "word " * 1500]),
            st.sampled_from([records.PENDING, records.PENDING, records.SKIP, records.MANUAL]),
        ),
        max_size=40,
    ),
    st.dictionaries(st.sampled_from("abcdefg"), st.lists(st.sampled_from("abcdefg"), max_size=4)),
)
@pytest.mark.filterwarnings("ignore")
def test_every_pending_text_is_in_exactly_one_chunk(rows, calls):
    found = [
        record(text, kind, file, line, status=status)
        for line, (file, kind, text, status) in enumerate(rows, 1)
    ]
    chunks, too_long = chunk(found, calls)
    placed = Counter(uid for part in chunks for task in part.tasks for uid in task.uids)
    assert too_long == []
    assert placed == Counter(r.uid for r in found if r.status == records.PENDING)
    assert all(len(part.serialized()) <= MAX_CHARS for part in chunks)
    assert all(part.tasks for part in chunks)
