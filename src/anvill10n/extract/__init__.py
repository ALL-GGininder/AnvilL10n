"""從工作區抽取所有要翻譯的文字，寫成 l10n/strings.jsonl。"""

import hashlib
import json
import re
from collections.abc import Iterator
from dataclasses import dataclass, field
from pathlib import Path

from anvill10n import records
from anvill10n.extract import content, itemmodel, mcfunction, syntax, world
from anvill10n.extract.jsonfile import JsonError, LineIndex, Node, parse
from anvill10n.extract.packs import Pack, find_packs
from anvill10n.extract.players import Players
from anvill10n.nbt import NbtError
from anvill10n.nbt import parse as parse_nbt
from anvill10n.nbt.container import NbtFile, RegionFile, open_container
from anvill10n.profiles import PROFILES, Profile, Release, release_for
from anvill10n.records import PLACEHOLDER, Record
from anvill10n.refgraph import PAIR_KINDS, ReferenceGraph, swap_site
from anvill10n.textcomp import ComponentError
from anvill10n.textcomp.model import TextFormat
from anvill10n.workspace import locate, map_files, read_manifest, verify_original

_CHINESE = re.compile(r"[\u3400-\u9fff\uf900-\ufaff\U00020000-\U0003ffff]")
_LETTERS = re.compile(r"[A-Za-z\u00c0-\u024f]+")
_UNTRANSLATABLE = re.compile(r"\{(?:selector|score|keybind|nbt|translate|sprite|player|font|icon)\}")
_FUNCTION = re.compile(r"data/([^/]+)/(functions?)/(.+)\.mcfunction")
_REGISTRY = re.compile(r"data/([^/]+)/([a-z_]+)/(.+)\.json")
# 24w21a（資料包格式 45）起，這些資料夾的名稱由複數改成單數
_RENAMED = {
    "functions": "function",
    "advancements": "advancement",
    "loot_tables": "loot_table",
    "item_modifiers": "item_modifier",
    "predicates": "predicate",
    "recipes": "recipe",
    "structures": "structure",
}
_SINGULAR_FORMAT = 45
_LANG = re.compile(r"assets/([^/]+)/lang/en_us\.json")


GRAPH = "l10n/graph.json"  # 函式之間的呼叫關係，以及被機關拿來比對的文字
# 可以只替換名稱的語法 → pairs.swap 使用的容器
PAIR_FORMS = {
    "snbt:stored": "snbt",
    "snbt:component": "snbt",
    "json:component": "json",
    "json:stored": "json",
    "nbt:stored": "value",
}


@dataclass
class ExtractResult:
    records: list[Record]
    ignored: list[str] = field(default_factory=list)  # 這個版本用不到的檔案
    calls: dict[str, list[str]] = field(default_factory=dict)  # 函式檔 → 它呼叫的函式檔
    references: dict[str, list[dict]] = field(default_factory=dict)  # 被比對的文字 → 原因與位置
    pairs: dict[str, list[dict]] = field(default_factory=dict)  # 要成對改寫的名稱 → 比對條件的位置


def extract(workspace: Path) -> ExtractResult:
    """從原圖抽取文字並存檔。先前已有的譯文會保留。"""
    verify_original(workspace)
    result = Extractor(workspace).run()
    if (workspace / records.STRINGS).exists():
        _keep_translations(result.records, records.load(workspace))
    records.save(workspace, result.records)
    content = {"calls": result.calls, "references": result.references, "pairs": result.pairs}
    graph = json.dumps(content, ensure_ascii=False, indent=1)
    records.write_atomic(workspace / GRAPH, f"{graph}\n".encode())
    return result


# 先前已經有結論、重新抽取也不必再試的原因
_SETTLED = {records.MODEL_SKIP, records.SERVER_ERROR, records.REBUILD_FAILED}


# 抽取時由程式決定不翻的原因；其他的 skip 是使用者自己標的
_AUTOMATIC_SKIP = {"already_chinese", "no_letters", "custom_font", "has_zh_tw"}


