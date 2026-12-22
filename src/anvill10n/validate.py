"""靜態檢查：不啟動遊戲，重新解析地圖裡的檔案，找出漢化造成的錯誤。

原圖本來就有的問題也會列出，但標成 existing，不算漢化的錯誤。
"""

import json
import re
from collections import Counter, defaultdict
from collections.abc import Iterator
from dataclasses import asdict, dataclass
from pathlib import Path

from anvill10n import guardrail, records
from anvill10n.extract import Extractor, itemmodel, mcfunction, world
from anvill10n.extract.jsonfile import JsonError, LineIndex, parse
from anvill10n.extract.packs import Pack
from anvill10n.nbt import NbtError
from anvill10n.nbt import parse as parse_nbt
from anvill10n.patch import Patcher, batch_of, imported_hashes
from anvill10n.records import sha256, write_atomic
from anvill10n.refgraph import PAIR_KINDS
from anvill10n.textcomp import ComponentError
from anvill10n.textcomp.markup import visible_text
from anvill10n.workspace import baseline_file, commit, unfinished_problem

REPORT = "l10n/validate_report.json"

_FUNCTION = re.compile(r"data/[^/]+/functions?/.+\.mcfunction")
_LANG = re.compile(r"assets/([^/]+)/lang/en_us\.json")


@dataclass(frozen=True)
class Issue:
    kind: str  # bom、encoding、json、command、missing_key、arguments、nbt、missing、pair、name、model、unfinished
    file: str
    line: int
    message: str
    existing: bool = False  # 原圖就有


@dataclass
class Report:
    issues: list[Issue]
    counts: dict[str, int]  # 狀態 → 筆數
    untranslated: list[dict]  # 沒有寫入譯文的文字與原因
    notices: list[str]  # 不算錯誤，但匯出前要知道的事

    @property
    def new_issues(self) -> list[Issue]:
        return [issue for issue in self.issues if not issue.existing]


def validate(workspace: Path) -> Report:
    checker = _Checker(workspace)
    issues = sorted(checker.run(), key=lambda issue: (issue.existing, issue.file, issue.line, issue.kind))
    found = records.load(workspace)
    if changed := sum(r.reason == records.NAME_CHANGED for r in found):
        checker.notices.append(f"有 {changed} 句譯文用到的名稱已變更，還沒有人確認")
    report = Report(
        issues,
        dict(sorted(Counter(record.status for record in found).items())),
        [
            {"file": r.file, "line": r.line, "place": r.place, "kind": r.kind, "text": r.raw_text_joined,
             "status": r.status, "reason": r.reason}
            for r in found if r.status != records.PATCHED
        ],
        checker.notices,
    )  # fmt: skip
    text = json.dumps(asdict(report), ensure_ascii=False, indent=1)
    write_atomic(workspace / REPORT, f"{text}\n".encode("utf-8", "replace"))
    commit(workspace, f"validate: 新問題 {len(report.new_issues)} 個")
    return report


