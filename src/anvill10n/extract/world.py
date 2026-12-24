"""在世界存檔的 NBT 裡尋找文字：告示牌、書、容器、實體、記分板、玩家物品欄等。"""

import re
from collections.abc import Iterator
from dataclasses import dataclass

from anvill10n.extract import players
from anvill10n.extract.content import (
    COMPONENT,
    LISTED,
    PLAIN,
    RUN,
    SIGN,
    STORED,
    Found,
    commands_in,
    find_in_storage,
    find_texts,
    uncovered,
    unknown_texts,
)
from anvill10n.nbt import Tag, to_plain
from anvill10n.nbt.tags import COMPOUND, INT, LIST, STRING, outline
from anvill10n.profiles import Profile
from anvill10n.textcomp import ComponentError, json_codec
from anvill10n.textcomp.model import Raw, TextFormat

SNBT_TEXT_VERSION = 4298  # 25w02a 起，NBT 裡的文字元件不再是內含 JSON 的字串

_REGION = re.compile(r"(?:.+/)?(region|entities)/r\.-?\d+\.-?\d+\.mca")
_STRUCTURE = re.compile(r"(?:generated|datapacks/.+/data)/.+\.nbt")
_MAP = re.compile(r"data/(?:map_\d+|[^/]+/maps/\d+)\.dat")
_STORAGE = re.compile(r"data/(?:command_storage_[^/]+|[^/]+/command_storage)\.dat")
_COMMAND_BLOCKS = {"command_block", "chain_command_block", "repeating_command_block", "command_block_minecart"}
_SIGN_KEYS = ("Text1", "Text2", "Text3", "Text4")

# 區塊裡會有文字的只有方塊實體與實體；1.17 以前的區塊多包一層 Level
_CONTENTS = ("block_entities", "TileEntities", "entities", "Entities")
_LEVEL = "Level"

# 內容裡沒有這些字樣的區塊不可能有文字、比對條件或玩家名稱
_HINTS = (
    b"CustomName", b"custom_name", b"item_name", b"lore", b"Lore", b"Name", b"pages", b"title", b"messages",
    b"Text1", b"text", b"Command", b"Lock", b"lock", b"profile", b"description", b"override", b"custom_data", b"marker",
)  # fmt: skip


@dataclass(frozen=True)
class WorldText:
    kind: str
    form: str  # 空字串代表用途不明，只記錄、不翻譯
    paths: tuple[tuple, ...]  # 在 NBT 裡的位置；1.19.4 以前的告示牌四行分開存，所以有四個
    value: object  # 一般的值；有四個位置時是四個值的清單
    where: str


@dataclass(frozen=True)
class Condition:
    """容器鎖等比對名稱的條件。"""

    reason: str
    value: object
    where: str
    path: tuple | None = None  # 在 NBT 裡的位置；None 代表不能改寫


@dataclass(frozen=True)
class CommandText:
    """命令方塊的指令，或點擊文字後執行的指令。"""

    text: str
    where: str
    path: tuple | None = None  # 命令方塊的指令在 NBT 裡的位置


@dataclass(frozen=True)
class PlayerName:
    """可能是玩家的名稱；source 是 players 裡的來源。"""

    name: str
    source: str


@dataclass(frozen=True)
class Selector:
    """文字元件裡的選擇器，或直接寫出的名稱。"""

    value: str
    where: str


@dataclass(frozen=True)
class Displayed:
    """顯示在側邊欄的記分項目；分數的名稱這時才看得到。"""

    objective: str


@dataclass(frozen=True)
class ScoreHolder:
    """分數的名稱。地圖常用假玩家的名稱當成側邊欄的文字。"""

    name: str
    objective: str
    path: tuple


@dataclass(frozen=True)
class _Part:
    """要搜尋的一部分內容。"""

    path: tuple
    value: object
    where: str


