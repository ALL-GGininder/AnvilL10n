"""保留位置的 JSON 解析：除了值，也記得每個值在檔案中的起訖位置。"""

import json
import re
from bisect import bisect_right
from collections.abc import Iterator
from dataclasses import dataclass

from anvill10n.textcomp.model import ComponentError, Raw

MAX_DEPTH = 256

_SPACE = re.compile(r"[ \t\r\n]*")
_STRING = re.compile(r'"(?:[^"\\]|\\.)*"', re.DOTALL)
_LITERAL = re.compile(r"-?(?:0|[1-9][0-9]*)(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?|true|false|null")
_LINE_END = re.compile(r"\r\n|\n|\r")


class JsonError(ComponentError):
    """JSON 格式錯誤；position 是出錯的位置。"""

    def __init__(self, reason: str, position: int) -> None:
        super().__init__(reason)
        self.position = position


@dataclass(frozen=True)
class Node:
    """value 是 str、Raw、bool、None、list[Node] 或 dict[str, Node]。"""

    value: object
    start: int
    end: int

    def get(self, *path) -> "Node | None":
        """依序往下取值，中途不存在就回傳 None。"""
        node = self
        for key in path:
            value = node.value
            if isinstance(value, dict) and key in value:
                node = value[key]
            elif isinstance(value, list) and isinstance(key, int) and key < len(value):
                node = value[key]
            else:
                return None
        return node

    def plain(self):
        """去掉位置，變成和 json_codec 相同的值。"""
        if isinstance(self.value, dict):
            return {key: node.plain() for key, node in self.value.items()}
        if isinstance(self.value, list):
            return [node.plain() for node in self.value]
        return self.value

    def walk(self, path: tuple = ()) -> Iterator[tuple[tuple, "Node"]]:
        """自己與底下所有的值，以及各自的路徑。"""
        yield path, self
        if isinstance(self.value, dict):
            for key, node in self.value.items():
                yield from node.walk((*path, key))
        elif isinstance(self.value, list):
            for index, node in enumerate(self.value):
                yield from node.walk((*path, index))


def parse(text: str) -> Node:
    node, end = _value(text, _skip(text, 0), 0)
    end = _skip(text, end)
    if end != len(text):
        raise JsonError("後面有多餘的內容", end)
    return node


def _skip(text: str, position: int) -> int:
    return _SPACE.match(text, position).end()


def _value(text: str, start: int, depth: int) -> tuple[Node, int]:
    if depth > MAX_DEPTH:
        raise JsonError("巢狀太深", start)
    character = text[start : start + 1]
    if character == "{":
        return _container(text, start, depth, "}")
    if character == "[":
        return _container(text, start, depth, "]")
    if character == '"':
        value, end = _string(text, start)
        return Node(value, start, end), end
    if match := _LITERAL.match(text, start):
        value = {"true": True, "false": False, "null": None}.get(match[0], Raw(match[0]))
        return Node(value, start, match.end()), match.end()
    raise JsonError("缺少內容" if start >= len(text) else f"出現不允許的字元 {character!r}", start)


def _string(text: str, start: int) -> tuple[str, int]:
    match = _STRING.match(text, start)
    if match is None:
        raise JsonError("字串沒有結束", start)
    try:
        return json.loads(match[0], strict=False), match.end()
    except json.JSONDecodeError as error:
        raise JsonError(f"字串格式錯誤：{error.msg}", start + error.pos) from error


def _container(text: str, start: int, depth: int, closing: str) -> tuple[Node, int]:
    fields: dict[str, Node] = {}
    items: list[Node] = []
    position = _skip(text, start + 1)
    if text[position : position + 1] != closing:
        while True:
            if closing == "}":
                if text[position : position + 1] != '"':
                    raise JsonError("缺少欄位名稱", position)
                key, position = _string(text, position)
                position = _skip(text, position)
                if text[position : position + 1] != ":":
                    raise JsonError("缺少冒號", position)
                fields[key], position = _value(text, _skip(text, position + 1), depth + 1)
            else:
                item, position = _value(text, position, depth + 1)
                items.append(item)
            position = _skip(text, position)
            if text[position : position + 1] == closing:
                break
            if text[position : position + 1] != ",":
                raise JsonError(f"缺少逗號或 {closing}", position)
            position = _skip(text, position + 1)
    end = position + 1
    return Node(fields if closing == "}" else items, start, end), end


class LineIndex:
    """由位置查行號（從 1 開始）。"""

    def __init__(self, text: str) -> None:
        self._starts = [match.end() for match in _LINE_END.finditer(text)]

    def __call__(self, position: int) -> int:
        return bisect_right(self._starts, position) + 1
