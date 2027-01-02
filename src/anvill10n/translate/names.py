"""每一筆的狀態，以及同名的名稱怎麼合成一個。"""

import hashlib
import json
from collections.abc import Iterable, Mapping
from dataclasses import dataclass

from anvill10n.textcomp.markup import MarkupError, visible_text
from anvill10n.translate.glossary import Term
from anvill10n.workspace import records
from anvill10n.workspace.records import NAME_KINDS, Record

# 給人看的分類
PENDING, TRANSLATED, WAITS, FAILED, SKIPPED, UNSUPPORTED = (
    "pending", "translated", "person", "failed", "skip", "unsupported",
)  # fmt: skip
HIDDEN = "hidden"  # 因為玩家名稱遮住，可以由人填譯文；要看原文才知道，見 Reading.is_hidden
_KEPT = (records.MODEL_SKIP, records.PERSON_SKIP)  # 由 Agent 或人決定保留原文；其他的 skip 是抽取時自動判斷的
UNUSABLE = (records.REBUILD_FAILED, records.SERVER_ERROR)  # 譯文不能用，要換一種寫法
# 模組翻譯：不發給 AI 的原因
NOT_CHOSEN, SAME_ENGLISH, TERM_SKIPPED = "not_chosen", "same_english", "term_skipped"
_REASONS = {
    records.TOO_LONG: "文字太長，要由人翻譯",
    records.REBUILD_FAILED: "譯文放不回地圖，保留原文；可以改寫譯文再試",
    records.SERVER_ERROR: "譯文讓遊戲出錯，保留原文；可以改寫譯文再試",
    records.NAME_CHANGED: "用到的名稱已變更，待人確認",
    records.MODEL_SKIP: "Agent 判斷不需要翻譯",
    records.PERSON_SKIP: "使用者決定不翻譯",
    "already_chinese": "已經是中文",
    "no_letters": "沒有要翻譯的文字",
    "custom_font": "使用自訂字型",
    "has_zh_tw": "地圖已有繁體中文",
    "macro": "巨集產生的文字，無法自動處理",
    "unknown_use": "用途不明，無法自動處理",
    "damaged_chunk": "區塊損壞，無法讀取",
    "not_utf8": "檔案不是 UTF-8 編碼",
    "syntax_error": "格式無法解析",
    records.PLAYER_NAME: "含有玩家名稱，不送給 AI，保留原文",
    "score_holder": "這是記分板上分數的名稱，所有用到的指令都要一起改，所以保留原文",
    "input_value": "這是輸入框的預設值或選項的代號，按下按鈕後會交給指令，所以保留原文",
    NOT_CHOSEN: "這個模組還沒有勾選",
    SAME_ENGLISH: "模組附了繁中，但內容和英文相同；要翻的話，勾選「包含還是英文的」",
    TERM_SKIPPED: "使用者略過了這個常用詞",
    "other_locale": "只寫在其他地區的英文語言檔，en_us.json 沒有這個鍵",
}


def reason_of(record: Record) -> str | None:
    """沒有翻譯的原因，給人看的說明。"""
    if record.status == records.LOGIC_BOUND:
        return "機關會比對這段文字，翻譯會讓機關失效，所以保留原文"
    return _REASONS.get(record.reason, record.reason)


def dumps(value) -> str:
    """回傳內容實際送出的樣子；字元上限以它計算。"""
    return json.dumps(value, ensure_ascii=False, separators=(",", ":"))


@dataclass
class Name:
    """一個名稱，以及地圖裡用到它的每一處；標成例外的地方自己是一個 Name。"""

    source: str
    records: list[Record]
    target: str | None = None
    confirmed: bool = False

    @property
    def main(self) -> Record:
        """標記最少的那一筆，代表這個名稱。"""
        return min(self.records, key=lambda r: (r.markup.count("<"), len(r.markup)))

    @property
    def separate(self) -> bool:
        return self.records[0].separate

    @property
    def is_complete(self) -> bool:
        return all(r.status == records.TRANSLATED or is_kept(r) for r in self.records)