def source_type(file: str, profile: Profile) -> str | None:
    """世界存檔裡會有文字的檔案；其他檔案回傳 None。file 是邏輯路徑。"""
    if match := _REGION.fullmatch(file):
        return match[1]
    if file == "level.dat":
        return "level"
    if file == profile.scoreboard:
        return "scoreboard"
    if re.fullmatch(rf"{re.escape(profile.player_data)}/[0-9a-f\-]+\.dat", file):
        return "playerdata"
    if _STORAGE.fullmatch(file):
        return "storage"
    if _MAP.fullmatch(file):
        return "map"
    return "structure" if _STRUCTURE.fullmatch(file) else None


def may_have_text(data: bytes) -> bool:
    return any(hint in data for hint in _HINTS) and not is_empty(data)


def is_empty(data: bytes) -> bool:
    """確定這個區塊完好，而且沒有方塊實體與實體。

    方塊清單裡一定有 Name，所以只看字樣的話，每個區塊都要完整解析。不能確定時回傳假，由完整解析
    決定；損壞的區塊才會照樣列出來。
    """
    found = outline(data, _LEVEL.encode())
    if found is None or found.get((b"DataVersion",), (0, 0))[0] != INT:
        return False
    places = [(*inside, name.encode()) for inside in ((), (_LEVEL.encode(),)) for name in _CONTENTS]
    return all(found.get(place, (LIST, 0)) == (LIST, 0) for place in places)


def text_format(root: Tag, default: TextFormat) -> TextFormat:
    """這份 NBT 的文字格式。

    地圖裡可能混有舊版本存下、之後沒有再載入過的區塊，格式要依各自的 DataVersion 判斷。
    """
    version = root.get("DataVersion") or (root.get("Data") and root.get("Data").get("DataVersion"))
    try:
        number = int(to_plain(version).text)
    except (AttributeError, ValueError):  # 沒有 DataVersion，或類型不對
        return default
    return "snbt" if number >= SNBT_TEXT_VERSION else "json"


def scan(kind: str, root: Tag) -> Iterator[WorldText | Condition | CommandText | PlayerName | Selector | Displayed | ScoreHolder]:
    """列出一份 NBT 裡的文字、比對條件、指令與玩家名稱。"""
    if kind == "scoreboard":
        yield from _scoreboard(root)
        yield from _selectors(to_plain(root), "記分板")
        return
    if kind == "storage":
        yield from _storage(root)
        yield from _selectors(to_plain(root), "storage")
        return
    if kind == "map":
        yield from _map_markers(root)
        return
    for part in _parts(kind, root):
        yield from _texts(part)
        yield from _others(part.value, part.where, part.path)
        yield from _selectors(part.value, part.where)
    if kind == "level":
        yield from _level(root)


def _selectors(value, where: str) -> Iterator[Selector]:
    return (Selector(target, where) for target in players.targets_in(value))


def _parts(kind: str, root: Tag) -> Iterator[_Part]:
    if kind in ("region", "entities"):
        level = root.get(_LEVEL)
        base, prefix = (level, (_LEVEL,)) if level else (root, ())
        for name in _CONTENTS:
            yield from _list(base.get(name), (*prefix, name))
    elif kind == "structure":
        for name in ("blocks", "entities"):
            yield from _list(root.get(name), (name,), "nbt")
    elif kind == "playerdata":
        yield _Part((), to_plain(root), "玩家資料")
    elif kind == "level" and (player := root.get("Data") and root.get("Data").get("Player")):
        yield _Part(("Data", "Player"), to_plain(player), "單人遊戲的玩家資料")


def _list(tag: Tag | None, path: tuple, inner: str | None = None) -> Iterator[_Part]:
    # 型別不對的內容遊戲也讀不到，只略過這一處
    for index, item in enumerate(tag.value if tag and tag.kind == LIST else ()):
        target = item.get(inner) if inner else item
        if target is not None:
            value = to_plain(target)
            yield _Part((*path, index, *([inner] if inner else [])), value, _describe(value))