class _Checker:
    def __init__(self, workspace: Path) -> None:
        self.workspace = workspace
        self.extractor = Extractor(workspace)
        self.patcher = Patcher(workspace)
        self.imported = imported_hashes(workspace)
        self.notices: list[str] = []

    def run(self) -> Iterator[Issue]:
        if problem := unfinished_problem(self.workspace):
            yield Issue("unfinished", "", 0, problem)
        for pack in self.extractor.packs:
            for name, file in {"pack.mcmeta": f"{pack.prefix}pack.mcmeta", **pack.files}.items():
                path = self.extractor.files[file]
                if _FUNCTION.fullmatch(name) or path.suffix in (".json", ".mcmeta"):
                    yield from self._file(file, path, is_function=path.suffix == ".mcfunction")
            if not pack.is_data:
                yield from self._language_files(pack)
        yield from self._world_files()
        yield from self._pairs()
        yield from self._item_names()
        yield from self._item_models()

    def _file(self, file: str, path: Path, *, is_function: bool) -> Iterator[Issue]:
        if not path.exists():
            yield Issue("missing", file, 1, "檔案不見了")
            return
        data = path.read_bytes()
        unchanged = sha256(data) == self.imported.get(path.relative_to(self.workspace).as_posix())
        found = list(self._content(file, data, is_function))
        if found and not unchanged:
            before = self._before(file, path, is_function)
        for issue, key in found:
            existing = unchanged or key in before
            yield Issue(issue.kind, issue.file, issue.line, issue.message, existing)

    def _before(self, file: str, path: Path, is_function: bool) -> set:
        """匯入時就有的問題；用內容比對，因為行號可能改變。"""
        if path.relative_to(self.workspace).as_posix() not in self.imported:
            return set()
        return {key for _, key in self._content(file, baseline_file(self.workspace, path), is_function)}

    def _content(self, file: str, data: bytes, is_function: bool) -> Iterator[tuple[Issue, object]]:
        """（問題, 用來和原圖比對的鍵）。"""
        try:
            text = data.decode("utf-8")
        except UnicodeDecodeError as error:
            line = data.count(b"\n", 0, error.start) + 1
            yield Issue("encoding", file, line, "不是 UTF-8 編碼"), "encoding"
            return
        if text.startswith("\ufeff"):
            yield Issue("bom", file, 1, "檔案開頭有 BOM，遊戲會無法讀取"), "bom"
        if is_function:
            for line in mcfunction.lines(text, self.extractor.release):
                if not self.extractor.commands.is_macro(line.text):
                    if self.extractor.commands.parse(line.text) is None:
                        yield Issue("command", file, line.number, f"指令無法解析：{line.text[:120]}"), line.text
            return
        body = text.removeprefix("\ufeff")
        try:
            json.loads(body, strict=False)  # 比 parse 快很多；有錯時才用 parse 找位置
            return
        except (ValueError, RecursionError):
            pass
        try:
            parse(body)
        except JsonError as error:
            yield Issue("json", file, LineIndex(body)(error.position), str(error)), "json"

    def _pairs(self) -> Iterator[Issue]:
        """機關使用的名稱：改寫後不能還有任何一處留著原文，否則比對會失敗。"""
        names = {
            r.raw_text_joined: visible_text(r.translation)
            for r in self.patcher.records
            if r.risk == "LOGIC_BOUND" and r.status == records.PATCHED
        }
        if not names or not all(path.exists() for path in self.extractor.files.values()):
            return  # 少了檔案時無法完整檢查，前面已經回報
        extractor = Extractor(self.workspace)
        found = extractor.run()
        for name, target in names.items():
            shown = [r for r in found.records if r.kind in PAIR_KINDS and r.raw_text_joined == name]
            left = [(r.file, r.line, r.place) for r in shown]
            left += [(r.where.rpartition(":")[0] or r.where, 0, r.where) for r in extractor.references.names[name]]
            for file, line, place in left:
                yield Issue("pair", file, line, f"「{name}」在這裡還是原文，但其他地方已改成「{target}」：{place}")
            if extractor.references.reason_for(target) is None:
                yield Issue("pair", "", 0, f"找不到比對「{target}」的條件，原文是「{name}」")

    def _item_names(self) -> Iterator[Issue]:
        """同名的物品要用同一個譯名，否則不能堆疊，交易與寶庫也認不出來。"""
        places: dict[str, dict[str, list[records.Record]]] = defaultdict(lambda: defaultdict(list))
        waiting: dict[str, set[int]] = defaultdict(set)  # 名稱 → 還沒寫入的批次
        for record in self.patcher.records:
            if record.kind != "item_name" or not record.markup:
                continue
            name = record.raw_text_joined.strip()
            if record.status == records.TRANSLATED:
                waiting[name].add(batch_of(record))
            else:
                shown = visible_text(record.translation).strip() if record.status == records.PATCHED else name
                places[name][shown].append(record)
        for name, found in sorted(places.items()):
            if len(found) > 1:
                rare = min(found.values(), key=len)[0]  # 最少的那一種多半就是漏改的
                variants = "、".join(f"「{shown}」{len(group)} 處" for shown, group in found.items())
                message = f"物品「{name}」在地圖裡有不同的名稱：{variants}（例如 {rare.place}）"
                yield Issue("name", rare.file, rare.line, message)
        # 只寫入部分批次時，同一種物品會有的是中文、有的還是英文
        mixed = {name for name in waiting if any(shown != name for shown in places.get(name, ()))}
        if mixed:
            batches = "、".join(map(str, sorted(set().union(*(waiting[name] for name in mixed)))))
            self.notices.append(f"第 {batches} 批還沒寫入，有 {len(mixed)} 種同名的物品名稱不一致，寫完再匯出")

    def _item_models(self) -> Iterator[Issue]:
        """資源包依名稱選擇模型的條件，要包含地圖裡用到的譯名。"""
        for file in self.patcher.model_files():
            expected, clashes = self.patcher.item_model(file)
            line = LineIndex(expected)
            for clash in clashes:
                message = f"「{clash.name}」和「{clash.other}」都翻成「{clash.target}」，資源包無法用名稱分辨；請改成不同的譯名"
                yield Issue("model", file, line(clash.position), message)
            try:
                current = itemmodel.names_in(self.extractor.read(file))
            except (ComponentError, UnicodeDecodeError, OSError):
                continue  # 前面已經回報
            missing = [shown for key, shown in itemmodel.names_in(expected).items() if key not in current]
            if missing:
                names = "、".join(f"「{shown}」" for shown in missing[:5])
                message = f"選擇模型的條件少了 {len(missing)} 個名稱：{names}；這些物品會失去自訂的外觀"
                yield Issue("model", file, 1, message)

    def _world_files(self) -> Iterator[Issue]:
        """改寫過的世界存檔：每個區塊都要能讀取。原本就損壞的區塊在抽取時已經記錄。"""
        for file, path in self.extractor.files.items():
            if world.source_type(file, self.extractor.profile) is None:
                continue
            if path.relative_to(self.workspace).as_posix() not in self.patcher.applied:
                continue
            if not path.exists():
                yield Issue("missing", file, 0, "檔案不見了")
                continue
            before = {chunk for chunk, _ in self._unreadable(file, baseline_file(self.workspace, path))}
            for chunk, message in self._unreadable(file, path.read_bytes()):
                yield Issue("nbt", file, 0, f"區塊 {chunk}：{message}", chunk in before)

    def _unreadable(self, file: str, data: bytes) -> list[tuple[int, str]]:
        container, found = self.extractor.open_container(file, data), []
        for chunk, content in container.items():
            try:
                parse_nbt(content)
            except NbtError as error:
                found.append((chunk, str(error)))
        return found + container.problems

    def _language_files(self, pack: Pack) -> Iterator[Issue]:
        """第 1 批寫入後，en_us.json 的每個鍵都要在 zh_tw.json 裡。"""
        for name, file in pack.files.items():
            if not _LANG.fullmatch(name):
                continue
            existing = self.patcher.existing_chinese(file)
            path = existing[0] if existing else self.extractor.files[file].with_name("zh_tw.json")
            key = path.relative_to(self.workspace).as_posix()
            if key not in self.patcher.applied:
                continue
            chinese_file = str(Path(file).with_name("zh_tw.json").as_posix())
            if not existing:  # 新增的檔案不在匯入清單裡，前面沒有檢查過
                yield from self._file(chinese_file, path, is_function=False)
            try:
                text = self.extractor.read(file).removeprefix("\ufeff")
                english = parse(text).value
                chinese = parse(path.read_bytes().decode("utf-8").removeprefix("\ufeff")).value
            except (ComponentError, UnicodeDecodeError, OSError):
                continue  # 前面已經回報
            line = LineIndex(text)
            for entry, node in english.items():
                if not isinstance(node.value, str):
                    continue
                if entry not in chinese:
                    yield Issue("missing_key", file, line(node.start), f"zh_tw.json 缺少 {entry}")
                elif isinstance(chinese[entry].value, str):
                    for problem in guardrail.format_arguments(node.value, chinese[entry].value):
                        was_there = entry in (parse(existing[1].removeprefix("\ufeff")).value if existing else {})
                        yield Issue("arguments", file, line(node.start), f"{entry}：{problem}", was_there)
