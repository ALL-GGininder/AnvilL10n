"""把譯文寫回地圖。

每個檔案都從剛匯入時的內容（baseline）重新組出來：原文加上目前所有的譯文。所以重複執行
結果相同，也可以邊翻邊寫。只替換文字所在的片段，檔案的其他部分一個位元組都不動。

寫入前會確認檔案仍是匯入時的內容，或上一次寫入的結果；被別的程式改過就停下來。
"""

import json
from collections import defaultdict
from collections.abc import Collection, Iterable
from dataclasses import dataclass, field
from pathlib import Path

from anvill10n import records
from anvill10n.extract import Extractor, mcfunction, syntax
from anvill10n.extract.jsonfile import parse
from anvill10n.records import Record, sha256, write_atomic
from anvill10n.textcomp import ComponentError, MarkupError, dumps
from anvill10n.workspace import RAW, WorkspaceError, baseline_file, commit, read_manifest

APPLIED = "l10n/applied.json"  # 檔案 → 最後一次寫入的內容的 SHA-256

BATCHES = {
    1: "語言檔與資料包、資源包的說明",
    2: "資料包中顯示給玩家的文字",
}
_BATCH_OF = {"lang": 1, "pack_mcmeta": 1}  # 其餘都是資料包的內容，屬於第 2 批
_READY = (records.TRANSLATED, records.PATCHED)


@dataclass
class ApplyResult:
    files: list[str] = field(default_factory=list)  # 內容有變更的檔案
    patched: int = 0
    failed: list[Record] = field(default_factory=list)  # 組不回去，保留原文


