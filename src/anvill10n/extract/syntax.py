"""各種原文片段的語法：解析成翻譯單位，再由譯文寫回原本的語法。

抽取與回填使用同一套程式，確保回填時看到的單位和抽取時相同。

分成兩層：open_value 處理已經解析成 Python 值的內容（世界存檔直接使用），parse 再加上
JSON 或 SNBT 的讀寫，處理文字檔裡的片段。
"""

import re
from collections.abc import Iterable, Sequence
from typing import Protocol

from anvill10n.extract.content import COMPONENT, EMBEDDED, OBJECT, PLAIN, RUN, SIGN, STORED, Found, find_in_registry, find_texts
from anvill10n.textcomp import CommandReader, ComponentError, Message, Unit, dumps, json_codec, snbt_codec
from anvill10n.textcomp.markup import CLICK_EVENTS, clicked_content, read_event
from anvill10n.textcomp.model import TextFormat, flatten

COMMAND = "command"  # 指令的文字元件參數，語法依版本是 JSON 或 SNBT
CHAT = "chat"  # say、msg 等指令的訊息，可以夾帶選擇器
JSON = "json:component"  # JSON 檔裡的文字元件
JSON_STRING = "json:plain"  # JSON 檔裡的純字串
LINE = "line"  # 純文字檔的一行，例如 splashes.txt

SIGN_LINES = 4

_SELECTOR = re.compile(r"@[praesn](?![A-Za-z0-9_])")
_PLAYER_NAME = "PLAYERNAME"  # end.txt 裡代表玩家名稱的字樣，遊戲會換掉


class Fragment(Protocol):
    def units(self) -> list[Unit]: ...

    def rebuild(self, markups: Sequence[str]): ...


def parse(
    syntax: str, source: str, text_format: TextFormat, commands: CommandReader | None = None
) -> Fragment:
    """解析原文片段；格式錯誤時丟出 ComponentError。

    syntax 是 COMMAND、CHAT、LINE，或「容器:形式」：容器是 json 或 snbt，形式見 content。commands
    用來讀取點擊文字後執行的指令等內容。
    """
    if syntax == CHAT:
        return _Chat(source)
    if syntax == LINE:
        return _Line(source)
    if syntax == COMMAND:
        container, form = text_format, COMPONENT
    else:
        container, form = syntax.split(":")
    return _Text(container, form, source, text_format, commands)


def open_value(form: str, value, text_format: TextFormat, commands: CommandReader | None = None) -> Fragment:
    """處理已解析的值；rebuild 回傳同樣形式的新值。"""
    if form == COMPONENT:
        return Message(value, text_format, commands=commands)
    if form == OBJECT:
        return Message(value, text_format, commands=commands, keep_object=True)
    if form == PLAIN:
        return Message(value, text_format, plain=True)
    if form == STORED:
        return _Stored(value, text_format, commands)
    if form == SIGN:
        return _Sign(value, text_format, commands)
    if form == EMBEDDED:
        return _Embedded(value, text_format, commands)
    if form == RUN:
        return _Run(value, commands)
    raise ValueError(f"未知的形式：{form}")


def dialog_texts(dialog: dict, text_format: TextFormat, commands: CommandReader) -> "_Parts | None":
    """直接寫在點擊事件裡的對話框；沒有文字時回傳 None。"""
    return _parts(dialog, find_in_registry("dialog", dialog), text_format, commands)


def hover_item_texts(item, text_format: TextFormat, commands: CommandReader) -> "_Parts | None":
    """滑鼠提示裡的物品：名稱與說明。

    1.20.4 以前是包著 SNBT 的字串，可能再包一層 {"text": …}；1.20.5 起是物品的元件。
    """
    if isinstance(item, str):
        found = [Found("item_name", (), EMBEDDED)] if item.lstrip().startswith("{") else []
    elif isinstance(item, dict) and isinstance(item.get("text"), str):
        found = [Found("item_name", ("text",), EMBEDDED)] if item["text"].lstrip().startswith("{") else []
    elif isinstance(item, dict):
        found = list(find_texts({"id": item.get("id"), "components": item.get("components")}))
        if isinstance(item.get("tag"), str):
            found.append(Found("item_name", ("tag",), EMBEDDED))
    else:
        return None
    parts = _parts(item, found, text_format, commands)
    if parts:
        parts.hover = True
    return parts


class _Text:
    """文字檔裡的片段。"""

    def __init__(
        self, container: str, form: str, source: str, text_format: TextFormat, commands: CommandReader | None
    ) -> None:
        codec = json_codec if container == "json" else snbt_codec
        self.content = open_value(form, codec.loads(source), text_format, commands)
        self.legacy_snbt = container == "snbt" and text_format == "json"

    def units(self) -> list[Unit]:
        return self.content.units()

    def rebuild(self, markups: Sequence[str]) -> str:
        value = self.content.rebuild(markups)
        return _dump_legacy_snbt(same_type_lists(value)) if self.legacy_snbt else dumps(value)


