"""讓 nbtlib 不需要 numpy 也能載入。要在 beet、mecha、nbtlib 之前匯入。

mecha 用 nbtlib 的標籤表示指令裡的 NBT，nbtlib 只拿 numpy 存三種陣列（`[B;…]`、`[I;…]`、
`[L;…]`），卻占了打包後約四分之一的體積。所以載入 nbtlib 的那一刻換成下面的小替身，只有
nbtlib 用到的功能；之後其他套件看到的仍是真正的情況（有裝就有，沒裝就沒有）。
"""

import importlib
import struct
import sys
from dataclasses import dataclass
from types import ModuleType


_CODES = {"b": "b", "i4": "i", "i8": "q"}  # numpy 的寫法 → struct 的寫法


@dataclass(frozen=True)
class _Type:
    """元素的型別，寫法和 numpy 相同，例如 `>i4`。"""

    name: str

    @property
    def itemsize(self) -> int:
        return struct.calcsize(self.layout(1))

    def layout(self, count: int) -> str:
        return f"{self.name[0]}{count}{_CODES[self.name[1:]]}"


class _Array(list):
    dtype: _Type

    def __init__(self, *arguments, **options) -> None:
        """內容在 __new__ 就放好了，不要照 list 的方式再放一次。"""

    def __getitem__(self, index):
        found = super().__getitem__(index)
        return _asarray(found, self.dtype).view(type(self)) if isinstance(index, slice) else found

    def __iter__(self):
        return (self[index] for index in range(len(self)))  # nbtlib 靠 __getitem__ 換成自己的數字型別

    def view(self, kind: type) -> "_Array":
        result = list.__new__(kind)
        list.extend(result, self.tolist())
        result.dtype = self.dtype
        return result

    def tolist(self) -> list[int]:
        return list(map(int, self))

    def byteswap(self) -> "_Array":
        """只用來接著 tobytes，所以換型別就好。"""
        return _asarray(self, _Type(("<" if self.dtype.name[0] == ">" else ">") + self.dtype.name[1:]))

    def tobytes(self) -> bytes:
        return struct.pack(self.dtype.layout(len(self)), *self)


def _asarray(value, item_type: _Type) -> _Array:
    result = _Array()
    list.extend(result, map(int, value))
    result.dtype = item_type
    try:
        result.tobytes()
    except struct.error as error:
        raise OverflowError(str(error)) from error  # numpy 也是這個例外
    return result


def _load() -> None:
    if "nbtlib" in sys.modules:
        return
    fake = ModuleType("numpy")
    fake.dtype = _Type
    fake.ndarray = _Array
    fake.asarray = _asarray
    fake.zeros = lambda shape, item_type: _asarray([0] * shape[0], item_type)
    fake.frombuffer = lambda data, item_type: _asarray(
        struct.unpack(item_type.layout(len(data) // item_type.itemsize), data), item_type
    )
    fake.copy = lambda value: value.view(_Array)
    before = {"numpy": sys.modules["numpy"]} if "numpy" in sys.modules else {}
    sys.modules["numpy"] = fake
    try:
        importlib.import_module("nbtlib")
    finally:
        del sys.modules["numpy"]
        sys.modules.update(before)


_load()
