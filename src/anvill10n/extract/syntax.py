"""各種原文片段的語法：解析成翻譯單位，再由譯文寫回原本的語法。

抽取與回填使用同一套程式，確保回填時看到的單位和抽取時相同。

分成兩層：open_value 處理已經解析成 Python 值的內容（世界存檔直接使用），parse 再加上
JSON 或 SNBT 的讀寫，處理文字檔裡的片段。
"""

import re
from collections.abc import Sequence
from dataclasses import replace
from typing import Protocol

from anvill10n.extract.content import COMPONENT, EMBEDDED, PLAIN, SIGN, STORED, find_texts
from anvill10n.textcomp import ComponentError, Message, Unit, dumps, json_codec, snbt_codec
from anvill10n.textcomp.model import TextFormat, flatten

COMMAND = "command"  # 指令的文字元件參數，語法依版本是 JSON 或 SNBT
CHAT = "chat"  # say、msg 等指令的訊息，可以夾帶選擇器
JSON = "json:component"  # JSON 檔裡的文字元件
JSON_STRING = "json:plain"  # JSON 檔裡的純字串

SIGN_LINES = 4

_SELECTOR = re.compile(r"@[praesn](?![A-Za-z0-9_])")


class Fragment(Protocol):
    def units(self) -> list[Unit]: ...

    def rebuild(self, markups: Sequence[str]): ...


def parse(syntax: str, source: str, text_format: TextFormat) -> Fragment:
    """解析原文片段；格式錯誤時丟出 ComponentError。

    syntax 是 COMMAND、CHAT，或「容器:形式」：容器是 json 或 snbt，形式見 content。
    """
    if syntax == CHAT:
        return _Chat(source)
    if syntax == COMMAND:
        container, form = text_format, COMPONENT
    else:
        container, form = syntax.split(":")
    return _Text(container, form, source, text_format)


def open_value(form: str, value, text_format: TextFormat) -> Fragment:
    """處理已解析的值；rebuild 回傳同樣形式的新值。"""
    if form == COMPONENT:
        return Message(value, text_format)
    if form == PLAIN:
        return Message(value, text_format, plain=True)
    if form == STORED:
        return _Stored(value, text_format)
    if form == SIGN:
        return _Sign(value, text_format)
    if form == EMBEDDED:
        return _Embedded(value, text_format)
    raise ValueError(f"未知的形式：{form}")


class _Text:
    """文字檔裡的片段。"""

    def __init__(self, container: str, form: str, source: str, text_format: TextFormat) -> None:
        codec = json_codec if container == "json" else snbt_codec
        self.content = open_value(form, codec.loads(source), text_format)
        self.legacy_snbt = container == "snbt" and text_format == "json"

    def units(self) -> list[Unit]:
        return self.content.units()

    def rebuild(self, markups: Sequence[str]) -> str:
        value = self.content.rebuild(markups)
        return _dump_legacy_snbt(value) if self.legacy_snbt else dumps(value)


def _dump_legacy_snbt(value) -> str:
    """1.21.4 以前的 SNBT：字串裡只能跳脫反斜線與引號。"""
    if isinstance(value, list):
        return "[" + ",".join(map(_dump_legacy_snbt, value)) + "]"
    if isinstance(value, dict):
        return "{" + ",".join(f"{_quote(key)}:{_dump_legacy_snbt(item)}" for key, item in value.items()) + "}"
    return _quote(value) if isinstance(value, str) else dumps(value)


def _quote(text: str) -> str:
    if re.search(r"[\r\n]", text):
        raise ComponentError("這個版本的指令字串不能換行")
    escaped = text.replace("\\", "\\\\")
    if '"' in text and "'" not in text:
        return f"'{escaped}'"
    return '"' + escaped.replace('"', '\\"') + '"'


# ---------------------------------------------------------------- 存在 NBT 裡的元件


def decode_stored(value, text_format: TextFormat):
    """NBT 裡的文字元件 → 解析後的元件。"""
    if text_format == "snbt":
        return value
    if not isinstance(value, str):
        raise ComponentError("這個版本的文字應該是內含 JSON 的字串")
    return json_codec.loads(value) if value else ""


def encode_stored(component, text_format: TextFormat):
    return component if text_format == "snbt" else dumps(component)


class _Stored:
    def __init__(self, value, text_format: TextFormat) -> None:
        self.text_format = text_format
        self.message = Message(decode_stored(value, text_format), text_format)

    def units(self) -> list[Unit]:
        return self.message.units()

    def rebuild(self, markups: Sequence[str]):
        return encode_stored(self.message.rebuild(markups), self.text_format)


