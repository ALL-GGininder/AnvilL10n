"""無損的 NBT 樹。

數字、陣列、字串都保留原始位元組，沒有修改過的部分寫回去時一定和原本相同。要處理文字時
用 to_plain 轉成一般的 Python 值，改好再用 replace_at 換掉其中一處。
"""

import re
import struct
from dataclasses import dataclass

import mutf8

from anvill10n.nbt.codec import MAX_DEPTH, NbtError
from anvill10n.textcomp.model import Raw

BYTE, SHORT, INT, LONG, FLOAT, DOUBLE, BYTES, STRING, LIST, COMPOUND, INTS, LONGS = range(1, 13)

_SIZES = {BYTE: 1, SHORT: 2, INT: 4, LONG: 8, FLOAT: 4, DOUBLE: 8}
_FORMATS = {BYTE: ">b", SHORT: ">h", INT: ">i", LONG: ">q", FLOAT: ">f", DOUBLE: ">d"}
_SUFFIXES = {BYTE: "b", SHORT: "s", INT: "", LONG: "L", FLOAT: "f", DOUBLE: "d"}
_ITEMS = {BYTES: (1, "b", "B"), INTS: (4, "i", "I"), LONGS: (8, "q", "L")}


@dataclass(slots=True)
class Tag:
    """kind 是標籤類型。value 是：

    數字：原始位元組；陣列：不含長度的原始位元組；字串：Modified UTF-8 的位元組；
    清單：Tag 的 list；compound：名稱（位元組）→ Tag 的 dict。
    """

    kind: int
    value: object
    item: int = 0  # 清單元素的類型；空清單也要保留原本寫的類型

    def get(self, name: str) -> "Tag | None":
        return self.value.get(name.encode()) if self.kind == COMPOUND else None

    @property
    def text(self) -> str:
        return mutf8.decode_modified_utf8(self.value)


def string(text: str) -> Tag:
    data = mutf8.encode_modified_utf8(text)
    if len(data) > 0xFFFF:
        raise NbtError("字串超過 65,535 位元組")
    return Tag(STRING, data)


# ---------------------------------------------------------------- 位元組 ↔ 樹


def parse(data: bytes) -> tuple[bytes, Tag]:
    """讀取未壓縮的 NBT，回傳（根標籤的名稱, 根 compound）。

    為了保證無損，會確認寫回去和原本完全相同；例如同一個 compound 有重複的名稱時就不行。
    """
    if data[:1] != b"\x0a":
        raise NbtError("根標籤不是 compound")
    try:
        name, position = _name(data, 1)
        root, end = _payload(data, position, COMPOUND, 0)
    except (struct.error, IndexError) as error:
        raise NbtError(f"NBT 資料損壞：{error}") from error
    if end != len(data):
        raise NbtError("NBT 後面有多餘的資料")
    if write(name, root) != data:
        raise NbtError("NBT 內容無法原樣寫回")
    return name, root


def outline(data: bytes, nested: bytes) -> dict[tuple[bytes, ...], tuple[int, int]] | None:
    """最外層與 nested 那個 compound 底下，每個標籤的位置 → (類型, 清單的長度)。

    只走過結構、不建立物件，比 parse 快得多。回傳 None 代表 parse 會失敗或無法確定，這時要改用
    parse，才會得到正確的錯誤訊息；有回傳結果時，parse 一定成功。
    """
    found: dict[tuple[bytes, ...], tuple[int, int]] = {}
    if data[:1] != b"\x0a":
        return None
    try:
        start = 3 + int.from_bytes(data[1:3], "big")
        end = _skip(data, start, COMPOUND, 0, found, (), nested)
    except (NbtError, IndexError):
        return None
    return found if end == len(data) else None


