"""把譯文寫回地圖。

每個檔案都從剛匯入時的內容（baseline）重新組出來：原文加上目前所有的譯文。所以重複執行
結果相同，也可以邊翻邊寫。只替換文字所在的片段，檔案的其他部分一個位元組都不動。

寫入前會確認檔案仍是匯入時的內容，或上一次寫入的結果；被別的程式改過就停下來。
"""

import json
import re
from collections import defaultdict
from collections.abc import Collection, Iterable, Mapping
from dataclasses import dataclass, field
from pathlib import Path

from anvill10n import records
from anvill10n.extract import GRAPH, PAIR_FORMS, Extractor, itemmodel, mcfunction, syntax
from anvill10n.extract.jsonfile import parse
from anvill10n.extract.world import get_plain, source_type
from anvill10n.nbt import NbtError, Tag, from_plain, replace_at, to_plain
from anvill10n.nbt import parse as parse_nbt
from anvill10n.nbt import write as write_nbt
from anvill10n.records import Record, sha256, write_atomic
from anvill10n.refgraph import PAIR_KINDS, swap_site
from anvill10n.textcomp import ComponentError, MarkupError, dumps
from anvill10n.textcomp.markup import visible_text
from anvill10n.workspace import (
    RAW, WorkspaceError, baseline_file, begin_change, commit, finish_change, read_manifest, unfinished,
)  # fmt: skip

APPLIED = "l10n/applied.json"  # 檔案 → 最後一次寫入的內容的 SHA-256

BATCHES = {
    1: "語言檔與資料包、資源包的說明",
    2: "資料包中顯示給玩家的文字",
    3: "世界存檔：告示牌、書、容器、實體、記分板",
    4: "命令方塊的文字，以及機關使用的名稱（顯示與比對一起改）",
}
MAX_COMMAND = 32_500  # 命令方塊的指令長度上限
_WORLD = ("region", "entities", "level", "scoreboard", "playerdata", "storage", "structure")
_BATCH_OF = {"lang": 1, "pack_mcmeta": 1, **dict.fromkeys(_WORLD, 3)}  # 其餘都是資料包的內容，屬於第 2 批
_READY = (records.TRANSLATED, records.PATCHED)
_LANG = re.compile(r".*assets/[^/]+/lang/en_us\.json")


class _PairFailed(Exception):
    """機關使用的名稱有一處改不動。"""

    def __init__(self, name: str) -> None:
        self.name = name


@dataclass
class ApplyResult:
    files: list[str] = field(default_factory=list)  # 內容有變更的檔案
    patched: int = 0
    failed: list[Record] = field(default_factory=list)  # 組不回去，保留原文


def batch_of(record: Record) -> int:
    if "command" in record.anchor or record.risk == "LOGIC_BOUND":
        return 4
    return _BATCH_OF.get(record.source_type, 2)


def apply(workspace: Path, batch: int, *, files: Collection[str] = ()) -> ApplyResult:
    """寫入第 batch 批的譯文並建立一個 commit。

    files 中的檔案就算已經沒有譯文也會重新產生，用來把譯文改回原文。
    """
    if batch not in BATCHES:
        raise WorkspaceError(f"沒有第 {batch} 批；可用的是 {'、'.join(map(str, BATCHES))}")
    return Patcher(workspace).apply(batch, files)