def _dump_legacy_snbt(value) -> str:
    """1.21.4 以前的 SNBT：字串裡只能跳脫反斜線與引號。"""
    if isinstance(value, list):
        return "[" + ",".join(map(_dump_legacy_snbt, value)) + "]"
    if isinstance(value, dict):
        return "{" + ",".join(f"{_quote(key)}:{_dump_legacy_snbt(item)}" for key, item in value.items()) + "}"
    return _quote(value) if isinstance(value, str) else dumps(value)


def same_type_lists(value):
    """1.21.4 以前，NBT 清單的元素必須是同一類型；重組後混有字串與元件的清單，字串改寫成元件。"""
    if isinstance(value, dict):
        return {key: same_type_lists(child) for key, child in value.items()}
    if not isinstance(value, list):
        return value
    items = [same_type_lists(child) for child in value]
    if len({type(item) for item in items}) <= 1 or not all(isinstance(item, (str, dict, list)) for item in items):
        return items
    if any(isinstance(item, list) for item in items):
        return [item if isinstance(item, list) else [item] for item in items]
    return [{"text": item} if isinstance(item, str) else item for item in items]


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
    def __init__(self, value, text_format: TextFormat, commands: CommandReader | None) -> None:
        self.text_format = text_format
        self.message = Message(decode_stored(value, text_format), text_format, commands=commands)

    def units(self) -> list[Unit]:
        return self.message.units()

    def rebuild(self, markups: Sequence[str]):
        return encode_stored(self.message.rebuild(markups), self.text_format)


