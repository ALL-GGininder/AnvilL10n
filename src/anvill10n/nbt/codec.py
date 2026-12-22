"""把 NBT 讀成一般的 Python 值。

目前只有讀取，供辨識地圖版本使用；無損寫回與 region 檔由 M9 加入。
"""

import io
import struct
import zlib
from gzip import BadGzipFile, GzipFile

import mutf8

MAX_DEPTH = 512  # 與遊戲相同
MAX_SIZE = 64 * 1024 * 1024

_NUMBERS = {1: ">b", 2: ">h", 3: ">i", 4: ">q", 5: ">f", 6: ">d"}
_ARRAYS = {7: "b", 11: "i", 12: "q"}


class NbtError(ValueError):
    """NBT 資料損壞或格式不符。"""


def read_gzip(data: bytes) -> dict:
    """讀取 gzip 壓縮的 NBT，例如 level.dat。"""
    try:
        with GzipFile(fileobj=io.BytesIO(data)) as file:
            raw = file.read(MAX_SIZE + 1)
    except (BadGzipFile, EOFError, zlib.error) as error:
        raise NbtError(f"不是有效的 gzip 資料：{error}") from error
    if len(raw) > MAX_SIZE:
        raise NbtError(f"解壓後超過 {MAX_SIZE // 1024 // 1024} MB")
    return read(raw)


def read(data: bytes) -> dict:
    """讀取未壓縮的 NBT，回傳根 compound 的內容。"""
    if data[:1] != b"\x0a":
        raise NbtError("根標籤不是 compound")
    try:
        reader = _Reader(data)
        reader.string()
        return reader.payload(10, 0)
    except (struct.error, IndexError, UnicodeDecodeError) as error:
        raise NbtError(f"NBT 資料損壞：{error}") from error


class _Reader:
    def __init__(self, data: bytes) -> None:
        self.data = data
        self.pos = 1

    def number(self, layout: str):
        [value] = struct.unpack_from(layout, self.data, self.pos)
        self.pos += struct.calcsize(layout)
        return value

    def string(self) -> str:
        length = self.number(">H")
        raw = self.data[self.pos : self.pos + length]
        if len(raw) != length:
            raise NbtError("字串長度超出資料範圍")
        self.pos += length
        return mutf8.decode_modified_utf8(raw)

    def payload(self, tag: int, depth: int):
        if depth > MAX_DEPTH:
            raise NbtError(f"巢狀超過 {MAX_DEPTH} 層")
        if tag in _NUMBERS:
            return self.number(_NUMBERS[tag])
        if tag == 8:
            return self.string()
        if tag in _ARRAYS:
            layout = f">{self._length()}{_ARRAYS[tag]}"
            values = struct.unpack_from(layout, self.data, self.pos)
            self.pos += struct.calcsize(layout)
            return values
        if tag == 9:
            item = self.number(">B")
            length = self._length()
            if item == 0 and length:
                raise NbtError("清單的元素類型無效")
            return [self.payload(item, depth + 1) for _ in range(length)]
        if tag == 10:
            values = {}
            while item := self.number(">B"):
                name = self.string()
                values[name] = self.payload(item, depth + 1)
            return values
        raise NbtError(f"未知的標籤類型：{tag}")

    def _length(self) -> int:
        length = self.number(">i")
        if length > len(self.data) - self.pos:
            raise NbtError("長度超出資料範圍")
        return max(length, 0)
