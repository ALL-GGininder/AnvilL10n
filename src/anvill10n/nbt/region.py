"""region 檔（.mca）的無損讀寫。

只重寫內容有變的區塊；其他區塊的壓縮資料、位置與時間戳記都不動。
"""

import gzip
import math
import re
import struct
import zlib
from collections.abc import Callable, Iterator, Mapping
from dataclasses import dataclass

import lz4.block

SECTOR = 4096
CHUNKS = 1024
MAX_SECTORS = 255  # 位置表只有 8 位元記錄長度；更大的區塊存在另外的 .mcc 檔
MAX_CHUNK = 256 * 1024 * 1024
EXTERNAL = 128

GZIP, ZLIB, NONE, LZ4, CUSTOM = 1, 2, 3, 4, 127


class RegionError(ValueError):
    """區塊損壞或使用不支援的壓縮方式。"""


@dataclass(frozen=True)
class Problem:
    chunk: int
    message: str


@dataclass(frozen=True)
class _Slot:
    offset: int  # 以 sector 計
    sectors: int
    compression: int
    external: bool
    data: bytes  # 壓縮過的內容


class Region:
    """一個 region 檔。read_external 讀取同資料夾的 .mcc 檔，參數是檔名。"""

    def __init__(self, data: bytes, name: str, read_external: Callable[[str], bytes]) -> None:
        self.data = data
        self.name = name
        self.problems: list[Problem] = []
        self._read_external = read_external
        self._slots: dict[int, _Slot] = {}
        if not data:
            return  # 遊戲會留下 0 位元組的檔案，代表沒有區塊
        if len(data) < 2 * SECTOR:
            self.problems.append(Problem(-1, "檔案比標頭還短"))
            return
        for index in range(CHUNKS):
            location = int.from_bytes(data[index * 4 : index * 4 + 4], "big")
            if location:
                try:
                    self._slots[index] = self._slot(index, location >> 8, location & 0xFF)
                except RegionError as error:
                    self.problems.append(Problem(index, str(error)))

    def _slot(self, index: int, offset: int, sectors: int) -> _Slot:
        start = offset * SECTOR
        if offset < 2 or start + 5 > len(self.data):
            raise RegionError("位置超出檔案範圍")
        length, compression = struct.unpack_from(">IB", self.data, start)
        external = bool(compression & EXTERNAL)
        end = start + 4 + length
        if length < 1 or end > len(self.data) or length + 4 > sectors * SECTOR:
            raise RegionError("長度超出範圍")
        data = self.data[start + 5 : end]
        if external:
            name = self.external_name(index)
            try:
                data = self._read_external(name)
            except (OSError, KeyError) as error:
                raise RegionError(f"找不到外部檔案 {name}") from error
        return _Slot(offset, sectors, compression & ~EXTERNAL, external, data)

    def external_name(self, index: int) -> str:
        """大型區塊的檔名，例如 c.33.-5.mcc。"""
        match = re.fullmatch(r"r\.(-?\d+)\.(-?\d+)\.mca", self.name)
        if match is None:
            raise RegionError(f"檔名不是 r.X.Z.mca：{self.name}")
        return f"c.{int(match[1]) * 32 + index % 32}.{int(match[2]) * 32 + index // 32}.mcc"

    def externals(self) -> dict[str, bytes]:
        """讀入的 .mcc 檔：檔名 → 內容。"""
        return {self.external_name(index): slot.data for index, slot in self._slots.items() if slot.external}

    def chunks(self) -> Iterator[tuple[int, bytes]]:
        """（區塊編號, 解壓後的 NBT）；損壞或不支援的區塊記在 problems 並略過。"""
        for index, slot in self._slots.items():
            try:
                yield index, decompress(slot.compression, slot.data)
            except RegionError as error:
                self.problems.append(Problem(index, str(error)))

    def write(self, changed: Mapping[int, bytes]) -> tuple[bytes, dict[str, bytes]]:
        """把 changed（區塊編號 → 新的 NBT）寫進去。

        回傳新的檔案內容，以及需要一併寫入的 .mcc 檔。新內容放得進原位就放原位，否則接在
        檔案最後，所以其他區塊完全不受影響。位置表宣告的範圍和別的區塊重疊時，也不放原位。
        """
        if not changed:
            return self.data, {}
        output, externals = bytearray(self.data), {}
        shared = self._shared_sectors()
        for index, content in sorted(changed.items()):
            slot = self._slots[index]
            packed = compress(slot.compression, content)
            sectors = math.ceil((len(packed) + 5) / SECTOR)
            compression = slot.compression
            if sectors > MAX_SECTORS:
                externals[self.external_name(index)] = packed
                packed, sectors, compression = b"", 1, compression | EXTERNAL
            offset = slot.offset
            if sectors > slot.sectors or not shared.isdisjoint(range(offset, offset + sectors)):
                output += bytes(-len(output) % SECTOR)
                offset = len(output) // SECTOR
                output += bytes(sectors * SECTOR)
                output[index * 4 : index * 4 + 4] = (offset << 8 | sectors).to_bytes(4, "big")
            record = struct.pack(">IB", len(packed) + 1, compression) + packed
            start = offset * SECTOR
            output[start : start + len(record)] = record
        return bytes(output), externals


    def _shared_sectors(self) -> set[int]:
        """位置表上屬於兩個以上區塊的 sector；損壞的區塊也算，它們要原樣保留。"""
        used, shared = {0, 1}, set()
        for index in range(CHUNKS if len(self.data) >= 2 * SECTOR else 0):
            location = int.from_bytes(self.data[index * 4 : index * 4 + 4], "big")
            sectors = set(range(location >> 8, (location >> 8) + (location & 0xFF)))
            shared |= sectors & used
            used |= sectors
        return shared


