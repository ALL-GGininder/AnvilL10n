"""各種原文片段的語法：解析成翻譯單位，再由譯文寫回原本的語法。

抽取與回填使用同一套程式，確保回填時看到的單位和抽取時相同。
"""

import json
import re
from collections.abc import Sequence
from typing import Protocol

from anvill10n.textcomp import ComponentError, Message, Unit, dumps, json_codec
from anvill10n.textcomp.model import TextFormat, flatten

COMMAND = "command"  # 指令裡的文字元件，語法依版本是 JSON 或 SNBT
JSON = "json"  # JSON 檔裡的文字元件
JSON_STRING = "json_string"  # JSON 檔裡的純字串
CHAT = "chat"  # say、msg 等指令的訊息，可以夾帶選擇器

_SELECTOR = re.compile(r"@[praesn](?![A-Za-z0-9_])")


class Fragment(Protocol):
    def units(self) -> list[Unit]: ...

    def rebuild(self, markups: Sequence[str]) -> str: ...


def parse(syntax: str, source: str, text_format: TextFormat) -> Fragment:
    """解析原文片段；格式錯誤時丟出 ComponentError。"""
    if syntax == COMMAND:
        return _Component(Message.loads(source, text_format))
    if syntax == JSON:
        return _Component(Message(json_codec.loads(source), text_format))
    if syntax == JSON_STRING:
        return _Component(Message(_json_string(source), text_format, plain=True))
    if syntax == CHAT:
        return _Chat(source)
    raise ValueError(f"未知的語法：{syntax}")


def _json_string(source: str) -> str:
    try:
        return json.loads(source, strict=False)
    except json.JSONDecodeError as error:
        raise ComponentError(f"JSON 字串格式錯誤：{error}") from error


class _Component:
    def __init__(self, message: Message) -> None:
        self.message = message

    def units(self) -> list[Unit]:
        return self.message.units()

    def rebuild(self, markups: Sequence[str]) -> str:
        return dumps(self.message.rebuild(markups))


class _Chat:
    def __init__(self, source: str) -> None:
        self.selectors = _selectors(source)
        self.message = Message(["", *_split_selectors(source)], "json")

    def units(self) -> list[Unit]:
        return self.message.units()

    def rebuild(self, markups: Sequence[str]) -> str:
        segments = flatten(self.message.rebuild(markups))
        result = "".join(segment.content.get("selector", segment.text) for segment in segments)
        if re.search(r"[\r\n]", result):
            raise ComponentError("這個指令的訊息不能換行")
        if _selectors(result) != self.selectors:
            raise ComponentError("譯文多出或少了選擇器")
        return result


def _selectors(text: str) -> list[str]:
    return sorted(part["selector"] for part in _split_selectors(text) if isinstance(part, dict))


def _split_selectors(text: str) -> list:
    parts, start, position = [], 0, 0
    while match := _SELECTOR.search(text, position):
        position = _end_of_options(text, match.end())
        if match.start() > start:
            parts.append(text[start : match.start()])
        parts.append({"selector": text[match.start() : position]})
        start = position
    if start < len(text):
        parts.append(text[start:])
    return parts


def _end_of_options(text: str, position: int) -> int:
    """選擇器後面 [...] 的結尾；括號不成對時視為沒有條件。"""
    if text[position : position + 1] != "[":
        return position
    depth, quote, index = 0, "", position
    while index < len(text):
        character = text[index]
        if quote:
            if character == "\\":
                index += 1
            elif character == quote:
                quote = ""
        elif character in "\"'":
            quote = character
        elif character in "[{":
            depth += 1
        elif character in "]}":
            depth -= 1
            if depth == 0:
                return index + 1
        index += 1
    return position
