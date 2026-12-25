"""靜態檢查：不啟動遊戲，重新解析成品裡的檔案，找出漢化造成的錯誤。

原圖本來就有的問題也會列出，但標成 existing，不算漢化的錯誤。
"""

import json
import re
from collections import Counter, defaultdict
from collections.abc import Iterator
from dataclasses import asdict, dataclass
from pathlib import Path

from anvill10n.build import leftovers
from anvill10n.build.patch import FileFailed, Patcher, batch_of, chinese_beside
from anvill10n.common.files import write_atomic
from anvill10n.extract import Extractor, itemmodel, mcfunction, world
from anvill10n.extract.jsonfile import JsonError, LineIndex, parse, parse_lang
from anvill10n.extract.packs import Pack
from anvill10n.extract.refgraph import PAIR_KINDS
from anvill10n.nbt import NbtError
from anvill10n.nbt import parse as parse_nbt
from anvill10n.textcomp import ComponentError
from anvill10n.textcomp.markup import visible_text
from anvill10n.translate import guardrail
from anvill10n.workspace import BUILT, damaged, read_build, records
from anvill10n.workspace.records import NAME_KINDS

REPORT = "l10n/validate_report.json"

_FUNCTION = re.compile(r"data/[^/]+/functions?/.+\.mcfunction")
_LANG = re.compile(r"assets/([^/]+)/lang/en_us\.json")
_IN_LANG = re.compile(r"assets/[^/]+/lang/\w+\.json$")


@dataclass(frozen=True)
class Issue:
    kind: str  # bom、encoding、json、command、missing_key、arguments、nbt、missing、pair、name、model、edited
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
    leftovers: list[dict]  # 殘留英文清單：程式無法翻譯的英文、位置與原因

    @property
    def new_issues(self) -> list[Issue]:
        return [issue for issue in self.issues if not issue.existing]


def validate(workspace: Path, built: Path | None = None, found: list[records.Record] | None = None) -> Report:
    """檢查成品 built；省略時檢查目前的成品，並把報告存進工作區。found 是產生成品時的譯文。"""
    if built is None:
        report = validate(workspace, workspace / BUILT, found)
        save_report(workspace, report)
        return report
    found = records.load(workspace) if found is None else found
    checker = _Checker(workspace, built, found)
    issues = sorted(checker.run(), key=lambda issue: (issue.existing, issue.file, issue.line, issue.kind))
    written = checker.written
    if not checker.build["batches"]:
        checker.notices.append("還沒有產生漢化後的地圖，檢查的是原圖")
    if waiting := sum(r.status == records.TRANSLATED and written.get(r.uid) != r.translation for r in found):
        checker.notices.append(f"有 {waiting} 筆譯文還沒寫入成品（沒有選到那一批、整組保留英文，或之後才改的）")
    if changed := sum(r.reason == records.NAME_CHANGED for r in found):
        checker.notices.append(f"有 {changed} 句譯文用到的名稱已變更，還沒有人確認")
    if unread := sum(r.reason in ("damaged_chunk", "not_utf8") or (r.kind == "unparsed" and not r.raw_text_joined) for r in found):
        checker.notices.append(f"原圖有 {unread} 個檔案或區塊讀不出來，裡面的英文沒有列進殘留英文清單")
    return Report(
        issues,
        dict(sorted(Counter("written" if record.uid in written else record.status for record in found).items())),
        [
            {"file": r.file, "line": r.line, "place": r.place, "kind": r.kind, "text": r.raw_text_joined,
             "status": r.status, "reason": r.reason}
            for r in found if r.uid not in written
        ],
        checker.notices,
        leftovers.find(found, written),
    )  # fmt: skip


def save_report(workspace: Path, report: Report) -> None:
    text = json.dumps(asdict(report), ensure_ascii=False, indent=1)
    write_atomic(workspace / REPORT, f"{text}\n".encode("utf-8", "replace"))


def _nbt_error(content: bytes) -> str | None:
    try:
        parse_nbt(content)
    except NbtError as error:
        return str(error) or "無法解析"
    return None


