"""文字元件與標記文字的互相轉換。

標記文字是給翻譯模型看的形式：

    Click <1>here</1> to help <2/>.

- 沒有標記的部分使用整則訊息最主要的樣式。
- <1>…</1> 是樣式不同的文字。
- <2/> 是不能翻譯的內容：玩家名稱、分數、圖示字元、自訂字型的文字等。

譯文可以調整標記的順序，但每個標記都要保留一次。顏色、點擊效果等資料不會交給模型，由
Message.rebuild 依標記放回去。原文裡剛好長得像標記的文字，前面會加上反斜線。
"""

import re
from collections.abc import Callable, Iterable, Iterator, Sequence
from dataclasses import dataclass, replace
from typing import Protocol

from anvill10n.textcomp import json_codec, snbt_codec
from anvill10n.textcomp.model import ComponentError, Segment, TextFormat, dumps, flatten

_TAG = r"<(/?)([0-9]+)(/?)>"
_TAG_LIKE = re.compile(r"(\\*)(</?[0-9]+/?>)")
_TOKEN = re.compile(rf"(\\*){_TAG}")
_PRIVATE_USE = re.compile("([\ue000-\uf8ff\U000f0000-\U000ffffd\U00100000-\U0010fffd]+)")
# 這些字型有完整的中文字，可以翻譯
_READABLE_FONTS = {"default", "minecraft:default", "uniform", "minecraft:uniform"}

_EVENTS = {"json": "hoverEvent", "snbt": "hover_event"}
CLICK_EVENTS = {"json": "clickEvent", "snbt": "click_event"}


class MarkupError(ValueError):
    """譯文的標記與原文不符。"""


@dataclass(frozen=True)
class Unit:
    """一個要翻譯的單位。kind 是空字串時代表訊息本身，其餘是附屬在裡面的文字。"""

    kind: str
    markup: str
    text: str  # 玩家看到的文字；不能翻譯的部分以 {類型} 表示
    fonts: tuple[tuple[str, str], ...] = ()  # 使用自訂字型而沒有送翻的部分：（字型, 文字）


@dataclass(frozen=True)
class _Run:
    segment: Segment
    tag: int | None  # None 代表不加標記
    label: str = ""  # 有值時是不能翻譯的內容


class Texts(Protocol):
    """裡面有文字要翻譯的東西。"""

    def units(self) -> list[Unit]: ...

    def rebuild(self, markups: Sequence[str]): ...


# 讀取點擊後執行的指令；沒有文字時回傳 None
CommandReader = Callable[[str], Texts | None]


class Message:
    """一則文字訊息。units() 列出要翻譯的文字，rebuild() 用譯文組回元件。"""

    def __init__(
        self,
        value,
        text_format: TextFormat,
        *,
        plain: bool = False,
        commands: CommandReader | None = None,
    ) -> None:
        """value 是解析後的元件。

        text_format 決定事件欄位的名稱（hoverEvent 或 hover_event），依地圖版本而定，與 value
        原本存成 JSON 或 SNBT 無關。plain 表示這裡只能放純字串，例如語言檔的內容。commands 用來
        讀取點擊後執行的指令，沒有提供時不處理。
        """
        if plain and not isinstance(value, str):
            raise ComponentError("這裡只能是純字串")
        try:
            segments = list(flatten(value))
            self._runs = _tagged([(segment, "") for segment in segments] if plain else _split(segments))
            self._nested = [] if plain else list(_Nested.find(self._runs, text_format, commands))
        except RecursionError as error:
            raise ComponentError("文字元件巢狀太深") from error
        self._base = next((run.segment.style for run in self._runs if run.tag is None), {})

    @classmethod
    def loads(cls, text: str, text_format: TextFormat, commands: CommandReader | None = None) -> "Message":
        """解析指令中的元件，語法與欄位名稱都依 text_format。"""
        codec = json_codec if text_format == "json" else snbt_codec
        return cls(codec.loads(text), text_format, commands=commands)

    def units(self) -> list[Unit]:
        """訊息本身，接著是滑鼠提示等附屬的文字。"""
        fonts = tuple((str(r.segment.style["font"]), r.segment.text) for r in self._runs if r.label == "font")
        units = [Unit("", self._markup(), self._text(), fonts)]
        for nested in self._nested:
            [own, *deeper] = nested.message.units()
            units += [replace(own, kind=own.kind or nested.kind), *deeper]
        return units

    def rebuild(self, markups: Sequence[str]):
        """用譯文重建元件；markups 的順序與數量要和 units() 相同。"""
        own, *remaining = markups or [None]
        counts = [len(nested.message.units()) for nested in self._nested]
        if own is None or len(remaining) != sum(counts):
            raise ValueError(f"譯文的數量不對：需要 {1 + sum(counts)} 個，得到 {len(markups)} 個")
        segments = self._parse(own)
        translated = []
        for nested, count in zip(self._nested, counts):
            translated.append((nested, nested.message.rebuild(remaining[:count])))
            remaining = remaining[count:]
        parts = [_translate_nested(segment, translated).component() for segment in segments]
        if len(parts) == 1:
            return parts[0]
        return ["", *parts] if parts else ""

    def _markup(self) -> str:
        parts = []
        for index, run in enumerate(self._runs):
            if run.label:
                parts.append(f"<{run.tag}/>")
                continue
            tagged_next = run.tag is not None or index + 1 < len(self._runs)
            text = _escape(run.segment.text, before_tag=tagged_next)
            parts.append(text if run.tag is None else f"<{run.tag}>{text}</{run.tag}>")
        return "".join(parts)

    def _text(self) -> str:
        return "".join(f"{{{run.label}}}" if run.label else run.segment.text for run in self._runs)

    def _parse(self, markup: str) -> list[Segment]:
        """把譯文拆成 Segment，並檢查標記。"""
        runs = {run.tag: run for run in self._runs if run.tag is not None}
        tags = Tags(
            frozenset(tag for tag, run in runs.items() if not run.label),
            frozenset(tag for tag, run in runs.items() if run.label),
        )
        segments = []
        for piece in split_markup(markup, tags):
            if piece.single:
                segments.append(runs[piece.tag].segment)
            else:
                style = self._base if piece.tag is None else runs[piece.tag].segment.style
                segments.append(Segment("text", {"text": piece.text}, style))
        return segments


