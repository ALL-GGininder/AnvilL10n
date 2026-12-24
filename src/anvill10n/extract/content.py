"""在物品、實體、方塊的資料中找出玩家看得到的文字。

指令裡的 SNBT、資料包的 JSON、世界存檔的 NBT 都先轉成一般的 Python 值（dict、list、
str），再用同一套規則尋找，所以三種來源的判斷方式一致。
"""

import re
from collections.abc import Iterator
from dataclasses import dataclass

from anvill10n.textcomp import ComponentError, json_codec
from anvill10n.textcomp.markup import PLACEHOLDER, TRANSLATE_KEY, is_literal_key
from anvill10n.textcomp.model import CONTENT_FIELDS, STYLE_FIELDS, Node, Raw

# 文字存放的形式
COMPONENT = "component"  # 文字元件
OBJECT = "object"  # 文字元件，而且原本是物件就要維持物件
STORED = "stored"  # 存在 NBT 裡的文字元件：1.21.4 以前是內含 JSON 的字串，之後是元件本身
PLAIN = "plain"  # 純字串，不能有樣式
SIGN = "sign"  # 告示牌一面的四行
EMBEDDED = "embedded"  # 字串裡包著一整段 SNBT，裡面可能有多個文字
RUN = "run"  # 字串裡是一條完整的指令
LISTED = ""  # 只列進殘留英文清單，不翻譯

# 不會顯示給玩家的內容；有些是比對條件，由 refgraph 處理
_HIDDEN = {"custom_data", "can_place_on", "can_break", "lock", "Lock"}
_LEGACY_SIGN = {"Text1", "Text2", "Text3", "Text4"}
# 直接寫在物品上的唱片、樂器、紋飾：說明文字在 description
_INLINE = {"jukebox_playable", "instrument", "trim", "provides_trim_material"}
# 遊戲寫死的名稱有特殊效果（上下顛倒、彩虹羊、攻擊所有生物、特殊的兔子），翻譯後就失效
_EFFECT_NAMES = {"Dinnerbone": "", "Grumm": "", "jeb_": "sheep", "Johnny": "vindicator", "Toast": "rabbit"}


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
            if not _has_effect(child, entity):
                yield Found("entity_name", here, STORED)
        elif name == "potion_contents" and isinstance(child, dict):
            # 這裡的 custom_name 是翻譯鍵的一部分（item.minecraft.potion.effect.<名稱>），不是文字
            yield from _walk({k: v for k, v in child.items() if k != "custom_name"}, here, "", "")
        elif name in ("custom_name", "item_name"):
            if item != "name_tag" or not _has_effect(child, ""):  # 命名牌可以把名稱給生物
                yield Found("item_name", here, STORED)
        elif name in _INLINE:
            yield from _descriptions(child, here)
        elif name in ("variant", "painting/variant") and isinstance(child, dict):
            yield from _each_field("description", here, child, ("title", "author"))
        elif name == "attribute_modifiers":  # 1.21.6 起可以自訂顯示的文字
            yield from _attributes(child, here)
        elif key == "Command" and isinstance(child, str) and child.strip():
            yield Found("command", here, RUN)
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
            for side in ("messages", "filtered_messages"):
                if isinstance(child.get(side), list):
                    yield Found("sign", (*here, side), SIGN)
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


def _has_effect(name, entity: str) -> bool:
    """名稱是不是遊戲寫死的；不知道是哪一種生物時也算。"""
    if isinstance(name, str) and name[:1] in ('"', "{", "["):  # 1.21.4 以前是內含 JSON 的字串
        try:
            name = json_codec.loads(name)
        except ComponentError:
            return False
    text = name.get("text", name.get("translate")) if isinstance(name, dict) else name
    return isinstance(text, str) and text in _EFFECT_NAMES and (not entity or _EFFECT_NAMES[text] in ("", entity))


def _each(kind: str, path: tuple, values: list, form: str) -> Iterator[Found]:
    for index in range(len(values)):
        yield Found(kind, (*path, index), form)


