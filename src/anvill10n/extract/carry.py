"""從工作區抽取文字並存檔（l10n/strings.jsonl）；先前已有的譯文會保留。"""

import json
from pathlib import Path

from anvill10n.common.files import write_atomic
from anvill10n.extract import players
from anvill10n.extract.extractor import ExtractResult, Extractor
from anvill10n.workspace import records, verify_original
from anvill10n.workspace.records import NAME_KINDS, Record

GRAPH = "l10n/graph.json"  # 函式之間的呼叫關係，以及被機關拿來比對的文字


def extract(workspace: Path) -> ExtractResult:
    """從原圖抽取文字並存檔。先前已有的譯文會保留。"""
    verify_original(workspace)
    result = Extractor(workspace).run()
    if (workspace / records.STRINGS).exists():
        old = records.load(workspace)
        allowed = {record.uid for record in old if record.allowed}
        # 含有玩家名稱、由使用者自己填了譯文的；同名的要一起
        filled = [record for record in old if record.has_player and record.reason != records.PLAYER_NAME]
        uids = {record.uid for record in filled}
        names = {record.raw_text_joined.strip() for record in filled if record.kind in NAME_KINDS and not record.separate}
        alone = {record.uid for record in old if record.separate}
        for record in result.records:
            if (content := result.hidden.get(record.uid)) is None:
                continue
            if record.uid in allowed:
                records.show(record, content)
            elif record.uid in uids:
                records.reveal(record, content)
            elif record.kind in NAME_KINDS and record.uid not in alone and content["raw_text_joined"].strip() in names:
                records.reveal(record, content)
        _keep_translations(result.records, old)
        for record in result.records:
            if record.has_player and record.status == records.PENDING:  # 先前的譯文對不上，不能變成待翻
                if record.kind in NAME_KINDS:
                    record.status, record.reason = records.GUARD_FAILED, records.NEEDS_PERSON
                else:
                    records.hide(record)
    hidden = json.dumps(result.hidden, ensure_ascii=False, indent=1)
    write_atomic(workspace / records.HIDDEN_TEXTS, f"{hidden}\n".encode("utf-8", "surrogatepass"))
    players.save_names(workspace, result.players)
    records.save_styles(workspace, result.styles)
    records.save(workspace, result.records)
    content = {"calls": result.calls, "references": result.references, "pairs": result.pairs}
    write_atomic(workspace / GRAPH, records.json_file(content))
    return result


def extract_styles(workspace: Path) -> int:
    """替舊版建立的工作區補上顏色，不動其他檔案；回傳有樣式的筆數。"""
    verify_original(workspace)
    styles = Extractor(workspace).run().styles
    records.save_styles(workspace, styles)
    return len(styles)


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
