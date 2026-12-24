"""略過沒有內容的區塊：只有確定完好、而且沒有方塊實體與實體時才略過。"""

from collections import Counter

import pytest
from hypothesis import given, settings
from hypothesis import strategies as st

from anvill10n.extract import world
from anvill10n.nbt import NbtError, Tag, parse, write
from anvill10n.nbt.codec import MAX_DEPTH
from anvill10n.nbt.tags import BYTE, BYTES, COMPOUND, INT, INTS, LIST, LONG, LONGS, STRING, outline

VERSION = Tag(INT, (4440).to_bytes(4, "big"))
BLOCKS = Tag(LIST, [Tag(COMPOUND, {b"Name": Tag(STRING, b"minecraft:stone")})], COMPOUND)
SIGN = Tag(LIST, [Tag(COMPOUND, {b"id": Tag(STRING, b"minecraft:oak_sign"), b"CustomName": Tag(STRING, b"Hello")})], COMPOUND)
NOTHING = Tag(LIST, [], 0)


def chunk(**fields: Tag) -> bytes:
    return write(b"", Tag(COMPOUND, {b"DataVersion": VERSION, b"palette": BLOCKS} | {name.encode(): tag for name, tag in fields.items()}))


def level(**fields: Tag) -> Tag:
    return Tag(COMPOUND, {name.encode(): tag for name, tag in fields.items()})


@pytest.mark.parametrize("name", ["block_entities", "TileEntities", "entities", "Entities"])
def test_only_chunks_without_contents_are_skipped(name):
    assert not world.may_have_text(chunk())
    assert not world.may_have_text(chunk(**{name: NOTHING}))
    assert not world.may_have_text(chunk(**{name: Tag(LIST, [], COMPOUND)}))
    assert not world.may_have_text(chunk(Level=level(**{name: NOTHING})))
    assert world.may_have_text(chunk(**{name: SIGN}))
    assert world.may_have_text(chunk(Level=level(**{name: SIGN})))
    assert world.may_have_text(chunk(**{name: Tag(STRING, b"")}))  # 類型不對，由完整解析處理


def test_the_version_must_be_known():
    """格式不明的區塊不略過。"""
    for fields in ({}, {b"DataVersion": Tag(STRING, b"4440")}, {b"Data": level(DataVersion=VERSION)}):
        assert world.may_have_text(write(b"", Tag(COMPOUND, {b"palette": BLOCKS} | fields)))


def raw(*fields: bytes) -> bytes:
    """最外層的 compound；每一項是類型、名稱與內容。"""
    return b"\x0a\x00\x00\x03\x00\x0bDataVersion\x00\x00\x11\x58\x08\x00\x04Name\x00\x00" + b"".join(fields) + b"\x00"


def deep(levels: int) -> bytes:
    return raw(b"\x0a\x00\x01a" * levels + b"\x00" * levels)


BROKEN = {
    "中途結束": raw()[:-1],
    "結尾有多餘的資料": raw() + b"\x00",
    "根標籤不是 compound": b"\x09" + raw()[1:],
    "名稱重複": raw(b"\x01\x00\x01a\x00", b"\x01\x00\x01a\x00"),
    "裡面的名稱重複": raw(b"\x0a\x00\x01a\x01\x00\x01b\x00\x01\x00\x01b\x00\x00"),
    "未知的類型": raw(b"\x0d\x00\x01a\x00"),
    "清單裡是未知的類型": raw(b"\x09\x00\x01a\x0d\x00\x00\x00\x01\x00"),
    "清單的長度是負數": raw(b"\x09\x00\x01a\x01\xff\xff\xff\xff"),
    "沒有內容的類型卻有長度": raw(b"\x09\x00\x01a\x00\x00\x00\x00\x01"),
    "清單超出範圍": raw(b"\x09\x00\x01a\x01\x7f\xff\xff\xff\x00"),
    "陣列的清單超出範圍": raw(b"\x09\x00\x01a\x0b\x7f\xff\xff\xff\x00"),  # 沒有檢查長度時會空轉二十億次
    "陣列的長度是負數": raw(b"\x0b\x00\x01a\xff\xff\xff\xff"),
    "陣列超出範圍": raw(b"\x0c\x00\x01a\x00\x00\x00\x09\x00"),
    "字串超出範圍": raw(b"\x08\x00\x01a\xff\xff"),
    "名稱超出範圍": raw(b"\x01\xff\xff"),
    "太深": deep(MAX_DEPTH + 1),
}


