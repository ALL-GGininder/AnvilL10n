"""從工作區抽取所有要翻譯的文字，寫成 l10n/strings.jsonl。"""

import hashlib
import json
import re
from collections.abc import Iterator
from dataclasses import dataclass, field
from pathlib import Path

from anvill10n import records
from anvill10n.extract import mcfunction, syntax
from anvill10n.extract.jsonfile import JsonError, LineIndex, Node, parse
from anvill10n.extract.packs import Pack, find_packs
from anvill10n.profiles import PROFILES, Profile, Release, release_for
from anvill10n.records import PLACEHOLDER, Record
from anvill10n.textcomp import ComponentError
from anvill10n.workspace import WorkspaceError, changed_since_baseline, commit, map_files, read_manifest

_CHINESE = re.compile(r"[\u3400-\u9fff\uf900-\ufaff\U00020000-\U0003ffff]")
_LETTERS = re.compile(r"[A-Za-z\u00c0-\u024f]+")
_UNTRANSLATABLE = re.compile(r"\{(?:selector|score|keybind|nbt|translate|sprite|player|font|icon)\}")
_FUNCTION = re.compile(r"data/([^/]+)/(functions?)/(.+)\.mcfunction")
_LANG = re.compile(r"assets/([^/]+)/lang/en_us\.json")


GRAPH = "l10n/graph.json"  # 檔案之間的關係，供分批使用


@dataclass
class ExtractResult:
    records: list[Record]
    ignored: list[str] = field(default_factory=list)  # 這個版本用不到的檔案
    calls: dict[str, list[str]] = field(default_factory=dict)  # 函式檔 → 它呼叫的函式檔


def extract(workspace: Path) -> ExtractResult:
    """抽取文字並存檔。先前已有的譯文會保留。"""
    if changed := changed_since_baseline(workspace):
        raise WorkspaceError(
            f"地圖內容和剛匯入時不同（{len(changed)} 個檔案，例如 {changed[0]}），請先執行 rollback 再抽取"
        )
    result = Extractor(workspace).run()
    if (workspace / records.STRINGS).exists():
        _keep_translations(result.records, records.load(workspace))
    records.save(workspace, result.records)
    graph = json.dumps({"calls": result.calls}, ensure_ascii=False, indent=1)
    records.write_atomic(workspace / GRAPH, f"{graph}\n".encode())
    commit(workspace, f"extract: {len(result.records)} 筆文字")
    return result


def _keep_translations(new: list[Record], old: list[Record]) -> None:
    done = {record.uid: record for record in old if record.translation is not None}
    for record in new:
        previous = done.get(record.uid)
        if previous and previous.markup == record.markup and record.status == records.PENDING:
            record.translation = previous.translation
            # 地圖已經還原成原文，所以先前寫入過的也要重新寫入
            patched = previous.status == records.PATCHED
            record.status = records.TRANSLATED if patched else previous.status
            record.reason = previous.reason


class Extractor:
    def __init__(self, workspace: Path) -> None:
        manifest = read_manifest(workspace)
        self.files = map_files(workspace)
        self.profile: Profile = next(p for p in PROFILES if p.id == manifest["profile"])
        self.release: Release = release_for(manifest["data_version"])
        self.commands = mcfunction.CommandParser(self.release)
        self.packs = find_packs(self.files, self.profile, self.release, self.read)
        self._functions_by_id: dict[str, str] = {}  # quest:intro → 檔案
        self._calls: dict[str, list[str]] = {}  # 檔案 → 呼叫的函式

    def run(self) -> ExtractResult:
        result = ExtractResult([])
        for pack in self.packs:
            result.ignored += pack.ignored
            result.records += self._pack_meta(f"{pack.prefix}pack.mcmeta")
            result.records += self._functions(pack, result.ignored) if pack.is_data else self._lang(pack)
        for file, targets in sorted(self._calls.items()):
            found = [self._functions_by_id[name] for name in targets if name in self._functions_by_id]
            if found:
                result.calls[file] = list(dict.fromkeys(found))
        result.records.sort(key=lambda r: (r.file, r.span or [0, 0], r.anchor["unit"]))
        result.ignored.sort()
        uids = [record.uid for record in result.records]
        assert len(set(uids)) == len(uids), "uid 重複"
        return result

    def read(self, file: str) -> str:
        return self.files[file].read_bytes().decode("utf-8")

    # ------------------------------------------------------------ 各種來源

    def _functions(self, pack: Pack, ignored: list[str]) -> Iterator[Record]:
        folder = "function" if self.release.data_format[0] >= 45 else "functions"  # 24w21a 改名
        for name, file in pack.files.items():
            if not (match := _FUNCTION.fullmatch(name)):
                continue
            if match[2] != folder:
                ignored.append(file)
                continue
            self._functions_by_id[f"{match[1]}:{match[3]}"] = file
            yield from self._function(file, f"{match[1]}:{match[3]}")

    def _function(self, file: str, function: str) -> Iterator[Record]:
        source = _Source(self, file, "mcfunction", f"函式 {function}")
        if source.text is None:
            yield source.failure(1, "not_utf8")
            return
        for line in mcfunction.lines(source.text, self.release):
            if self.commands.is_macro(line.text):
                if text := mcfunction.loose_text(line.text):
                    span = line.source_span(0, len(line.text))
                    yield source.note(line.number, span, "macro", records.MANUAL, "macro", text)
                continue
            fragments = self.commands.fragments(line.text)
            if fragments is None:
                yield source.unparsed_line(line)
                continue
            self._calls.setdefault(file, []).extend(self.commands.calls(line.text))
            for fragment in fragments:
                span = line.source_span(fragment.start, fragment.end)
                text = line.text[fragment.start : fragment.end]
                try:
                    yield from source.fragment(line.number, span, fragment.kind, fragment.syntax, text)
                except ComponentError:
                    yield source.unparsed_line(line)

    def _pack_meta(self, file: str) -> Iterator[Record]:
        source = _Source(self, file, "pack_mcmeta", "資料包或資源包的說明")
        yield from source.json_fields(
            lambda root: [("pack_description", syntax.JSON, None, root.get("pack", "description"))]
        )

    def _lang(self, pack: Pack) -> Iterator[Record]:
        for name, file in pack.files.items():
            if not (match := _LANG.fullmatch(name)):
                continue
            existing = self._existing_translations(pack, match[1])
            source = _Source(self, file, "lang", f"語言檔 {match[1]}")

            def fields(root: Node):
                for key, node in root.value.items() if isinstance(root.value, dict) else ():
                    if isinstance(node.value, str):
                        yield "lang", syntax.JSON_STRING, key, node

            for record in source.json_fields(fields):
                if record.anchor.get("key") in existing:
                    record.status, record.reason = records.SKIP, "has_zh_tw"
                yield record

    def _existing_translations(self, pack: Pack, namespace: str) -> set[str]:
        file = pack.files.get(f"assets/{namespace}/lang/zh_tw.json")
        try:
            root = parse(self.read(file).removeprefix("\ufeff")) if file else None
        except (ComponentError, UnicodeDecodeError):
            return set()
        return set(root.value) if root and isinstance(root.value, dict) else set()


