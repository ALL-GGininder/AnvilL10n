"""抽取 .mcfunction 中玩家看得到的文字。

逐行解析：檔案裡有一行寫錯時，mecha 會放棄整個檔案（見 docs/spikes.md 的 S1）。
"""

import re
from collections import Counter
from collections.abc import Callable, Iterator, Sequence
from dataclasses import dataclass, replace
from functools import lru_cache
from importlib.resources import files as resource_files

from beet import Function
from mecha import AstNode, DiagnosticError, Mecha
from mecha.ast import AstCommand, AstMessage, AstResourceLocation

from anvill10n.extract import syntax
from anvill10n.extract.commands import ArgumentReader, Condition, selector_conditions, selector_names, walk
from anvill10n.pairs import SELECTOR
from anvill10n.profiles import RELEASES, Release, detect
from anvill10n.refgraph import ReferenceGraph
from anvill10n.textcomp import ComponentError, Unit, json_codec, snbt_codec
from anvill10n.textcomp.model import Node, TextFormat

# mecha 的指令識別名稱 → 文字的類型；文字都是最後一個參數
COMPONENTS = {
    "tellraw:targets:message": "tellraw",
    "title:targets:title:title": "title",
    "title:targets:subtitle:title": "title",
    "title:targets:actionbar:title": "actionbar",
    "bossbar:add:id:name": "bossbar",
    "bossbar:set:id:name:name": "bossbar",
    "scoreboard:objectives:add:objective:criteria:displayName": "objective",
    "scoreboard:objectives:modify:objective:displayname:displayName": "objective",
    "scoreboard:objectives:modify:objective:numberformat:fixed:contents": "objective",
    "scoreboard:players:display:name:targets:objective:name": "objective",
    "scoreboard:players:display:numberformat:targets:objective:fixed:contents": "objective",
    "team:add:team:displayName": "team",
    "team:modify:team:displayName:displayName": "team",
    "team:modify:team:prefix:prefix": "team",
    "team:modify:team:suffix:suffix": "team",
}
MESSAGES = {
    "say:message", "me:action", "msg:targets:message", "tell:targets:message", "w:targets:message",
    "teammsg:message", "tm:message", "kick:targets:reason", "ban:targets:reason", "ban-ip:target:reason",
}  # fmt: skip

_LINE = re.compile(r"[^\r\n]*(?:\r\n|\r|\n|$)")
_JAVA_SPACE = "".join(map(chr, range(33)))  # String.trim() 去除的字元
_CONTINUATION_FORMAT = 18  # 1.20.2 起，行尾的 \ 代表接續下一行；同一版加入 $ 巨集

_QUOTED = r""""(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'"""
_TEXT_FIELD = re.compile(
    rf"""(?:["']?\b(?:text|fallback|custom_name|item_name|CustomName|title|value|contents)["']?\s*[:=]\s*)({_QUOTED})"""
)
_DISPLAY = re.compile(r"\b(?:tellraw|title|bossbar|scoreboard|team)\b")
_CHAT = re.compile(r"\b(?:say|me|teammsg|tm)\s+(.+)|\b(?:msg|tell|w)\s+\S+\s+(.+)")


@dataclass(frozen=True)
class Line:
    """一行指令；用 \\ 接續的多行已合併。"""

    number: int
    text: str
    pieces: tuple[tuple[int, int], ...]  # （在 text 中的起點、在原始檔中的起點）

    def source_span(self, start: int, end: int) -> tuple[int, int]:
        """把 text 中的範圍換算成原始檔中的範圍，兩端都落在實際的字元上。"""
        return self._source(start), self._source(end - 1) + 1

    def _source(self, position: int) -> int:
        joined, source = [piece for piece in self.pieces if piece[0] <= position][-1]
        return source + position - joined


@dataclass(frozen=True)
class Fragment:
    """指令中的一段文字。start、end 是在 Line.text 中的位置。

    syntax 是空字串時代表用途不明，只記錄、不翻譯。
    """

    kind: str
    syntax: str
    start: int
    end: int