# ---------------------------------------------------------------- 壓縮


def decompress(compression: int, data: bytes) -> bytes:
    try:
        if compression == GZIP:
            return _inflate(data, 31)
        if compression == ZLIB:
            return _inflate(data, 15)
        if compression == NONE:
            return data
        if compression == LZ4:
            return _read_lz4(data)
    except (zlib.error, EOFError, struct.error, lz4.block.LZ4BlockError) as error:
        raise RegionError(f"區塊資料損壞：{error}") from error
    if compression == CUSTOM:
        raise RegionError("使用自訂的壓縮方式，無法讀取")
    raise RegionError(f"未知的壓縮方式：{compression}")


def compress(compression: int, data: bytes) -> bytes:
    if compression == GZIP:
        return gzip.compress(data, mtime=0)
    if compression == ZLIB:
        return zlib.compress(data)
    if compression == NONE:
        return data
    if compression == LZ4:
        return _write_lz4(data)
    raise RegionError(f"不支援的壓縮方式：{compression}")


def _inflate(data: bytes, window: int) -> bytes:
    stream = zlib.decompressobj(window)
    result = stream.decompress(data, MAX_CHUNK)
    if not stream.eof:
        raise RegionError("區塊資料不完整或太大")
    return result


# 遊戲用 lz4-java 的 LZ4BlockOutputStream，它的格式和標準的 LZ4 frame 不同：每個區段是
# 「LZ4Block」、類型、壓縮後長度、原本長度、檢查碼（都是小端序），最後以長度 0 的區段結束。
_LZ4_MAGIC = b"LZ4Block"
_LZ4_HEADER = struct.Struct("<8sBiiI")
_LZ4_RAW, _LZ4_PACKED = 0x10, 0x20
_LZ4_BLOCK = 1 << 16
_LZ4_LEVEL = 6  # log2(區段大小) - 10
_LZ4_SEED = 0x9747B28C


def _read_lz4(data: bytes) -> bytes:
    parts, position, total = [], 0, 0
    while position < len(data):
        magic, token, packed, size, _ = _LZ4_HEADER.unpack_from(data, position)
        position += _LZ4_HEADER.size
        body = data[position : position + packed]
        if magic != _LZ4_MAGIC or packed < 0 or size < 0 or len(body) != packed:
            raise RegionError("LZ4 區段損壞")
        if size == 0:
            break
        total += size
        if total > MAX_CHUNK:
            raise RegionError("區塊太大")
        method = token & 0xF0
        if method == _LZ4_PACKED:
            body = lz4.block.decompress(body, uncompressed_size=size)
        if method not in (_LZ4_RAW, _LZ4_PACKED) or len(body) != size:
            raise RegionError("LZ4 區段損壞")
        parts.append(body)
        position += packed
    else:
        raise RegionError("LZ4 資料沒有結束標記")
    return b"".join(parts)


def _write_lz4(data: bytes) -> bytes:
    parts = []
    for start in range(0, len(data), _LZ4_BLOCK):
        block = data[start : start + _LZ4_BLOCK]
        body = lz4.block.compress(block, store_size=False)
        method = _LZ4_PACKED
        if len(body) >= len(block):
            body, method = block, _LZ4_RAW
        checksum = xxh32(block, _LZ4_SEED) & 0x0FFFFFFF  # lz4-java 只保留 28 位元
        parts += (_LZ4_HEADER.pack(_LZ4_MAGIC, method | _LZ4_LEVEL, len(body), len(block), checksum), body)
    parts.append(_LZ4_HEADER.pack(_LZ4_MAGIC, _LZ4_RAW | _LZ4_LEVEL, 0, 0, 0))
    return b"".join(parts)


def xxh32(data: bytes, seed: int) -> int:
    """XXH32 雜湊；lz4-java 用它當檢查碼。"""
    p1, p2, p3, p4, p5 = 0x9E3779B1, 0x85EBCA77, 0xC2B2AE3D, 0x27D4EB2F, 0x165667B1
    mask, length, position = 0xFFFFFFFF, len(data), 0
    if length >= 16:
        a, b, c, d = (seed + p1 + p2) & mask, (seed + p2) & mask, seed, (seed - p1) & mask
        for w, x, y, z in struct.iter_unpack("<4I", data[: length & ~15]):
            a = (a + w * p2) & mask
            a = ((a << 13 | a >> 19) * p1) & mask
            b = (b + x * p2) & mask
            b = ((b << 13 | b >> 19) * p1) & mask
            c = (c + y * p2) & mask
            c = ((c << 13 | c >> 19) * p1) & mask
            d = (d + z * p2) & mask
            d = ((d << 13 | d >> 19) * p1) & mask
        result = ((a << 1 | a >> 31) + (b << 7 | b >> 25) + (c << 12 | c >> 20) + (d << 18 | d >> 14)) & mask
        position = length & ~15
    else:
        result = (seed + p5) & mask
    result = (result + length) & mask
    while position + 4 <= length:
        [word] = struct.unpack_from("<I", data, position)
        result = (result + word * p3) & mask
        result = ((result << 17 | result >> 15) * p4) & mask
        position += 4
    for byte in data[position:]:
        result = (result + byte * p5) & mask
        result = ((result << 11 | result >> 21) * p1) & mask
    result = ((result ^ result >> 15) * p2) & mask
    result = ((result ^ result >> 13) * p3) & mask
    return result ^ result >> 16
