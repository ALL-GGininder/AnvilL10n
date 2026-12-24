"""抽取 .mcfunction 中玩家看得到的文字。

逐行解析：檔案裡有一行寫錯時，mecha 會放棄整個檔案（見 docs/spikes.md 的 S1）。
"""

import re
from collections import Counter
from collections.abc import Callable, Iterator, Sequence
from dataclasses import dataclass
from functools import lru_cache
from importlib.resources import files as resource_files

from beet import Function
from mecha import AstNode, DiagnosticError, Mecha
from mecha.ast import AstCommand, AstMessage, AstObjective, AstPlayerName, AstResourceLocation, AstSelector

from anvill10n.extract import content, players, syntax
from anvill10n.extract.commands import ArgumentReader, Condition, selector_conditions, selector_names, walk
from anvill10n.extract.pairs import SELECTOR
from anvill10n.extract.refgraph import ReferenceGraph
from anvill10n.profiles import RELEASES, Release, detect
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

    syntax 是空字串時代表用途不明，只記錄、不翻譯；這時 text 是它的內容。
    """

    kind: str
    syntax: str
    start: int
    end: int
    text: str = ""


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


_WHOLE_SELECTOR = re.compile(r"@[aprsen]\[.*\]", re.DOTALL)
_VARIABLE = re.compile(r"\$\(([A-Za-z0-9_]+)\)")


@dataclass(frozen=True)
class Macro:
    """巨集行：遊戲把 $(變數) 換掉之後才是指令，所以只列出文字，不翻譯。"""

    text: str  # 玩家看得到的文字
    bound: frozenset[str]  # 用在文字以外的變數，例如 function quest:talk/$(name)
    parsed: bool = True  # 假代表看不懂這一行，文字是猜的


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

    def dialog_texts(self, dialog: dict, text_format: TextFormat):
        return syntax.dialog_texts(dialog, text_format, self)

    def hover_item_texts(self, item, text_format: TextFormat):
        return syntax.hover_item_texts(item, text_format, self)

    def visible(self, text: str, *, single_words: bool = False) -> str:
        """用途不明的字串裡，玩家可能看到的文字；如果整個字串是一條指令，只取指令裡的文字。"""
        if self.is_macro(text):
            return self.macro(text).text
        if "$(" in text and self.is_macro(f"${text}") and (macro := self.macro(f"${text}")).parsed:
            return macro.text
        # help 後面可以接任何內容，不能當成指令
        if not text.lstrip().startswith("help ") and self.is_valid(text):
            found = self.texts(text)
            return " ".join(unit.text for unit in found.units() if unit.text.strip()) if found else ""
        return text if content.looks_like_text(text, single_words=single_words) else ""

    def macro(self, text: str) -> Macro:
        """text 是 $ 開頭的一整行。先把變數換成同樣長度的數字或字母，再照一般的指令解析。"""
        body = text[1:].lstrip()
        used = Counter(_VARIABLE.findall(body))
        command, filled = self._filled(body)
        if command is None:
            return Macro(guess_text(text), frozenset(used), parsed=False)
        shown = " ".join(
            part for fragment in self._fragments(command, filled)
            for part in self._macro_texts(fragment, body[fragment.start : fragment.end])
        )  # fmt: skip
        bound = used - Counter(_VARIABLE.findall(shown))
        return Macro(re.sub(r"\s+", " ", shown).strip(), frozenset(bound))

    def _filled(self, body: str) -> tuple[AstNode | None, str]:
        """換掉變數之後的（語法樹, 指令）；長度不變，位置才對得上。"""
        for filler in ("1", "a"):
            filled = _VARIABLE.sub(lambda match: filler * len(match[0]), body)
            if (command := self.parse(filled)) is not None:
                return command, filled
        return None, body

    def _macro_texts(self, fragment: Fragment, source: str) -> list[str]:
        """source 是換掉變數之前的片段。"""
        if not fragment.syntax:
            return [source[1:-1] if source[:1] in ("'", '"') else source]
        try:
            units = syntax.parse(fragment.syntax, source, self.text_format, self).units()
        except ComponentError:
            return []
        return [unit.text for unit in units if unit.text.strip()]

    def listed(self, kind: str, text: str) -> str:
        """只列出、不翻譯的字串裡，玩家看得到的文字。"""
        if kind in ("dialog_initial", "dialog_option"):
            return text
        if kind == "dialog_template":
            return self.macro(f"${text}").text
        return self.visible(text, single_words=kind != "unknown")

    def names_copied(self, text: str) -> set[str]:
        """這行指令把實體或物品的名稱複製到哪些欄位。"""
        command = self.parse(text) if "set" in text else None
        nodes = walk(command) if command else ()
        return {key for node in nodes if isinstance(node, AstCommand) and (key := self.arguments.copied_name(node))}

    def scores(self, text: str) -> tuple[list[tuple[str, str]], set[str]]:
        """（分數的名稱, 記分項目）的清單，以及顯示在側邊欄的記分項目。"""
        holders, displayed = [], set()
        command = self.parse(text) if "scoreboard" in text else None
        for node in walk(command) if command else ():
            if not isinstance(node, AstCommand) or not node.identifier.startswith("scoreboard:"):
                continue
            arguments = node.arguments
            if node.identifier.startswith("scoreboard:objectives:setdisplay:slot:objective"):
                if arguments[0].value.startswith("sidebar"):
                    displayed.add(arguments[1].value)
            for holder, objective in zip(arguments, arguments[1:]):
                if isinstance(holder, AstPlayerName) and isinstance(objective, AstObjective):
                    holders.append((holder.value, objective.value))
        return holders, displayed

    def targets(self, text: str, depth: int = 0) -> Iterator[tuple[str, str]]:
        """指令裡直接寫出的名稱：（名稱, players 的來源）。

        對象直接寫名稱時只能是玩家；選擇器的 name 條件、文字元件的 selector、玩家頭顱也算。顯示的文字裡
        寫了指令或選擇器不算，因為遊戲不會執行。包括點擊後執行的指令；只填進聊天欄的（suggest_command）
        不會執行，證據比較弱。
        """
        body = text[re.match(r"\s*/?", text).end() :]
        if self.is_macro(body):
            body = body[1:].lstrip()
            command, filled = self._filled(body)
        else:
            command, filled = self.parse(body), body
        if command is None:
            yield from players.loose_targets(body)
            return

        by_player = False  # @s 是不是玩家
        for node in walk(command):
            if not isinstance(node, AstCommand):
                continue
            # 只有玩家能使用 trigger，所以 enable 的對象也是玩家
            kind = players.SCORE if node.identifier.startswith("team:") else players.HOLDER
            kind = players.SURE if node.identifier.startswith("scoreboard:players:enable:") else kind
            for argument, parser in zip(node.arguments, self.arguments.parsers(node.identifier)):
                source = players.SURE if parser in ("entity", "game_profile") else kind
                yield from self._names_written(argument, source, body, by_player)
            if node.identifier.startswith("execute:as:"):
                target = node.arguments[0]
                if not (isinstance(target, AstSelector) and target.variable == "s"):
                    by_player = isinstance(target, AstPlayerName) or _selects_players(target)
            elif node.identifier.startswith(("execute:on:", "execute:summon:")):
                by_player = False

            values = self._values(node, filled)
            for value in (*values, *self.arguments.compared(node, filled)):
                yield from players.names_in(value)
            written = list(players.targets_in(values))
            if node.identifier.startswith(("function:", "data:merge:storage:", "data:modify:storage:")):  # 之後交給巨集使用
                written += [text for text in content.strings_in(values) if _WHOLE_SELECTOR.fullmatch(text)]
            for target in written if depth < 3 else ():
                yield from self.targets(f"kill {target}", depth + 1)
            for value in values if depth < 3 else ():
                for inner in content.commands_in(value):
                    yield from self.targets(inner, depth + 1)
                for inner in content.commands_in(value, "suggest_command"):
                    found = self.targets(inner, depth + 1)
                    yield from ((name, players.AUTHOR) for name, source in found if source != players.HOLDER)

    def _names_written(self, argument: AstNode, source: str, body: str, by_player: bool) -> Iterator[tuple[str, str]]:
        """一個參數裡直接寫出的名稱。body 是換掉巨集變數之前的指令；名稱裡有變數的不算。"""

        def fixed(node: AstNode) -> bool:
            return "$(" not in body[node.location.pos : node.end_location.pos]

        if isinstance(argument, AstPlayerName) and fixed(argument):
            yield argument.value, source
        elif isinstance(argument, AstCommand):
            return  # execute 後面的指令另外處理
        for node in walk(argument):
            if isinstance(node, AstSelector) and (_selects_players(node) or node.variable == "s" and by_player):
                for condition in node.arguments:
                    if condition.key.value == "name" and condition.value is not None and fixed(condition):
                        yield str(getattr(condition.value, "value", "")), players.SURE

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
                if found.form:
                    yield Fragment(found.kind, f"snbt:{found.form}", value.start, value.end)
                elif text_shown := self.listed(found.kind, value.value):
                    yield Fragment(found.kind, "", value.start, value.end, text_shown)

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
                if depth < 3:  # 點擊文字後執行的指令、放下的命令方塊等，也可能比對名稱
                    for inner in self._inner_commands(node, text):
                        self.add_references(inner, where, graph, depth=depth + 1)
        for condition in conditions:
            graph.add_value(
                condition.node.plain(), condition.reason, where, item=condition.item, key=condition.key,
                locate=lambda path, node=condition.node: site("snbt", node.get(*path)),
            )  # fmt: skip

    def _inner_commands(self, node: AstCommand, text: str) -> Iterator[str]:
        for value in self._values(node, text):
            yield from content.commands_in(value)

    def _values(self, node: AstCommand, text: str) -> list:
        """指令裡直接寫的文字元件、物品、實體等資料。"""
        if node.identifier not in COMPONENTS:
            return list(self.arguments.values(node, text))
        component = node.arguments[-1]
        source = text[component.location.pos : component.end_location.pos]
        try:
            return [(json_codec if self.text_format == "json" else snbt_codec).loads(source)]
        except ComponentError:
            return []


def _selects_players(selector: AstNode) -> bool:
    """選擇器只會選到玩家。"""
    if not isinstance(selector, AstSelector):
        return False
    for condition in selector.arguments:
        key, value = condition.key.value, condition.value
        if key in players.PLAYER_ONLY:
            return True
        if key == "type" and not condition.inverted and isinstance(value, AstResourceLocation) and not value.is_tag:
            if value.get_canonical_value() == "minecraft:player":
                return True
    return selector.variable in ("a", "p", "r")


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
                text = syntax.parse(fragment.syntax, command[start:end], parser.text_format, parser)
                self.parts.append((start, end, fragment.kind, text))

    def units(self) -> list[Unit]:
        return [unit.inside(kind) for _, _, kind, text in self.parts for unit in text.units()]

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


def _mecha_version(release: Release) -> str:
    """mecha 還不支援最新版時，改用它認得的最近版本。"""
    known = {path.name for path in resource_files("mecha").joinpath("resources").iterdir()}
    for candidate in reversed(RELEASES[: RELEASES.index(release) + 1]):
        if f"{candidate.name.replace('.', '_')}.json" in known:
            return candidate.name
    raise ValueError(f"mecha 不支援 {release.name}")


def guess_text(text: str) -> str:
    """和 loose_text 相同；一段都找不到時，列出引號裡看起來像句子的字串。"""
    if found := loose_text(text):
        return found
    quoted = (re.sub(r"\\(.)", r"\1", part[1:-1]) for part in re.findall(_QUOTED, text))
    return " ".join(part for part in quoted if content.looks_like_text(part))


def loose_text(text: str) -> str:
    """無法解析的指令中，看起來會顯示給玩家的文字；只用在報告，不會拿來回填。"""
    found = [match[1] for match in _TEXT_FIELD.finditer(text)]
    if not found and (chat := _CHAT.search(text)):
        return (chat[1] or chat[2]).strip()
    if not found and _DISPLAY.search(text):
        found = re.findall(_QUOTED, text)[-1:]
    text = " ".join(re.sub(r"\\(.)", r"\1", quoted[1:-1]) for quoted in found)
    return re.sub(r"\s+", " ", text).strip()