def _skip(
    data: bytes, position: int, kind: int, depth: int,
    found: dict | None = None, path: tuple[bytes, ...] = (), nested: bytes = b"",
) -> int:  # fmt: skip
    """走過一個標籤，回傳結束的位置。

    不逐項檢查有沒有超出範圍：位置只會增加，而最外層的 compound 一定要讀到結尾的 0，所以超出時
    會是 IndexError。清單的長度例外，否則錯誤的長度會讓迴圈空轉很久。
    """
    if depth > MAX_DEPTH:
        raise NbtError("太深")
    if kind == COMPOUND:
        names = []
        while child := data[position]:
            start = position + 3
            position = start + (data[position + 1] << 8 | data[position + 2])
            names.append(name := data[start:position])
            if found is not None:
                length = int.from_bytes(data[position + 1 : position + 5], "big", signed=True) if child == LIST else 0
                found[*path, name] = child, length
            if size := _SIZES.get(child):
                position += size
            elif child == STRING:
                position += 2 + (data[position] << 8 | data[position + 1])
            elif found is not None and not path and name == nested:
                position = _skip(data, position, child, depth + 1, found, (name,))
            else:
                position = _skip(data, position, child, depth + 1)
        if len(set(names)) != len(names):
            raise NbtError("名稱重複")
        return position + 1
    if kind == LIST:
        item = data[position]
        length = int.from_bytes(data[position + 1 : position + 5], "big", signed=True)
        position += 5
        if not 0 <= length <= len(data) - position or item > LONGS or (length and not item):
            raise NbtError("清單的長度或類型無效")
        if size := _SIZES.get(item):
            return position + length * size
        for _ in range(length):
            if item == STRING:
                position += 2 + (data[position] << 8 | data[position + 1])
            else:
                position = _skip(data, position, item, depth + 1)
        return position
    if kind in _ITEMS:
        length = int.from_bytes(data[position : position + 4], "big", signed=True)
        if length < 0:
            raise NbtError("陣列的長度無效")
        return position + 4 + length * _ITEMS[kind][0]
    raise NbtError("未知的標籤類型")


def write(name: bytes, root: Tag) -> bytes:
    parts = [b"\x0a", len(name).to_bytes(2, "big"), name]
    _write(root, parts)
    return b"".join(parts)


def _name(data: bytes, position: int) -> tuple[bytes, int]:
    length = int.from_bytes(data[position : position + 2], "big")
    end = position + 2 + length
    if end > len(data):
        raise NbtError("字串長度超出資料範圍")
    return data[position + 2 : end], end


def _payload(data: bytes, position: int, kind: int, depth: int) -> tuple[Tag, int]:
    if size := _SIZES.get(kind):
        end = position + size
        if end > len(data):
            raise NbtError("資料中途結束")
        return Tag(kind, data[position:end]), end
    if kind == STRING:
        text, end = _name(data, position)
        return Tag(kind, text), end
    if depth > MAX_DEPTH:
        raise NbtError(f"巢狀超過 {MAX_DEPTH} 層")
    if kind == COMPOUND:
        fields = {}
        while child := data[position]:
            name, position = _name(data, position + 1)
            fields[name], position = _payload(data, position, child, depth + 1)
        return Tag(kind, fields), position + 1
    if kind == LIST:
        item = data[position]
        [length] = struct.unpack_from(">i", data, position + 1)
        position += 5
        if length > len(data) - position or (length > 0 and not 1 <= item <= 12):
            raise NbtError("清單的長度或類型無效")
        items = []
        for _ in range(length):
            child, position = _payload(data, position, item, depth + 1)
            items.append(child)
        return Tag(kind, items, item), position
    if kind in _ITEMS:
        [length] = struct.unpack_from(">i", data, position)
        end = position + 4 + max(length, 0) * _ITEMS[kind][0]
        if end > len(data):
            raise NbtError("陣列長度超出資料範圍")
        return Tag(kind, data[position + 4 : end]), end
    raise NbtError(f"未知的標籤類型：{kind}")


