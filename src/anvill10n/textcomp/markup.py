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
from dataclasses import dataclass, field, replace
from typing import Protocol

from anvill10n.textcomp import json_codec, snbt_codec
from anvill10n.textcomp.model import CONTENT_FIELDS, ComponentError, Raw, Segment, TextFormat, dumps, flatten

_TAG = r"<(/?)([0-9]+)(/?)>"
# 只從第一個反斜線開始找，否則一長串反斜線的每一個都要重找一次，很長時要好幾秒
_TAG_LIKE = re.compile(r"(?<!\\)(\\*)(</?[0-9]+/?>)")
_TOKEN = re.compile(rf"(?<!\\)(\\*){_TAG}")
_PRIVATE_USE = re.compile("([\ue000-\uf8ff\U000f0000-\U000ffffd\U00100000-\U0010fffd]+)")
# 這些字型有完整的中文字，可以翻譯
_READABLE_FONTS = {"default", "minecraft:default", "uniform", "minecraft:uniform"}

_EVENTS = {"json": "hoverEvent", "snbt": "hover_event"}
CLICK_EVENTS = {"json": "clickEvent", "snbt": "click_event"}

# 附屬文字的類型；_READ 裡的由 CommandReader 讀取
TRANSLATE_KEY = "translate_key"  # 直接拿英文當翻譯鍵
FALLBACK = "fallback"  # 沒有這個翻譯鍵時顯示的文字
RUN, DIALOG, HOVER_ITEM = "command", "dialog", "hover_item"
_READ = {RUN, DIALOG, HOVER_ITEM}
# 變數與格式碼：%s、%1$s、$(名稱)、§6
_ARGUMENT = re.compile(r"%(?:(\d+)\$)?s|%%")
PLACEHOLDER = re.compile(r"%(?:\d+\$)?[sdf]|%%|\$\([A-Za-z0-9_]+\)|§.")
# 只影響外觀、可以直接畫在介面上的樣式
_FLAGS = ("bold", "italic", "underlined", "strikethrough", "obfuscated")
_NONZERO = re.compile(r"[+-]?0*[1-9]\d*[bsil]?", re.IGNORECASE)
BASE = "base"  # 沒有標記的部分，見 Unit.looks


class MarkupError(ValueError):
    """譯文的標記與原文不符。"""


@dataclass(frozen=True)
class Unit:
    """一個要翻譯的單位。kind 是空字串時代表訊息本身，其餘是附屬在裡面的文字。"""

    kind: str
    markup: str
    text: str  # 玩家看到的文字；不能翻譯的部分以 {類型} 表示
    fonts: tuple[tuple[str, str], ...] = ()  # 使用自訂字型而沒有送翻的部分：（字型, 文字）
    hover: bool = False  # 滑鼠提示裡的物品：只是顯示，機關比對不到
    owner: str = ""  # 屬於哪一種文字，例如物品名稱裡的翻譯鍵是 item_name；空字串代表由外層決定
    whole: str = ""  # 用翻譯鍵寫成的文字，沒有語言檔時的完整內容；機關比對的是它
    looks: dict[str, dict] = field(default_factory=dict)  # 標記編號或 BASE → 看得到的樣式；沒有樣式的不列

    def inside(self, kind: str, *, hover: bool = False) -> "Unit":
        """放在 kind 這種文字裡。"""
        return replace(self, kind=self.kind or kind, owner=self.owner or kind, hover=self.hover or hover)

    @property
    def is_whole(self) -> bool:
        """整則訊息就是一個翻譯鍵（或它的 fallback），等於直接寫這段文字。"""
        return self.kind in (TRANSLATE_KEY, FALLBACK) and self.text == self.whole and "%" not in self.text


@dataclass(frozen=True)
class _Run:
    segment: Segment
    tag: int | None  # None 代表不加標記
    label: str = ""  # 有值時是不能翻譯的內容


class Texts(Protocol):
    """裡面有文字要翻譯的東西。"""

    def units(self) -> list[Unit]: ...

    def rebuild(self, markups: Sequence[str]): ...


class CommandReader(Protocol):
    """讀取點擊事件與滑鼠提示裡的內容；沒有文字或無法解析時回傳 None。"""

    def texts(self, command: str) -> Texts | None: ...

    def dialog_texts(self, dialog: dict, text_format: TextFormat) -> Texts | None: ...

    def hover_item_texts(self, item, text_format: TextFormat) -> Texts | None: ...


