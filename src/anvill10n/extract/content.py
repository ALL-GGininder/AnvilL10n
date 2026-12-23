"""在物品、實體、方塊的資料中找出玩家看得到的文字。

指令裡的 SNBT、資料包的 JSON、世界存檔的 NBT 都先轉成一般的 Python 值（dict、list、
str），再用同一套規則尋找，所以三種來源的判斷方式一致。
"""

import re
from collections.abc import Iterator
from dataclasses import dataclass

from anvill10n.textcomp.model import Node, Raw

# 文字存放的形式
COMPONENT = "component"  # 文字元件
STORED = "stored"  # 存在 NBT 裡的文字元件：1.21.4 以前是內含 JSON 的字串，之後是元件本身
PLAIN = "plain"  # 純字串，不能有樣式
SIGN = "sign"  # 告示牌一面的四行
EMBEDDED = "embedded"  # 字串裡包著一整段 SNBT，裡面可能有多個文字

# 不會顯示給玩家的內容；有些是比對條件，由 refgraph 處理
_HIDDEN = {"custom_data", "can_place_on", "can_break", "lock", "Lock", "filtered_messages"}
_LEGACY_SIGN = {"Text1", "Text2", "Text3", "Text4"}


@dataclass(frozen=True)
class Found:
    kind: str
    path: tuple
    form: str


def find_texts(value, *, item: str = "", entity: str = "") -> Iterator[Found]:
    """找出 value 裡的文字。

    item、entity 是 value 所屬的物品或實體，例如 written_book、text_display；value 本身有
    id 欄位時會自動判斷。
    """
    yield from _walk(value, (), item, entity)


def _walk(value, path: tuple, item: str, entity: str) -> Iterator[Found]:
    if isinstance(value, list):
        for index, child in enumerate(value):
            yield from _walk(child, (*path, index), item, "")
        return
    if not isinstance(value, dict):
        return
    own = _short(value.get("id"))
    item, entity = own or item, own or entity
    for key, child in value.items():
        here, name = (*path, key), key.removeprefix("minecraft:")
        if name in _HIDDEN:
            continue
        if key == "CustomName":
            yield Found("entity_name", here, STORED)
        elif name == "potion_contents" and isinstance(child, dict):
            # 這裡的 custom_name 是翻譯鍵的一部分（item.minecraft.potion.effect.<名稱>），不是文字
            yield from _walk({k: v for k, v in child.items() if k != "custom_name"}, here, "", "")
        elif name in ("custom_name", "item_name"):
            yield Found("item_name", here, STORED)
        elif name == "lore" and isinstance(child, list):
            yield from _each("item_lore", here, child, STORED)
        elif key == "display" and isinstance(child, dict) and ("Name" in child or "Lore" in child):
            if "Name" in child:
                yield Found("item_name", (*here, "Name"), STORED)
            if isinstance(child.get("Lore"), list):
                yield from _each("item_lore", (*here, "Lore"), child["Lore"], STORED)
        elif name == "written_book_content" and isinstance(child, dict):
            yield from _book(child, here, STORED)
        elif name == "writable_book_content" and isinstance(child, dict):
            yield from _book(child, here, PLAIN)
        elif key == "pages" and item in ("written_book", "writable_book"):  # 1.20.4 以前
            yield from _book({key: child}, path, STORED if item == "written_book" else PLAIN)
        elif key == "title" and item == "written_book":
            yield from _book({key: child}, path, STORED)
        elif key in ("front_text", "back_text") and isinstance(child, dict):
            if isinstance(child.get("messages"), list):
                yield Found("sign", (*here, "messages"), SIGN)
        elif key in _LEGACY_SIGN:
            yield Found("sign", here, STORED)
        elif key == "text" and entity == "text_display":
            yield Found("text_display", here, STORED)
        elif key == "tag" and isinstance(child, dict):
            yield from _walk(child, here, item, "")
        else:
            yield from _walk(child, here, "", "")


def _short(name) -> str:
    return name.removeprefix("minecraft:") if isinstance(name, str) else ""


def _each(kind: str, path: tuple, values: list, form: str) -> Iterator[Found]:
    for index in range(len(values)):
        yield Found(kind, (*path, index), form)


def _book(book: dict, path: tuple, form: str) -> Iterator[Found]:
    """書名與內文；作者名稱不翻譯。每一項可能包在 {raw: …} 裡。"""
    title = book.get("title")
    if isinstance(title, str):
        yield Found("book_title", (*path, "title"), PLAIN)
    elif isinstance(title, dict) and "raw" in title:
        yield Found("book_title", (*path, "title", "raw"), PLAIN)
    pages = book.get("pages")
    for index, page in enumerate(pages if isinstance(pages, list) else []):
        wrapped = isinstance(page, dict) and "raw" in page
        yield Found("book", (*path, "pages", index, *(["raw"] if wrapped else [])), form)


# ---------------------------------------------------------------- 資料包的 JSON 檔

_CONDITIONS = {"conditions", "condition", "criteria", "predicate", "predicates", "terms", "term", "unlocked"}
_DIALOG_TEXTS = {"title", "external_title", "label", "tooltip", "contents", "display", "description"}
_DESCRIBED = {"enchantment", "jukebox_song", "trim_material", "trim_pattern", "instrument"}