# ---------------------------------------------------------------- 讀取標記


@dataclass(frozen=True)
class Tags:
    """一則標記文字中應該出現的標記。"""

    pairs: frozenset[int]  # <1>…</1>
    singles: frozenset[int]  # <2/>


@dataclass(frozen=True)
class Piece:
    """標記文字的一段：一個 <2/>，或在 tag（None 代表不在標記內）裡的文字。"""

    tag: int | None
    text: str = ""
    single: bool = False


def tags_of(markup: str) -> Tags:
    """原文的標記；只能用在程式產生的標記文字。"""
    pairs, singles = set(), set()
    for match in _TOKEN.finditer(markup):
        slashes, closing, number, single = match.groups()
        if len(slashes) % 2 == 0 and not closing:
            (singles if single else pairs).add(int(number))
    return Tags(frozenset(pairs), frozenset(singles))


def split_markup(markup: str, tags: Tags) -> list[Piece]:
    """拆開標記文字；標記有缺少、重複、交錯或多餘時丟出 MarkupError。"""
    pieces: list[Piece] = []
    waiting = tags.pairs | tags.singles
    filled: set[int] = set()
    opened: list[int] = []
    text = ""
    end = 0

    def flush() -> None:
        nonlocal text
        if text:
            pieces.append(Piece(opened[-1] if opened else None, text))
            filled.update(opened[-1:])
        text = ""

    for match in _TOKEN.finditer(markup):
        slashes, closing, number, single = match.groups()
        text += markup[end : match.start()] + "\\" * (len(slashes) // 2)
        end = match.end()
        if len(slashes) % 2:
            text += match[0][len(slashes) :]
            continue
        flush()
        tag = int(number) if len(number) < 10 else -1
        if closing:
            if single or not opened or opened[-1] != tag:
                raise MarkupError(f"標記 {match[0]} 沒有對應的開頭")
            if tag not in filled:
                raise MarkupError(f"標記 <{tag}> 裡面沒有文字")
            opened.pop()
            continue
        if tag not in tags.pairs | tags.singles:
            raise MarkupError(f"原文沒有標記 {match[0][:20]}")
        if tag not in waiting:
            raise MarkupError(f"標記 <{tag}> 重複")
        if bool(single) != (tag in tags.singles):
            raise MarkupError(f"標記 {match[0]} 的形式與原文不同")
        waiting -= {tag}
        if single:
            pieces.append(Piece(tag, single=True))
        else:
            opened.append(tag)
    text += markup[end:]
    flush()
    if opened:
        raise MarkupError(f"標記 <{opened[-1]}> 沒有結束")
    if waiting:
        raise MarkupError(f"缺少標記 <{min(waiting)}>")
    return pieces


def visible_text(markup: str) -> str:
    """去掉標記後的文字。"""
    return "".join(piece.text for piece in split_markup(markup, tags_of(markup)))


# ---------------------------------------------------------------- 附屬的文字


@dataclass(frozen=True)
class _Nested:
    """訊息裡另外顯示的文字。相同位置的相同內容只算一個，翻譯後全部替換。"""

    kind: str
    message: Texts
    owner: str  # "style" 或 "content"
    path: tuple  # 從 owner 到這個值的位置
    original: str

    @classmethod
    def find(
        cls, runs: list[_Run], text_format: TextFormat, commands: CommandReader | None
    ) -> Iterator["_Nested"]:
        seen = set()
        for run in runs:
            for kind, owner, path in _nested_paths(run.segment, text_format):
                value = _get(getattr(run.segment, owner), path)
                key = (owner, path, dumps(value))
                if key in seen:
                    continue
                seen.add(key)
                if kind != "command":
                    yield cls(kind, Message(value, text_format, plain=kind == "fallback", commands=commands), *key)
                elif commands and (texts := commands(value)):
                    yield cls(kind, texts, *key)

    def matches(self, segment: Segment) -> bool:
        fields = getattr(segment, self.owner)
        return _has(fields, self.path) and dumps(_get(fields, self.path)) == self.original


def _translate_nested(segment: Segment, translated: list[tuple[_Nested, object]]) -> Segment:
    result = segment
    for nested, value in translated:
        if nested.matches(segment):  # 和原文比對，不能和已經替換過的內容比對
            fields = _set(getattr(result, nested.owner), nested.path, value)
            result = replace(result, **{nested.owner: fields})
    return result


def _nested_paths(segment: Segment, text_format: TextFormat) -> Iterator[tuple[str, str, tuple]]:
    content = segment.content
    if segment.kind == "translate":
        if isinstance(content.get("fallback"), str):
            yield "fallback", "content", ("fallback",)
        arguments = content.get("with")
        if isinstance(arguments, list):
            for index, argument in enumerate(arguments):
                if isinstance(argument, (str, dict, list)):
                    yield "argument", "content", ("with", index)
    if isinstance(content.get("separator"), (str, dict, list)):
        yield "separator", "content", ("separator",)

    if path := clicked_command(segment.style, text_format):
        yield "command", "style", path

    event = _EVENTS[text_format]
    hover = segment.style.get(event)
    if not isinstance(hover, dict):
        return
    field = next((name for name in ("contents", "value") if name in hover), None)
    if hover.get("action") == "show_text" and field:
        yield "hover", "style", (event, field)
    elif hover.get("action") == "show_entity":
        path = (event, "contents", "name") if isinstance(hover.get("contents"), dict) else (event, "name")
        if _has(segment.style, path):
            yield "hover", "style", path


def clicked_command(style: dict, text_format: TextFormat) -> tuple | None:
    """點擊後執行的指令在樣式中的位置；沒有時回傳 None。"""
    event = CLICK_EVENTS[text_format]
    click = style.get(event)
    if not isinstance(click, dict) or click.get("action") != "run_command":
        return None
    field = "command" if "command" in click else "value"
    return (event, field) if isinstance(click.get(field), str) else None


def _has(fields: dict, path: tuple) -> bool:
    try:
        _get(fields, path)
    except (KeyError, IndexError, TypeError):
        return False
    return True


def _get(fields, path: tuple):
    for key in path:
        fields = fields[key]
    return fields


def _set(fields, path: tuple, value):
    """回傳替換後的複本，不修改原本的資料。"""
    if not path:
        return value
    key, *rest = path
    copy = fields.copy()
    copy[key] = _set(fields[key], tuple(rest), value)
    return copy


# ---------------------------------------------------------------- 分段與編號


def _split(segments: list[Segment]) -> Iterator[tuple[Segment, str]]:
    """標出不能翻譯的部分：非文字內容、自訂字型、私用區的圖示字元。"""
    for segment in segments:
        if segment.kind != "text":
            yield segment, segment.kind
        elif segment.style.get("font", "default") not in _READABLE_FONTS:
            yield segment, "font"
        elif "§" in segment.text:
            # § 格式碼的效果只到這段文字結束，拆開會改變後半段的樣式
            yield segment, ""
        else:
            for index, text in enumerate(_PRIVATE_USE.split(segment.text)):
                if text:
                    yield Segment("text", {"text": text}, segment.style), "icon" if index % 2 else ""


def _tagged(pieces: Iterable[tuple[Segment, str]]) -> list[_Run]:
    """合併樣式相同的相鄰文字，選出主要樣式，並替其餘部分編號。"""
    merged: list[tuple[Segment, str]] = []
    for segment, label in pieces:
        if merged and not label and not merged[-1][1]:
            previous = merged[-1][0]
            if previous.style == segment.style and "§" not in previous.text:
                merged[-1] = Segment("text", {"text": previous.text + segment.text}, segment.style), ""
                continue
        merged.append((segment, label))

    readable = [segment for segment, label in merged if not label]
    base = max(  # 字數最多的樣式；同分時取先出現的
        (segment.style for segment in readable),
        key=lambda style: sum(len(segment.text) for segment in readable if segment.style == style),
        default=None,
    )

    runs: list[_Run] = []
    number = 0
    for index, (segment, label) in enumerate(merged):
        following = merged[index + 1] if index + 1 < len(merged) else None
        # 兩段主要樣式的文字相鄰，代表前一段有 § 不能合併，要用標記隔開
        separate = following is not None and not following[1] and following[0].style == segment.style
        if label or segment.style != base or separate:
            number += 1
            runs.append(_Run(segment, number, label))
        else:
            runs.append(_Run(segment, None))
    return runs


def _escape(text: str, *, before_tag: bool) -> str:
    text = _TAG_LIKE.sub(lambda match: match[1] * 2 + "\\" + match[2], text)
    if before_tag:
        text = re.sub(r"\\+\Z", lambda match: match[0] * 2, text)
    return text