def _describe(value) -> str:
    """方塊或實體的名稱與座標，例如 oak_sign（12 64 -8）。"""
    if not isinstance(value, dict):
        return ""
    name = value.get("id")
    position = value.get("Pos")
    if not isinstance(position, list):
        position = [value.get(axis) for axis in "xyz"]
    numbers = [re.match(r"-?\d+", axis.text) for axis in position if isinstance(axis, Raw)]
    place = " ".join(match[0] for match in numbers if match)
    return (name.removeprefix("minecraft:") if isinstance(name, str) else "") + (f"（{place}）" if place else "")


def _texts(part: _Part) -> Iterator[WorldText]:
    found = list(find_texts(part.value))
    for item in unknown_texts(part.value, found):
        yield _world_text(part, item.kind, LISTED, [item.path])
    found = [item for item in found if item.form != RUN]  # 命令方塊的指令由 _others 處理
    lines: dict[tuple, dict[str, Found]] = {}
    for item in found:
        if item.path[-1] in _SIGN_KEYS:
            lines.setdefault(item.path[:-1], {})[item.path[-1]] = item
    for item in found:
        parent = item.path[:-1]
        if item.path[-1] not in _SIGN_KEYS or len(lines[parent]) != 4:
            yield _world_text(part, item.kind, item.form, [item.path])
        elif item.path[-1] == _SIGN_KEYS[0]:
            yield _world_text(part, "sign", SIGN, [(*parent, key) for key in _SIGN_KEYS])


def _world_text(part: _Part, kind: str, form: str, paths: list[tuple]) -> WorldText:
    values = [get_plain(part.value, path) for path in paths]
    full = tuple((*part.path, *path) for path in paths)
    return WorldText(kind, form, full, values[0] if len(values) == 1 else values, part.where)


def get_plain(value, path: tuple):
    for key in path:
        value = value[key]
    return value


def _others(value, where: str, path: tuple) -> Iterator[Condition | CommandText | PlayerName]:
    """容器鎖、冒險模式的放置條件、命令方塊與點擊事件的指令，以及玩家名稱。"""
    if isinstance(value, list):
        for index, child in enumerate(value):
            yield from _others(child, where, (*path, index))
    elif isinstance(value, str):
        if "clickEvent" in value:  # 1.21.4 以前，文字元件是內含 JSON 的字串
            try:
                yield from _others(json_codec.loads(value), where, path)
            except ComponentError:
                pass
    elif isinstance(value, dict):
        name = value.get("id")
        if isinstance(name, str) and name.removeprefix("minecraft:") in _COMMAND_BLOCKS | {"commandblock_minecart"}:
            if isinstance(value.get("Command"), str) and value["Command"].strip():
                yield CommandText(value["Command"], where, (*path, "Command"))
        for key, child in value.items():
            if key in ("click_event", "clickEvent") and isinstance(child, dict):
                command = child.get("command", child.get("value"))
                if child.get("action") == "run_command" and isinstance(command, str):
                    yield CommandText(command, where)
                else:  # 直接寫在裡面的對話框，按鈕也會執行指令
                    yield from (CommandText(inner, where) for inner in commands_in(child))
                continue
            short = key.removeprefix("minecraft:")
            if short in ("SkullOwner", "profile") and (owner := players.head_name(child)):
                yield PlayerName(owner, players.SURE)
            elif short in ("lastKnownName", "author") and isinstance(child, str):
                yield PlayerName(child, players.SURE if short == "lastKnownName" else players.AUTHOR)
            if short in ("Lock", "lock"):
                yield Condition("container_lock", child, where, (*path, key))
            elif short in ("can_place_on", "can_break"):
                yield Condition("block_predicate", child, where)
            else:
                yield from _others(child, where, (*path, key))