class Patcher:
    def __init__(self, workspace: Path) -> None:
        self.workspace = workspace
        self.extractor = Extractor(workspace)
        self.files = dict(self.extractor.files)
        self.records = records.load(workspace)
        self.applied: dict[str, str] = _load_applied(workspace)
        self._imported = imported_hashes(workspace)
        self._interrupted = list(unfinished(workspace).values())  # 寫到一半中斷的檔案
        graph = workspace / GRAPH
        self.pairs: dict[str, list[dict]] = (
            json.loads(graph.read_text(encoding="utf-8")).get("pairs", {}) if graph.exists() else {}
        )
        self.names: dict[str, str] = {}
        self.batch = 0

    def apply(self, batch: int, files: Collection[str] = ()) -> ApplyResult:
        self.batch = batch
        result = ApplyResult()
        files = set(files)
        while True:
            try:
                outputs = self._build(batch, files, result)
                break
            except _PairFailed as error:
                # 名稱有一處改不動，整組都保留原文，重新組一次
                group = self._pair_records(error.name)
                self._fail(group, result)
                # 先前可能已經寫進別的檔案，也要一起改回原文，機關的兩邊才會一致
                files |= {record.file for record in group} | {site["file"] for site in self.pairs.get(error.name, ())}
                result.patched = 0
        # 全部組好、確認都沒問題後才開始寫入
        message = f"apply: 第 {batch} 批，{BATCHES[batch]}（{result.patched} 筆）"
        result.files = self._write(outputs, f"apply --batch {batch}", message)
        return result

    def _write(self, outputs: Mapping[Path, bytes], command: str, message: str) -> list[str]:
        """寫入檔案與紀錄；中途中斷時，重新執行 command 就能完成。"""
        begin_change(self.workspace, command, {self._key(path): sha256(data) for path, data in outputs.items()})
        records.save(self.workspace, self.records)
        changed = []
        for path, data in outputs.items():
            if not path.exists() or path.read_bytes() != data:
                write_atomic(path, data)
                changed.append(self._key(path))
            self.applied[self._key(path)] = sha256(data)
        _save_applied(self.workspace, self.applied)
        commit(self.workspace, message)
        finish_change(self.workspace, command)
        return changed

    def write_files(self, contents: Mapping[str, bytes], message: str) -> list[str]:
        """寫入文字以外的檔案（例如圖片），並建立一個 commit。鍵是邏輯路徑。"""
        outputs = {self.files[file]: data for file, data in contents.items()}
        for path, data in outputs.items():
            self._refuse_if_edited(path, data)
        return self._write(outputs, "media apply", message)

    def _build(self, batch: int, files: Collection[str], result: ApplyResult) -> dict[Path, bytes]:
        """組出這一批要寫入的所有檔案。"""
        self.names = self._active_pairs(batch)
        self.sites: dict[str, list[tuple[str, dict]]] = defaultdict(list)  # 檔案 → [(名稱, 比對條件的位置)]
        for name in self.names:
            for site in self.pairs[name]:
                self.sites[site["file"]].append((name, site))
        conditions = {site["file"] for sites in self.pairs.values() for site in sites}

        by_file: dict[str, list[Record]] = defaultdict(list)
        for record in self.records:
            by_file[record.file].append(record)
        outputs: dict[Path, bytes] = {}
        for file in dict.fromkeys([*by_file, *sorted(conditions)]):
            relevant = [r for r in by_file[file] if batch_of(r) == batch]
            changes = any(r.status in _READY for r in relevant) or (batch == 4 and file in self.sites)
            # 寫入過、但譯文後來拿掉了，也要重新產生，地圖才會回到原文
            outdated = self._is_written(file) and (relevant or (batch == 4 and file in conditions) or file in files)
            if not changes and not outdated:
                continue
            wanted = [r for r in by_file[file] if batch_of(r) == batch or r.status == records.PATCHED]
            for path, data in self._file(file, wanted, result).items():
                self._refuse_if_edited(path, data)
                outputs[path] = data
        for file in self.model_files():
            path, data = self.files[file], self.item_model(file)[0].encode("utf-8")
            if self._is_written(file) or data != path.read_bytes():
                self._refuse_if_edited(path, data)
                outputs[path] = data
        return outputs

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

    def item_model(self, file: str) -> tuple[str, list[itemmodel.Clash]]:
        """依目前寫進地圖的名稱，組出模型檔的內容。"""
        names: dict[str, set[str]] = defaultdict(set)
        for record in self.records:
            if record.status == records.PATCHED and record.kind in PAIR_KINDS:
                names[record.markup].add(record.translation)
        original = self._original(file, []).decode("utf-8")
        return itemmodel.add_names(original, names, self.extractor.profile.text_format)

    def _is_written(self, file: str) -> bool:
        """這個工具寫入過這個檔案（語言檔則是它的 zh_tw.json）。"""
        key = self._key(self.output_path(file))
        return key in self.applied or any(key in interrupted for interrupted in self._interrupted)

    def output_path(self, file: str) -> Path:
        """這個檔案的譯文寫在哪裡；語言檔寫在旁邊的 zh_tw.json，其他都是原檔。"""
        path = self.files[file]
        if not _LANG.fullmatch(file):
            return path
        chinese = self._chinese_name(file)
        return self.files[chinese] if chinese else path.with_name("zh_tw.json")

    def _file(self, file: str, wanted: list[Record], result: ApplyResult) -> dict[Path, bytes]:
        if wanted and wanted[0].source_type == "lang":
            return self._language_file(file, wanted, result)
        if source_type(file, self.extractor.profile):
            return self._world_file(file, wanted, result)
        return self._replaced(file, wanted, result)

    # ------------------------------------------------------------ 成對改寫的名稱

    def _pair_records(self, name: str) -> list[Record]:
        return [r for r in self.records if r.risk == "LOGIC_BOUND" and r.raw_text_joined == name]

    def _active_pairs(self, batch: int) -> dict[str, str]:
        """這次要成對改寫的名稱 → 譯名。顯示的一邊全部有相同的譯文才改。"""
        active = {}
        for name in self.pairs:
            found = self._pair_records(name)
            if batch != 4 and not any(r.status == records.PATCHED for r in found):
                continue
            targets = {r.translation if r.status in _READY else None for r in found}
            if len(targets) == 1 and (target := targets.pop()) is not None:
                active[name] = visible_text(target)
        return active

    def _swap(self, record: Record, source):
        """只替換名稱，其餘寫法不變，比對時兩邊才會一致。"""
        name = record.raw_text_joined
        if name not in self.names:
            raise _PairFailed(name)
        try:
            return swap_site({"form": PAIR_FORMS[record.syntax]}, source, name, self.names[name])
        except ComponentError as error:
            raise _PairFailed(name) from error

    def _swap_condition(self, name: str, site: dict, source):
        if source != site["source"]:
            raise WorkspaceError(f"{site['file']} 和抽取時的內容不同，請重新執行 extract")
        try:
            return swap_site(site, source, name, self.names[name])
        except ComponentError as error:
            raise _PairFailed(name) from error

    def _key(self, path: Path) -> str:
        return path.relative_to(self.workspace).as_posix()

    def _refuse_if_edited(self, path: Path, output: bytes) -> None:
        if not path.exists():
            return
        key, current = self._key(path), path.read_bytes()
        known = [self.applied.get(key), self._imported.get(key), *(files.get(key) for files in self._interrupted)]
        if current != output and sha256(current) not in known:
            raise WorkspaceError(f"檔案在匯入後被其他程式改過，沒有寫入任何東西：{key}")

    def _original(self, file: str, found: list[Record]) -> bytes:
        """檔案剛匯入時的內容。"""
        path = self.files[file]
        expected = found[0].file_sha256 if found else self._imported[self._key(path)]
        data = path.read_bytes()
        if sha256(data) != expected:
            data = baseline_file(self.workspace, path)
            if sha256(data) != expected:
                raise WorkspaceError(f"{file} 和抽取時的內容不同，請重新執行 extract")
        return data

    # ------------------------------------------------------------ 原地替換

    def _replaced(self, file: str, found: list[Record], result: ApplyResult) -> dict[Path, bytes]:
        text = self._original(file, found).decode("utf-8")
        groups: dict[tuple[int, int], list[Record]] = defaultdict(list)
        for record in found:
            if record.status in _READY:
                groups[tuple(record.span)].append(record)
        sites = {tuple(site["span"]): (name, site) for name, site in self.sites[file]}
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
                    raise _PairFailed(name)
                text = changed
                continue
            group = groups[span]
            changed = self._rebuild(text, span, group, starts.get(group[0].line))
            if changed is None:
                self._fail(group, result)
                continue
            text = changed
            self._done(group, result)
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
        if group[0].risk == "LOGIC_BOUND":
            return self._swap(group[0], source)
        text_format = self.extractor.profile.text_format
        return _rebuild(syntax.parse(group[0].syntax, source, text_format, self.extractor.commands.texts), group)

    def _done(self, group: Iterable[Record], result: ApplyResult) -> None:
        for record in group:
            record.status = records.PATCHED
            if record.reason != records.NAME_CHANGED:  # 還要由人確認，寫進地圖不算確認
                record.reason = None
            result.patched += batch_of(record) == self.batch  # 同檔案裡先前寫過的不重複計算

    @staticmethod
    def _fail(group: Iterable[Record], result: ApplyResult) -> None:
        for record in group:
            record.status, record.reason = records.MANUAL, records.REBUILD_FAILED
            result.failed.append(record)

    # ------------------------------------------------------------ 世界存檔

    def _world_file(self, file: str, found: list[Record], result: ApplyResult) -> dict[Path, bytes]:
        """只重寫有譯文的區塊；區塊裡也只有文字所在的位置會變。"""
        data = self._original(file, found)
        # .mcc 和 .mca 是同一份內容，兩個都要用匯入時的樣子
        container = self.extractor.open_container(file, data, lambda external: self._original(external, []))
        chunks: dict[int, dict[str, list[Record]]] = defaultdict(lambda: defaultdict(list))
        for record in found:
            if record.status in _READY:
                chunks[record.anchor["chunk"]][json.dumps(record.anchor["paths"])].append(record)
        sites: dict[int, dict[str, list[tuple[str, dict]]]] = defaultdict(lambda: defaultdict(list))
        for name, site in self.sites[file]:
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
                    self._replace_command(root, tuple(json.loads(key)[0]), group, here, result)
                    continue
                for name, site in here:  # 容器鎖
                    path = tuple(site["path"])
                    replace_at(root, path, self._swap_condition(name, site, _plain_at(root, path)))
                if not group:
                    continue
                try:
                    self._replace_in_nbt(root, group)
                except (ComponentError, MarkupError, NbtError, LookupError):
                    self._fail(group, result)
                    continue
                self._done(group, result)
            changed[chunk] = write_nbt(root_name, root)
        output, externals = container.write(changed)
        folder = self.files[file].parent
        for name, original in container.externals.items():  # 譯文都拿掉的大型區塊也要回到原樣
            if name not in externals and (folder / name).read_bytes() != original:
                externals[name] = original
        return {self.files[file]: output, **{folder / name: extra for name, extra in externals.items()}}

    def _replace_in_nbt(self, root: Tag, group: list[Record]) -> None:
        anchor, form = group[0].anchor, group[0].syntax.removeprefix("nbt:")
        paths = [tuple(path) for path in anchor["paths"]]
        values = [_plain_at(root, path) for path in paths]
        value = values[0] if len(paths) == 1 else values
        if group[0].risk == "LOGIC_BOUND":
            replace_at(root, paths[0], self._swap(group[0], value))
            return
        changed = _rebuild(syntax.open_value(form, value, anchor["format"], self.extractor.commands.texts), group)
        outputs = [changed] if len(paths) == 1 else changed
        for output in outputs:  # 全部轉換成功才動手，避免只改到一半
            from_plain(output)
        for path, output in zip(paths, outputs, strict=True):
            replace_at(root, path, output)

    def _replace_command(
        self, root: Tag, path: tuple, found: list[Record], sites: list[tuple[str, dict]], result: ApplyResult
    ) -> None:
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
                name = group[0].raw_text_joined if group[0].risk == "LOGIC_BOUND" else None
                try:
                    text = self._rebuild_text(source, group)
                except (ComponentError, MarkupError):
                    text = None
            changed = command[:start] + (text or "") + command[end:]
            if text is None or len(changed) > MAX_COMMAND or not commands.is_valid(changed):
                if name is not None:
                    raise _PairFailed(name)
                self._fail(group, result)
                continue
            command = changed
            if (start, end) in groups:
                self._done(groups[start, end], result)
        replace_at(root, path, command)

    # ------------------------------------------------------------ 語言檔

    def _language_file(self, file: str, found: list[Record], result: ApplyResult) -> dict[Path, bytes]:
        """產生 zh_tw.json，內含 en_us.json 所有的鍵。

        沒有譯文的鍵也要寫入原文：地圖如果改掉了原版的鍵，而 zh_tw.json 沒有寫，繁體中文
        玩家看到的會是原版的翻譯，不是地圖的內容。
        """
        english = parse(self._original(file, found).decode("utf-8").removeprefix("\ufeff"))
        translated = {}
        for record in found:
            if record.status in _READY:
                key = record.anchor["key"]
                source = dumps(english.value[key].value)
                translated[key] = json.loads(self._rebuild_text(source, [record]))
                self._done([record], result)
        entries = {
            key: translated.get(key, node.value)
            for key, node in english.value.items()
            if isinstance(node.value, str)
        }
        existing = self.existing_chinese(file)
        if existing is None:
            path = self.files[file].with_name("zh_tw.json")
            if RAW in path.parts:
                raise WorkspaceError(f"路徑太長或檔名特殊，無法在旁邊新增 zh_tw.json：{file}")
            lines = ",\n".join(f"  {dumps(key)}: {dumps(value)}" for key, value in entries.items())
            return {path: f"{{\n{lines}\n}}\n".encode()}
        path, text = existing
        return {path: _add_missing(text, entries, path).encode("utf-8")}

    def existing_chinese(self, file: str) -> tuple[Path, str] | None:
        """地圖原本就有的 zh_tw.json。"""
        if (chinese := self._chinese_name(file)) is None:
            return None
        path = self.files[chinese]
        return path, baseline_file(self.workspace, path).decode("utf-8")

    def _chinese_name(self, file: str) -> str | None:
        for pack in self.extractor.packs:
            for name, effective in pack.files.items():
                if effective == file:
                    return pack.files.get(name.replace("en_us.json", "zh_tw.json"))
        return None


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


