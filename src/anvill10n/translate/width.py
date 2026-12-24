"""估算文字在遊戲中的寬度，找出譯文可能超出版面的地方。"""

import re
from dataclasses import dataclass

from anvill10n.textcomp.markup import visible_text
from anvill10n.translate.names import readable
from anvill10n.workspace.records import Record

# 預設字型每個字元前進的像素（含 1 像素間距）；沒有列出的英數字與符號是 6
_NARROW = {
    **dict.fromkeys(" \"()*I[]t{}", 4), **dict.fromkeys("!',.:;i|", 2), **dict.fromkeys("<>fk", 5),
    "`": 3, "l": 3, "@": 7, "~": 7,
}  # fmt: skip
_CHINESE = 9
MAX_RATIO = 1.6
SIGN_WIDTH, HANGING_SIGN_WIDTH = 90, 60
PAGE_WIDTH, PAGE_LINES = 114, 14

# 顯示在固定寬度的介面上、不會自動換行的文字
_GUI_KINDS = {
    "item_name", "entity_name", "bossbar", "objective", "team", "book_title", "title", "actionbar", "lang",
    "advancement", "dialog", "description", "level_name",
}  # fmt: skip


@dataclass(frozen=True)
class Overflow:
    place: str
    kind: str
    source: str
    translation: str
    reason: str


def width(text: str) -> int:
    """最寬一行的像素寬度。"""
    plain = re.sub(r"§.", "", text)
    return max(sum(map(_advance, line)) for line in plain.split("\n"))


def _advance(character: str) -> int:
    if character in _NARROW:
        return _NARROW[character]
    return _CHINESE if ord(character) >= 0x2E80 or character in "—…“”‘’" else 6


def page_lines(text: str) -> int:
    """在書頁裡自動換行後的行數；英文以單字為單位，中文每個字都能換行。"""
    total = 0
    for line in re.sub(r"§.", "", text).split("\n"):
        used, rows = 0, 1
        for piece in re.findall(r"[^\s\u2e80-\uffff]+|\s|[\u2e80-\uffff]", line):
            size = sum(map(_advance, piece))
            if used and used + size > PAGE_WIDTH and not piece.isspace():
                used, rows = 0, rows + 1
            used += size
        total += rows
    return total


def check(record: Record) -> Overflow | None:
    """譯文可能放不下時，回傳說明。"""
    if not record.translation:
        return None
    source, text = visible_text(record.markup), readable(record.translation)
    reason = _reason(record, source, text)
    return reason and Overflow(record.place, record.kind, source, text, reason)


def _reason(record: Record, source: str, text: str) -> str | None:
    if record.kind == "sign":
        hanging = "hanging_sign" in record.anchor.get("at", "")
        limit = HANGING_SIGN_WIDTH if hanging else SIGN_WIDTH
        if width(text) > limit:
            return f"告示牌一行最多 {limit} 像素（約 {limit // _CHINESE} 個中文字），譯文有 {width(text)} 像素"
    elif record.kind == "book":
        if page_lines(text) > max(PAGE_LINES, page_lines(source)):
            return f"書頁最多 {PAGE_LINES} 行，譯文約 {page_lines(text)} 行"
    elif record.kind in _GUI_KINDS and width(source) and width(text) > MAX_RATIO * width(source):
        return f"譯文寬度是原文的 {width(text) / width(source):.1f} 倍（{width(source)} → {width(text)} 像素），建議縮短"
    return None