class Message:
    """一則文字訊息。units() 列出要翻譯的文字，rebuild() 用譯文組回元件。"""

    def __init__(
        self,
        value,
        text_format: TextFormat,
        *,
        plain: bool = False,
        commands: CommandReader | None = None,
        keep_object: bool = False,
        inherited: dict | None = None,
    ) -> None:
        """value 是解析後的元件。

        text_format 決定事件欄位的名稱（hoverEvent 或 hover_event），依地圖版本而定，與 value
        原本存成 JSON 或 SNBT 無關。plain 表示這裡只能放純字串，例如語言檔的內容。commands 用來
        讀取點擊後執行的指令、開啟的對話框，以及滑鼠提示裡的物品，沒有提供時不處理。keep_object 表示原本是物件時，不能寫成清單。
        inherited 是外層的樣式，只用來顯示：翻譯鍵與參數會繼承它。
        """
        if plain and not isinstance(value, str):
            raise ComponentError("這裡只能是純字串")
        self._inherited = inherited or {}
        try:
            segments = list(flatten(value))
            self._runs = _tagged([(segment, "") for segment in segments] if plain else _split(segments))
            self._nested = [] if plain else list(_Nested.find(self._runs, text_format, commands, self._inherited))
            has_key = any(segment.kind == "translate" for segment in segments)
            self._whole = "".join(map(_said, segments)) if has_key else ""
        except RecursionError as error:
            raise ComponentError("文字元件巢狀太深") from error
        self._is_compound = isinstance(value, dict)
        self._keep_object = self._is_compound and keep_object
        self._base = next((run.segment.style for run in self._runs if run.tag is None), {})

    @classmethod
    def loads(cls, text: str, text_format: TextFormat, commands: CommandReader | None = None) -> "Message":
        """解析指令中的元件，語法與欄位名稱都依 text_format。"""
        codec = json_codec if text_format == "json" else snbt_codec
        return cls(codec.loads(text), text_format, commands=commands)

    def units(self) -> list[Unit]:
        """訊息本身，接著是滑鼠提示等附屬的文字。"""
        fonts = tuple((str(r.segment.style["font"]), r.segment.text) for r in self._runs if r.label == "font")
        units = [Unit("", self._markup(), self._text(), fonts, whole=self._whole, looks=self._looks())]
        for nested in self._nested:
            [own, *deeper] = nested.message.units()
            found = [replace(own, kind=own.kind or nested.kind), *deeper]
            if nested.owner == "content":  # 參數、翻譯鍵是這則訊息的一部分
                units += [unit if unit.owner else replace(unit, whole=self._whole) for unit in found]
            else:
                units += [unit.inside(nested.kind) for unit in found]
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
        if self._keep_object:
            return _compound(parts)
        if len(parts) == 1:
            return {"text": parts[0]} if self._is_compound and isinstance(parts[0], str) else parts[0]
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

    def _looks(self) -> dict[str, dict]:
        styles = {BASE if run.tag is None else str(run.tag): self._inherited | run.segment.style for run in self._runs}
        return {name: look for name, style in styles.items() if (look := _look(style))}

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


def _look(style: dict) -> dict:
    """樣式裡看得到的部分。粗體等在 NBT 裡是 1b，在指令裡多半是 true。"""

    def is_on(value) -> bool:
        return bool(_NONZERO.fullmatch(value.text)) if isinstance(value, Raw) else value in (True, "true")

    color = style.get("color")
    look = {"color": color} if isinstance(color, str) else {}
    return look | {name: True for name in _FLAGS if is_on(style.get(name))}


def _compound(parts: list) -> dict:
    """幾段內容合成一個物件。"""
    first, *rest = [{"text": part} if isinstance(part, str) else part for part in parts or [""]]
    if not rest:
        return first
    style = {key for key in first if key not in CONTENT_FIELDS}
    if all(style <= part.keys() for part in rest):  # 其餘的繼承第一段的樣式之後，都會被自己的蓋掉
        return {**first, "extra": parts[1:]}
    return {"text": "", "extra": parts}