def batch_of(record: Record) -> int:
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

    def apply(self, batch: int, files: Collection[str] = ()) -> ApplyResult:
        by_file: dict[str, list[Record]] = defaultdict(list)
        for record in self.records:
            by_file[record.file].append(record)

        result = ApplyResult()
        outputs: dict[Path, bytes] = {}
        for file, found in by_file.items():
            relevant = [r for r in found if batch_of(r) == batch]
            if not relevant or not (file in files or any(r.status in _READY for r in relevant)):
                continue
            wanted = [r for r in found if batch_of(r) == batch or r.status == records.PATCHED]
            build = self._language_file if found[0].source_type == "lang" else self._replaced
            path, data = build(file, wanted, result)
            self._refuse_if_edited(path, data)
            outputs[path] = data
        # 全部組好、確認都沒問題後才開始寫入
        for path, data in outputs.items():
            if not path.exists() or path.read_bytes() != data:
                write_atomic(path, data)
                result.files.append(self._key(path))
            self.applied[self._key(path)] = sha256(data)
        records.save(self.workspace, self.records)
        _save_applied(self.workspace, self.applied)
        commit(self.workspace, f"apply: 第 {batch} 批，{BATCHES[batch]}（{result.patched} 筆）")
        return result

    def _key(self, path: Path) -> str:
        return path.relative_to(self.workspace).as_posix()

    def _refuse_if_edited(self, path: Path, output: bytes) -> None:
        if not path.exists():
            return
        key, current = self._key(path), path.read_bytes()
        # 內容已經和要寫入的相同：上次寫到一半中斷，可以繼續
        if current != output and sha256(current) not in (self.applied.get(key), self._imported.get(key)):
            raise WorkspaceError(f"檔案在匯入後被其他程式改過，沒有寫入任何東西：{key}")

    def _original(self, file: str, expected: str) -> str:
        """檔案剛匯入時的文字。"""
        path = self.files[file]
        data = path.read_bytes()
        if sha256(data) != expected:
            data = baseline_file(self.workspace, path)
            if sha256(data) != expected:
                raise WorkspaceError(f"{file} 和抽取時的內容不同，請重新執行 extract")
        return data.decode("utf-8")

    # ------------------------------------------------------------ 原地替換

    def _replaced(self, file: str, found: list[Record], result: ApplyResult) -> tuple[Path, bytes]:
        text = self._original(file, found[0].file_sha256)
        groups: dict[tuple[int, int], list[Record]] = defaultdict(list)
        for record in found:
            if record.status in _READY:
                groups[tuple(record.span)].append(record)
        starts = {}
        if found[0].source_type == "mcfunction":
            starts = {line.number: line.pieces[0][1] for line in mcfunction.lines(text, self.extractor.release)}
        for span in sorted(groups, reverse=True):  # 由後往前，前面的位置才不會跑掉
            group = groups[span]
            changed = self._rebuild(text, span, group, starts.get(group[0].line))
            if changed is None:
                self._fail(group, result)
                continue
            text = changed
            self._done(group, result)
        return self.files[file], text.encode("utf-8")

    def _rebuild(
        self, text: str, span: tuple[int, int], group: list[Record], line_start: int | None
    ) -> str | None:
        """替換一個片段；組出來的內容無法通過解析時回傳 None。line_start 是指令那一行的開頭。"""
        start, end = span
        source = text[start:end]
        if line_start is not None:
            source = mcfunction.join_lines(source)
        try:
            replacement = rebuild_fragment(source, group, self.extractor.profile.text_format)
        except (ComponentError, MarkupError):
            return None
        changed = text[:start] + replacement + text[end:]
        if line_start is not None:
            line = next(mcfunction.lines(changed[line_start:], self.extractor.release))
            if self.extractor.commands.parse(line.text) is None:
                return None
        return changed

    @staticmethod
    def _done(group: Iterable[Record], result: ApplyResult) -> None:
        for record in group:
            record.status, record.reason = records.PATCHED, None
            result.patched += 1

    @staticmethod
    def _fail(group: Iterable[Record], result: ApplyResult) -> None:
        for record in group:
            record.status, record.reason = records.MANUAL, "rebuild_failed"
            result.failed.append(record)

    # ------------------------------------------------------------ 語言檔

    def _language_file(self, file: str, found: list[Record], result: ApplyResult) -> tuple[Path, bytes]:
        """產生 zh_tw.json，內含 en_us.json 所有的鍵。

        沒有譯文的鍵也要寫入原文：地圖如果改掉了原版的鍵，而 zh_tw.json 沒有寫，繁體中文
        玩家看到的會是原版的翻譯，不是地圖的內容。
        """
        english = parse(self._original(file, found[0].file_sha256).removeprefix("\ufeff"))
        translated = {}
        for record in found:
            if record.status in _READY:
                key = record.anchor["key"]
                source = dumps(english.value[key].value)
                translated[key] = json.loads(rebuild_fragment(source, [record], "json"))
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
            return path, f"{{\n{lines}\n}}\n".encode()
        path, text = existing
        return path, _add_missing(text, entries, path).encode("utf-8")

    def existing_chinese(self, file: str) -> tuple[Path, str] | None:
        """地圖原本就有的 zh_tw.json。"""
        for pack in self.extractor.packs:
            for name, effective in pack.files.items():
                if effective == file:
                    chinese = pack.files.get(name.replace("en_us.json", "zh_tw.json"))
                    if chinese is None:
                        return None
                    path = self.files[chinese]
                    return path, baseline_file(self.workspace, path).decode("utf-8")
        return None


def rebuild_fragment(source: str, group: Iterable[Record], text_format) -> str:
    """用譯文重建一個片段；同一片段中沒有譯文的單位保留原文。"""
    fragment = syntax.parse(source=source, syntax=next(iter(group)).syntax, text_format=text_format)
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
    if not (workspace / APPLIED).exists():
        return
    applied = {
        name: digest
        for name, digest in _load_applied(workspace).items()
        if (workspace / name).exists() and sha256((workspace / name).read_bytes()) == digest
    }
    patcher = Patcher(workspace)
    for record in patcher.records:
        if record.status != records.PATCHED:
            continue
        path = patcher.files[record.file]
        if record.source_type == "lang":
            existing = patcher.existing_chinese(record.file)
            path = existing[0] if existing else path.with_name("zh_tw.json")
        if patcher._key(path) not in applied:
            record.status = records.TRANSLATED
    records.save(workspace, patcher.records)
    _save_applied(workspace, applied)
    commit(workspace, "rollback: 更新紀錄")