def lines(source: str, release: Release) -> Iterator[Line]:
    """依遊戲的規則切成一行行指令，略過空行與註解。"""
    joins = release.data_format[0] >= _CONTINUATION_FORMAT
    number, position = 0, 1 if source.startswith("\ufeff") else 0
    while position < len(source):
        text, pieces, first = "", [], number + 1
        while position < len(source):
            raw = _LINE.match(source, position)
            number += 1
            line = raw[0].rstrip("\r\n")
            trimmed = line.strip(_JAVA_SPACE)
            offset = len(line) - len(line.lstrip(_JAVA_SPACE))
            pieces.append((len(text), position + offset))
            position = raw.end()
            text += trimmed
            if not (joins and text.endswith("\\")):
                break
            text = text[:-1]
        if text and not text.startswith("#"):
            yield Line(first, text, tuple(pieces))


_CONTINUATION = re.compile(r"\\[\x00-\x09\x0b\x0c\x0e-\x20]*(?:\r\n|\r|\n)[\x00-\x20]*")


def join_lines(fragment: str) -> str:
    """把原始檔中跨行的片段合併成一行，和 lines() 的結果相同。"""
    return _CONTINUATION.sub("", fragment)


# 把一行指令中的範圍（起, 訖）換算成檔案裡的位置
LocateSpan = Callable[[int, int], dict]


class CommandParser:
    """解析單行指令，找出其中的文字。"""

    def __init__(self, release: Release) -> None:
        self.release = release
        self._mecha = Mecha(version=_mecha_version(release))
        self.arguments = ArgumentReader(self._mecha)
        self.parse = lru_cache(maxsize=4_096)(self._parse)

    def is_macro(self, text: str) -> bool:
        return text.startswith("$") and self.release.data_format[0] >= _CONTINUATION_FORMAT

    def _parse(self, text: str) -> AstNode | None:
        """回傳整行的語法樹；解析失敗時回傳 None。"""
        try:
            [command] = self._mecha.parse(Function(text)).commands
        except (DiagnosticError, ValueError, RecursionError):
            return None
        return command

    @property
    def text_format(self) -> TextFormat:
        return detect(self.release.data_version).text_format

    def is_valid(self, command: str) -> bool:
        """命令方塊的指令（可以有開頭的 /）能不能解析。"""
        return self.parse(command[re.match(r"\s*/?", command).end() :]) is not None

    def texts(self, command: str) -> "CommandTexts | None":
        """一條完整指令（可以有開頭的 /）裡要翻譯的文字；沒有文字或無法解析時回傳 None。"""
        try:
            found = CommandTexts(self, command)
        except ComponentError:
            return None
        return found if any(unit.text.strip() for unit in found.units()) else None

    def calls(self, text: str) -> list[str]:
        """這行指令呼叫或排程的函式，例如 quest:intro；不含函式標籤。"""
        command = self.parse(text)
        found = []
        for node in walk(command) if command else ():
            if isinstance(node, AstCommand) and node.identifier.startswith(("function:", "schedule:function:")):
                target = node.arguments[0]
                if isinstance(target, AstResourceLocation) and not target.is_tag:
                    found.append(target.get_canonical_value())
        return found

    def fragments(self, text: str) -> list[Fragment] | None:
        """這行指令裡的文字；解析失敗時回傳 None。"""
        command = self.parse(text)
        return None if command is None else list(self._fragments(command, text))

    def _fragments(self, command: AstNode, text: str) -> Iterator[Fragment]:
        for node in walk(command):
            if not isinstance(node, AstCommand):
                continue
            if kind := COMPONENTS.get(node.identifier):
                component = node.arguments[-1]
                yield Fragment(kind, syntax.COMMAND, component.location.pos, component.end_location.pos)
            elif node.identifier in MESSAGES and isinstance(node.arguments[-1], AstMessage):
                message = node.arguments[-1]
                yield Fragment("say", syntax.CHAT, message.location.pos, message.end_location.pos)
            for value, found in self.arguments.texts(node, text):
                form = f"snbt:{found.form}" if found.form else ""
                yield Fragment(found.kind, form, value.start, value.end)

    def add_references(
        self, text: str, where: str, graph: ReferenceGraph, locate: LocateSpan | None = None, depth: int = 0
    ) -> None:
        """把這行指令用來比對的文字加進引用圖譜。

        locate 把 text 中的範圍換算成檔案裡的位置，之後才能改寫；沒有提供時，這行的條件都視為
        無法改寫。
        """

        def site(form: str, node: Node) -> dict | None:
            if locate is None:
                return None
            return {**locate(node.start, node.end), "form": form, "source": text[node.start : node.end]}

        command = None if self.is_macro(text) else self.parse(text)
        names, tags = selector_conditions(command, text) if command else ([], [])
        for node in names:
            graph.add(node.value, "selector_name", where, site(SELECTOR, node))
        for name in (Counter(selector_names(text)) - Counter(node.value for node in names)).elements():
            graph.add(name, "selector_name", where)
        if command is None:
            graph.add_loose(text)
            return

        conditions = [Condition("selector_nbt", node) for node in tags]
        for node in walk(command):
            if isinstance(node, AstCommand):
                conditions += self.arguments.conditions(node, text)
                if node.identifier in COMPONENTS and depth < 3:
                    # 點擊文字後執行的指令也可能比對名稱
                    component = node.arguments[-1]
                    source = text[component.location.pos : component.end_location.pos]
                    for inner in _clicked_commands(source, graph.text_format):
                        self.add_references(inner, where, graph, depth=depth + 1)
        for condition in conditions:
            graph.add_value(
                condition.node.plain(), condition.reason, where, item=condition.item, key=condition.key,
                locate=lambda path, node=condition.node: site("snbt", node.get(*path)),
            )  # fmt: skip