def _add_missing(text: str, entries: dict[str, str], path: Path) -> str:
    """在原有的 zh_tw.json 最後補上缺少的鍵，其餘內容不變。"""
    offset = 1 if text.startswith("\ufeff") else 0
    try:
        root = parse(text[offset:])
    except ComponentError as error:
        raise WorkspaceError(f"原有的 {path.name} 格式錯誤，請先修正：{path}（{error}）") from error
    if not isinstance(root.value, dict):
        raise WorkspaceError(f"原有的 {path.name} 不是語言檔：{path}")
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


def imported_content(workspace: Path, path: Path) -> bytes:
    """檔案剛匯入時的內容。"""
    data = path.read_bytes() if path.exists() else b""
    expected = imported_hashes(workspace).get(path.relative_to(workspace).as_posix())
    return data if sha256(data) == expected else baseline_file(workspace, path)


def imported_hashes(workspace: Path) -> dict[str, str]:
    """工作區中的路徑 → 匯入時內容的 SHA-256。"""
    manifest = read_manifest(workspace)
    groups = [manifest["files"], *(r["files"] for r in [*manifest["files"], *manifest["packs"]] if "files" in r)]
    return {
        record["path"]: record["sha256"]
        for group in groups
        for record in group
        if "path" in record and "files" not in record
    }