class _Embedded:
    """包在字串裡的 SNBT，例如 "{display:{Name:'…'}}"；只替換其中的文字，其餘保留原文。"""

    def __init__(self, source, text_format: TextFormat) -> None:
        if not isinstance(source, str):
            raise ComponentError("這裡應該是內含 SNBT 的字串")
        self.source = source
        root = snbt_codec.loads_node(source)
        self.parts = []
        for found in find_texts(root.plain()):
            node = root.get(*found.path)
            text = source[node.start : node.end]
            self.parts.append((node, found.kind, _Text("snbt", found.form, text, text_format)))
        self.parts.sort(key=lambda part: part[0].start)

    def units(self) -> list[Unit]:
        return [
            replace(unit, kind=unit.kind or kind) for _, kind, fragment in self.parts for unit in fragment.units()
        ]

    def rebuild(self, markups: Sequence[str]) -> str:
        remaining, result, position = list(markups), [], 0
        for node, _, fragment in self.parts:
            count = len(fragment.units())
            result += [self.source[position : node.start], fragment.rebuild(remaining[:count])]
            remaining, position = remaining[count:], node.end
        if remaining:
            raise ValueError("譯文的數量過多")
        return "".join([*result, self.source[position:]])


class _Sign:
    """告示牌的一面：四行合成一則訊息，讓模型看到完整的句子，翻好再分行。

    點擊告示牌時，遊戲執行的是每一行「最外層」的點擊事件，就算那一行沒有文字也算，所以
    重建後每一行原有的點擊事件都要留在同一行的最外層。
    """

    def __init__(self, messages, text_format: TextFormat) -> None:
        if not isinstance(messages, list) or len(messages) > SIGN_LINES:
            raise ComponentError("告示牌的內容不是四行以內的清單")
        self.text_format = text_format
        self.messages = messages
        self.event = "clickEvent" if text_format == "json" else "click_event"
        self.lines = [decode_stored(message, text_format) for message in messages]
        segments = [list(flatten(line)) for line in self.lines]
        # 只有空白的行是用來排版或放點擊事件的，不送翻
        segments = [line if any(s.kind != "text" or s.text.strip() for s in line) else [] for line in segments]
        used = [index for index, line in enumerate(segments) if line]
        self.first, self.last = (used[0], used[-1]) if used else (0, -1)
        parts: list = [""]
        for index in range(self.first, self.last + 1):
            line = [segment.component() for segment in segments[index]]
            parts += line
            if index < self.last:
                _append_newline(parts)
        self.message = Message(parts, text_format)

    def units(self) -> list[Unit]:
        return self.message.units()

    def rebuild(self, markups: Sequence[str]) -> list:
        lines: list[list] = [[]]
        for segment in flatten(self.message.rebuild(markups)):
            if segment.kind != "text":
                lines[-1].append(segment.component())
                continue
            for index, text in enumerate(segment.text.split("\n")):
                if index:
                    lines.append([])
                if text:
                    lines[-1].append({"text": text, **segment.style} if segment.style else text)
        if len(lines) > SIGN_LINES:
            raise ComponentError(f"告示牌最多 {SIGN_LINES} 行")
        first = min(self.first, SIGN_LINES - len(lines))
        result = list(self.messages) + [encode_stored("", self.text_format)] * (SIGN_LINES - len(self.messages))
        for index in range(SIGN_LINES):
            inside = first <= index < first + len(lines)
            if not inside and not self.first <= index <= self.last:
                continue  # 原本就空白的行，原樣保留
            parts = lines[index - first] if inside else []
            line = parts[0] if len(parts) == 1 else ["", *parts] if parts else ""
            result[index] = encode_stored(self._with_event(index, line), self.text_format)
        while len(result) > max(len(self.messages), first + len(lines)):
            result.pop()
        return result

    def _with_event(self, index: int, line):
        root = self.lines[index] if index < len(self.lines) else ""
        while isinstance(root, list) and root:
            root = root[0]
        event = root.get(self.event) if isinstance(root, dict) else None
        if event is None or (isinstance(line, dict) and line.get(self.event) == event):
            return line
        return {"text": "", self.event: event, **({"extra": [line]} if line else {})}


def _append_newline(parts: list) -> None:
    """換行併入前一段文字，避免多出只有換行的標記。"""
    if len(parts) > 1 and isinstance(parts[-1], str):
        parts[-1] += "\n"
    elif isinstance(parts[-1], dict) and isinstance(parts[-1].get("text"), str):
        parts[-1] = {**parts[-1], "text": parts[-1]["text"] + "\n"}
    else:
        parts.append("\n")


# ---------------------------------------------------------------- 聊天訊息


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
