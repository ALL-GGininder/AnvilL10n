import gzip
import struct
import zlib

import lz4.block
import pytest
from hypothesis import given, settings
from hypothesis import strategies as st

from anvill10n.nbt.region import SECTOR, Region, RegionError, compress, decompress, xxh32

PACK = {
    1: gzip.compress,
    2: zlib.compress,
    3: bytes,
}


def build(chunks: dict[int, tuple[int, bytes]], gap: int = 0) -> bytes:
    """另外寫的 region 產生器；chunks 是 區塊編號 → （壓縮方式, 已壓縮的內容）。"""
    locations, times, body = bytearray(SECTOR), bytearray(SECTOR), b""
    for index, (compression, packed) in chunks.items():
        body += b"\xee" * SECTOR * gap  # 沒有使用的空間
        record = struct.pack(">IB", len(packed) + 1, compression) + packed
        sectors = -(-len(record) // SECTOR)
        offset = 2 + len(body) // SECTOR
        locations[index * 4 : index * 4 + 4] = (offset << 8 | sectors).to_bytes(4, "big")
        times[index * 4 : index * 4 + 4] = (1000 + index).to_bytes(4, "big")
        body += record + b"\xaa" * (sectors * SECTOR - len(record))  # 遊戲留下的填充不一定是 0
    return bytes(locations) + bytes(times) + body


def nothing_external(name: str) -> bytes:
    raise FileNotFoundError(name)


def raw_chunk(data: bytes, index: int) -> bytes:
    """某個區塊實際使用的 sector。"""
    location = int.from_bytes(data[index * 4 : index * 4 + 4], "big")
    return data[(location >> 8) * SECTOR : ((location >> 8) + (location & 0xFF)) * SECTOR]


def noise(size: int, seed: int = 1) -> bytes:
    """壓縮不了的內容。"""
    value, result = seed, bytearray()
    while len(result) < size:
        value = value * 6364136223846793005 + 1442695040888963407 & (1 << 64) - 1
        result += (value >> 16).to_bytes(6, "big")
    return bytes(result[:size])


@pytest.mark.parametrize("compression", [1, 2, 3])
def test_reading(compression):
    region = Region(build({0: (compression, PACK[compression](b"one")), 1023: (2, zlib.compress(b"two"))}, gap=1),
                    "r.0.0.mca", nothing_external)  # fmt: skip
    assert dict(region.chunks()) == {0: b"one", 1023: b"two"}
    assert region.problems == []


@settings(max_examples=60, deadline=None)
@given(st.dictionaries(st.integers(0, 1023), st.tuples(st.sampled_from([1, 2, 3, 4]), st.binary(max_size=9000)),
                       min_size=1, max_size=8), st.integers(0, 7), st.integers(0, 20_000))  # fmt: skip
def test_changing_one_chunk_leaves_the_others_alone(chunks, choice, size):
    before = build({index: (kind, compress(kind, data)) for index, (kind, data) in chunks.items()})
    target = sorted(chunks)[choice % len(chunks)]
    content = noise(size)
    after, externals = Region(before, "r.0.0.mca", nothing_external).write({target: content})
    assert externals == {}
    assert len(after) % SECTOR == 0
    assert after[SECTOR : 2 * SECTOR] == before[SECTOR : 2 * SECTOR]  # 時間戳記
    for index in set(chunks) - {target}:
        assert after[index * 4 : index * 4 + 4] == before[index * 4 : index * 4 + 4]
        assert raw_chunk(after, index) == raw_chunk(before, index)
    again = Region(after, "r.0.0.mca", nothing_external)
    assert dict(again.chunks()) == {index: data for index, (_, data) in chunks.items()} | {target: content}
    assert raw_chunk(after, target)[4] == chunks[target][0]  # 壓縮方式不變


def test_nothing_changed_means_the_same_bytes():
    data = build({5: (2, zlib.compress(b"x"))}) + b"tail"  # 長度不是 4096 的倍數
    assert Region(data, "r.0.0.mca", nothing_external).write({}) == (data, {})


def test_growing_a_chunk_in_an_unaligned_file():
    data = build({5: (2, zlib.compress(b"x")), 6: (2, zlib.compress(b"y"))}) + b"tail"
    after, _ = Region(data, "r.0.0.mca", nothing_external).write({5: noise(10_000)})
    assert dict(Region(after, "r.0.0.mca", nothing_external).chunks()) == {5: noise(10_000), 6: b"y"}


def test_very_large_chunks_use_a_separate_file():
    content = noise(1_100_000)
    data = build({33: (2, zlib.compress(b"small"))})
    after, externals = Region(data, "r.-1.2.mca", nothing_external).write({33: content})
    assert list(externals) == ["c.-31.65.mcc"]
    region = Region(after, "r.-1.2.mca", externals.__getitem__)
    assert dict(region.chunks()) == {33: content}
    # 變小之後放回 region 檔裡
    smaller, externals = region.write({33: b"small again"})
    assert externals == {}
    assert dict(Region(smaller, "r.-1.2.mca", nothing_external).chunks()) == {33: b"small again"}


def test_empty_files():
    region = Region(b"", "r.0.0.mca", nothing_external)
    assert list(region.chunks()) == [] and region.problems == [] and region.write({}) == (b"", {})
    assert list(Region(bytes(8192), "r.0.0.mca", nothing_external).chunks()) == []


def test_damaged_chunks_are_reported_and_the_rest_still_read():
    good = zlib.compress(b"good")
    data = bytearray(build({
        0: (2, good),
        1: (127, b"\0\x05a:bcd"),
        2: (9, b"?"),
        3: (2, good[:-3]),
        4: (2, b"garbage"),
        5: (128 | 2, b""),
        6: (4, b"LZ4Block"),
        7: (2, good),
        8: (1, good),
    }))  # fmt: skip
    data[9 * 4 : 9 * 4 + 4] = (5000 << 8 | 1).to_bytes(4, "big")  # 位置在檔案外
    data[10 * 4 : 10 * 4 + 4] = (1 << 8 | 1).to_bytes(4, "big")  # 位置在標頭裡
    start = (int.from_bytes(data[28:32], "big") >> 8) * SECTOR
    data[start : start + 4] = (1 << 30).to_bytes(4, "big")  # 長度超出檔案
    region = Region(bytes(data), "r.0.0.mca", nothing_external)
    assert dict(region.chunks()) == {0: b"good"}
    assert sorted(problem.chunk for problem in region.problems) == [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]
    assert "自訂" in next(p.message for p in region.problems if p.chunk == 1)
    [problem] = Region(b"short", "r.0.0.mca", nothing_external).problems
    assert problem.chunk == -1


def test_decompression_is_limited(monkeypatch):
    monkeypatch.setattr("anvill10n.nbt.region.MAX_CHUNK", 1000)
    for compression in (1, 2, 4):
        with pytest.raises(RegionError):
            decompress(compression, compress(compression, bytes(5000)))


# ---------------------------------------------------------------- LZ4


def test_lz4_layout():
    """依 lz4-java 的 LZ4BlockOutputStream 逐欄檢查。"""
    data = b"abcd" * 20_000 + noise(1000)
    packed = compress(4, data)
    position, result = 0, b""
    while True:
        magic, token, size, original, checksum = struct.unpack_from("<8sBiiI", packed, position)
        position += 21
        assert magic == b"LZ4Block" and token & 0x0F == 6
        if original == 0:
            assert (size, checksum, position) == (0, 0, len(packed))
            break
        body = packed[position : position + size]
        block = lz4.block.decompress(body, uncompressed_size=original) if token & 0xF0 == 0x20 else body
        assert checksum == xxh32(block, 0x9747B28C) & 0x0FFFFFFF
        result += block
        position += size
    assert result == data == decompress(4, packed)
    assert decompress(4, compress(4, b"")) == b""


@pytest.mark.parametrize(
    ("data", "value"),
    [(b"", 0x02CC5D05), (b"a", 0x550D7456), (b"abc", 0x32D153FF), (b"Nobody inspects the spammish repetition", 0xE2293B2F)],
)  # fmt: skip
def test_xxh32_reference_values(data, value):
    assert xxh32(data, 0) == value