# ---------------------------------------------------------------- 寫入紀錄


def _load_applied(workspace: Path) -> dict[str, str]:
    path = workspace / APPLIED
    return json.loads(path.read_text(encoding="utf-8")) if path.exists() else {}


def _save_applied(workspace: Path, applied: dict[str, str]) -> None:
    text = json.dumps(dict(sorted(applied.items())), ensure_ascii=False, indent=1)
    write_atomic(workspace / APPLIED, f"{text}\n".encode())


def sync_after_rollback(workspace: Path) -> None:
    """地圖還原後，讓紀錄的狀態和地圖的實際內容一致。"""
    if not (workspace / APPLIED).exists() and not unfinished(workspace):
        return
    patcher = Patcher(workspace)
    with_records = {patcher._key(patcher.output_path(record.file)) for record in patcher.records}
    applied = {}
    for name, digest in _load_applied(workspace).items():
        if (workspace / name).exists():
            current = sha256((workspace / name).read_bytes())
            # 沒有對應紀錄的檔案（例如物品模型、圖片）不影響狀態，內容就是還原後的樣子
            if current == digest or name not in with_records:
                applied[name] = current
    for record in patcher.records:
        if record.status != records.PATCHED:
            continue
        if patcher._key(patcher.output_path(record.file)) not in applied:
            record.status = records.TRANSLATED
    records.save(workspace, patcher.records)
    _save_applied(workspace, applied)
    commit(workspace, "rollback: 更新紀錄")
    finish_change(workspace)