def find_in_registry(registry: str, value) -> Iterator[Found]:
    """找出資料包 JSON 檔（或指令中同樣結構的內容）裡的文字；registry 用單數，例如 loot_table。"""
    if registry == "advancement":
        display = value.get("display") if isinstance(value, dict) else None
        for key in ("title", "description"):
            if isinstance(display, dict) and key in display:
                yield Found("advancement", ("display", key), COMPONENT)
    elif registry == "dialog":
        yield from _dialog(value, ())
    elif registry in _DESCRIBED:
        if isinstance(value, dict) and "description" in value:
            yield Found("description", ("description",), COMPONENT)
    elif registry == "painting_variant":
        for key in ("title", "author"):
            if isinstance(value, dict) and key in value:
                yield Found("description", (key,), COMPONENT)
    elif registry in ("loot_table", "item_modifier", "recipe", "villager_trade"):
        yield from _loot(value, ())
    elif registry == "trial_spawner":  # 生怪的實體資料，包括身上的裝備
        yield from find_texts(value)


def _loot(value, path: tuple) -> Iterator[Found]:
    if isinstance(value, list):
        for index, child in enumerate(value):
            yield from _loot(child, (*path, index))
        return
    if not isinstance(value, dict):
        return
    function = _short(value.get("function"))
    if function == "set_name" and "name" in value:
        yield Found("item_name", (*path, "name"), COMPONENT)
    elif function == "set_lore" and isinstance(value.get("lore"), list):
        yield from _each("item_lore", (*path, "lore"), value["lore"], COMPONENT)
    elif function == "set_nbt" and isinstance(value.get("tag"), str):  # 1.20.4 以前
        yield Found("item_name", (*path, "tag"), EMBEDDED)
    elif function == "set_book_cover" and "title" in value:
        yield from _book({"title": value["title"]}, path, COMPONENT)
    elif function == "set_written_book_pages":
        yield from _book({"pages": value.get("pages")}, path, COMPONENT)
    elif function == "set_writable_book_pages":
        yield from _book({"pages": value.get("pages")}, path, PLAIN)
    for key, child in value.items():
        if key in _CONDITIONS:
            continue
        if key == "components":
            yield from _walk(child, (*path, key), "", "")
        else:
            yield from _loot(child, (*path, key))


def _dialog(value, path: tuple) -> Iterator[Found]:
    if isinstance(value, list):
        for index, child in enumerate(value):
            yield from _dialog(child, (*path, index))
    elif isinstance(value, dict):
        for key, child in value.items():
            here = (*path, key)
            if key in ("action", "dialogs"):
                continue  # 按下按鈕後的動作，不是文字
            if key == "components":
                yield from _walk(child, here, "", "")
            elif key == "description" and isinstance(child, dict) and "contents" in child:
                yield Found("dialog", (*here, "contents"), COMPONENT)
            elif key in _DIALOG_TEXTS:
                yield Found("dialog", here, COMPONENT)
            else:
                yield from _dialog(child, here)


def conditions_in(node: Node) -> Iterator[Node]:
    """JSON 檔裡所有的比對條件。"""
    if isinstance(node.value, list):
        for child in node.value:
            yield from conditions_in(child)
    elif isinstance(node.value, dict):
        for key, child in node.value.items():
            if key in _CONDITIONS:
                yield child
            else:
                yield from conditions_in(child)


# ---------------------------------------------------------------- storage


def find_in_storage(value, path: tuple = ()) -> Iterator[Found]:
    """storage 裡會顯示給玩家的內容：文字元件（之後用 {"nbt":…,"interpret":true} 顯示），以及物品的
    名稱與說明。其他欄位的意義由地圖作者決定，不猜測。

    文字元件的清單常常是一行一筆、由機關依序取用，所以每個元素分開處理，長度不變。
    """
    if _is_component(value):
        yield Found("storage_text", path, COMPONENT)
    elif isinstance(value, (list, dict)):
        for key, child in enumerate(value) if isinstance(value, list) else value.items():
            item = list(find_texts({key: child})) if key in ("display", "components") else []
            if item:
                yield from (Found(found.kind, (*path, *found.path), found.form) for found in item)
            else:
                yield from find_in_storage(child, (*path, key))


def _is_component(value) -> bool:
    if isinstance(value, dict):
        return isinstance(value.get("text"), str) or isinstance(value.get("translate"), str)
    if isinstance(value, list):  # 混合字串與元件的清單，只可能是一整段文字
        kinds = {type(child) for child in value}
        return kinds == {str, dict} and all(_is_component(v) for v in value if isinstance(v, dict))
    return False


def looks_like_sentence(text: str) -> bool:
    return re.search(r"[A-Za-z]{2,}\s+[A-Za-z]{2,}", text) is not None


def strings_in(value) -> Iterator[str]:
    """所有的字串值，不含欄位名稱與數字。"""
    if isinstance(value, str):
        yield value
    elif isinstance(value, (list, dict)) and not isinstance(value, Raw):
        for child in value if isinstance(value, list) else value.values():
            yield from strings_in(child)
