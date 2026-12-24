"""殘留英文清單：程式沒辦法翻譯、會留在地圖裡的英文，以及各自的原因。

內容都來自 strings.jsonl。還沒翻的、有譯文但還沒寫入的，以及人或 Agent 決定保留原文的不算，
另外有筆數可以看。
"""

import re
from collections.abc import Iterable

from anvill10n.media import fonts
from anvill10n.textcomp.markup import PLACEHOLDER
from anvill10n.translate.progress import reason_of
from anvill10n.workspace import records
from anvill10n.workspace.records import Record

_LEFT = {records.MANUAL, records.UNPARSED, records.LOGIC_BOUND, records.GUARD_FAILED}
_CONTENT = re.compile(r"\{\w+\}")  # 不能翻譯的內容，例如 {selector}


def find(found: Iterable[Record], written: Iterable[str]) -> list[dict]:
    """written 是已經寫進成品的 uid。"""
    done = set(written)
    result = []
    for record in found:
        if record.uid not in done and (text := _english(record)):
            where = record.anchor.get("at") or record.context_hint
            if record.line:
                where = f"{where} 第 {record.line} 行".lstrip()
            result.append({"file": record.file, "where": where, "text": text, "reason": reason_of(record)})
    return result


def _english(record: Record) -> str:
    """這一筆留下的英文；沒有英文，或已經有譯文時是空字串。"""
    if record.reason == "custom_font":
        shown = [text for _, text in record.anchor.get("fonts", ()) if fonts.is_readable(text)]
        return " ".join(shown).strip()
    if record.status not in _LEFT or record.anchor.get("no_text"):
        return ""
    plain = PLACEHOLDER.sub(" ", _CONTENT.sub(" ", record.raw_text_joined))
    return record.raw_text_joined if record.reason == records.PLAYER_NAME or re.search(r"[A-Za-z]{2}", plain) else ""