@pytest.mark.parametrize("data", BROKEN.values(), ids=BROKEN)
def test_damaged_chunks_are_never_skipped(data):
    with pytest.raises(NbtError):
        parse(data)
    assert outline(data, b"Level") is None
    assert world.may_have_text(data)


def test_the_deepest_allowed_chunk_is_skipped():
    parse(deep(MAX_DEPTH))
    assert not world.may_have_text(deep(MAX_DEPTH))


NAMES = st.sampled_from([b"DataVersion", b"Level", b"entities", b"Entities", b"block_entities", b"TileEntities", b"Name", b"a", b""])
NUMBERS = st.one_of(
    st.binary(min_size=1, max_size=1).map(lambda data: Tag(BYTE, data)),
    st.binary(min_size=4, max_size=4).map(lambda data: Tag(INT, data)),
    st.binary(min_size=8, max_size=8).map(lambda data: Tag(LONG, data)),
    st.binary(max_size=6).map(lambda data: Tag(STRING, data)),
    st.binary(max_size=6).map(lambda data: Tag(BYTES, data)),
    st.integers(0, 3).map(lambda count: Tag(INTS, b"\x01" * 4 * count)),
    st.integers(0, 3).map(lambda count: Tag(LONGS, b"\x01" * 8 * count)),
)


def lists(children):
    same = st.lists(children, max_size=4).map(lambda found: [tag for tag in found if tag.kind == found[0].kind])
    return st.builds(lambda items, empty: Tag(LIST, items, items[0].kind if items else empty), same, st.integers(0, 12))


TAGS = st.recursive(NUMBERS, lambda inner: st.one_of(lists(inner), st.dictionaries(NAMES, inner, max_size=5).map(lambda f: Tag(COMPOUND, f))), max_leaves=12)
CHUNKS = st.builds(
    lambda fields, version: Tag(COMPOUND, fields | ({b"DataVersion": VERSION} if version else {}) | {b"palette": BLOCKS}),
    st.dictionaries(NAMES, TAGS, max_size=6), st.integers(0, 9).map(bool),
)  # fmt: skip


skipped = Counter()


def check(data: bytes) -> None:
    """略過的一定能完整解析，而且裡面什麼都沒有。"""
    if not world.is_empty(data):
        return
    skipped["empty"] += 1
    _, root = parse(data)
    world.text_format(root, "json")  # 不會出錯
    assert list(world.scan("region", root)) == list(world.scan("entities", root)) == []


@settings(max_examples=600, deadline=None)
@given(CHUNKS)
def test_skipped_chunks_really_are_empty(root):
    data = write(b"", root)
    kinds = {name: (tag.kind, len(tag.value) if tag.kind == LIST else 0) for name, tag in root.value.items()}
    assert {path[0]: kind for path, kind in outline(data, b"").items() if len(path) == 1} == kinds
    check(data)


def test_the_random_chunks_include_empty_ones():
    """沒有略過任何一個時，上面和下面的測試什麼都沒有驗證到。"""
    skipped.clear()
    test_skipped_chunks_really_are_empty()
    assert skipped["empty"] >= 50


@settings(max_examples=1500, deadline=None)
@given(CHUNKS, st.data())
def test_changed_bytes_never_hide_damage(root, draw):
    data = bytearray(write(b"", root))
    for _ in range(draw.draw(st.integers(1, 3))):
        data[draw.draw(st.integers(0, len(data) - 1))] = draw.draw(st.integers(0, 255))
    cut = draw.draw(st.integers(0, 3))
    check(bytes(data[: len(data) - cut]))
