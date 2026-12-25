"""把一個來源檔裡的文字變成紀錄。"""

import hashlib
import re
from collections.abc import Callable, Iterator

from anvill10n.extract import content, mcfunction, syntax, world
from anvill10n.extract.jsonfile import JsonError, LineIndex, Node, parse, parse_lang
from anvill10n.extract.refgraph import COMPARABLE, PAIR_KINDS
from anvill10n.textcomp import ComponentError
from anvill10n.textcomp.markup import PLACEHOLDER, TRANSLATE_KEY
from anvill10n.textcomp.model import TextFormat
from anvill10n.workspace import records
from anvill10n.workspace.records import NAME_KINDS, Record

_CHINESE = re.compile(r"[\u3400-\u9fff\uf900-\ufaff\U00020000-\U0003ffff]")
_LETTERS = re.compile(r"[A-Za-z\u00c0-\u024f]+")
_UNTRANSLATABLE = re.compile(r"\{(?:selector|score|keybind|nbt|translate|sprite|player|font|icon)\}")

# 只列出、不翻譯的原因；其他的是 unknown_use
LISTED = {
    "score_holder": "score_holder",
    "dialog_initial": "input_value",
    "dialog_option": "input_value",
    "dialog_template": "macro",
}

# 可以只替換名稱的語法 → pairs.swap 使用的容器
PAIR_FORMS = {
    "snbt:stored": "snbt",
    "snbt:component": "snbt",
    "json:component": "json",
    "json:stored": "json",
    "nbt:stored": "value",
}


