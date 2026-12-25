"""用原圖與譯文組出成品的內容。

每個檔案都從原圖重新組出來，所以同樣的輸入一定得到相同的結果。只替換文字所在的片段，檔案
的其他部分一個位元組都不動。這裡只計算內容；寫入與換上成品在 build.py。
"""

import json
import re
from collections import defaultdict
from collections.abc import Collection, Iterable, Mapping, Sequence
from dataclasses import dataclass, field
from pathlib import Path

from anvill10n.common.errors import WorkspaceError
from anvill10n.extract import GRAPH, PAIR_FORMS, Extractor, itemmodel, mcfunction, syntax
from anvill10n.extract.jsonfile import parse, parse_lang
from anvill10n.extract.refgraph import PAIR_KINDS, swap_site
from anvill10n.extract.world import get_plain, source_type
from anvill10n.nbt import NbtError, Tag, from_plain, replace_at, to_plain
from anvill10n.nbt import parse as parse_nbt
from anvill10n.nbt import write as write_nbt
from anvill10n.textcomp import ComponentError, MarkupError, dumps
from anvill10n.textcomp.markup import visible_text
from anvill10n.workspace import RAW, read_original, records
from anvill10n.workspace.records import NAME_KINDS, Record, sha256

BATCHES = {
    1: "語言檔、字幕等資源包的文字，與資料包、資源包的說明",
    2: "資料包中顯示給玩家的文字",
    3: "世界存檔：告示牌、書、容器、實體、記分板",
    4: "命令方塊的文字，以及機關使用的名稱（顯示與比對一起改）",
}
MAX_COMMAND = 32_500  # 命令方塊的指令長度上限
_WORLD = ("region", "entities", "level", "scoreboard", "playerdata", "storage", "structure", "map")
_BATCH_OF = {"lang": 1, "pack_mcmeta": 1, "resource_text": 1, **dict.fromkeys(_WORLD, 3)}  # 其餘都是資料包的內容，屬於第 2 批
_UNUSABLE = (records.REBUILD_FAILED, records.SERVER_ERROR)  # 先前就放不回去的譯文
_LANG = re.compile(r".*assets/[^/]+/lang/en_us\.json")


# 保留英文的原因
DOES_NOT_FIT = "譯文放不回地圖，保留原文"
NAME_DOES_NOT_FIT = "有一處放不下這個譯名，整組保留英文"
NAME_HAS_BACKSLASH = "譯名裡有反斜線（\\），指令沒辦法比對這種名稱，整組保留英文；請把反斜線拿掉"
NAME_IS_INCOMPLETE = "有一處還沒有譯文，整組保留英文"
NAME_IS_LOCKED = "機關會比對這個名稱，而且有地方無法一起改，整組保留英文"
NAME_IS_MIXED = "各處的譯名不同，整組保留英文；請在名稱表決定一個譯名"


class _NameFailed(Exception):
    """名稱有一處改不動。"""

    def __init__(self, names: Iterable[str]) -> None:
        self.names = set(names)


class FileFailed(Exception):
    """整個檔案都不能寫入譯文；訊息是原因。"""


@dataclass
class Composed:
    files: dict[str, bytes] = field(default_factory=dict)  # 和原圖不同的檔案：存放的位置 → 內容
    written: dict[str, str] = field(default_factory=dict)  # uid → 寫入的譯文
    failed: list[Record] = field(default_factory=list)  # 這次才發現組不回去的
    kept_english: list[dict] = field(default_factory=list)  # 整組保留英文的名稱，以及放不回去的譯文：name、reason


def _why_unfit(group: Iterable[Record]) -> str:
    """同一個名稱放不回去的原因；選擇器解析不了含有反斜線的名稱。"""
    return NAME_HAS_BACKSLASH if any("\\" in (record.translation or "") for record in group) else NAME_DOES_NOT_FIT


def batch_of(record: Record) -> int:
    if "command" in record.anchor or record.risk == "LOGIC_BOUND":
        return 4
    return _BATCH_OF.get(record.source_type, 2)


