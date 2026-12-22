"""引用圖譜：地圖的機關拿哪些文字來比對。

例如 @e[name="Blacksmith"] 或「手上物品的名稱是 Old Key」。這些文字如果只翻譯顯示的一邊，
比對就會失敗，所以標成 logic_bound，不單獨翻譯。判斷寧可過寬：漏翻只是留下英文，誤翻會
弄壞地圖。
"""

import re
from collections import defaultdict
from collections.abc import Iterable
from dataclasses import dataclass, field

from anvill10n import records
from anvill10n.extract.content import find_texts, strings_in
from anvill10n.extract.syntax import open_value
from anvill10n.records import Record
from anvill10n.textcomp import ComponentError, snbt_codec
from anvill10n.textcomp.model import TextFormat

# 遊戲能夠比對的文字；聊天訊息、標題等只會顯示，沒有指令能比對它們
COMPARABLE = {
    "item_name", "item_lore", "entity_name", "book", "book_title", "sign", "text_display", "storage_text",
}  # fmt: skip


@dataclass
class ReferenceGraph:
    text_format: TextFormat
    names: dict[str, set[tuple[str, str]]] = field(default_factory=lambda: defaultdict(set))  # 文字 → {(原因, 位置)}
    loose: list[str] = field(default_factory=list)  # 無法解析的內容
    _known: dict[str, str | None] = field(default_factory=dict)  # reason_for 的結果

    def add(self, text: str, reason: str, where: str) -> None:
        if re.search(r"\w", text):
            self.names[text.strip()].add((reason, where))
            self._known.clear()

    def add_value(
        self, value, reason: str, where: str, item: str = "", text_format: TextFormat | None = None
    ) -> None:
        """value 是比對條件的內容：裡面的字串，以及字串或元件代表的文字。"""
        for text in strings_in(value):
            self.add(text, reason, where)
            if text.lstrip().startswith("{"):  # 1.20.4 以前的條件把 NBT 寫成字串
                try:
                    self.add_value(snbt_codec.loads(text), reason, where, item, text_format)
                except ComponentError:
                    self.add_loose(text)
        for found in find_texts(value, item=item):
            inner = value
            for key in found.path:
                inner = inner[key]
            try:
                unit = open_value(found.form, inner, text_format or self.text_format).units()[0]
            except ComponentError:
                continue
            for line in {unit.text, *unit.text.split("\n")}:
                self.add(line, reason, where)

    def add_loose(self, text: str) -> None:
        """無法解析的指令；裡面的每個字串都可能是比對條件。"""
        self.loose += {text, text.replace("\\", "")}  # 多層跳脫的字串也要能比對
        self._known.clear()

    def reason_for(self, text: str) -> str | None:
        """文字被拿來比對的原因；沒有被比對時回傳 None。"""
        if text not in self._known:
            self._known[text] = self._reason(text)
        return self._known[text]

    def _reason(self, text: str) -> str | None:
        for line in [text, *text.split("\n")]:
            line = line.strip()
            if found := self.names.get(line):
                return min(reason for reason, _ in found)
        whole = text.strip()
        if len(whole) > 1:
            # 要是一個完整的值才算，例如 name="Old Key" 或 {n:Old Key}；只是句子的一部分不算
            pattern = re.compile(rf"""["'=:,\[{{(]\s*{re.escape(whole)}\s*(?:["',\]}})]|$)""")
            if any(whole in line and pattern.search(line) for line in self.loose):
                return "unparsed_reference"
        return None

    def mark(self, found: Iterable[Record]) -> None:
        """把被比對的文字標成 logic_bound。"""
        for record in found:
            if record.status == records.PENDING and record.kind in COMPARABLE:
                if reason := self.reason_for(record.raw_text_joined):
                    record.status, record.reason, record.risk = records.LOGIC_BOUND, reason, "LOGIC_BOUND"

    def as_json(self) -> dict:
        return {
            text: [{"reason": reason, "where": where} for reason, where in sorted(found)]
            for text, found in sorted(self.names.items())
        }
