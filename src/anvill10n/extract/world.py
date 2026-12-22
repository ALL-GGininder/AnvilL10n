"""在世界存檔的 NBT 裡尋找文字：告示牌、書、容器、實體、記分板、玩家物品欄等。"""

import re
from collections.abc import Iterator
from dataclasses import dataclass

from anvill10n.extract import players
from anvill10n.extract.content import (
    PLAIN,
    SIGN,
    STORED,
    Found,
    find_in_storage,
    find_texts,
    looks_like_sentence,
    strings_in,
)
from anvill10n.nbt import Tag, to_plain
from anvill10n.profiles import Profile
from anvill10n.textcomp import ComponentError, json_codec
from anvill10n.textcomp.model import Raw, TextFormat

SNBT_TEXT_VERSION = 4298  # 25w02a 起，NBT 裡的文字元件不再是內含 JSON 的字串

_REGION = re.compile(r"(?:.+/)?(region|entities)/r\.-?\d+\.-?\d+\.mca")
_STRUCTURE = re.compile(r"(?:generated|datapacks/.+/data)/.+\.nbt")
_STORAGE = re.compile(r"data/(?:command_storage_[^/]+|[^/]+/command_storage)\.dat")
_COMMAND_BLOCKS = {"command_block", "chain_command_block", "repeating_command_block", "command_block_minecart"}
_SIGN_KEYS = ("Text1", "Text2", "Text3", "Text4")

# 內容裡沒有這些字樣的區塊不可能有文字、比對條件或玩家名稱
_HINTS = (
    b"CustomName", b"custom_name", b"item_name", b"lore", b"Lore", b"Name", b"pages", b"title", b"messages",
    b"Text1", b"text", b"Command", b"Lock", b"lock", b"profile",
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
    return "structure" if _STRUCTURE.fullmatch(file) else None


def may_have_text(data: bytes) -> bool:
    return any(hint in data for hint in _HINTS)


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


def scan(kind: str, root: Tag) -> Iterator[WorldText | Condition | CommandText | PlayerName]:
    """列出一份 NBT 裡的文字、比對條件、指令與玩家名稱。"""
    if kind == "scoreboard":
        yield from _scoreboard(root)
        return
    if kind == "storage":
        yield from _storage(root)
        return
    for part in _parts(kind, root):
        yield from _texts(part)
        yield from _others(part.value, part.where, part.path)
    if kind == "level":
        yield from _level(root)


def _parts(kind: str, root: Tag) -> Iterator[_Part]:
    if kind in ("region", "entities"):
        level = root.get("Level")  # 1.17 以前的區塊多包一層
        base, prefix = (level, ("Level",)) if level else (root, ())
        for name in ("block_entities", "TileEntities", "entities", "Entities"):
            yield from _list(base.get(name), (*prefix, name))
    elif kind == "structure":
        for name in ("blocks", "entities"):
            yield from _list(root.get(name), (name,), "nbt")
    elif kind == "playerdata":
        yield _Part((), to_plain(root), "玩家資料")
    elif kind == "level" and (player := root.get("Data") and root.get("Data").get("Player")):
        yield _Part(("Data", "Player"), to_plain(player), "單人遊戲的玩家資料")


def _list(tag: Tag | None, path: tuple, inner: str | None = None) -> Iterator[_Part]:
    for index, item in enumerate(tag.value if tag else ()):
        target = item.get(inner) if inner else item
        if target is not None:
            value = to_plain(target)
            yield _Part((*path, index, *([inner] if inner else [])), value, _describe(value))


def _describe(value) -> str:
    """方塊或實體的名稱與座標，例如 oak_sign（12 64 -8）。"""
    if not isinstance(value, dict):
        return ""
    name = value.get("id")
    position = value.get("Pos") or [value.get(axis) for axis in "xyz"]
    numbers = [re.match(r"-?\d+", axis.text) for axis in position if isinstance(axis, Raw)]
    place = " ".join(match[0] for match in numbers if match)
    return (name.removeprefix("minecraft:") if isinstance(name, str) else "") + (f"（{place}）" if place else "")


def _texts(part: _Part) -> Iterator[WorldText]:
    found = list(find_texts(part.value))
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


def _level(root: Tag) -> Iterator[WorldText]:
    data = root.get("Data")
    if data is None:
        return
    if name := data.get("LevelName"):
        yield WorldText("level_name", PLAIN, (("Data", "LevelName"),), to_plain(name), "世界名稱")
    bars = data.get("CustomBossEvents")
    for key, bar in to_plain(bars).items() if bars else ():
        if isinstance(bar, dict) and "Name" in bar:
            yield WorldText("bossbar", STORED, (("Data", "CustomBossEvents", key, "Name"),), bar["Name"], f"boss 血條 {key}")


_SCOREBOARD = {
    "Objectives": ("objective", ("DisplayName",), "記分板的標題"),
    "Teams": ("team", ("DisplayName", "MemberNamePrefix", "MemberNameSuffix"), "記分板的隊伍"),
    "PlayerScores": ("objective", ("display",), "記分板的分數"),
}


def _scoreboard(root: Tag) -> Iterator[WorldText | PlayerName]:
    """只有顯示名稱；內部名稱（Name）是指令使用的識別碼，不能動。

    內部名稱可能就是玩家名稱，所以不寫在位置說明裡，因為它會跟著文字送給模型。
    """
    data = root.get("data")
    for name, (kind, fields, where) in _SCOREBOARD.items():
        entries = data.get(name) if data else None
        for index, entry in enumerate(to_plain(entries) if entries else ()):
            if not isinstance(entry, dict):
                continue
            holders = [entry.get("Name")] if name == "PlayerScores" else entry.get("Players", [])
            for holder in holders if isinstance(holders, list) else ():
                if isinstance(holder, str):
                    yield PlayerName(holder, players.SCORE)
            for field in fields:
                if field in entry:
                    yield WorldText(kind, STORED, (("data", name, index, field),), entry[field], where)


def _storage(root: Tag) -> Iterator[WorldText | Condition]:
    contents = root.get("data") and root.get("data").get("contents")
    value = to_plain(contents) if contents else {}
    found = list(find_in_storage(value))
    for item in found:
        where = f"storage {item.path[0]}" if item.path else "storage"
        path = ("data", "contents", *item.path)
        yield WorldText(item.kind, item.form, (path,), get_plain(value, item.path), where)
    for path, text in _strings(value):
        if any(path[: len(item.path)] == item.path for item in found):
            continue
        yield Condition("string_literal", text, "storage")
        if looks_like_sentence(text):  # 用途不明；列出來讓使用者判斷
            yield WorldText("storage_string", "", (("data", "contents", *path),), text, f"storage {path[0]}")


def _strings(value, path: tuple = ()) -> Iterator[tuple[tuple, str]]:
    if isinstance(value, str):
        yield path, value
    elif isinstance(value, (dict, list)):
        for key, child in value.items() if isinstance(value, dict) else enumerate(value):
            yield from _strings(child, (*path, key))