class Patcher:
    """found、pairs 省略時讀工作區目前的內容。"""

    def __init__(self, workspace: Path, found: list[Record] | None = None, pairs: dict | None = None) -> None:
        self.workspace = workspace
        self.extractor = Extractor(workspace)
        self.files = self.extractor.files
        self.records = records.load(workspace) if found is None else found
        self.pairs: dict[str, list[dict]] = load_pairs(workspace) if pairs is None else pairs
        self.batches: set[int] = set()
        self.names: dict[str, str] = {}  # 這次要成對改寫的名稱 → 譯名
        self.kept: dict[str, str] = {}  # 整組保留英文的名稱 → 原因

    def compose(self, batches: Collection[int]) -> Composed:
        """組出選擇的批次；一個名稱有一處改不動時，所有地方都保留英文。"""
        self.batches = set(batches)
        self.kept = self._inconsistent_names()
        self.names = self._active_pairs()
        self.sites: dict[str, list[tuple[str, dict]]] = defaultdict(list)  # 檔案 → [（名稱, 比對條件的位置）]
        for name in self.names:
            for site in self.pairs[name]:
                self.sites[site["file"]].append((name, site))
        by_file: dict[str, list[Record]] = defaultdict(list)
        for record in self.records:
            by_file[record.file].append(record)

        self._written: dict[str, dict[str, str]] = {}  # 檔案 → uid → 譯文
        self._failed: dict[str, dict[str, tuple[Record, str]]] = {}
        outputs: dict[str, dict[str, bytes]] = {}
        order = list(dict.fromkeys([*by_file, *sorted(self.sites)]))
        waiting = order
        while waiting:
            again = set()
            for file in waiting:
                self._written[file], self._failed[file] = {}, {}
                try:
                    outputs[file] = self._file(file, by_file[file])
                except _NameFailed as error:
                    again |= {file, *self._keep_names(error.names)}
            waiting = [file for file in order if file in again]
        return self._result(outputs)

    def _result(self, outputs: Mapping[str, dict[str, bytes]]) -> Composed:
        written = {uid: text for texts in self._written.values() for uid, text in texts.items()}
        files = {stored: data for group in outputs.values() for stored, data in group.items()}
        for file in self.model_files():
            files[self.files[file]] = self.item_model(file, written)[0].encode("utf-8")
        failed = {uid: entry for found in self._failed.values() for uid, entry in found.items()}
        reasons = {}
        for record in self.records:
            if batch_of(record) not in self.batches:
                continue
            if record.uid in failed:
                reason = failed[record.uid][1]
            elif record.kind in NAME_KINDS and record.name in self.kept:
                reason = self.kept[record.name]
            elif record.reason in _UNUSABLE:
                reason = _why_unfit([record]) if record.kind in NAME_KINDS else DOES_NOT_FIT
            else:
                continue
            reasons[record.raw_text_joined, reason] = None
        broken = {name for name, reason in self.kept.items() if reason in (NAME_DOES_NOT_FIT, NAME_HAS_BACKSLASH)}
        return Composed(
            {stored: data for stored, data in sorted(files.items()) if data != self._imported(stored)},
            dict(sorted(written.items())),
            [
                record for record in self.records
                if record.uid in failed or (
                    record.kind in NAME_KINDS and record.name in broken and record.status == records.TRANSLATED
                )
            ],
            [{"name": name, "reason": reason} for name, reason in reasons],
        )  # fmt: skip

    def _imported(self, stored: str) -> bytes | None:
        try:
            return read_original(self.workspace, stored)
        except FileNotFoundError:
            return None  # 新增的檔案

    # ------------------------------------------------------------ 名稱

    def _inconsistent_names(self) -> dict[str, str]:
        """同一個名稱要在所有地方都有相同的譯名才寫入；回傳不能寫入的名稱與原因。"""
        groups: dict[str, list[Record]] = defaultdict(list)
        for record in self.records:
            if record.kind in NAME_KINDS and record.status != records.UNPARSED:
                groups[record.name].append(record)
        found = {}
        for name, group in groups.items():
            if any(record.status == records.LOGIC_BOUND for record in group):
                found[name] = NAME_IS_LOCKED
                continue
            shown = {
                visible_text(record.translation).strip() if record.status == records.TRANSLATED else None
                for record in group
            }
            if shown == {None}:
                continue  # 沒有譯文可以寫
            if None in shown:
                unusable = any(record.reason in _UNUSABLE for record in group)
                found[name] = _why_unfit(group) if unusable else NAME_IS_INCOMPLETE
            elif len(shown) > 1:
                found[name] = NAME_IS_MIXED
        return found

    def _active_pairs(self) -> dict[str, str]:
        """這次要成對改寫的名稱 → 譯名；顯示與比對屬於同一批。"""
        found = {
            record.raw_text_joined: visible_text(record.translation).strip()
            for record in self.records
            if record.risk == "LOGIC_BOUND" and self._is_ready(record)
        }
        return {name: target for name, target in found.items() if name in self.pairs}

    def _keep_names(self, names: Iterable[str]) -> set[str]:
        """這些名稱改成保留英文；回傳要重新組的檔案。"""
        files = set()
        for name in names:
            self.kept[name] = _why_unfit(r for r in self.records if r.kind in NAME_KINDS and r.name == name)
            self.names.pop(name, None)
            files |= {record.file for record in self.records if record.kind in NAME_KINDS and record.name == name}
            files |= {site["file"] for site in self.pairs.get(name, ())}
        return files

    def _is_ready(self, record: Record) -> bool:
        return (
            record.status == records.TRANSLATED
            and batch_of(record) in self.batches
            and not (record.kind in NAME_KINDS and record.name in self.kept)
        )

    # ------------------------------------------------------------ 一個檔案

    def _file(self, file: str, found: list[Record]) -> dict[str, bytes]:
        wanted = [record for record in found if self._is_ready(record)]
        self._sites = [(name, site) for name, site in self.sites.get(file, ()) if name in self.names]
        if not wanted and not self._sites:
            return {}
        if wanted and wanted[0].source_type == "lang":
            try:
                return self._language_file(file, wanted)
            except FileFailed as error:
                self._written[file] = {}
                self._failed[file] = {record.uid: (record, str(error)) for record in wanted}
                return {}
        if source_type(file, self.extractor.profile):
            return self._world_file(file, wanted)
        return self._replaced(file, wanted)

    def model_files(self) -> list[str]:
        """資源包裡依名稱選擇模型的檔案；格式錯誤的留給 validate 回報。"""
        found = []
        for file in (f for pack in self.extractor.packs if not pack.is_data for f in self.extractor.model_files(pack)):
            try:
                if itemmodel.names_in(self._original(file, []).decode("utf-8")):
                    found.append(file)
            except (ComponentError, UnicodeDecodeError):
                continue
        return found

    def item_model(self, file: str, written: Mapping[str, str]) -> tuple[str, list[itemmodel.Clash]]:
        """依寫進成品的名稱，組出模型檔的內容。"""
        names: dict[str, set[str]] = defaultdict(set)
        for record in self.records:
            if record.uid in written and record.kind in PAIR_KINDS:
                names[record.markup].add(written[record.uid])
        original = self._original(file, []).decode("utf-8")
        return itemmodel.add_names(original, names, self.extractor.profile.text_format)

    # ------------------------------------------------------------ 成對改寫的名稱

    def _swap(self, record: Record, source):
        """只替換名稱，其餘寫法不變，比對時兩邊才會一致。"""
        name = record.raw_text_joined
        if name not in self.names:
            raise _NameFailed([record.name])
        try:
            return swap_site({"form": PAIR_FORMS[record.syntax]}, source, name, self.names[name])
        except ComponentError as error:
            raise _NameFailed([name]) from error

    def _swap_condition(self, name: str, site: dict, source):
        if source != site["source"]:
            raise WorkspaceError(f"{site['file']} 和抽取時的內容不同，請重新執行 extract")
        try:
            return swap_site(site, source, name, self.names[name])
        except ComponentError as error:
            raise _NameFailed([name]) from error

    def _original(self, file: str, found: Sequence[Record]) -> bytes:
        """檔案在原圖裡的內容。"""
        data = read_original(self.workspace, self.files[file])
        if found and sha256(data) != found[0].file_sha256:
            raise WorkspaceError(f"{file} 和抽取時的內容不同，請重新執行 extract")
        return data

    # ------------------------------------------------------------ 原地替換

    def _replaced(self, file: str, found: list[Record]) -> dict[str, bytes]:
        text = self._original(file, found).decode("utf-8")
        groups: dict[tuple[int, int], list[Record]] = defaultdict(list)
        for record in found:
            groups[tuple(record.span)].append(record)
        sites = {tuple(site["span"]): (name, site) for name, site in self._sites}
        starts = {}
        if file.endswith(".mcfunction"):
            starts = {line.number: line.pieces[0][1] for line in mcfunction.lines(text, self.extractor.release)}
        for span in sorted([*groups, *sites], reverse=True):  # 由後往前，前面的位置才不會跑掉
            if span in sites:
                name, site = sites[span]
                source = text[slice(*span)]
                if starts:
                    source = mcfunction.join_lines(source)
                changed = text[: span[0]] + self._swap_condition(name, site, source) + text[span[1] :]
                if not self._line_is_valid(changed, starts.get(site["line"])):
                    raise _NameFailed([name])
                text = changed
                continue
            group = groups[span]
            changed = self._rebuild(text, span, group, starts.get(group[0].line))
            if changed is None:
                self._fail(group)
                continue
            text = changed
            self._done(group)
        return {self.files[file]: text.encode("utf-8")}

    def _rebuild(
        self, text: str, span: tuple[int, int], group: list[Record], line_start: int | None
    ) -> str | None:
        """替換一個片段；組出來的內容無法通過解析時回傳 None。line_start 是指令那一行的開頭。"""
        start, end = span
        source = text[start:end]
        if line_start is not None:
            source = mcfunction.join_lines(source)
        try:
            replacement = self._rebuild_text(source, group)
        except (ComponentError, MarkupError):
            return None
        changed = text[:start] + replacement + text[end:]
        return changed if self._line_is_valid(changed, line_start) else None

    def _line_is_valid(self, text: str, line_start: int | None) -> bool:
        if line_start is None:
            return True
        line = next(mcfunction.lines(text[line_start:], self.extractor.release))
        return self.extractor.commands.parse(line.text) is not None

    def _rebuild_text(self, source: str, group: list[Record]) -> str:
        """用譯文重建指令或文字檔裡的一個片段。"""
        if _is_pair(group[0]):
            return self._swap(group[0], source)
        text_format = self.extractor.profile.text_format
        return self._rebuilt(syntax.parse(group[0].syntax, source, text_format, self.extractor.commands), group)

    def _rebuilt(self, fragment: syntax.Fragment, group: list[Record]):
        """滑鼠提示裡的物品名稱如果和機關的名稱相同，也用同一個譯名。"""
        for record in group:
            if record.risk == "LOGIC_BOUND" and record.raw_text_joined not in self.names:
                raise _NameFailed([record.name])
        return _rebuild(fragment, group)

    def _done(self, group: Iterable[Record]) -> None:
        for record in group:
            self._written[record.file][record.uid] = record.translation

    def _fail(self, group: Sequence[Record]) -> None:
        """這一段組不回去。名稱要整組一起保留英文，其他文字只留這一段。"""
        if names := {record.name for record in group if record.kind in NAME_KINDS}:
            raise _NameFailed(names)
        for record in group:
            self._failed[record.file][record.uid] = record, DOES_NOT_FIT

    # ------------------------------------------------------------ 世界存檔

    def _world_file(self, file: str, found: list[Record]) -> dict[str, bytes]:
        """只重寫有譯文的區塊；區塊裡也只有文字所在的位置會變。"""
        data = self._original(file, found)
        container = self.extractor.open_container(file, data)
        chunks: dict[int, dict[str, list[Record]]] = defaultdict(lambda: defaultdict(list))
        for record in found:
            chunks[record.anchor["chunk"]][json.dumps(record.anchor["paths"])].append(record)
        sites: dict[int, dict[str, list[tuple[str, dict]]]] = defaultdict(lambda: defaultdict(list))
        for name, site in self._sites:
            sites[site["chunk"]][json.dumps([site["path"]])].append((name, site))
            chunks[site["chunk"]][json.dumps([site["path"]])]  # 只有比對條件的地方也要處理
        changed = {}
        for chunk, content in container.items():
            if chunk not in chunks:
                continue
            root_name, root = parse_nbt(content)
            for key, group in chunks.pop(chunk).items():
                here = sites[chunk][key]
                if any("command" in site for _, site in here) or (group and "command" in group[0].anchor):
                    self._replace_command(root, tuple(json.loads(key)[0]), group, here)
                    continue
                for name, site in here:  # 容器鎖
                    path = tuple(site["path"])
                    replace_at(root, path, self._swap_condition(name, site, _plain_at(root, path)))
                if not group:
                    continue
                try:
                    self._replace_in_nbt(root, group)
                except (ComponentError, MarkupError, NbtError, LookupError):
                    self._fail(group)
                    continue
                self._done(group)
            changed[chunk] = write_nbt(root_name, root)
        output, externals = container.write(changed)
        folder = self.files[file].rpartition("/")[0]
        return {self.files[file]: output, **{f"{folder}/{name}": extra for name, extra in externals.items()}}

    def _replace_in_nbt(self, root: Tag, group: list[Record]) -> None:
        anchor, form = group[0].anchor, group[0].syntax.removeprefix("nbt:")
        paths = [tuple(path) for path in anchor["paths"]]
        values = [_plain_at(root, path) for path in paths]
        value = values[0] if len(paths) == 1 else values
        if _is_pair(group[0]):
            replace_at(root, paths[0], self._swap(group[0], value))
            return
        changed = self._rebuilt(syntax.open_value(form, value, anchor["format"], self.extractor.commands), group)
        if anchor["format"] == "json":
            changed = syntax.same_type_lists(changed)
        outputs = [changed] if len(paths) == 1 else changed
        for output in outputs:  # 全部轉換成功才動手，避免只改到一半
            from_plain(output)
        for path, output in zip(paths, outputs, strict=True):
            replace_at(root, path, output)

    def _replace_command(self, root: Tag, path: tuple, found: list[Record], sites: list[tuple[str, dict]]) -> None:
        """換掉一個命令方塊裡的文字；一段組不回去時，其他段照常處理。"""
        command = _plain_at(root, path)
        commands = self.extractor.commands
        groups: dict[tuple[int, int], list[Record]] = defaultdict(list)
        for record in found:
            groups[tuple(record.anchor["command"])].append(record)
        conditions = {tuple(site["command"]): (name, site) for name, site in sites}
        for start, end in sorted([*groups, *conditions], reverse=True):
            source, name = command[start:end], None
            if (start, end) in conditions:
                name, site = conditions[start, end]
                text = self._swap_condition(name, site, source)
            else:
                group = groups[start, end]
                name = group[0].raw_text_joined if _is_pair(group[0]) else None
                try:
                    text = self._rebuild_text(source, group)
                except (ComponentError, MarkupError):
                    text = None
            changed = command[:start] + (text or "") + command[end:]
            if text is None or len(changed) > MAX_COMMAND or not commands.is_valid(changed):
                if name is not None:
                    raise _NameFailed([name])
                self._fail(group)
                continue
            command = changed
            if (start, end) in groups:
                self._done(groups[start, end])
        replace_at(root, path, command)

    # ------------------------------------------------------------ 語言檔

    def _language_file(self, file: str, found: list[Record]) -> dict[str, bytes]:
        """產生 zh_tw.json，內含 en_us.json 所有的鍵。

        沒有譯文的鍵也要寫入原文：地圖如果改掉了原版的鍵，而 zh_tw.json 沒有寫，繁體中文
        玩家看到的會是原版的翻譯，不是地圖的內容。
        """
        english = parse_lang(self._original(file, found).decode("utf-8").removeprefix("\ufeff"))
        translated = {}
        for record in found:
            key = record.anchor["key"]
            try:
                translated[key] = json.loads(self._rebuild_text(dumps(english.value[key].value), [record]))
            except (ComponentError, MarkupError):
                self._fail([record])
                continue
            self._done([record])
        entries = {
            key: translated.get(key, node.value)
            for key, node in english.value.items()
            if isinstance(node.value, str)
        }
        existing = self.existing_chinese(file)
        if existing is None:
            stored = chinese_beside(self.files[file])
            if f"/{RAW}/" in stored:
                raise FileFailed(f"路徑太長或檔名特殊，無法在旁邊新增 zh_tw.json：{file}")
            lines = ",\n".join(f"  {dumps(key)}: {dumps(value)}" for key, value in entries.items())
            return {stored: f"{{\n{lines}\n}}\n".encode()}
        stored, text = existing
        return {stored: _add_missing(text, entries, stored).encode("utf-8")}

    def existing_chinese(self, file: str) -> tuple[str, str] | None:
        """地圖原本就有的 zh_tw.json：（存放的位置, 內容）。"""
        if (chinese := self._chinese_name(file)) is None:
            return None
        stored = self.files[chinese]
        try:
            return stored, read_original(self.workspace, stored).decode("utf-8")
        except UnicodeDecodeError as error:
            raise FileFailed(f"地圖原有的 zh_tw.json 不是 UTF-8 編碼，不能補上譯文：{stored}") from error

    def _chinese_name(self, file: str) -> str | None:
        for pack in self.extractor.packs:
            for name, effective in pack.files.items():
                if effective == file:
                    return pack.files.get(name.replace("en_us.json", "zh_tw.json"))
        return None