class _Checker:
    def __init__(self, workspace: Path, built: Path, found: list[records.Record]) -> None:
        self.workspace, self.built = workspace, built
        self.build = read_build(workspace, built)
        self.written: dict[str, str] = self.build["written"]
        self.extractor = Extractor(workspace, built)
        self.patcher = Patcher(workspace, found)  # 讀取原圖
        self.notices: list[str] = []

    def run(self) -> Iterator[Issue]:
        yield from self._edited()
        for pack in self.extractor.packs:
            for name, file in {"pack.mcmeta": f"{pack.prefix}pack.mcmeta", **pack.files}.items():
                if _FUNCTION.fullmatch(name) or name.endswith((".json", ".mcmeta")):
                    yield from self._file(file, is_function=name.endswith(".mcfunction"))
            if not pack.is_data:
                yield from self._language_files(pack)
        yield from self._world_files()
        yield from self._pairs()
        yield from self._item_names()
        yield from self._map_markers()
        yield from self._item_models()
        self._name_notices()

    def _edited(self) -> Iterator[Issue]:
        """成品產生之後被其他程式改過的檔案。"""
        for stored, reason in damaged(self.workspace, self.built).items():
            kind = "edited" if (self.built / stored).is_file() else "missing"
            yield Issue(kind, stored, 0, f"這個檔案{reason}，請重新產生")

    def _file(self, file: str, *, is_function: bool) -> Iterator[Issue]:
        try:
            data = self.extractor.read_bytes(file)
        except FileNotFoundError:
            yield Issue("missing", file, 1, "檔案不見了")
            return
        found = list(self._content(file, data, is_function))
        # 原圖就有的問題用內容比對，因為行號可能改變
        before = {key for _, key in self._content(file, self.patcher.extractor.read_bytes(file), is_function)} if (
            found and self._is_changed(file)
        ) else {key for _, key in found}  # fmt: skip
        for issue, key in found:
            yield Issue(issue.kind, issue.file, issue.line, issue.message, key in before)

    def _is_changed(self, file: str) -> bool:
        return self.extractor.path(file) != self.patcher.extractor.path(file)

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
            (parse_lang if _IN_LANG.search(file) else parse)(body)
        except JsonError as error:
            yield Issue("json", file, LineIndex(body)(error.position), str(error)), "json"

    def _pairs(self) -> Iterator[Issue]:
        """機關使用的名稱：改寫後不能還有任何一處留著原文，否則比對會失敗。"""
        names = {
            r.raw_text_joined: visible_text(self.written[r.uid])
            for r in self.patcher.records
            if r.risk == "LOGIC_BOUND" and r.uid in self.written
        }
        if not names or not all(self.extractor.path(file).exists() for file in self.extractor.files):
            return  # 少了檔案時無法完整檢查，前面已經回報
        extractor = Extractor(self.workspace, self.built)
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
        for record in self.patcher.records:
            if record.kind != "item_name" or not record.markup or record.separate:
                continue
            name = record.raw_text_joined.strip()
            if record.uid in self.written:
                places[name][visible_text(self.written[record.uid]).strip()].append(record)
            elif record.status != records.TRANSLATED:  # 有譯文的只是還沒選到那一批，見 _name_notices
                places[name][name].append(record)
        for name, found in sorted(places.items()):
            if len(found) > 1:
                rare = min(found.values(), key=len)[0]  # 最少的那一種多半就是漏改的
                variants = "、".join(f"「{shown}」{len(group)} 處" for shown, group in found.items())
                message = f"物品「{name}」在地圖裡有不同的名稱：{variants}（例如 {rare.place}）"
                yield Issue("name", rare.file, rare.line, message)

    def _map_markers(self) -> Iterator[Issue]:
        """地圖上的旗幟標記要和旗幟方塊同名，否則玩家打開地圖時標記會消失。"""
        shown = {r.uid: visible_text(self.written.get(r.uid) or r.markup).strip() for r in self.patcher.records}
        banners: dict[str, list[records.Record]] = defaultdict(list)
        for record in self.patcher.records:
            if record.source_type != "map" and record.kind == "entity_name" and "banner" in record.anchor.get("at", ""):
                banners[record.raw_text_joined.strip()].append(record)
        for record in self.patcher.records:
            found = banners[record.raw_text_joined.strip()] if record.source_type == "map" else []
            if found and all(shown[banner.uid] != shown[record.uid] for banner in found):
                message = f"地圖上的標記「{shown[record.uid]}」和旗幟的名稱「{shown[found[0].uid]}」不同，標記會消失"
                yield Issue("marker", record.file, 0, message)

    def _name_notices(self) -> None:
        """不算錯誤、但使用者要知道的名稱問題。"""
        written: set[str] = set()
        waiting: dict[str, set[int]] = defaultdict(set)  # 名稱 → 還沒寫入的批次
        compared: dict[str, set[str]] = defaultdict(set)  # 譯名 → 機關會比對的名稱
        for record in self.patcher.records:
            if record.kind not in NAME_KINDS:
                continue
            if record.uid in self.written:
                written.add(record.name)
                if record.risk == "LOGIC_BOUND":
                    compared[visible_text(self.written[record.uid]).strip()].add(record.raw_text_joined)
            elif record.status == records.TRANSLATED:
                waiting[record.name].add(batch_of(record))
        # 只寫入部分批次時，同一個名稱會有的地方是中文、有的還是英文
        if mixed := written & waiting.keys():
            batches = "、".join(map(str, sorted(set().union(*(waiting[name] for name in mixed)))))
            self.notices.append(f"第 {batches} 批還沒寫入，有 {len(mixed)} 個名稱各處不一致，加進來再匯出")
        for target, names in sorted(compared.items()):
            if len(names) > 1:
                listing = "、".join(f"「{name}」" for name in sorted(names))
                self.notices.append(f"{listing}都翻成「{target}」，機關可能分不出來；建議改成不同的譯名")

    def _item_models(self) -> Iterator[Issue]:
        """資源包依名稱選擇模型的條件，要包含地圖裡用到的譯名。"""
        for file in self.patcher.model_files():
            expected, clashes = self.patcher.item_model(file, self.written)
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
        """改寫過的世界存檔：改過的區塊都要能讀取。內容和原圖相同的不用再看，原本就損壞的在抽取時已經記錄。"""
        for file in self.extractor.files:
            if world.source_type(file, self.extractor.profile) is None or not self._is_changed(file):
                continue
            old, new = (e.open_container(file, e.read_bytes(file)) for e in (self.patcher.extractor, self.extractor))
            original = dict(old.items())
            found = [
                (chunk, error, chunk in original and _nbt_error(original[chunk]) is not None)
                for chunk, content in new.items()
                if content != original.get(chunk) and (error := _nbt_error(content))
            ]
            before = {chunk for chunk, _ in old.problems}
            found += [(chunk, message, chunk in before) for chunk, message in new.problems]
            for chunk, message, existing in found:
                yield Issue("nbt", file, 0, f"區塊 {chunk}：{message}", existing)

    def _language_files(self, pack: Pack) -> Iterator[Issue]:
        """寫了 zh_tw.json 的，en_us.json 的每個鍵都要在裡面。"""
        for name, file in pack.files.items():
            if not _LANG.fullmatch(name):
                continue
            try:
                existing = self.patcher.existing_chinese(file)
            except FileFailed:
                continue  # 原圖就壞了，沒有寫入
            path = self.built / (existing[0] if existing else chinese_beside(self.extractor.files[file]))
            if not path.is_file():
                continue
            if not existing:  # 新增的檔案不在匯入清單裡，前面沒有檢查過
                for issue, _ in self._content(chinese_beside(file), path.read_bytes(), False):
                    yield issue
            try:
                text = self.extractor.read(file).removeprefix("\ufeff")
                english = parse_lang(text).value
                chinese = parse_lang(path.read_bytes().decode("utf-8").removeprefix("\ufeff")).value
            except (ComponentError, UnicodeDecodeError, OSError):
                continue  # 前面已經回報
            line = LineIndex(text)
            for entry, node in english.items():
                if not isinstance(node.value, str):
                    continue
                if entry not in chinese:
                    yield Issue("missing_key", file, line(node.start), f"zh_tw.json 缺少 {entry}")
                elif isinstance(chinese[entry].value, str) and chinese[entry].value != node.value:  # 照抄的原文不會更糟
                    for problem in guardrail.format_arguments(node.value, chinese[entry].value):
                        was_there = entry in (parse_lang(existing[1].removeprefix("\ufeff")).value if existing else {})
                        yield Issue("arguments", file, line(node.start), f"{entry}：{problem}", was_there)
