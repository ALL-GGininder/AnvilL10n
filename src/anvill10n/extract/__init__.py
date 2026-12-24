"""從工作區抽取所有要翻譯的文字，寫成 l10n/strings.jsonl。"""

import hashlib
import json
import re
from collections.abc import Callable, Iterator
from dataclasses import dataclass, field, replace
from pathlib import Path

from anvill10n import nbtlib_light  # nbtlib_light 要在 mecha 之前  # noqa: F401
from anvill10n.common.errors import WorkspaceError
from anvill10n.common.files import write_atomic
from anvill10n.extract import content, itemmodel, mcfunction, players, syntax, world
from anvill10n.extract.jsonfile import JsonError, LineIndex, Node, parse
from anvill10n.extract.packs import Pack, find_packs
from anvill10n.extract.players import Players
from anvill10n.extract.refgraph import COMPARABLE, PAIR_KINDS, ReferenceGraph, swap_site
from anvill10n.nbt import NbtError
from anvill10n.nbt import parse as parse_nbt
from anvill10n.nbt.container import NbtFile, RegionFile, open_container
from anvill10n.profiles import PROFILES, Profile, Release, release_for
from anvill10n.textcomp import ComponentError
from anvill10n.textcomp.markup import PLACEHOLDER, TRANSLATE_KEY
from anvill10n.textcomp.model import TextFormat
from anvill10n.workspace import locate, map_files, read_manifest, records, verify_original
from anvill10n.workspace.records import NAME_KINDS, Record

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
_ANY_LANG = re.compile(r"assets/([^/]+)/lang/(\w+)\.json")
_CREDITS = "assets/minecraft/texts/credits.json"
_TEXT_FILE = re.compile(r"assets/minecraft/texts/(splashes|end|postcredits)\.txt")
_SOUNDS = re.compile(r"assets/([^/]+)/sounds\.json")
_UUID = re.compile(r"[0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}")
_TOKEN = re.compile(r"[A-Za-z0-9_.+\-]+")

# 只列出、不翻譯的原因；其他的是 unknown_use
_LISTED = {
    "score_holder": "score_holder",
    "dialog_initial": "input_value",
    "dialog_option": "input_value",
    "dialog_template": "macro",
}

GRAPH = "l10n/graph.json"  # 函式之間的呼叫關係，以及被機關拿來比對的文字
# 世界存檔裡的玩家名稱從哪裡來，給人看的說明
_PLAYER_FROM = {
    players.SURE: "世界存檔裡的玩家資料或頭顱",
    players.SCORE: "記分板的分數或隊伍成員",
    players.AUTHOR: "世界存檔裡書的作者",
}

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
    hidden: dict[str, dict] = field(default_factory=dict)  # 因為玩家名稱遮住的文字，見 records.HIDDEN_TEXTS
    players: list[str] = field(default_factory=list)  # 找到的玩家名稱


def extract(workspace: Path) -> ExtractResult:
    """從原圖抽取文字並存檔。先前已有的譯文會保留。"""
    verify_original(workspace)
    result = Extractor(workspace).run()
    if (workspace / records.STRINGS).exists():
        old = records.load(workspace)
        allowed = {record.uid for record in old if record.allowed}
        for record in result.records:
            if record.uid in allowed and record.uid in result.hidden:
                records.show(record, result.hidden[record.uid])
        _keep_translations(result.records, old)
    hidden = json.dumps(result.hidden, ensure_ascii=False, indent=1)
    write_atomic(workspace / records.HIDDEN_TEXTS, f"{hidden}\n".encode("utf-8", "surrogatepass"))
    players.save_names(workspace, result.players)
    records.save(workspace, result.records)
    content = {"calls": result.calls, "references": result.references, "pairs": result.pairs}
    graph = json.dumps(content, ensure_ascii=False, indent=1)
    write_atomic(workspace / GRAPH, f"{graph}\n".encode())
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