def _keep_translations(new: list[Record], old: list[Record]) -> None:
    def is_settled(record: Record) -> bool:
        by_hand = record.status == records.SKIP and record.reason not in _AUTOMATIC_SKIP
        settled = record.status == records.GUARD_FAILED or record.reason in _SETTLED
        return record.translation is not None or settled or by_hand

    done = {record.uid: record for record in old if is_settled(record)}
    separate = {record.uid for record in old if record.separate}
    for record in new:
        record.separate = record.uid in separate and record.risk != "LOGIC_BOUND"
        previous = done.get(record.uid)
        # skip 的文字使用者可以自己填譯文；其他狀態（例如 logic_bound）改了也寫不進去
        if previous and previous.markup == record.markup and record.status in (records.PENDING, records.SKIP):
            record.translation = previous.translation
            record.status, record.reason = previous.status, previous.reason
            record.by, record.confirmed = previous.by, previous.confirmed


class Extractor:
    """讀取原圖；built 有值時改讀成品，成品裡沒有的檔案仍用原圖。"""

    def __init__(self, workspace: Path, built: Path | None = None) -> None:
        manifest = read_manifest(workspace)
        self.workspace, self.built = workspace, built
        self.files = map_files(workspace)
        self.profile: Profile = next(p for p in PROFILES if p.id == manifest["profile"])
        self.release: Release = release_for(manifest["data_version"])
        self.commands = mcfunction.CommandParser(self.release)
        self.packs = find_packs(self.files, self.profile, self.release, self.read)
        self._functions_by_id: dict[str, str] = {}  # quest:intro → 檔案
        self._calls: dict[str, list[str]] = {}  # 檔案 → 呼叫的函式
        self.references = ReferenceGraph(self.profile.text_format)
        self.players = Players()
        self.sources: dict[str, tuple[str, object]] = {}  # 名稱類紀錄的 uid →（語法, 原文）

    def run(self) -> ExtractResult:
        result = ExtractResult([])
        for pack in self.packs:
            result.ignored += pack.ignored
            result.records += self._pack_meta(f"{pack.prefix}pack.mcmeta")
            if pack.is_data:
                result.records += self._functions(pack, result.ignored)
                result.records += self._data_files(pack, result.ignored)
            else:
                result.records += self._lang(pack)
                self._item_models(pack)
        result.records += self._world(result)
        complete = not any(r.reason in ("damaged_chunk", "not_utf8") for r in result.records)
        self.references.mark(result.records, self._can_swap, complete)
        self.players.hide(result.records)
        for file, targets in sorted(self._calls.items()):
            found = [self._functions_by_id[name] for name in targets if name in self._functions_by_id]
            if found:
                result.calls[file] = list(dict.fromkeys(found))
        # 同一個位置的順序（單位、區塊內的先後）在產生時就已經固定
        result.records.sort(key=lambda r: (r.file, r.span or [0, 0]))
        result.ignored.sort()
        result.references = self.references.as_json()
        result.pairs = dict(sorted(self.references.pairs.items()))
        # 同一行有兩段都無法解析時，會記到同一個位置；留一筆就夠
        result.records = list({record.uid: record for record in reversed(result.records)}.values())[::-1]
        return result

    def _can_swap(self, record: Record) -> bool:
        """顯示的名稱能不能只替換文字、其餘不變。"""
        form, source = self.sources.get(record.uid, ("", None))
        try:
            swap_site({"form": form}, source, record.raw_text_joined, "名")
        except (ComponentError, KeyError, TypeError):
            return False
        return True

    def path(self, file: str) -> Path:
        return locate(self.workspace, self.files[file], self.built)

    def read_bytes(self, file: str) -> bytes:
        return self.path(file).read_bytes()

    def read(self, file: str) -> str:
        return self.read_bytes(file).decode("utf-8")

    # ------------------------------------------------------------ 各種來源

    def _functions(self, pack: Pack, ignored: list[str]) -> Iterator[Record]:
        for name, file in pack.files.items():
            if not (match := _FUNCTION.fullmatch(name)):
                continue
            if self._registry(match[2]) is None:
                ignored.append(file)
                continue
            self._functions_by_id[f"{match[1]}:{match[3]}"] = file
            yield from self._function(file, f"{match[1]}:{match[3]}")

    def _registry(self, folder: str) -> str | None:
        """資料夾對應的類型（單數）；這個版本不會讀取的資料夾回傳 None。"""
        plural = self.release.data_format[0] < _SINGULAR_FORMAT
        if folder in _RENAMED:
            return _RENAMED[folder] if plural else None
        return None if plural and folder in _RENAMED.values() else folder

    def _data_files(self, pack: Pack, ignored: list[str]) -> Iterator[Record]:
        """進度、戰利品表等 JSON 檔。"""
        for name, file in pack.files.items():
            if not (match := _REGISTRY.fullmatch(name)) or match[2] == "tags":
                continue
            registry = self._registry(match[2])
            if registry is None:
                ignored.append(file)
                continue
            source = _Source(self, file, registry, f"{registry} {match[1]}:{match[3]}")

            def fields(root: Node, registry=registry, file=file, source=source):
                for condition in [root] if registry == "predicate" else content.conditions_in(root):
                    self.references.add_value(
                        condition.plain(), "json_predicate", file,
                        locate=lambda path, node=condition: source.json_site(node.get(*path)),
                    )  # fmt: skip
                for found in content.find_in_registry(registry, root.plain()):
                    yield found.kind, f"json:{found.form}", None, root.get(*found.path)

            yield from source.json_fields(fields)

    def _item_models(self, pack: Pack) -> None:
        """依物品的說明等內容選擇模型的條件。依名稱選擇的不用處理，寫入時會加上譯名。"""
        for file in self.model_files(pack):
            try:
                root = parse(self.read(file).removeprefix("\ufeff"))
            except (ComponentError, UnicodeDecodeError):
                continue  # validate 會列出格式錯誤的檔案
            for condition in itemmodel.other_conditions(root):
                self.references.add_value(condition.plain(), "item_model", file)

    def model_files(self, pack: Pack) -> list[str]:
        """資源包裡依物品內容選擇模型的檔案。"""
        files = [file for name, file in pack.files.items() if itemmodel.FILE.fullmatch(name)]
        return [file for file in files if b"component" in self.read_bytes(file)]

    def _function(self, file: str, function: str) -> Iterator[Record]:
        source = _Source(self, file, "mcfunction", f"函式 {function}")
        if source.text is None:
            yield source.failure(1, "not_utf8")
            return
        for line in mcfunction.lines(source.text, self.release):
            where = f"{file}:{line.number}"
            self.players.read_command(line.text)
            self.commands.add_references(
                line.text, where, self.references,
                lambda start, end, line=line: {
                    "file": file, "line": line.number, "span": list(line.source_span(start, end)),
                },
            )  # fmt: skip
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
                if not fragment.syntax:
                    yield source.note(line.number, span, fragment.kind, records.MANUAL, "unknown_use", text)
                    continue
                try:
                    yield from source.fragment(line.number, span, fragment.kind, fragment.syntax, text)
                except ComponentError:
                    yield source.unparsed_line(line)

    def _pack_meta(self, file: str) -> Iterator[Record]:
        source = _Source(self, file, "pack_mcmeta", "資料包或資源包的說明")
        yield from source.json_fields(
            lambda root: [("pack_description", syntax.JSON, None, root.get("pack", "description"))]
        )

    # ------------------------------------------------------------ 世界存檔

    def _world(self, result: ExtractResult) -> Iterator[Record]:
        inactive = {file for pack in self.packs for file in pack.ignored}
        for file in sorted(self.files):
            kind = world.source_type(file, self.profile)
            if kind is None or file in inactive or file.startswith("@packs/"):
                continue
            if match := re.search(r"^datapacks/.+/data/[^/]+/([^/]+)/", file):
                if self._registry(match[1]) is None:
                    result.ignored.append(file)
                    continue
            source = _Source(self, file, kind, "", decode=False)
            container = self.open_container(file, self.read_bytes(file))
            for chunk, data in container.items():
                if kind in ("region", "entities") and not world.may_have_text(data):
                    continue
                yield from self._nbt(source, kind, chunk, data)
            for chunk, message in container.problems:
                yield source.damaged(chunk, message)

    def open_container(self, file: str, data: bytes) -> NbtFile | RegionFile:
        """data 是 file 的內容；同資料夾的 .mcc 檔也從同一份地圖讀取。"""
        folder = file.rpartition("/")[0]

        def read(name: str) -> bytes:
            if f"{folder}/{name}" in self.files:
                return self.read_bytes(f"{folder}/{name}")
            # 譯文變長後新增的檔案，原圖裡沒有
            beside = self.files[file].rpartition("/")[0]
            return locate(self.workspace, f"{beside}/{name}", self.built).read_bytes()

        return open_container(Path(file).name, data, read)

    def _nbt(self, source: "_Source", kind: str, chunk: int, data: bytes) -> Iterator[Record]:
        try:
            _, root = parse_nbt(data)
            text_format = world.text_format(root, self.profile.text_format)
            found = list(world.scan(kind, root))
        except (NbtError, UnicodeDecodeError) as error:
            yield source.damaged(chunk, str(error))
            return
        for item in found:
            if isinstance(item, world.Condition):
                place = {"file": source.file, "chunk": chunk, "form": "value"}
                if isinstance(item.value, str) and item.path:  # 1.21.1 以前的容器鎖是純字串，內容就是物品名稱
                    site = {**place, "path": list(item.path), "source": item.value}
                    self.references.add(item.value, item.reason, item.where, site)
                    continue
                self.references.add_value(
                    item.value, item.reason, item.where, text_format=text_format,
                    locate=lambda path, item=item: item.path and {
                        **place, "path": [*item.path, *path], "source": world.get_plain(item.value, path),
                    },
                )  # fmt: skip
            elif isinstance(item, world.PlayerName):
                self.players.add(item.name, item.source)
            elif isinstance(item, world.CommandText):
                self.players.read_command(item.text)
                offset = re.match(r"\s*/?", item.text).end()
                locate = None
                if item.path is not None:
                    place = {"file": source.file, "chunk": chunk, "path": list(item.path)}
                    locate = lambda start, end, place=place: {**place, "command": [start + offset, end + offset]}
                self.commands.add_references(item.text[offset:], item.where, self.references, locate)
                if item.path is not None:
                    yield from source.command_block(chunk, item, offset)
            else:
                yield from source.world_text(chunk, item, text_format)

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

    def __init__(
        self, extractor: Extractor, file: str, source_type: str, hint: str, *, decode: bool = True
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
        extra = {} if key is None else {"key": key}
        commands = self.extractor.commands
        fragment = syntax.parse(form, text, self.extractor.profile.text_format, commands.texts)
        return self._units(fragment, kind, form, span, {"line": line}, extra, text)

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
            return [self._record(anchor, None, "", item.value, "", status=records.MANUAL, reason="unknown_use")]
        try:
            fragment = syntax.open_value(item.form, item.value, text_format, self.extractor.commands.texts)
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
            text = mcfunction.loose_text(body) or body[:200]
            yield note("unparsed", records.UNPARSED, "syntax_error", text)
            return
        for fragment in fragments:
            text = body[fragment.start : fragment.end]
            if not fragment.syntax:
                yield note(fragment.kind, records.MANUAL, "unknown_use", text, fragment.start, fragment.end)
                continue
            here = {**place, "command": [fragment.start + offset, fragment.end + offset]}
            try:
                texts = syntax.parse(fragment.syntax, text, commands.text_format, commands.texts)
                yield from self._units(texts, fragment.kind, fragment.syntax, None, here, {}, text)
            except ComponentError:
                yield note("unparsed", records.UNPARSED, "syntax_error", text, fragment.start, fragment.end)

    def damaged(self, chunk: int, message: str) -> Record:
        """無法讀取的區塊；內容原樣保留。"""
        anchor = {"line": 0, "at": f"區塊 {chunk}", "chunk": chunk, "kind": "unparsed", "unit": 0}
        return self._record(anchor, None, "", message, "", status=records.UNPARSED, reason="damaged_chunk")

    def _units(self, fragment, kind: str, form: str, span, place: dict, extra: dict, source) -> list[Record]:
        found = []
        for index, unit in enumerate(fragment.units()):
            if not unit.text.strip():
                continue
            anchor = {**place, "kind": unit.kind or kind, "unit": index, **extra}
            if unit.fonts:
                anchor["fonts"] = [list(item) for item in unit.fonts]
            reason = skip_reason(unit.text)
            record = self._record(
                anchor, span, form, unit.text, unit.markup,
                status=records.SKIP if reason else records.PENDING, reason=reason,
            )  # fmt: skip
            found.append(record)
            if index == 0 and record.kind in PAIR_KINDS and form in PAIR_FORMS:
                self.extractor.sources[record.uid] = PAIR_FORMS[form], source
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
        place = span or (anchor.get("chunk"), anchor.get("paths"), *anchor.get("command", ()))
        identity = "\0".join(map(str, (self.file, anchor["kind"], place, anchor["unit"])))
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
    if words:
        return None
    return "custom_font" if "{font}" in text else "no_letters"
