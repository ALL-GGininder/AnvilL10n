"""文字元件的資料模型，以及樣式繼承的展開。

解析後的元件以一般的 Python 值表示：str、bool、None、list、dict。數字與 SNBT 特有的
寫法用 Raw 保留原文，寫回時一個字都不變。
"""

import json
import re
from collections.abc import Iterator
from dataclasses import dataclass
from typing import Literal

TextFormat = Literal["json", "snbt"]


class ComponentError(ValueError):
    """不是有效的文字元件。"""


@dataclass(frozen=True)
class Raw:
    """保留原文的值，例如 1.50、1b、[I; 1, 2]。"""

    text: str


@dataclass(frozen=True)
class Node:
    """帶有位置的值；value 是 str、Raw、bool、None、list[Node] 或 dict[str, Node]。"""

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
        """去掉位置，變成一般的值。"""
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


# 內容類型 → 屬於內容的欄位；順序是遊戲判斷類型的優先順序。其餘欄位都視為樣式。
_CONTENTS = {
    "text": ("text",),
    "translate": ("translate", "fallback", "with"),
    "keybind": ("keybind",),
    "score": ("score",),
    "selector": ("selector", "separator"),
    "nbt": ("nbt", "interpret", "separator", "source", "block", "entity", "storage"),
    "sprite": ("sprite", "atlas", "object"),  # 1.21.9 起
    "player": ("player", "hat", "object"),
}
_TYPES = {"translatable": "translate"}  # type 欄位的寫法與上面不同的
_NOT_STYLE = {"type", "extra"}.union(*_CONTENTS.values())
CONTENT_FIELDS = frozenset(_NOT_STYLE)
STYLE_FIELDS = frozenset({
    "color", "font", "bold", "italic", "underlined", "strikethrough", "obfuscated", "shadow_color", "insertion",
    "clickEvent", "hoverEvent", "click_event", "hover_event",
})  # fmt: skip


@dataclass(frozen=True)
class Segment:
    """展開後的一段內容，style 是已經套用繼承的完整樣式。"""

    kind: str
    content: dict
    style: dict

    @property
    def text(self) -> str:
        return self.content["text"] if self.kind == "text" else ""

    def component(self) -> str | dict:
        """轉回獨立的元件；沒有樣式的文字用純字串表示。"""
        if self.kind == "text" and not self.style:
            return self.text
        return {**self.content, **self.style}


def flatten(value, inherited: dict | None = None) -> Iterator[Segment]:
    """依遊戲的規則展開成一連串的 Segment，略過空文字。

    子元件繼承上層的樣式；清單的第一個元素是其餘元素的上層。
    """
    style = inherited or {}
    if isinstance(value, dict):
        style = {**style, **{key: item for key, item in value.items() if key not in _NOT_STYLE}}
        segment = _own_content(value, style)
        if segment.kind != "text" or segment.text:
            yield segment
        extra = value.get("extra", [])
        if not isinstance(extra, list):
            raise ComponentError("extra 不是清單")
        for child in extra:
            yield from flatten(child, style)
    elif isinstance(value, list):
        if not value:
            raise ComponentError("空的清單不是有效的文字元件")
        first, *rest = value
        yield from flatten(first, style)
        for child in rest:
            yield from flatten(child, {**style, **_root_style(first)})
    elif text := _plain_text(value):
        yield Segment("text", {"text": text}, style)


def _root_style(value) -> dict:
    """元件最上層的樣式，也就是附加在它後面的元件會繼承的部分。"""
    while isinstance(value, list) and value:
        value = value[0]
    if not isinstance(value, dict):
        return {}
    return {key: item for key, item in value.items() if key not in _NOT_STYLE}


def _own_content(value: dict, style: dict) -> Segment:
    kind = value.get("type")
    kind = _TYPES.get(kind, kind) if isinstance(kind, str) else None
    if kind == "object":
        kind = "player" if "player" in value else "sprite"
    if kind not in _CONTENTS:
        kind = next((name for name in _CONTENTS if name in value), None)
    if kind is None or kind not in value:
        raise ComponentError("元件沒有內容（缺少 text、translate 等欄位）")
    if kind == "text":
        return Segment("text", {"text": _plain_text(value["text"])}, style)
    fields = ("type", *_CONTENTS[kind])
    return Segment(kind, {key: value[key] for key in value if key in fields}, style)


def _plain_text(value) -> str:
    """純文字；JSON 的數字與布林值依遊戲的寬鬆規則視為文字。"""
    if isinstance(value, str):
        return value
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, Raw) and re.fullmatch(r"-?\d+(\.\d+)?([eE][+-]?\d+)?", value.text):
        return value.text
    raise ComponentError(f"不能當成文字：{value!r}")


def dumps(value) -> str:
    """寫成文字。字串都用雙引號，跳脫字元是兩種格式共通的，所以 JSON 與 SNBT 都適用。"""
    if isinstance(value, Raw):
        return value.text
    if isinstance(value, dict):
        return "{" + ",".join(f"{_quote(key)}:{dumps(item)}" for key, item in value.items()) + "}"
    if isinstance(value, list):
        return "[" + ",".join(map(dumps, value)) + "]"
    if isinstance(value, str):
        return _quote(value)
    if value is None or isinstance(value, bool):
        return json.dumps(value)
    raise TypeError(f"無法寫出 {type(value).__name__}")


def _quote(text: str) -> str:
    quoted = json.dumps(text, ensure_ascii=False)
    # 單獨的代理字元無法存成 UTF-8
    return re.sub(r"[\ud800-\udfff]", lambda match: f"\\u{ord(match[0]):04x}", quoted)
