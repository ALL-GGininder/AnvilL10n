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
from collections.abc import Iterable, Iterator, Sequence
from dataclasses import dataclass, replace

from anvill10n.textcomp import json_codec, snbt_codec
from anvill10n.textcomp.model import ComponentError, Segment, TextFormat, dumps, flatten

_TAG = r"<(/?)([0-9]+)(/?)>"
_TAG_LIKE = re.compile(r"(\\*)(</?[0-9]+/?>)")
_TOKEN = re.compile(rf"(\\*){_TAG}")
_PRIVATE_USE = re.compile("([\ue000-\uf8ff\U000f0000-\U000ffffd\U00100000-\U0010fffd]+)")
# 這些字型有完整的中文字，可以翻譯
_READABLE_FONTS = {"default", "minecraft:default", "uniform", "minecraft:uniform"}

_EVENTS = {"json": "hoverEvent", "snbt": "hover_event"}


class MarkupError(ValueError):
    """譯文的標記與原文不符。"""


@dataclass(frozen=True)
class Unit:
    """一個要翻譯的單位。kind 是空字串時代表訊息本身，其餘是附屬在裡面的文字。"""

    kind: str
    markup: str
    text: str  # 玩家看到的文字；不能翻譯的部分以 {類型} 表示


@dataclass(frozen=True)
class _Run:
    segment: Segment
    tag: int | None  # None 代表不加標記
    label: str = ""  # 有值時是不能翻譯的內容


class Message:
    """一則文字訊息。units() 列出要翻譯的文字，rebuild() 用譯文組回元件。"""

    def __init__(self, value, text_format: TextFormat, *, plain: bool = False) -> None:
        """value 是解析後的元件。

        text_format 決定事件欄位的名稱（hoverEvent 或 hover_event），依地圖版本而定，與 value
        原本存成 JSON 或 SNBT 無關。plain 表示這裡只能放純字串，例如語言檔的內容。
        """
        if plain and not isinstance(value, str):
            raise ComponentError("這裡只能是純字串")
        try:
            segments = list(flatten(value))
            self._runs = _tagged([(segment, "") for segment in segments] if plain else _split(segments))
            self._nested = [] if plain else list(_Nested.find(self._runs, text_format))
        except RecursionError as error:
            raise ComponentError("文字元件巢狀太深") from error
        self._base = next((run.segment.style for run in self._runs if run.tag is None), {})

    @classmethod
    def loads(cls, text: str, text_format: TextFormat) -> "Message":
        """解析指令中的元件，語法與欄位名稱都依 text_format。"""
        codec = json_codec if text_format == "json" else snbt_codec
        return cls(codec.loads(text), text_format)

    def units(self) -> list[Unit]:
        """訊息本身，接著是滑鼠提示等附屬的文字。"""
        units = [Unit("", self._markup(), self._text())]
        for nested in self._nested:
            [own, *deeper] = nested.message.units()
            units += [Unit(nested.kind, own.markup, own.text), *deeper]
        return units

    def rebuild(self, markups: Sequence[str]):
        """用譯文重建元件；markups 的順序與數量要和 units() 相同。"""
        remaining = iter(markups)
        try:
            value = self._rebuild(remaining)
        except StopIteration:
            raise ValueError("譯文的數量不足") from None
        if next(remaining, None) is not None:
            raise ValueError("譯文的數量過多")
        return value

    def _rebuild(self, markups: Iterator[str]):
        segments = self._parse(next(markups))
        translated = [(nested, nested.message._rebuild(markups)) for nested in self._nested]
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
        segments: list[Segment] = []
        waiting = set(runs)
        opened: list[int] = []
        text = ""

        def flush() -> None:
            nonlocal text
            if text:
                style = runs[opened[-1]].segment.style if opened else self._base
                segments.append(Segment("text", {"text": text}, style))
                filled.update(opened[-1:])
            text = ""

        filled: set[int] = set()
        end = 0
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
            if tag not in runs:
                raise MarkupError(f"原文沒有標記 <{tag}>")
            if tag not in waiting:
                raise MarkupError(f"標記 <{tag}> 重複")
            if bool(single) != bool(runs[tag].label):
                raise MarkupError(f"標記 {match[0]} 的形式與原文不同")
            waiting.remove(tag)
            if single:
                segments.append(runs[tag].segment)
            else:
                opened.append(tag)
        text += markup[end:]
        flush()
        if opened:
            raise MarkupError(f"標記 <{opened[-1]}> 沒有結束")
        if waiting:
            raise MarkupError(f"缺少標記 <{min(waiting)}>")
        return segments


# ---------------------------------------------------------------- 附屬的文字


@dataclass(frozen=True)
class _Nested:
    """訊息裡另外顯示的文字。相同位置的相同內容只算一個，翻譯後全部替換。"""

    kind: str
    message: Message
    owner: str  # "style" 或 "content"
    path: tuple  # 從 owner 到這個值的位置
    original: str

    @classmethod
    def find(cls, runs: list[_Run], text_format: TextFormat) -> Iterator["_Nested"]:
        seen = set()
        for run in runs:
            for kind, owner, path in _nested_paths(run.segment, text_format):
                value = _get(getattr(run.segment, owner), path)
                key = (owner, path, dumps(value))
                if key not in seen:
                    seen.add(key)
                    yield cls(kind, Message(value, text_format, plain=kind == "fallback"), *key)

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
