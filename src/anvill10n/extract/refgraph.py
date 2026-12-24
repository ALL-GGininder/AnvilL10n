"""引用圖譜：地圖的機關拿哪些文字來比對。

例如 @e[name="Blacksmith"] 或「手上物品的名稱是 Old Key」。這些文字如果只翻譯顯示的一邊，
比對就會失敗。所以分成兩種：

- 每一處都找得到、也改得動的，顯示與比對一起改寫（pairs）。
- 其餘標成 logic_bound，不翻譯。

判斷寧可過寬：漏翻只是留下英文，誤翻會弄壞地圖。
"""

import re
from collections import defaultdict
from collections.abc import Callable, Iterable, Iterator, Mapping
from dataclasses import dataclass, field

from anvill10n.extract import pairs
from anvill10n.extract.content import find_texts
from anvill10n.extract.syntax import open_value
from anvill10n.textcomp import ComponentError, snbt_codec
from anvill10n.textcomp.model import TextFormat
from anvill10n.workspace import records
from anvill10n.workspace.records import Record

# 遊戲能夠比對的文字；聊天訊息、標題等只會顯示，沒有指令能比對它們
COMPARABLE = {
    "item_name", "item_lore", "entity_name", "book", "book_title", "sign", "text_display", "storage_text",
}  # fmt: skip
# 可以成對改寫的類型
PAIR_KINDS = {"item_name", "entity_name"}

# 由值裡面的路徑得到改寫時需要的位置；不能改寫時回傳 None
Locate = Callable[[tuple], dict | None]


@dataclass(frozen=True)
class Reference:
    reason: str
    where: str
    site: dict | None = None  # 在檔案裡的位置，見 patch；None 代表無法改寫


@dataclass
class ReferenceGraph:
    text_format: TextFormat
    names: dict[str, list[Reference]] = field(default_factory=lambda: defaultdict(list))
    loose: list[str] = field(default_factory=list)  # 無法解析的內容
    pairs: dict[str, list[dict]] = field(default_factory=dict)  # 可以成對改寫的名稱 → 比對條件的位置
    _known: dict[str, str | None] = field(default_factory=dict)  # reason_for 的結果

    def add(self, text: str, reason: str, where: str, site: dict | None = None) -> None:
        if not re.search(r"\w", text):
            return
        if site is not None and not _can_swap(site, text):
            site = None
        self.names[text.strip()].append(Reference(reason, where, site))
        self._known.clear()

    def add_value(
        self,
        value,
        reason: str,
        where: str,
        *,
        item: str = "",
        key: str | None = None,
        text_format: TextFormat | None = None,
        locate: Locate = lambda path: None,
    ) -> None:
        """value 是比對條件的內容：裡面的名稱，以及其他所有字串。

        key 有值時，value 是物品的這個元件，例如 custom_name。
        """
        prefix = 0 if key is None else 1
        covered = []
        for found in find_texts(value if key is None else {key: value}, item=item):
            path = found.path[prefix:]
            inner = value
            for step in path:
                inner = inner[step]
            try:
                units = open_value(found.form, inner, text_format or self.text_format).units()
            except ComponentError:
                continue
            covered.append(path)
            text = units[0].whole or units[0].text  # 用翻譯鍵寫的名稱，比對的是翻譯鍵本身
            # 這種寫法的名稱如果不會翻譯，條件也不能換
            fixed = units[0].whole and not any(unit.is_whole for unit in units)
            self.add(text, reason, where, locate(path) if found.kind in PAIR_KINDS and not fixed else None)
            if "\n" in text:
                for line in text.split("\n"):
                    self.add(line, reason, where)
        for path, text in _strings(value):
            if any(path[: len(done)] == done for done in covered):
                continue
            self.add(text, reason, where)
            if text.lstrip()[:1] in ("{", "["):  # 1.20.4 以前的條件把 NBT 或文字元件寫成字串
                try:
                    self.add_value(snbt_codec.loads(text), reason, where, item=item, text_format=text_format)
                except ComponentError:
                    if text.lstrip().startswith("{"):
                        self.add_loose(text)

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
            # 從無法解析的指令找到的名稱，反斜線都已經去掉
            if found := self.names.get(line.strip()) or self.names.get(line.strip().replace("\\", "")):
                return min(reference.reason for reference in found)
        return "unparsed_reference" if self._in_loose(text.strip()) else None

    def _in_loose(self, text: str) -> bool:
        if "\\" in text and self._in_loose(text.replace("\\", "")):
            return True
        if len(text) < 2:
            return False
        # 要是一個完整的值才算，例如 name="Old Key" 或 {n:Old Key}；只是句子的一部分不算
        pattern = re.compile(rf"""["'=:,\[{{(]\s*{re.escape(text)}\s*(?:["',\]}})]|$)""")
        return any(text in line and pattern.search(line) for line in self.loose)

    # ------------------------------------------------------------ 決定怎麼處理

    def mark(
        self, found: Iterable[Record], can_swap: Callable[[Record], bool], complete: bool, wholes: Mapping[str, str]
    ) -> None:
        """標出被比對的文字。

        wholes 是只有一部分用翻譯鍵寫成的文字：uid → 完整的內容。被比對時無法一起改，整則都保留原文。
        can_swap 判斷顯示的一邊能不能只替換名稱；complete 為假代表地圖有讀不到的內容，無法
        確定已經找到所有的比對條件，這時全部保留原文。
        """
        by_text: dict[str, list[Record]] = defaultdict(list)
        for record in found:
            if record.status == records.PENDING and (whole := wholes.get(record.uid)) and (reason := self.reason_for(whole)):
                record.status, record.reason, record.risk = records.LOGIC_BOUND, reason, "LOGIC_BOUND"
            if record.status == records.PENDING and record.kind in COMPARABLE:
                by_text[record.raw_text_joined.strip()].append(record)
        for text, group in by_text.items():
            reason = self.reason_for(text)
            if reason is None:
                continue
            names = [record for record in group if record.kind in PAIR_KINDS]
            if complete and names and self._pairable(text) and all(
                record.markup == record.raw_text_joined == text and can_swap(record) for record in names
            ):
                self.pairs[text] = [reference.site for reference in self.names[text]]
                for record in names:  # 其他類型（例如告示牌）沒有被比對，照常翻譯
                    record.risk = "LOGIC_BOUND"
                continue
            for record in group:
                record.status, record.reason, record.risk = records.LOGIC_BOUND, reason, "LOGIC_BOUND"

    def _pairable(self, text: str) -> bool:
        references = self.names.get(text)
        if "\\" in text and text.replace("\\", "") in self.names:
            return False
        return bool(references) and all(r.site for r in references) and not self._in_loose(text)

    def as_json(self) -> dict:
        return {
            text: [{"reason": r.reason, "where": r.where} for r in found]
            for text, found in sorted(self.names.items())
        }


def _can_swap(site: dict, text: str) -> bool:
    try:
        swap_site(site, site["source"], text, "名")
    except ComponentError:
        return False
    return True


def swap_site(site: dict, source, old: str, new: str):
    """改寫一個比對條件；source 是目前的內容。"""
    if site["form"] == pairs.VALUE:
        return pairs.swap_value(source, old, new)
    return pairs.swap(site["form"], source, old, new)


def _strings(value, path: tuple = ()) -> Iterator[tuple[tuple, str]]:
    if isinstance(value, str):
        yield path, value
    elif isinstance(value, (list, dict)):
        for key, child in enumerate(value) if isinstance(value, list) else value.items():
            yield from _strings(child, (*path, key))