class Source:
    """一個來源檔；負責產生紀錄。extractor 是使用它的 Extractor，在 extractor.py。"""

    def __init__(
        self, extractor, file: str, source_type: str, hint: str, *, decode: bool = True
    ) -> None:
        self.extractor = extractor
        self.file = file
        self.source_type = source_type
        self.hint = hint
        data = extractor.read_bytes(file)
        self.sha256 = records.sha256(data)
        self.text = None
        if not decode:
            return
        try:
            self.text = data.decode("utf-8")
        except UnicodeDecodeError:
            pass

    def json_fields(self, fields) -> Iterator[Record]:
        """解析整個 JSON 檔；fields 由根節點列出（類型、語法、鍵、節點）。"""
        if self.text is None:
            yield self.failure(1, "not_utf8")
            return
        line = LineIndex(self.text)
        offset = 1 if self.text.startswith("\ufeff") else 0
        try:
            root = (parse_lang if self.source_type == "lang" else parse)(self.text[offset:])
        except JsonError as error:
            yield self.failure(line(error.position + offset), "syntax_error")
            return
        for kind, form, key, node in fields(root):
            if node is None:
                continue
            start, end = node.start + offset, node.end + offset
            if not form:
                if text := node.value if kind == "other_locale" else self.extractor.commands.listed(kind, node.value):
                    reason = kind if kind == "other_locale" else LISTED.get(kind, "unknown_use")
                    yield self.note(line(start), (start, end), kind, records.MANUAL, reason, text)
                continue
            try:
                yield from self.fragment(line(start), (start, end), kind, form, self.text[start:end], key)
            except ComponentError:
                yield _unreadable(
                    lambda text: self.note(line(start), (start, end), "unparsed", records.UNPARSED, "syntax_error", text),
                    self.text[start:end],
                )

    def fragment(
        self, line: int, span: tuple[int, int], kind: str, form: str, text: str, key: str | None = None
    ) -> list[Record]:
        extra = {} if key is None else {"key": key}
        commands = self.extractor.commands
        fragment = syntax.parse(form, text, self.extractor.profile.text_format, commands)
        return self._units(fragment, kind, form, span, {"line": line}, extra, text)

    def text_lines(self, kind: str) -> Iterator[Record]:
        """純文字檔，一行一筆。"""
        if self.text is None:
            yield self.failure(1, "not_utf8")
            return
        for match in re.finditer(r"[^\r\n]+", self.text):
            start = match.start() + (1 if match[0].startswith("\ufeff") else 0)
            line = self.text.count("\n", 0, start) + 1
            yield from self.fragment(line, (start, match.end()), kind, syntax.LINE, self.text[start : match.end()])

    def json_site(self, node: Node) -> dict:
        """JSON 檔裡一個值的位置。"""
        offset = 1 if self.text.startswith("\ufeff") else 0
        start, end = node.start + offset, node.end + offset
        return {"file": self.file, "line": 0, "span": [start, end], "form": "json", "source": self.text[start:end]}

    def world_text(self, chunk: int, item: world.WorldText, text_format: TextFormat) -> list[Record]:
        """世界存檔裡的一段文字。沒有行號，改用區塊編號與 NBT 路徑定位。"""
        self.hint = item.where
        paths = [list(path) for path in item.paths]
        place = {"line": 0, "at": item.where, "chunk": chunk, "paths": paths, "format": text_format}
        if not item.form:
            anchor = {**place, "kind": item.kind, "unit": 0}
            reason = LISTED.get(item.kind, "unknown_use")
            return [self._record(anchor, None, "", item.value, "", status=records.MANUAL, reason=reason)]
        try:
            fragment = syntax.open_value(item.form, item.value, text_format, self.extractor.commands)
            return self._units(fragment, item.kind, f"nbt:{item.form}", None, place, {}, item.value)
        except ComponentError:
            anchor = {**place, "kind": "unparsed", "unit": 0}
            text = " ".join(content.strings_in(item.value))
            return [self._record(anchor, None, "", text, "", status=records.UNPARSED, reason="syntax_error")]

    def command_block(self, chunk: int, item: world.CommandText, offset: int) -> Iterator[Record]:
        """命令方塊的指令；語法依地圖的版本，遊戲不會升級命令方塊裡的指令。"""
        self.hint = item.where
        commands = self.extractor.commands
        place = {"line": 0, "at": item.where, "chunk": chunk, "paths": [list(item.path)], "format": commands.text_format}
        body = item.text[offset:]

        def note(kind: str, status: str, reason: str, text: str, start: int = 0, end: int = len(body)) -> Record:
            anchor = {**place, "command": [start + offset, end + offset], "kind": kind, "unit": 0}
            return self._record(anchor, None, "", text, "", status=status, reason=reason)

        fragments = commands.fragments(body)
        if fragments is None:
            yield _unreadable(lambda text: note("unparsed", records.UNPARSED, "syntax_error", text), body)
            return
        for fragment in fragments:
            text = body[fragment.start : fragment.end]
            if not fragment.syntax:
                reason = LISTED.get(fragment.kind, "unknown_use")
                yield note(fragment.kind, records.MANUAL, reason, fragment.text, fragment.start, fragment.end)
                continue
            here = {**place, "command": [fragment.start + offset, fragment.end + offset]}
            try:
                texts = syntax.parse(fragment.syntax, text, commands.text_format, commands)
                yield from self._units(texts, fragment.kind, fragment.syntax, None, here, {}, text)
            except ComponentError:
                yield _unreadable(
                    lambda text: note("unparsed", records.UNPARSED, "syntax_error", text, fragment.start, fragment.end),
                    text,
                )

    def damaged(self, chunk: int, message: str) -> Record:
        """無法讀取的區塊；內容原樣保留。"""
        anchor = {"line": 0, "at": f"區塊 {chunk}", "chunk": chunk, "kind": "unparsed", "unit": 0}
        anchor["no_text"] = True
        return self._record(anchor, None, "", message, "", status=records.UNPARSED, reason="damaged_chunk")

    def _units(self, fragment, kind: str, form: str, span, place: dict, extra: dict, source) -> list[Record]:
        found = []
        units = fragment.units()
        if units and kind in PAIR_KINDS and units[0].whole and not any(unit.is_whole for unit in units):
            # 例如 {"translate": "gem"}：不像英文，所以不翻譯，但遊戲照樣顯示 gem，機關也比對得到
            self.extractor.named_by_key.add(units[0].whole.strip())
        for index, unit in enumerate(units):
            if not unit.text.strip():
                continue
            is_outer = not unit.owner  # 直接在這個片段裡，不是滑鼠提示或指令裡的
            unit = unit.inside(kind)
            is_name = unit.is_whole and unit.owner in NAME_KINDS  # {"translate": "Boss Key"} 和直接寫 Boss Key 一樣是名稱
            if unit.kind == TRANSLATE_KEY and unit.text in self.extractor.lang_keys:
                if is_name:
                    self.extractor.named_by_key.add(unit.text.strip())
                continue  # 語言檔裡有這個鍵，由語言檔翻譯
            anchor = {**place, "kind": unit.owner if is_name else unit.kind, "unit": index, **extra}
            if unit.fonts:
                anchor["fonts"] = [list(item) for item in unit.fonts]
            if unit.hover:
                anchor["hover"] = True
            reason = skip_reason(unit.text)
            record = self._record(
                anchor, span, form, unit.text, unit.markup,
                status=records.SKIP if reason else records.PENDING, reason=reason,
            )  # fmt: skip
            found.append(record)
            if unit.looks:
                self.extractor.styles[record.uid] = unit.looks
            if unit.whole and not is_name and unit.owner in COMPARABLE | NAME_KINDS:
                self.extractor.wholes[record.uid] = unit.whole
            if (index == 0 or (is_name and is_outer)) and record.kind in PAIR_KINDS and form in PAIR_FORMS:
                self.extractor.sources[record.uid] = PAIR_FORMS[form], source
        return found

    def unparsed_line(self, line: mcfunction.Line) -> Record:
        span = line.source_span(0, len(line.text))
        return _unreadable(
            lambda text: self.note(line.number, span, "unparsed", records.UNPARSED, "syntax_error", text), line.text
        )

    def note(self, line: int, span, kind: str, status: str, reason: str, text: str) -> Record:
        """只記錄、不翻譯的內容。"""
        anchor = {"line": line, "kind": kind, "unit": 0}
        return self._record(anchor, span, "", text, "", status=status, reason=reason)

    def failure(self, line: int, reason: str) -> Record:
        """整個檔案都無法處理。"""
        return self.note(line, None, "unparsed", records.UNPARSED, reason, "")

    def _record(self, anchor: dict, span, form: str, text: str, markup: str, **fields) -> Record:
        place = span or (anchor.get("chunk"), anchor.get("paths"), *anchor.get("command", ()))
        identity = "\0".join(map(str, (self.file, anchor["kind"], place, anchor["unit"])))
        return Record(
            uid=f"{self.source_type}_{hashlib.sha256(identity.encode("utf-8", "surrogatepass")).hexdigest()[:12]}",
            source_type=self.source_type,
            file=self.file,
            anchor=anchor,
            span=list(span) if span else None,
            file_sha256=self.sha256,
            profile=self.extractor.profile.id,
            syntax=form,
            risk="SAFE",
            context_hint=self.hint,
            raw_text_joined=text,
            markup=markup,
            placeholders=PLACEHOLDER.findall(markup),
            **fields,
        )


def _unreadable(note: Callable[[str], Record], source: str) -> Record:
    """看不懂的內容：記下看起來會顯示的文字；找不到時記下原文，並註明那不是文字。"""
    text = mcfunction.guess_text(source)
    record = note(text or source[:200])
    if not text:
        record.anchor["no_text"] = True
    return record


def skip_reason(text: str) -> str | None:
    """不需要翻譯的原因；需要翻譯時回傳 None。"""
    rest = PLACEHOLDER.sub(" ", _UNTRANSLATABLE.sub(" ", text))
    chinese, words = len(_CHINESE.findall(rest)), len(_LETTERS.findall(rest))
    if chinese and chinese >= words:
        return "already_chinese"
    if words:
        return None
    return "custom_font" if "{font}" in text else "no_letters"