def _level(root: Tag) -> Iterator[WorldText | Selector]:
    data = root.get("Data")
    if data is None:
        return
    if (name := data.get("LevelName")) and name.kind == STRING:
        yield WorldText("level_name", PLAIN, (("Data", "LevelName"),), to_plain(name), "世界名稱")
    bars = data.get("CustomBossEvents")
    for key, bar in to_plain(bars).items() if bars and bars.kind == COMPOUND else ():
        if isinstance(bar, dict) and "Name" in bar:
            yield WorldText("bossbar", STORED, (("Data", "CustomBossEvents", key, "Name"),), bar["Name"], f"boss 血條 {key}")
            yield from _selectors(bar, "boss 血條")


_SCOREBOARD = {
    "Objectives": ("objective", ("DisplayName",), "記分板的標題"),
    "Teams": ("team", ("DisplayName", "MemberNamePrefix", "MemberNameSuffix"), "記分板的隊伍"),
    "PlayerScores": ("objective", ("display",), "記分板的分數"),
}
_SIDEBAR = re.compile(r"sidebar.*|slot_(?:1|[3-9]|1[0-8])")  # 1.20.1 以前用編號；0 是玩家清單，2 在名字下方


def _map_markers(root: Tag) -> Iterator[WorldText]:
    """地圖上的旗幟標記。名稱要和旗幟方塊相同，否則遊戲更新地圖時會移除標記，所以當成同一種名稱。"""
    banners = root.get("data") and root.get("data").get("banners")
    for index, banner in enumerate(to_plain(banners) if banners and banners.kind == LIST else ()):
        for field in ("name", "Name"):
            if isinstance(banner, dict) and field in banner:
                yield WorldText("entity_name", STORED, (("data", "banners", index, field),), banner[field], "地圖上的旗幟標記")


def _scoreboard(root: Tag) -> Iterator[WorldText | PlayerName | Displayed | ScoreHolder]:
    """只有顯示名稱；內部名稱（Name）是指令使用的識別碼，不能動。

    內部名稱可能就是玩家名稱，所以不寫在位置說明裡，因為它會跟著文字送給模型。
    """
    data = root.get("data")
    slots = data.get("DisplaySlots") if data else None
    for slot, objective in to_plain(slots).items() if slots and slots.kind == COMPOUND else ():
        if _SIDEBAR.fullmatch(slot) and isinstance(objective, str):
            yield Displayed(objective)
    for name, (kind, fields, where) in _SCOREBOARD.items():
        entries = data.get(name) if data else None
        for index, entry in enumerate(to_plain(entries) if entries and entries.kind == LIST else ()):
            if not isinstance(entry, dict):
                continue
            holders = [entry.get("Name")] if name == "PlayerScores" else entry.get("Players", [])
            for holder in holders if isinstance(holders, list) else ():
                if isinstance(holder, str):
                    yield PlayerName(holder, players.SCORE)
                    if name == "PlayerScores" and "display" not in entry:
                        yield ScoreHolder(holder, str(entry.get("Objective", "")), ("data", name, index, "Name"))
            for field in fields:
                if field in entry:
                    yield WorldText(kind, STORED, (("data", name, index, field),), entry[field], where)
            form = entry.get("format")  # 1.20.3 起可以把數字換成固定的文字
            if isinstance(form, dict) and str(form.get("type")).removeprefix("minecraft:") == "fixed" and "value" in form:
                yield WorldText("objective", COMPONENT, (("data", name, index, "format", "value"),), form["value"], where)


def _storage(root: Tag) -> Iterator[WorldText | Condition]:
    contents = root.get("data") and root.get("data").get("contents")
    value = to_plain(contents) if contents and contents.kind == COMPOUND else {}
    found = list(find_in_storage(value))
    for item in found:
        where = f"storage {item.path[0]}" if item.path else "storage"
        path = ("data", "contents", *item.path)
        yield WorldText(item.kind, item.form, (path,), get_plain(value, item.path), where)
    for _, text in uncovered(value, found):
        yield Condition("string_literal", text, "storage")
    for item in unknown_texts(value, found, free=True):  # 用途不明；列出來讓使用者判斷
        path = ("data", "contents", *item.path)
        yield WorldText("storage_string", LISTED, (path,), get_plain(value, item.path), f"storage {item.path[0]}")