# 遊戲存的區塊很少超過 8 MB；很多個這麼大的，多半是壓縮炸彈，讀完要好幾分鐘
_HUGE_CHUNK = 8 * 1024**2
_MAX_HUGE = 1024**3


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
        self.lang_keys = self._lang_keys()
        self.wholes: dict[str, str] = {}  # 有一部分用翻譯鍵寫成的文字：uid → 完整的內容
        self.named_by_key: set[str] = set()  # 名稱是翻譯鍵，而且語言檔有這個鍵：由語言檔翻譯，地圖裡的不會改
        self._copied: set[str] = {"CustomName"}  # 內容是名稱的欄位；function … with entity 直接有 CustomName
        self._macros: list[tuple[str, str, frozenset[str]]] = []  # （位置, 整行, 用在文字以外的變數）
        self._displayed: set[str] = set()  # 顯示在側邊欄的記分項目
        self._holders: dict[str, list[tuple[str, Record]]] = {}  # 分數的名稱 → [（記分項目, 紀錄）]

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
                result.records += self._resource_texts(pack)
                self._item_models(pack)
        result.records += self._world(result)
        result.records += self._score_holders()
        self._macro_names(result.records)
        complete = not any(r.reason in ("damaged_chunk", "not_utf8") for r in result.records)
        self.references.mark(result.records, self._can_swap, complete, self.wholes)
        result.hidden = self.players.hide(result.records)
        result.players = list(self.players.names)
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
        if record.anchor.get("hover"):  # 滑鼠提示裡的物品沒有機關會比對，照一般的方式換上譯名
            return True
        if record.raw_text_joined.strip() in self.named_by_key:
            return False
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
            if registry == "worldgen":
                registry = f"worldgen/{match[3].partition('/')[0]}"

            def fields(root: Node, registry=registry, file=file, source=source):
                value = root.plain()
                for command in content.commands_in(value):
                    self._read_command(command, file)
                for name, origin in players.names_in(value):
                    self.players.add(name, origin, f"{file} 的頭顱或書的作者")
                for target in players.targets_in(value):
                    self._read_target(target, file)
                for condition in [root] if registry == "predicate" else content.conditions_in(root):
                    self.references.add_value(
                        condition.plain(), "json_predicate", file,
                        locate=lambda path, node=condition: source.json_site(node.get(*path)),
                    )  # fmt: skip
                found = list(content.find_in_registry(registry, value))
                for item in (*found, *content.unknown_texts(value, found)):
                    yield item.kind, f"json:{item.form}" if item.form else "", None, root.get(*item.path)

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
            self._read_scores(source, line.text, line.number, line.source_span(0, len(line.text)))
            self._copied |= self.commands.names_copied(line.text)
            self._read_players(line.text, f"{file} 第 {line.number} 行的指令")
            self.commands.add_references(
                line.text, where, self.references,
                lambda start, end, line=line: {
                    "file": file, "line": line.number, "span": list(line.source_span(start, end)),
                },
            )  # fmt: skip
            if self.commands.is_macro(line.text):
                macro = self.commands.macro(line.text)
                self._macros.append((where, line.text, macro.bound))
                if macro.text:
                    span = line.source_span(0, len(line.text))
                    yield source.note(line.number, span, "macro", records.MANUAL, "macro", macro.text)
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
                    reason = _LISTED.get(fragment.kind, "unknown_use")
                    yield source.note(line.number, span, fragment.kind, records.MANUAL, reason, fragment.text)
                    continue
                try:
                    yield from source.fragment(line.number, span, fragment.kind, fragment.syntax, text)
                except ComponentError:
                    yield source.unparsed_line(line)

    # ------------------------------------------------------------ 分數的名稱、巨集用到的名稱

    def _read_command(self, command: str, where: str) -> None:
        """資料裡的指令：登記比對的文字與玩家名稱。位置不固定，所以用到的名稱都不能改寫。"""
        self._read_players(command, f"{where} 的指令")
        self._copied |= self.commands.names_copied(command)
        if self.commands.is_macro(command):
            self._macros.append((where, command, self.commands.macro(command).bound))
        self.commands.add_references(command, where, self.references)

    def _read_players(self, command: str, where: str) -> None:
        self.players.read_command(self.commands.targets(command), where)

    def _read_target(self, target: str, where: str) -> None:
        """文字元件裡的選擇器。"""
        self.players.read_command(self.commands.targets(f"kill {target}"), f"{where} 的文字")

    def _read_scores(self, source: "_Source", command: str, line: int, span: tuple[int, int]) -> None:
        holders, displayed = self.commands.scores(command)
        self._displayed |= displayed
        for name, objective in holders:
            self._add_holder(name, objective, lambda: source.note(
                line, span, "score_holder", records.MANUAL, _LISTED["score_holder"], name,
            ))  # fmt: skip

    def _add_holder(self, name: str, objective: str, note: Callable[[], Record]) -> None:
        """實體的 UUID，以及 # 開頭（不顯示）的不列。"""
        if name[:1] == "#" or not re.search(r"[A-Za-z]{2}", name) or _UUID.fullmatch(name):
            return
        known = self._holders.setdefault(name, [])
        if objective not in (other for other, _ in known):
            known.append((objective, note()))

    def _score_holders(self) -> Iterator[Record]:
        """顯示在側邊欄的假玩家名稱。所有指令都要一起改，所以只列出來；同一個名稱只列一次。"""
        for name, found in self._holders.items():
            if not self.players.may_be_player(name):
                yield from [record for objective, record in found if objective in self._displayed][:1]

    def _macro_names(self, found: list[Record]) -> None:
        """名稱複製到 storage 之後，巨集可能拿來組成函式名稱等代號；用到的名稱不能翻譯。"""
        names = {record.raw_text_joined.strip() for record in found if record.kind in PAIR_KINDS}
        for where, line, bound in self._macros:
            for variable in bound & self._copied:
                calls = re.findall(rf"\bfunction\s+(?!#)([^\s{{]*\$\({variable}\)[^\s{{]*)", line)
                if calls and line.count(f"$({variable})") == sum(call.count(f"$({variable})") for call in calls):
                    used = {name for call in calls for name in names if self._calls_function(call, variable, name)}
                else:
                    used = {name for name in names if _TOKEN.fullmatch(name)}
                for name in used:
                    self.references.add(name, "macro_variable", where)

    def _calls_function(self, call: str, variable: str, name: str) -> bool:
        parts = re.split(r"(\$\(\w+\))", call)
        pattern = "".join(
            re.escape(name) if part == f"$({variable})" else ".*" if part.startswith("$(") else re.escape(part)
            for part in parts
        )
        return any(re.fullmatch(pattern, function) for function in self._functions_by_id)

    def _pack_meta(self, file: str) -> Iterator[Record]:
        source = _Source(self, file, "pack_mcmeta", "資料包或資源包的說明")
        yield from source.json_fields(
            lambda root: [("pack_description", syntax.JSON, None, root.get("pack", "description"))]
        )

    # ------------------------------------------------------------ 世界存檔

    def _world(self, result: ExtractResult) -> Iterator[Record]:
        inactive = {file for pack in self.packs for file in pack.ignored}
        huge = 0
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
                huge += len(data) if len(data) > _HUGE_CHUNK else 0
                if huge > _MAX_HUGE:
                    raise WorkspaceError(
                        f"地圖裡特別大的區塊解壓後合計超過 {_MAX_HUGE // 1024**3} GB（例如 {file}），拒絕匯入。"
                        "請確認地圖是從可信的地方取得的"
                    )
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
                self.players.add(item.name, item.source, _PLAYER_FROM[item.source])
            elif isinstance(item, world.Selector):
                self._read_target(item.value, item.where)
            elif isinstance(item, world.Displayed):
                self._displayed.add(item.objective)
            elif isinstance(item, world.ScoreHolder):
                text = world.WorldText("score_holder", "", (item.path,), item.name, "記分板的分數")
                self._add_holder(
                    item.name, item.objective, lambda text=text: source.world_text(chunk, text, text_format)[0]
                )
            elif isinstance(item, world.CommandText):
                self._read_players(item.text, f"{item.where} 的指令")
                self._copied |= self.commands.names_copied(item.text)
                offset = re.match(r"\s*/?", item.text).end()
                locate = None
                if item.path is not None:
                    place = {"file": source.file, "chunk": chunk, "path": list(item.path)}
                    locate = lambda start, end, place=place: {**place, "command": [start + offset, end + offset]}
                self.commands.add_references(item.text[offset:], item.where, self.references, locate)
                if item.path is not None:
                    source.hint = item.where
                    self._read_command_block_scores(source, chunk, item, offset)
                    yield from source.command_block(chunk, item, offset)
            elif item.form or item.kind == "score_holder":
                yield from source.world_text(chunk, item, text_format)
            elif text := self.commands.listed(item.kind, item.value):
                yield from source.world_text(chunk, replace(item, value=text), text_format)

    def _read_command_block_scores(self, source: "_Source", chunk: int, item: world.CommandText, offset: int) -> None:
        holders, displayed = self.commands.scores(item.text[offset:])
        self._displayed |= displayed
        for name, objective in holders:
            text = world.WorldText("score_holder", "", (item.path,), name, item.where)
            self._add_holder(name, objective, lambda text=text: source.world_text(chunk, text, "snbt")[0])

    # ------------------------------------------------------------ 資源包

    def _lang_keys(self) -> set[str]:
        """資源包的語言檔裡所有的鍵。"""
        found: set[str] = set()
        for pack in self.packs:
            for name, file in pack.files.items() if not pack.is_data else ():
                if _ANY_LANG.fullmatch(name):
                    found |= self._keys(file)
        return found

    def _keys(self, file: str | None) -> set[str]:
        try:
            root = parse(self.read(file).removeprefix("\ufeff")) if file else None
        except (ComponentError, UnicodeDecodeError, FileNotFoundError):
            return set()
        return set(root.value) if root and isinstance(root.value, dict) else set()

    def _resource_texts(self, pack: Pack) -> Iterator[Record]:
        """字幕、標題畫面的短句、終界詩與製作名單；其他地區的英文語言檔只列出來。"""
        for name, file in pack.files.items():
            if match := _SOUNDS.fullmatch(name):
                yield from self._resource_json(file, f"音效字幕 {match[1]}", content.sound_subtitles)
            elif name == _CREDITS:
                yield from self._resource_json(file, "製作名單", content.credits)
            elif match := _TEXT_FILE.fullmatch(name):
                yield from _Source(self, file, "resource_text", f"texts/{match[1]}.txt").text_lines(match[1])
            elif (match := _ANY_LANG.fullmatch(name)) and match[2].startswith("en_") and match[2] != "en_us":
                yield from self._other_english(pack, file, match[1])

    def _resource_json(self, file: str, hint: str, find) -> Iterator[Record]:
        def fields(root: Node):
            value = root.plain()
            for name in content.credited_names(value):
                self.players.add(name, players.AUTHOR, "製作名單")
            for item in find(value):
                yield item.kind, f"json:{item.form}", None, root.get(*item.path)

        yield from _Source(self, file, "resource_text", hint).json_fields(fields)

    def _other_english(self, pack: Pack, file: str, namespace: str) -> Iterator[Record]:
        """只寫在 en_gb.json 等檔案裡的鍵；繁體中文的玩家看不到這個檔案，會直接看到鍵的名稱。"""
        known = self._keys(pack.files.get(f"assets/{namespace}/lang/en_us.json"))
        known |= self._existing_translations(pack, namespace)

        def fields(root: Node):
            for key, node in root.value.items() if isinstance(root.value, dict) else ():
                if key not in known and isinstance(node.value, str) and skip_reason(node.value) is None:
                    yield "other_locale", "", key, node

        yield from _Source(self, file, "lang", f"語言檔 {namespace}").json_fields(fields)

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
        return self._keys(pack.files.get(f"assets/{namespace}/lang/zh_tw.json"))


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
            if not form:
                if text := node.value if kind == "other_locale" else self.extractor.commands.listed(kind, node.value):
                    reason = kind if kind == "other_locale" else _LISTED.get(kind, "unknown_use")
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
            reason = _LISTED.get(item.kind, "unknown_use")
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
                reason = _LISTED.get(fragment.kind, "unknown_use")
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
        for index, unit in enumerate(fragment.units()):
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