def _write(tag: Tag, parts: list[bytes]) -> None:
    kind, value = tag.kind, tag.value
    if kind in _SIZES:
        parts.append(value)
    elif kind == STRING:
        parts += (len(value).to_bytes(2, "big"), value)
    elif kind == COMPOUND:
        for name, child in value.items():
            parts += (bytes((child.kind,)), len(name).to_bytes(2, "big"), name)
            _write(child, parts)
        parts.append(b"\x00")
    elif kind == LIST:
        parts += (bytes((tag.item,)), len(value).to_bytes(4, "big"))
        for child in value:
            _write(child, parts)
    else:
        parts += ((len(value) // _ITEMS[kind][0]).to_bytes(4, "big"), value)


# ---------------------------------------------------------------- 樹 ↔ 一般的值


def to_plain(tag: Tag):
    """轉成一般的值；數字與陣列變成 SNBT 寫法的 Raw，轉回來時類型不變。

    1.21.5 起，元素類型不同的清單會把元素包成 {"": 值}，這裡一併拆開。
    """
    kind, value = tag.kind, tag.value
    if kind == STRING:
        return tag.text
    if kind == COMPOUND:
        return {mutf8.decode_modified_utf8(name): to_plain(child) for name, child in value.items()}
    if kind == LIST:
        return [to_plain(_unwrap(child)) for child in value]
    if kind in _ITEMS:
        size, form, letter = _ITEMS[kind]
        numbers = struct.unpack(f">{len(value) // size}{form}", value)
        return Raw(f"[{letter};{','.join(map(str, numbers))}]")
    [number] = struct.unpack(_FORMATS[kind], value)
    return Raw(f"{number!r}{_SUFFIXES[kind]}")


def from_plain(value) -> Tag:
    if isinstance(value, str):
        return string(value)
    if isinstance(value, bool):
        return Tag(BYTE, b"\x01" if value else b"\x00")
    if isinstance(value, dict):
        return Tag(COMPOUND, {mutf8.encode_modified_utf8(name): from_plain(child) for name, child in value.items()})
    if isinstance(value, list):
        return make_list([from_plain(child) for child in value])
    if isinstance(value, Raw):
        return _number(value.text)
    raise NbtError(f"無法存成 NBT：{value!r}")


def make_list(items: list[Tag]) -> Tag:
    """元素類型不同時，依 1.21.5 起的規則把元素包成 {"": 值}。"""
    kinds = {item.kind for item in items}
    if len(kinds) <= 1:
        return Tag(LIST, items, kinds.pop() if kinds else 0)
    wrapped = [
        item if item.kind == COMPOUND and not _is_wrapper(item) else Tag(COMPOUND, {b"": item}) for item in items
    ]
    return Tag(LIST, wrapped, COMPOUND)


def _is_wrapper(tag: Tag) -> bool:
    return tag.kind == COMPOUND and len(tag.value) == 1 and b"" in tag.value


def _unwrap(tag: Tag) -> Tag:
    return tag.value[b""] if _is_wrapper(tag) else tag


_NUMBER = re.compile(r"([+-]?[0-9.eE+\-]+|[+-]?(?:inf|nan))([bsLfd]?)")


def _number(text: str) -> Tag:
    if array := re.fullmatch(r"\[([BIL]);(.*)\]", text):
        kind = {"B": BYTES, "I": INTS, "L": LONGS}[array[1]]
        numbers = [int(number) for number in array[2].split(",") if number]
        return Tag(kind, struct.pack(f">{len(numbers)}{_ITEMS[kind][1]}", *numbers))
    match = _NUMBER.fullmatch(text)
    if match is None:
        raise NbtError(f"無法存成 NBT：{text}")
    kind = next(kind for kind, suffix in _SUFFIXES.items() if suffix == match[2])
    try:
        return Tag(kind, struct.pack(_FORMATS[kind], (float if kind in (FLOAT, DOUBLE) else int)(match[1])))
    except (ValueError, struct.error) as error:
        raise NbtError(f"無法存成 NBT：{text}") from error


def replace_at(root: Tag, path: tuple, value) -> None:
    """把 path 所指的內容換成 value（一般的值）。path 和 to_plain 結果的結構相同。"""
    *parents, last = path
    tag = root
    for key in parents:
        tag = _child(tag, key)
    replacement = from_plain(value)
    if tag.kind == COMPOUND:
        name = mutf8.encode_modified_utf8(last)
        if name not in tag.value:
            raise NbtError(f"找不到 {last}")
        tag.value[name] = replacement
    else:
        items = [_unwrap(child) for child in tag.value]
        items[last] = replacement
        changed = make_list(items)
        tag.value, tag.item = changed.value, changed.item


def _child(tag: Tag, key) -> Tag:
    if tag.kind == COMPOUND:
        return tag.value[mutf8.encode_modified_utf8(key)]
    return _unwrap(tag.value[key])