@dataclass(frozen=True)
class Entry:
    """可以由人翻譯的一項：一個名稱，或一段文字（內容相同的物品說明只算一項）。

    同名但樣式不同、譯名套不上去的地方另外算一項，要自己寫標記。
    """

    main: Record  # 代表這一項
    records: list[Record]
    is_name: bool
    name: Name | None  # 譯文都放不回地圖的名稱沒有

    @property
    def is_kept(self) -> bool:
        """已經決定保留原文。"""
        return is_kept(self.main)

    @property
    def is_variant(self) -> bool:
        """同名但樣式不同的另一種寫法；譯名要和主要的那一項相同。"""
        return self.name is not None and all(record is not self.name.main for record in self.records)


def names_in(found: Iterable[Record], terms: Mapping[str, Term]) -> dict[str, Name]:
    """要翻譯的名稱：Record.name → Name。同名的都算同一個，標成例外的除外。

    決定保留原文的名稱也在裡面，譯名就是原文：Agent 不能自己決定不翻，要由人確認。
    """
    names: dict[str, Name] = {}
    for record in found:
        if record.kind in NAME_KINDS and is_translatable(record) and (record.status != records.SKIP or is_kept(record)):
            names.setdefault(record.name, Name(source_of(record), [])).records.append(record)
    for name in names.values():
        shown = {shown_text(r) for r in name.records if r.status == records.TRANSLATED}
        if len(shown) == 1:
            [name.target] = shown
        elif not shown and name.is_complete:
            name.target = name.source
        term = terms.get(name.source)
        if name.separate:
            name.confirmed = name.is_complete and all(r.confirmed for r in name.records)
        else:
            name.confirmed = name.is_complete and term is not None and term.locked and term.target == name.target
    return names


def source_of(record: Record) -> str:
    return record.raw_text_joined.strip()


def is_replaceable(record: Record) -> bool:
    """名稱的原文完整出現一次，可以直接換成譯名。"""
    return record.markup.count(source_of(record)) == 1


def is_kept(record: Record) -> bool:
    """由 Agent 或人決定保留原文。"""
    return record.status == records.SKIP and record.reason in _KEPT


def shown_text(record: Record) -> str:
    return readable(record.translation or "").strip()


def readable(text: str) -> str:
    """去掉標記後的文字；退回的譯文可能連標記都是壞的，那就照原樣。"""
    try:
        return visible_text(text)
    except MarkupError:
        return text


def is_translatable(record: Record) -> bool:
    """譯文寫得回地圖的紀錄；不能用的（_UNUSABLE）已經保留原文，不擋住流程。"""
    if record.status == records.MANUAL:
        return record.reason == records.TOO_LONG
    return record.status not in (records.LOGIC_BOUND, records.UNPARSED)


def uses_old_name(text: str, old: str | None, new: str) -> bool:
    """譯文用的是不是改名前的譯名；新舊名稱可能互相包含。"""
    if new not in text:
        return True
    return bool(old) and old != new and old in (text.replace(new, "") if old in new else text)


def status_of(record: Record) -> str:
    """給人看的分類。"""
    if record.reason in (records.NAME_CHANGED, records.TOO_LONG) or record.status == records.GUARD_FAILED:
        return WAITS
    if record.status == records.PENDING:
        return PENDING
    if record.status == records.TRANSLATED:
        return TRANSLATED
    if record.status == records.SKIP:
        return SKIPPED
    return FAILED if record.reason in UNUSABLE else UNSUPPORTED


def version_of(record: Record) -> str:
    """譯文的版本；內容相同就相同。"""
    content = [status_of(record), record.translation, record.by]
    return hashlib.sha256(dumps(content).encode("utf-8", "surrogatepass")).hexdigest()[:12]