def _each_field(kind: str, path: tuple, value, names: tuple[str, ...]) -> Iterator[Found]:
    for name in names:
        if isinstance(value, dict) and name in value:
            yield Found(kind, (*path, name), COMPONENT)


def _descriptions(value, path: tuple) -> Iterator[Found]:
    if isinstance(value, dict):
        yield from _each_field("description", path, value, ("description",))
        for key, child in value.items():
            if key != "description":
                yield from _descriptions(child, (*path, key))


def _attributes(value, path: tuple) -> Iterator[Found]:
    if isinstance(value, dict):  # 1.21.4 以前多包一層
        value, path = value.get("modifiers"), (*path, "modifiers")
    for index, modifier in enumerate(value if isinstance(value, list) else ()):
        display = modifier.get("display") if isinstance(modifier, dict) else None
        if isinstance(display, dict) and _short(display.get("type")) == "override":
            yield from _each_field("item_lore", (*path, index, "display"), display, ("value",))


def _book(book: dict, path: tuple, form: str) -> Iterator[Found]:
    """書名與內文；作者名稱不翻譯。每一項可能包在 {raw: …} 裡。"""
    title = book.get("title")
    if isinstance(title, str):
        yield Found("book_title", (*path, "title"), PLAIN)
    elif isinstance(title, dict):
        for version in _versions(title):
            yield Found("book_title", (*path, "title", version), PLAIN)
    pages = book.get("pages")
    for index, page in enumerate(pages if isinstance(pages, list) else []):
        if isinstance(page, dict) and "raw" in page:
            for version in _versions(page):
                yield Found("book", (*path, "pages", index, version), form)
        else:
            yield Found("book", (*path, "pages", index), form)


def _versions(value: dict) -> list[str]:
    """filtered 是開啟文字過濾的玩家看到的版本。"""
    return [name for name in ("raw", "filtered") if name in value]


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
    elif registry in ("trial_spawner", "worldgen/processor_list"):  # 生怪的實體資料與裝備；結構裡的方塊資料
        yield from find_texts(value)
    elif registry == "chat_type":
        for part in ("chat", "narration"):
            if isinstance(value, dict) and isinstance(value.get(part), dict):
                yield from _literal_key(value[part], (part,), "translation_key")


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
            if key == "action" and isinstance(child, dict) and "type" in child:
                yield from _dialog_action(child, here)
            elif key == "label_format":
                yield from _literal_key(value, path, key)
            elif key == "initial" and isinstance(child, str):
                yield Found("dialog_initial", here, LISTED)
            elif key == "options" and isinstance(child, list):
                for index, option in enumerate(child):
                    if isinstance(option, str):  # 沒有另外寫顯示的文字，代號直接當成選項
                        yield Found("dialog_option", (*here, index), LISTED)
                yield from _dialog(child, here)
            elif key == "components":
                yield from _walk(child, here, "", "")
            elif key == "description" and isinstance(child, dict) and "contents" in child:
                yield Found("dialog", (*here, "contents"), COMPONENT)
            elif key in _DIALOG_TEXTS:
                yield Found("dialog", here, COMPONENT)
            else:
                yield from _dialog(child, here)


def _dialog_action(action: dict, path: tuple) -> Iterator[Found]:
    """按下按鈕之後的動作。"""
    kind = _short(action["type"])
    if kind == "run_command" and isinstance(action.get("command"), str):
        yield Found("command", (*path, "command"), RUN)
    elif kind == "dynamic/run_command" and isinstance(action.get("template"), str):
        yield Found("dialog_template", (*path, "template"), LISTED)
    elif kind == "show_dialog":
        yield from _dialog(action.get("dialog"), (*path, "dialog"))


def _literal_key(value: dict, path: tuple, field: str) -> Iterator[Found]:
    if is_literal_key(value.get(field)):
        yield Found(TRANSLATE_KEY, (*path, field), PLAIN)


def sound_subtitles(value) -> Iterator[Found]:
    """sounds.json 的字幕；沒有寫在語言檔的字幕會原樣顯示。"""
    for name, sound in value.items() if isinstance(value, dict) else ():
        if isinstance(sound, dict):
            yield from _literal_key(sound, (name,), "subtitle")


