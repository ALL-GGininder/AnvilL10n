"""把 region 檔與單一 NBT 檔（.dat、.nbt）當成同一種東西處理：裝著一份或多份 NBT 的檔案。"""

import gzip
import zlib
from collections.abc import Callable, Iterator, Mapping

from anvill10n.nbt.codec import MAX_SIZE
from anvill10n.nbt.region import Region

SINGLE = -1  # 單一 NBT 檔裡唯一一份內容的編號


class NbtFile:
    """level.dat、玩家資料、結構檔等；通常以 gzip 壓縮。"""

    def __init__(self, data: bytes) -> None:
        self.data = data
        self.problems: list[tuple[int, str]] = []
        self._compressed = data[:2] == b"\x1f\x8b"
        self.externals: dict[str, bytes] = {}

    def items(self) -> Iterator[tuple[int, bytes]]:
        if not self._compressed:
            yield SINGLE, self.data
            return
        try:
            stream = zlib.decompressobj(31)
            content = stream.decompress(self.data, MAX_SIZE)
            if not stream.eof:
                raise zlib.error("資料不完整或太大")
        except zlib.error as error:
            self.problems.append((SINGLE, f"無法解壓縮：{error}"))
            return
        yield SINGLE, content

    def write(self, changed: Mapping[int, bytes]) -> tuple[bytes, dict[str, bytes]]:
        if not changed:
            return self.data, {}
        content = changed[SINGLE]
        return gzip.compress(content, mtime=0) if self._compressed else content, {}


class RegionFile:
    def __init__(self, data: bytes, name: str, read_external: Callable[[str], bytes]) -> None:
        self._region = Region(data, name, read_external)

    @property
    def problems(self) -> list[tuple[int, str]]:
        return [(problem.chunk, problem.message) for problem in self._region.problems]

    @property
    def externals(self) -> dict[str, bytes]:
        """讀入的 .mcc 檔：檔名 → 內容。"""
        return self._region.externals()

    def items(self) -> Iterator[tuple[int, bytes]]:
        return self._region.chunks()

    def write(self, changed: Mapping[int, bytes]) -> tuple[bytes, dict[str, bytes]]:
        return self._region.write(changed)


def open_container(name: str, data: bytes, read_external: Callable[[str], bytes]) -> NbtFile | RegionFile:
    """name 是檔名；read_external 讀取同資料夾的 .mcc 檔。"""
    return RegionFile(data, name, read_external) if name.endswith(".mca") else NbtFile(data)