def _is_pair(record: Record) -> bool:
    """機關會比對的名稱：只替換名稱本身。滑鼠提示裡的物品只是顯示，和一般文字一樣處理。"""
    return record.risk == "LOGIC_BOUND" and not record.anchor.get("hover")


def _plain_at(root: Tag, path: tuple):
    first, *rest = path
    tag = root.get(first)
    if tag is None:
        raise NbtError(f"找不到 {first}")
    return get_plain(to_plain(tag), tuple(rest))


def _rebuild(fragment: syntax.Fragment, group: list[Record]):
    """同一片段中沒有譯文的單位保留原文。"""
    markups = [unit.markup for unit in fragment.units()]
    for record in group:
        if markups[record.anchor["unit"]] != record.markup:
            raise ComponentError("片段的內容和抽取時不同")
        markups[record.anchor["unit"]] = record.translation
    return fragment.rebuild(markups)


def _add_missing(text: str, entries: dict[str, str], stored: str) -> str:
    """在原有的 zh_tw.json 最後補上缺少的鍵，其餘內容不變。"""
    offset = 1 if text.startswith("\ufeff") else 0
    try:
        root = parse_lang(text[offset:])
    except ComponentError as error:
        raise FileFailed(f"地圖原有的 zh_tw.json 格式錯誤，不能補上譯文：{stored}（{error}）") from error
    if not isinstance(root.value, dict):
        raise FileFailed(f"地圖原有的 zh_tw.json 不是語言檔，不能補上譯文：{stored}")
    missing = {key: value for key, value in entries.items() if key not in root.value}
    if not missing:
        return text
    newline = "\r\n" if "\r\n" in text else "\n"
    added = f",{newline}".join(f"  {dumps(key)}: {dumps(value)}" for key, value in missing.items())
    if root.value:
        position = offset + max(node.end for node in root.value.values())
        return f"{text[:position]},{newline}{added}{text[position:]}"
    position = offset + root.start + 1
    return f"{text[:position]}{newline}{added}{newline}{text[offset + root.end - 1 :]}"


def chinese_beside(stored: str) -> str:
    """en_us.json 旁邊的 zh_tw.json。"""
    return f"{stored.rpartition('/')[0]}/zh_tw.json"


def load_pairs(workspace: Path) -> dict[str, list[dict]]:
    graph = workspace / GRAPH
    return parse_pairs(graph.read_bytes()) if graph.exists() else {}


def parse_pairs(data: bytes) -> dict[str, list[dict]]:
    """graph.json 裡要成對改寫的名稱 → 比對條件的位置。"""
    try:
        return json.loads(data).get("pairs", {})
    except ValueError as error:
        raise records.damaged(GRAPH, error) from error