def credits(value) -> Iterator[Found]:
    """製作名單的標題；名單裡的人名不翻譯。"""
    if isinstance(value, list):
        for index, child in enumerate(value):
            yield from (Found(f.kind, (index, *f.path), f.form) for f in credits(child))
    elif isinstance(value, dict):
        for key, child in value.items():
            if key in ("section", "discipline", "title") and isinstance(child, str):
                yield Found("credits", (key,), PLAIN)
            elif key != "names":
                yield from (Found(f.kind, (key, *f.path), f.form) for f in credits(child))


def credited_names(value) -> Iterator[str]:
    if isinstance(value, (list, dict)):
        for key, child in enumerate(value) if isinstance(value, list) else value.items():
            yield from strings_in(child) if key == "names" else credited_names(child)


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

    文字元件的清單常常是一行一筆、由機關依序取用，所以每個元素分開處理，長度不變。元件裡如果另外放了
    自訂的欄位（例如對話的選項），文字和選項分開處理。
    """
    if _is_component(value):
        inner = [found for key in _custom_fields(value) for found in find_in_storage(value[key], (*path, key))]
        if not inner:
            yield Found("storage_text", path, OBJECT)  # 機關可能用 lines[0].text 這種路徑取用
            return
        if isinstance(value.get("text"), str):
            yield Found("storage_text", (*path, "text"), PLAIN)
        for index, child in enumerate(value["extra"] if isinstance(value.get("extra"), list) else ()):
            yield Found("storage_text", (*path, "extra", index), OBJECT)
        yield from inner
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


def _custom_fields(value) -> list[str]:
    """文字元件裡不屬於遊戲的欄位。"""
    return [key for key in value if key not in CONTENT_FIELDS | STYLE_FIELDS] if isinstance(value, dict) else []


# ---------------------------------------------------------------- 沒有抽到的字串

# 不會顯示的欄位。storage 與函式參數的欄位名稱由地圖作者決定，只排除物品等資料與註解的固定寫法
_NEVER_SHOWN = {"insertion", "profile", "SkullOwner", "can_place_on", "can_break", "_comment", "__comment__", "//"}
_INTERNAL = {
    *_CONDITIONS, *_NEVER_SHOWN, "icon", "LastOutput", "author", "names", "tags", "Tags", "comment", "lock", "Lock",
}  # fmt: skip
# 中間那段要以字母結尾，否則「a-----…」的每個 - 都有兩種配法，很長時要好幾秒
_WORD = re.compile(r"[^\w\s]*[A-Za-z](?:[A-Za-z'’\-]*[A-Za-z])?[^\w\s]*")
_CAPITALIZED = re.compile(r"[^\w\s]*[A-Z][a-z]{2,}[!?.:,…]*")
_REFERENCE = re.compile(
    r"""(?:^|[\s#!"'])(?=[0-9_.\-]*[a-z])[a-z0-9_.\-]+:[a-z0-9_./\-]+|@[praesn](?:\[|\s|$)|[~^](?:-?\d|\s+[~^])"""
)


# 可能會顯示文字的指令
_COMMAND = re.compile(
    r"\s*[/$]?(?:execute\s.*\brun\s+)?"
    r"(?:tellraw|title|say|me|msg|tell|w|give|summon|setblock|data|item|loot|bossbar|team|scoreboard)\s",
    re.DOTALL,
)


def uncovered(value, found: list[Found], path: tuple = ()) -> Iterator[tuple[tuple, str]]:
    """不在 found 裡的字串，以及各自的路徑；文字元件裡自訂欄位的字串也算。"""
    yield from _uncovered(value, {item.path: item.form for item in found}, path)


def _uncovered(value, forms: dict[tuple, str], path: tuple) -> Iterator[tuple[tuple, str]]:
    if path in forms:
        custom = _custom_fields(value) if forms[path] in (COMPONENT, OBJECT, STORED) else []
        for key in custom:
            yield from _uncovered(value[key], forms, (*path, key))
    elif isinstance(value, str):
        yield path, value
    elif isinstance(value, (dict, list)):
        for key, child in value.items() if isinstance(value, dict) else enumerate(value):
            yield from _uncovered(child, forms, (*path, key))


def unknown_texts(value, found: list[Found], *, free: bool = False, entity: str = "") -> Iterator[Found]:
    """用途不明、但看起來像英文的字串；只列出來，讓使用者判斷。

    也包括可能是指令的字串，要再由 CommandParser.visible 取出其中的文字。free 代表欄位的意義由地圖作者
    決定（storage、函式的參數）：單獨一個單字也算，欄位名稱也不能拿來判斷用途。
    """
    hidden = _NEVER_SHOWN if free else _INTERNAL
    for path, text in uncovered(value, found):
        if not hidden.isdisjoint(path) or (path and path[-1] == "text" and _ignores_text(value, path, entity)):
            continue
        # custom_data 只有地圖的指令會用，短的多半是代號
        words = 3 if "custom_data" in path or "minecraft:custom_data" in path else 2
        if looks_like_text(text, single_words=free, words=words) or _COMMAND.match(text):
            yield Found("unknown", path, LISTED)


def _ignores_text(value, path: tuple, entity: str) -> bool:
    """只有 text_display 會顯示 text 欄位，寫在其他實體上沒有作用。"""
    for key in path[:-1]:
        value = value[key]
    owner = _short(value.get("id")) or (entity if len(path) == 1 else "")
    return owner not in ("", "text_display")


def looks_like_text(text: str, *, single_words: bool = False, words: int = 2) -> bool:
    """像是給人看的英文：有相鄰的 words 個單字。指令、ID、選擇器與座標不算。

    single_words 為真時，首字母大寫的單字也算，例如 Blacksmith；只用在意義由地圖作者決定的地方。
    """
    plain = PLACEHOLDER.sub(" ", text).strip()
    if single_words and _CAPITALIZED.fullmatch(plain):
        return True
    if plain[:1] in ("{", "[", '"'):  # 1.21.4 以前，文字元件是內含 JSON 的字串
        try:
            return any(looks_like_text(part, words=words) for part in strings_in(json_codec.loads(plain)))
        except ComponentError:
            if plain[0] == "{":
                return False
    if _REFERENCE.search(plain) or "://" in plain:
        return False
    marks = "".join(
        "x" if _WORD.fullmatch(word) and len(re.findall(r"[A-Za-z]", word)) > 1 else " " for word in plain.split()
    )
    return "x" * words in marks


def commands_in(value, action: str = "run_command") -> Iterator[str]:
    """資料裡會執行的指令：點擊事件、對話框的按鈕、命令方塊。按鈕的樣板會換掉變數，以 $ 開頭表示巨集。

    action 是 suggest_command 時，改列出只會填進聊天欄的指令。
    """
    runs = action == "run_command"
    if isinstance(value, list):
        for child in value:
            yield from commands_in(child, action)
    elif isinstance(value, str):
        if "clickEvent" in value:  # 1.21.4 以前，文字元件是內含 JSON 的字串
            try:
                yield from commands_in(json_codec.loads(value), action)
            except ComponentError:
                pass
    elif isinstance(value, dict):
        kind = value.get("action", value.get("type"))
        command = value.get("command", value.get("value"))
        if isinstance(kind, str) and _short(kind) == action and isinstance(command, str):
            yield command.removeprefix("/")
        elif runs and isinstance(kind, str) and _short(kind) == "dynamic/run_command" and isinstance(value.get("template"), str):
            yield "$" + value["template"].removeprefix("/")
        if runs and isinstance(value.get("Command"), str) and value["Command"].strip():
            yield value["Command"].strip().removeprefix("/")
        for child in value.values():
            yield from commands_in(child, action)


def strings_in(value) -> Iterator[str]:
    """所有的字串值，不含欄位名稱與數字。"""
    if isinstance(value, str):
        yield value
    elif isinstance(value, (list, dict)) and not isinstance(value, Raw):
        for child in value if isinstance(value, list) else value.values():
            yield from strings_in(child)