class _Source:
    """一個來源檔；負責產生紀錄。"""

    def __init__(self, extractor: Extractor, file: str, source_type: str, hint: str) -> None:
        self.extractor = extractor
        self.file = file
        self.source_type = source_type
        self.hint = hint
        data = extractor.files[file].read_bytes()
        self.sha256 = hashlib.sha256(data).hexdigest()
        try:
            self.text = data.decode("utf-8")
        except UnicodeDecodeError:
            self.text = None

    def json_fields(self, fields) -> Iterator[Record]:
        """解析整個 JSON 檔；fields 由根節點列出（類型、語法、鍵、節點）。"""
        if self.text is None:
            yield self.failure(1, "not_utf8")
            return
        line = LineIndex(self.text)
        offset = 1 if self.text.startswith("\ufeff") else 0
        try:
            root = parse(self.text[offset:])
        except JsonError as error:
            yield self.failure(line(error.position + offset), "syntax_error")
            return
        for kind, form, key, node in fields(root):
            if node is None:
                continue
            start, end = node.start + offset, node.end + offset
            try:
                yield from self.fragment(line(start), (start, end), kind, form, self.text[start:end], key)
            except ComponentError:
                text = self.text[start:end]
                yield self.note(line(start), (start, end), "unparsed", records.UNPARSED, "syntax_error", text)

    def fragment(
        self, line: int, span: tuple[int, int], kind: str, form: str, text: str, key: str | None = None
    ) -> list[Record]:
        found = []
        fragment = syntax.parse(form, text, self.extractor.profile.text_format)
        for index, unit in enumerate(fragment.units()):
            if not unit.text.strip():
                continue
            anchor = {"line": line, "kind": unit.kind or kind, "unit": index}
            if key is not None:
                anchor["key"] = key
            reason = skip_reason(unit.text)
            found.append(
                self._record(
                    anchor, span, form, unit.text, unit.markup,
                    status=records.SKIP if reason else records.PENDING, reason=reason,
                )  # fmt: skip
            )
        return found

    def unparsed_line(self, line: mcfunction.Line) -> Record:
        text = mcfunction.loose_text(line.text) or line.text[:200]
        span = line.source_span(0, len(line.text))
        return self.note(line.number, span, "unparsed", records.UNPARSED, "syntax_error", text)

    def note(self, line: int, span, kind: str, status: str, reason: str, text: str) -> Record:
        """只記錄、不翻譯的內容。"""
        anchor = {"line": line, "kind": kind, "unit": 0}
        return self._record(anchor, span, "", text, "", status=status, reason=reason)

    def failure(self, line: int, reason: str) -> Record:
        """整個檔案都無法處理。"""
        return self.note(line, None, "unparsed", records.UNPARSED, reason, "")

    def _record(self, anchor: dict, span, form: str, text: str, markup: str, **fields) -> Record:
        identity = "\0".join(map(str, (self.file, anchor["kind"], span, anchor["unit"])))
        return Record(
            uid=f"{self.source_type}_{hashlib.sha256(identity.encode()).hexdigest()[:12]}",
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


def skip_reason(text: str) -> str | None:
    """不需要翻譯的原因；需要翻譯時回傳 None。"""
    rest = PLACEHOLDER.sub(" ", _UNTRANSLATABLE.sub(" ", text))
    chinese, words = len(_CHINESE.findall(rest)), len(_LETTERS.findall(rest))
    if chinese and chinese >= words:
        return "already_chinese"
    return None if words else "no_letters"
