"""資源包的物品模型：有些地圖用物品的名稱決定外觀。

assets/*/items/*.json 的 minecraft:select 可以依 custom_name 選擇模型，例如名稱是 Frost Blade
的鐵劍顯示成冰劍。名稱翻譯之後，條件要加上譯名，否則會變回普通的鐵劍。原本的英文保留在條件
裡，還沒翻譯或沒有寫入的物品才不會失去外觀。
"""

import re
from collections.abc import Collection, Iterator, Mapping
from dataclasses import dataclass

from anvill10n.extract.content import COMPONENT
from anvill10n.extract.jsonfile import parse
from anvill10n.extract.syntax import open_value
from anvill10n.textcomp import ComponentError, dumps
from anvill10n.textcomp.model import Node, TextFormat

FILE = re.compile(r"assets/[^/]+/items/.+\.json")
_NAMES = ("custom_name", "item_name")


@dataclass(frozen=True)
class Clash:
    """兩個物品翻譯後同名，無法再用名稱分辨。"""

    position: int
    name: str
    other: str
    target: str


def add_names(text: str, names: Mapping[str, Collection[str]], text_format: TextFormat) -> tuple[str, list[Clash]]:
    """在條件裡加上譯名。names 是名稱的標記文字 → 用到的譯文（也是標記文字）。

    格式錯誤時丟出 ComponentError。
    """
    offset = 1 if text.startswith("\ufeff") else 0
    edits, clashes = [], []
    for select in _selects(parse(text[offset:])):
        cases = [(case.get("when"), _options(case.get("when"))) for case in select.get("cases").value if case.get("when")]
        # 同一個值不能出現在兩個條件裡，遊戲會分不出要用哪一個模型
        taken = {_key(value): (index, value) for index, (_, options) in enumerate(cases) for value in options}
        for index, (when, options) in enumerate(cases):
            added = []
            for value in options:
                for new in _translated(value, names, text_format):
                    owner, other = taken.setdefault(_key(new), (index, value))
                    if owner != index:
                        clashes.append(Clash(when.start + offset, _shown(value), _shown(other), _shown(new)))
                    elif new not in options and new not in added:
                        added.append(new)
            if added:
                edits.append((when.start + offset, when.end + offset, dumps([*options, *added])))
    for start, end, replacement in sorted(edits, reverse=True):
        text = text[:start] + replacement + text[end:]
    return text, clashes


def names_in(text: str) -> dict[str, str]:
    """條件裡的所有名稱：比對用的鍵 → 顯示用的文字。"""
    selects = _selects(parse(text.removeprefix("\ufeff")))
    values = [v for select in selects for case in select.get("cases").value for v in _options(case.get("when"))]
    return {_key(value): _shown(value) for value in values}


def other_conditions(root: Node) -> Iterator[Node]:
    """依物品的其他內容（例如說明文字）選擇模型的條件；這些不會改寫，所以用到的文字不能翻譯。"""
    for node in _component_nodes(root):
        if node.get("cases") is None:
            yield from filter(None, [node.get("value")])
        elif not _by_name(node):
            yield from filter(None, (case.get("when") for case in _items(node.get("cases"))))


def _selects(root: Node) -> Iterator[Node]:
    return (node for node in _component_nodes(root) if _by_name(node))


def _component_nodes(root: Node) -> Iterator[Node]:
    for _, node in root.walk():
        if (name := node.get("property")) and _plain_id(name) == "component":
            yield node


def _by_name(node: Node) -> bool:
    component = node.get("component")
    return component is not None and _plain_id(component) in _NAMES and isinstance(_items(node.get("cases")), list)


def _items(node: Node | None) -> list[Node]:
    return node.value if node is not None and isinstance(node.value, list) else []


def _plain_id(node: Node) -> str | None:
    return node.value.removeprefix("minecraft:") if isinstance(node.value, str) else None


def _options(when: Node | None) -> list:
    """when 可以是一個值，或一串值；符合其中一個就算。"""
    if when is None:
        return []
    value = when.plain()
    return value if isinstance(value, list) else [value]


def _translated(value, names: Mapping[str, Collection[str]], text_format: TextFormat) -> Iterator:
    try:
        fragment = open_value(COMPONENT, value, text_format)
        units = fragment.units()
    except ComponentError:
        return
    # 名稱可能直接寫，也可能寫成翻譯鍵；有其他附屬文字的不處理
    shown = [index for index, unit in enumerate(units) if unit.is_whole or (len(units) == 1 and not unit.whole)]
    if len(shown) == 1 and len(units) <= 2:
        for target in sorted(names.get(units[shown[0]].markup, ())):
            yield fragment.rebuild([target if index == shown[0] else unit.markup for index, unit in enumerate(units)])


def _key(value) -> str:
    """遊戲裡相等的值要得到相同的鍵："名稱" 等於 {"text": "名稱"}，欄位的順序也沒有影響。"""
    if isinstance(value, dict):
        if value.keys() == {"text"}:
            return _key(value["text"])
        return "{" + ",".join(f"{dumps(name)}:{_key(value[name])}" for name in sorted(value)) + "}"
    if isinstance(value, list):
        return "[" + ",".join(map(_key, value)) + "]"
    return dumps(value)


def _shown(value) -> str:
    if isinstance(value, dict):
        return _shown(value.get("text", value.get("fallback", value.get("translate", "")))) + _shown(value.get("extra", []))
    if isinstance(value, list):
        return "".join(map(_shown, value))
    return value if isinstance(value, str) else ""