class _Embedded:
    """包在字串裡的 SNBT，例如 "{display:{Name:'…'}}"；只替換其中的文字，其餘保留原文。"""

    def __init__(self, source, text_format: TextFormat, commands: CommandReader | None) -> None:
        if not isinstance(source, str):
            raise ComponentError("這裡應該是內含 SNBT 的字串")
        self.source = source
        root = snbt_codec.loads_node(source)
        self.parts = []
        for found in find_texts(root.plain()):
            node = root.get(*found.path)
            text = source[node.start : node.end]
            self.parts.append((node, found.kind, _Text("snbt", found.form, text, text_format, commands)))
        self.parts.sort(key=lambda part: part[0].start)

    def units(self) -> list[Unit]:
        return [
            unit.inside(kind) for _, kind, fragment in self.parts for unit in fragment.units()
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


class _Parts:
    """一個值裡面的多處文字，例如對話框的標題與按鈕。"""

    def __init__(self, value, parts: list[tuple[tuple, str, Fragment]]) -> None:
        self.value = value
        self.parts = parts
        self.hover = False

    def units(self) -> list[Unit]:
        return [
            unit.inside(kind, hover=self.hover)
            for _, kind, fragment in self.parts for unit in fragment.units()
        ]  # fmt: skip

    def rebuild(self, markups: Sequence[str]):
        remaining, result = list(markups), self.value
        for path, _, fragment in self.parts:
            count = len(fragment.units())
            result = _replaced(result, path, fragment.rebuild(remaining[:count]))
            remaining = remaining[count:]
        if remaining:
            raise ValueError("譯文的數量過多")
        return result


def _parts(value, found: Iterable[Found], text_format: TextFormat, commands: CommandReader) -> _Parts | None:
    parts = []
    for item in found:
        if not item.form:
            continue
        inner = value
        for key in item.path:
            inner = inner[key]
        try:
            parts.append((item.path, item.kind, open_value(item.form, inner, text_format, commands)))
        except ComponentError:
            continue  # 這一處讀不懂，其他的照常處理
    result = _Parts(value, parts)
    return result if any(unit.text.strip() for unit in result.units()) else None


def _replaced(value, path: tuple, new):
    if not path:
        return new
    copy = value.copy()
    copy[path[0]] = _replaced(value[path[0]], path[1:], new)
    return copy


class _Run:
    """字串裡的一條指令，例如 setblock 放下的命令方塊。"""

    def __init__(self, command, commands: CommandReader | None) -> None:
        if not isinstance(command, str) or commands is None:
            raise ComponentError("這裡應該是指令")
        self.command = command
        self.content = commands.texts(command)

    def units(self) -> list[Unit]:
        return self.content.units() if self.content else []

    def rebuild(self, markups: Sequence[str]) -> str:
        return self.content.rebuild(markups) if self.content else self.command


class _Sign:
    """告示牌的一面：四行合成一則訊息，讓模型看到完整的句子，翻好再分行。

    點擊告示牌時，遊戲執行的是每一行「最外層」的點擊事件，就算那一行沒有文字也算。所以點擊
    事件和文字分開處理：文字重新分行後，每一行原有的事件仍留在同一行。事件的指令裡如果有
    文字（例如 /tellraw 顯示的對話）也要翻譯。
    """

    def __init__(self, messages, text_format: TextFormat, commands: CommandReader | None) -> None:
        if not isinstance(messages, list) or len(messages) > SIGN_LINES:
            raise ComponentError("告示牌的內容不是四行以內的清單")
        self.text_format = text_format
        self.messages = messages
        self.event = CLICK_EVENTS[text_format]
        self.events: list[dict | None] = []
        self.clicked: list[tuple[int, str, Fragment]] = []  # （行, 欄位, 指令或對話框裡的文字）
        segments = []
        for index, message in enumerate(messages):
            line, event = self._take_event(decode_stored(message, text_format))
            self.events.append(event)
            segments.append(list(flatten(line)))
            if clicked := clicked_content({self.event: event}, text_format):
                kind, (_, name) = clicked
                if texts := read_event(kind, event[name], text_format, commands):
                    self.clicked.append((index, name, texts))
        # 只有空白的行是用來排版或放點擊事件的，不送翻
        segments = [line if any(s.kind != "text" or s.text.strip() for s in line) else [] for line in segments]
        used = [index for index, line in enumerate(segments) if line]
        self.first, self.last = (used[0], used[-1]) if used else (0, -1)
        parts: list = [""]
        for index in range(self.first, self.last + 1):
            parts += [segment.component() for segment in segments[index]]
            if index < self.last:
                _append_newline(parts)
        self.message = Message(parts, text_format)

    def _take_event(self, line) -> tuple[object, dict | None]:
        """把最外層的點擊事件拿出來。"""
        if isinstance(line, list) and line:
            first, event = self._take_event(line[0])
            return [first, *line[1:]], event
        if isinstance(line, dict) and isinstance(line.get(self.event), dict):
            return {key: value for key, value in line.items() if key != self.event}, line[self.event]
        return line, None

    def units(self) -> list[Unit]:
        return self.message.units() + [unit for _, _, texts in self.clicked for unit in texts.units()]

    def rebuild(self, markups: Sequence[str]) -> list:
        count = len(self.message.units())
        own, rest = markups[:count], list(markups[count:])
        events, changed = list(self.events), set()
        for index, field, texts in self.clicked:
            size = len(texts.units())
            events[index] = {**events[index], field: texts.rebuild(rest[:size])}
            changed.add(index)
            rest = rest[size:]
        if rest:
            raise ValueError("譯文的數量過多")

        lines = self._split(own)
        first = min(self.first, SIGN_LINES - len(lines))
        shown = range(first, first + len(lines)) if self.last >= self.first else range(0)
        result = list(self.messages)
        for index in range(max(len(result), shown.stop)):
            if index >= len(result):
                result.append(encode_stored("", self.text_format))
            original = index in range(self.first, self.last + 1)
            if index not in shown and not original and index not in changed:
                continue  # 沒有要改的行，原樣保留
            if index in shown:
                parts = lines[index - first]
                line = parts[0] if len(parts) == 1 else ["", *parts] if parts else ""
            else:
                line = "" if original else self._take_event(decode_stored(result[index], self.text_format))[0]
            event = events[index] if index < len(events) else None
            result[index] = encode_stored(self._with_event(line, event), self.text_format)
        return result

    def _split(self, markups: Sequence[str]) -> list[list]:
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
        return lines

    def _with_event(self, line, event: dict | None):
        if event is None:
            return line
        if isinstance(line, dict):
            return {**line, self.event: event}
        if isinstance(line, str):
            return {"text": line, self.event: event}
        return {"text": "", self.event: event, "extra": [line]}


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
        self.continues = source.rstrip().endswith("\\")
        self.message = Message(["", *_split_selectors(source)], "json")

    def units(self) -> list[Unit]:
        return self.message.units()

    def rebuild(self, markups: Sequence[str]) -> str:
        segments = flatten(self.message.rebuild(markups))
        result = "".join(segment.content.get("selector", segment.text) for segment in segments)
        if re.search(r"[\r\n]", result):
            raise ComponentError("這個指令的訊息不能換行")
        if result.rstrip().endswith("\\") and not self.continues:
            raise ComponentError("訊息結尾的反斜線會把下一行指令接進來")
        if _selectors(result) != self.selectors:
            raise ComponentError("譯文多出或少了選擇器")
        return result


class _Line:
    """純文字檔的一行；end.txt 裡的 PLAYERNAME 由遊戲換成玩家的名稱，要原樣保留。"""

    def __init__(self, source: str) -> None:
        parts: list = [""]
        for index, text in enumerate(source.split(_PLAYER_NAME)):
            parts += [{"selector": _PLAYER_NAME}, text] if index else [text]
        self.message = Message(parts, "json")

    def units(self) -> list[Unit]:
        return self.message.units()

    def rebuild(self, markups: Sequence[str]) -> str:
        segments = flatten(self.message.rebuild(markups))
        result = "".join(segment.content.get("selector", segment.text) for segment in segments)
        if re.search(r"[\r\n]", result):
            raise ComponentError("這一行不能換行")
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