class CommandTexts:
    """一條指令裡的所有文字；rebuild 回傳換上譯文的整條指令。"""

    def __init__(self, parser: CommandParser, command: str) -> None:
        self.parser = parser
        self.command = command
        self.offset = re.match(r"\s*/?", command).end()
        fragments = parser.fragments(command[self.offset :])
        if fragments is None:
            raise ComponentError("指令無法解析")
        self.parts = []
        for fragment in sorted(fragments, key=lambda item: item.start):
            start, end = fragment.start + self.offset, fragment.end + self.offset
            if fragment.syntax:
                text = syntax.parse(fragment.syntax, command[start:end], parser.text_format, parser.texts)
                self.parts.append((start, end, fragment.kind, text))

    def units(self) -> list[Unit]:
        return [
            replace(unit, kind=unit.kind or kind) for _, _, kind, text in self.parts for unit in text.units()
        ]

    def rebuild(self, markups: Sequence[str]) -> str:
        remaining, result, position = list(markups), [], 0
        for start, end, _, text in self.parts:
            count = len(text.units())
            result += [self.command[position:start], text.rebuild(remaining[:count])]
            remaining, position = remaining[count:], end
        if remaining:
            raise ValueError("譯文的數量過多")
        command = "".join([*result, self.command[position:]])
        if self.parser.parse(command[self.offset :]) is None:
            raise ComponentError("換上譯文後的指令無法解析")
        return command


def _clicked_commands(source: str, text_format: TextFormat) -> Iterator[str]:
    codec = json_codec if text_format == "json" else snbt_codec
    try:
        pending = [codec.loads(source)]
    except ComponentError:
        return
    while pending:
        value = pending.pop()
        if isinstance(value, list):
            pending += value
        elif isinstance(value, dict):
            pending += value.values()
            command = value.get("command", value.get("value"))
            if value.get("action") == "run_command" and isinstance(command, str):
                yield command.removeprefix("/")


def _mecha_version(release: Release) -> str:
    """mecha 還不支援最新版時，改用它認得的最近版本。"""
    known = {path.name for path in resource_files("mecha").joinpath("resources").iterdir()}
    for candidate in reversed(RELEASES[: RELEASES.index(release) + 1]):
        if f"{candidate.name.replace('.', '_')}.json" in known:
            return candidate.name
    raise ValueError(f"mecha 不支援 {release.name}")


def loose_text(text: str) -> str:
    """無法解析的指令中，看起來會顯示給玩家的文字；只用在報告，不會拿來回填。"""
    found = [match[1] for match in _TEXT_FIELD.finditer(text)]
    if not found and (chat := _CHAT.search(text)):
        return (chat[1] or chat[2]).strip()
    if not found and _DISPLAY.search(text):
        found = re.findall(_QUOTED, text)[-1:]
    text = " ".join(re.sub(r"\\(.)", r"\1", quoted[1:-1]) for quoted in found)
    return re.sub(r"\s+", " ", text).strip()