def _said(segment: Segment) -> str:
    """一段內容沒有語言檔時的文字；選擇器等內容以 {類型} 表示。"""
    if segment.kind != "translate":
        return segment.text or f"{{{segment.kind}}}"
    arguments = segment.content.get("with")
    position = iter(range(len(arguments) if isinstance(arguments, list) else 0))

    def argument(match: re.Match) -> str:
        if match[0] == "%%":
            return "%"
        index = int(match[1]) - 1 if match[1] else next(position, -1)
        try:
            return "".join(map(_said, flatten(arguments[index]))) if index >= 0 else match[0]
        except (ComponentError, LookupError, TypeError):
            return match[0]

    fallback = segment.content.get("fallback")
    return _ARGUMENT.sub(argument, fallback if isinstance(fallback, str) else str(segment.content["translate"]))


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


def join_markup(pieces: Sequence[Piece]) -> str:
    """split_markup 的反向；內容像標記的文字會加上反斜線。"""
    parts = []
    for index, piece in enumerate(pieces):
        if piece.single:
            parts.append(f"<{piece.tag}/>")
            continue
        text = _escape(piece.text, before_tag=piece.tag is not None or index + 1 < len(pieces))
        parts.append(text if piece.tag is None else f"<{piece.tag}>{text}</{piece.tag}>")
    return "".join(parts)


def has_marks(text: str) -> bool:
    """有沒有寫標記，或像標記的文字。"""
    return _TAG_LIKE.search(text) is not None


def plain_markup(text: str) -> str:
    """沒有樣式的文字寫成標記文字：像標記的內容要跳脫。"""
    return _escape(text, before_tag=False)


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
        cls, runs: list[_Run], text_format: TextFormat, commands: CommandReader | None, inherited: dict
    ) -> Iterator["_Nested"]:
        seen = set()
        for run in runs:
            for kind, owner, path in _nested_paths(run.segment, text_format):
                value = _get(getattr(run.segment, owner), path)
                key = (owner, path, dumps(value))
                if key in seen:
                    continue
                seen.add(key)
                if kind not in _READ:
                    plain = kind in (FALLBACK, TRANSLATE_KEY)
                    style = inherited | run.segment.style if owner == "content" else None
                    yield cls(kind, Message(value, text_format, plain=plain, commands=commands, inherited=style), *key)
                elif texts := read_event(kind, value, text_format, commands):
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
            yield FALLBACK, "content", ("fallback",)
        elif is_literal_key(content["translate"]):
            yield TRANSLATE_KEY, "content", ("translate",)
        arguments = content.get("with")
        if isinstance(arguments, list):
            for index, argument in enumerate(arguments):
                if isinstance(argument, (str, dict, list)):
                    yield "argument", "content", ("with", index)
    if isinstance(content.get("separator"), (str, dict, list)):
        yield "separator", "content", ("separator",)

    if clicked := clicked_content(segment.style, text_format):
        yield clicked[0], "style", clicked[1]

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
    elif hover.get("action") == "show_item":  # 1.21.5 起，物品的欄位直接寫在事件裡
        yield HOVER_ITEM, "style", (event, field) if field else (event,)


def clicked_content(style: dict, text_format: TextFormat) -> tuple[str, tuple] | None:
    """點擊後執行的指令，或直接寫在裡面的對話框：（類型, 在樣式中的位置）；沒有時回傳 None。"""
    event = CLICK_EVENTS[text_format]
    click = style.get(event)
    if not isinstance(click, dict) or not isinstance(click.get("action"), str):
        return None
    action = click["action"].removeprefix("minecraft:")
    if action == "show_dialog" and isinstance(click.get("dialog"), dict):
        return DIALOG, (event, "dialog")
    field = "command" if "command" in click else "value"
    return (RUN, (event, field)) if action == "run_command" and isinstance(click.get(field), str) else None


def read_event(kind: str, value, text_format: TextFormat, commands: CommandReader | None) -> Texts | None:
    """點擊事件或滑鼠提示的內容裡，要翻譯的文字。"""
    if commands is None:
        return None
    if kind == RUN:
        return commands.texts(value)
    return (commands.dialog_texts if kind == DIALOG else commands.hover_item_texts)(value, text_format)


def is_literal_key(key) -> bool:
    """翻譯鍵其實是直接寫的英文；語言檔裡沒有這個鍵時，遊戲會把它原樣顯示出來。

    真正的翻譯鍵用句點分段，沒有空白，例如 quest.start。
    """
    if not isinstance(key, str):
        return False
    text = PLACEHOLDER.sub(" ", key).strip()
    if re.search(r"\s", key.strip()):
        return re.search(r"[A-Za-z]{2,}", text) is not None
    return re.fullmatch(r"[A-Z][a-z]+['’a-z]*[!?.:…]*", text) is not None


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
