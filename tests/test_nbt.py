import io
import struct

import nbtlib
import pytest
from hypothesis import given, settings
from hypothesis import strategies as st

from anvill10n.nbt import NbtError, from_plain, parse, read, replace_at, to_plain, write
from anvill10n.nbt.tags import COMPOUND, LIST, STRING
from anvill10n.textcomp.model import Raw

# ---------------------------------------------------------------- 對照用的編碼器
#
# 另外寫一次，不使用 anvill10n 的寫入程式。值是（類型, 內容）。


def modified_utf8(text: str) -> bytes:
    result = b""
    for unit in struct.unpack(f">{len(text.encode('utf-16-be', 'surrogatepass')) // 2}H", text.encode("utf-16-be", "surrogatepass")):
        if 1 <= unit < 0x80:
            result += bytes((unit,))
        elif unit < 0x800:
            result += bytes((0xC0 | unit >> 6, 0x80 | unit & 0x3F))
        else:
            result += bytes((0xE0 | unit >> 12, 0x80 | unit >> 6 & 0x3F, 0x80 | unit & 0x3F))
    return result


def encode_name(text: str) -> bytes:
    data = modified_utf8(text)
    return struct.pack(">H", len(data)) + data


def encode(kind: int, value) -> bytes:
    if kind == 8:
        return encode_name(value)
    if kind == 9:
        item, children = value
        return struct.pack(">bi", item, len(children)) + b"".join(encode(item, child) for child in children)
    if kind == 10:
        return b"".join(bytes((k,)) + encode_name(name) + encode(k, v) for name, (k, v) in value.items()) + b"\0"
    if kind in (7, 11, 12):
        size = {7: 1, 11: 4, 12: 8}[kind]
        return struct.pack(">i", len(value) // size) + value[: len(value) // size * size]
    return value  # 數字直接用原始位元組，包括 NaN


def document(fields: dict, name: str = "") -> bytes:
    return b"\x0a" + encode_name(name) + encode(10, fields)


strings = st.text(max_size=8) | st.sampled_from(["\0", "a\0b", "😀", "\ud83d", "譯文", ""])


def payload(kind: int, children):
    sizes = {1: 1, 2: 2, 3: 4, 4: 8, 5: 4, 6: 8}
    if kind in sizes:
        return st.binary(min_size=sizes[kind], max_size=sizes[kind])
    if kind == 8:
        return strings
    if kind in (7, 11, 12):
        return st.binary(max_size=24)
    if kind == 9:
        empty = st.tuples(st.integers(0, 12), st.just([]))
        return empty | st.integers(1, 12).flatmap(
            lambda item: st.tuples(st.just(item), st.lists(children(item), max_size=3))
        )
    return st.dictionaries(strings, tags(children), max_size=4)


def tags(children):
    return st.integers(1, 12).flatmap(lambda kind: st.tuples(st.just(kind), children(kind)))


def limited(depth: int):
    if depth == 0:
        return lambda kind: payload(kind, lambda item: payload(min(item, 8), None)) if kind < 9 else (
            st.just((0, [])) if kind == 9 else st.just({}) if kind == 10 else st.binary(max_size=8)
        )
    return lambda kind: payload(kind, limited(depth - 1))


documents = st.builds(document, st.dictionaries(strings, tags(limited(3)), max_size=5), strings)


@settings(max_examples=400, deadline=None)
@given(documents)
def test_any_document_is_written_back_exactly(data):
    name, root = parse(data)
    assert write(name, root) == data


@settings(max_examples=200, deadline=None)
@given(documents)
def test_plain_values_convert_back(data):
    """轉成一般的值再轉回來，內容相同（清單的包裝與空清單的類型除外）。"""
    _, root = parse(data)
    plain = to_plain(root)
    assert repr(to_plain(from_plain(plain))) == repr(plain).replace("-nan", "nan")


def test_agrees_with_another_library():
    tag = nbtlib.parse_nbt("{a:1b,b:-2s,c:3,d:4L,e:1.5f,f:-2.25d,g:'文字',h:[1,2],i:{j:[I;1,2],k:[L;3l],l:[B;4b]},m:[]}")
    buffer = io.BytesIO()
    nbtlib.File({"root": tag}).write(buffer)
    data = buffer.getvalue()
    name, root = parse(data)
    assert name == b"root" and write(name, root) == data
    assert to_plain(root) == {
        "a": Raw("1b"), "b": Raw("-2s"), "c": Raw("3"), "d": Raw("4L"), "e": Raw("1.5f"), "f": Raw("-2.25d"),
        "g": "文字", "h": [Raw("1"), Raw("2")],
        "i": {"j": Raw("[I;1,2]"), "k": Raw("[L;3]"), "l": Raw("[B;4]")}, "m": [],
    }  # fmt: skip
    assert read(data)["g"] == "文字"


@pytest.mark.parametrize(
    "data",
    [
        b"",
        document({})[:-1],
        document({}) + b"\0",  # 後面有多餘的資料
        document({"a": (1, b"\x01")})[:-1] + b"\x01\x00\x01a\x02\x00",  # 名稱重複，無法無損
        document({"a": (9, (3, []))}).replace(b"\0\0\0\0\0", b"\xff\xff\xff\xff\0"),  # 清單長度是負數
        b"\x0a\x00\x00" + b"\x0a\x00\x00" * 600,
    ],
)
def test_data_that_cannot_be_kept_exactly_is_refused(data):
    with pytest.raises(NbtError):
        parse(data)


# ---------------------------------------------------------------- 替換其中一處

BEFORE = {
    "x": (3, b"\0\0\0\x01"),
    "sign": (10, {"messages": (9, (8, ["", "Hello", "there", ""])), "glow": (1, b"\0")}),
    "nan": (5, b"\x7f\xc0\x12\x34"),
    "mixed": (9, (10, [{"": (8, "plain")}, {"text": (8, "rich")}])),
}


def replaced(path: tuple, value) -> dict:
    name, root = parse(document(BEFORE))
    replace_at(root, path, value)
    return parse(write(name, root))[1]


def test_replacing_a_string():
    after = replaced(("sign", "messages", 1), "哈囉\0😀")
    changed = {**BEFORE, "sign": (10, {**BEFORE["sign"][1], "messages": (9, (8, ["", "哈囉\0😀", "there", ""]))})}
    assert write(b"", after) == document(changed)  # 其餘位元組完全相同，包括 NaN


def test_lists_of_different_types_are_wrapped():
    """1.21.5 起的規則：元素類型不同時，非 compound 的元素包成 {"": 值}。"""
    messages = replaced(("sign", "messages"), ["", {"text": "哈囉", "bold": True}, "x", ""]).get("sign").get("messages")
    assert messages.kind == LIST and messages.item == COMPOUND
    assert [set(item.value) for item in messages.value] == [{b""}, {b"text", b"bold"}, {b""}, {b""}]
    assert to_plain(messages) == ["", {"text": "哈囉", "bold": Raw("1b")}, "x", ""]


def test_replacing_inside_a_wrapped_list():
    assert to_plain(replaced(("mixed", 0), "一").get("mixed")) == ["一", {"text": "rich"}]
    assert replaced(("mixed", 1), "二").get("mixed").item == STRING  # 類型相同後就不用再包


def test_wrong_replacements_are_refused():
    with pytest.raises(NbtError):
        replaced(("missing",), "x")
    with pytest.raises(NbtError):
        replaced(("sign",), "字" * 21_846)
    for text in ("abc", "1x", "300b"):
        with pytest.raises(NbtError):
            from_plain(Raw(text))
