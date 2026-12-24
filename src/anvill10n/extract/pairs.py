"""機關的成對改寫：顯示的名稱與拿來比對的名稱一起換。

只替換名稱本身，其餘的寫法（樣式、空格、引號）一字不動：1.20.4 以前的遊戲逐字比對物品
的 NBT，之後的版本也要求樣式完全相同，兩邊用同樣的方式替換才能維持原本的比對結果。
"""

from collections.abc import Iterator

from anvill10n.extract.jsonfile import parse
from anvill10n.textcomp import ComponentError, dumps, snbt_codec
from anvill10n.textcomp.model import Node

SELECTOR = "selector"  # 選擇器的 name=…
VALUE = "value"  # 世界存檔裡的值


def swap(container: str, source: str, old: str, new: str) -> str:
    """把 source 裡唯一一處的 old 換成 new；找不到或不只一處時丟出 ComponentError。

    container 是 source 的語法：snbt、json，或 SELECTOR。
    """
    if container == SELECTOR:
        return _quote('"', new)
    root = parse(source) if container == "json" else snbt_codec.loads_node(source)
    node, text = _target([child for _, child in root.walk() if isinstance(child.value, str)], old, new)
    quoted = dumps(text) if container == "json" else _quote(source[node.start], text)
    return source[: node.start] + quoted + source[node.end :]


def _target(strings: list[Node], old: str, new: str) -> tuple[Node, str]:
    """要替換的字串與它的新內容；名稱可能在字串所包的 JSON 裡面。"""
    exact = [node for node in strings if node.value == old]
    if len(exact) == 1:
        return exact[0], new
    inside = [node for node in strings if node.value.lstrip()[:1] in ("{", "[", '"') and old in node.value]
    if exact or len(inside) != 1:
        raise ComponentError(f"名稱「{old}」不是剛好出現一次")
    return inside[0], swap("json", inside[0].value, old, new)


def _quote(quote: str, text: str) -> str:
    if quote not in "\"'":
        quote = '"'  # 原本沒有引號；中文一定要加
    if "\n" in text or "\r" in text:
        raise ComponentError("名稱不能換行")
    escaped = text.replace("\\", "\\\\").replace(quote, "\\" + quote)
    return f"{quote}{escaped}{quote}"


def swap_value(value, old: str, new: str):
    """和 swap 相同，但處理已經解析成 Python 值的內容。"""
    paths = [path for path, text in _strings(value) if text == old]
    if len(paths) == 1:
        return _replaced(value, paths[0], new)
    inside = [(path, text) for path, text in _strings(value) if text.lstrip()[:1] in ("{", "[", '"') and old in text]
    if paths or len(inside) != 1:
        raise ComponentError(f"名稱「{old}」不是剛好出現一次")
    [(path, text)] = inside
    return _replaced(value, path, swap("json", text, old, new))


def _strings(value, path: tuple = ()) -> Iterator[tuple[tuple, str]]:
    if isinstance(value, str):
        yield path, value
    elif isinstance(value, (dict, list)):
        for key, child in value.items() if isinstance(value, dict) else enumerate(value):
            yield from _strings(child, (*path, key))


def _replaced(value, path: tuple, new: str):
    if not path:
        return new
    copy = value.copy()
    copy[path[0]] = _replaced(value[path[0]], path[1:], new)
    return copy
