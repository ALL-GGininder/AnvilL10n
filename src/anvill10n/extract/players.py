"""地圖裡的玩家名稱。文字與位置說明會送給模型，所以含有玩家名稱的都不送出，只記錄下來。

確定是玩家的：伺服器在玩家檔記下的名稱、玩家頭顱、指令直接寫出的對象（give 名稱 …）。記分板的分數與隊伍成員也可能是玩家，
但地圖常用一般單字當計時器之類的假玩家；指令直接設定過分數的單字不算。
"""

import base64
import binascii
import re
from collections.abc import Iterator

from anvill10n.records import MANUAL, PLACEHOLDER, PLAYER_NAME, Record

HIDDEN = "（含有玩家名稱，不送給 AI）"

SURE, SCORE, AUTHOR = "sure", "score", "author"  # 名稱的來源

_NAME = re.compile(r"[.*]?([A-Za-z0-9_]{3,16})")  # 開頭的符號代表基岩版玩家（Floodgate）
_WORD = re.compile(r"[A-Za-z0-9_]+")
_UNUSUAL = re.compile(r"(?=.*[a-z])(?=.*[0-9_]).{5,}")  # 不會是一般單字，例如 Alex_77
_SCORES = (
    re.compile(r"\bplayers (?:set|add|remove|reset|get|enable|operation|display \w+) (\S+)"),
    re.compile(r"\bplayers operation \S+ \S+ \S+ (\S+)"),
    re.compile(r"\bscore (\S+)"),
    re.compile(r"\bscore \S+ \S+ [<>=]+ (\S+)"),
    re.compile(r"""\bscore["']?\s*[:=]\s*\{[^{}]*?\bname["']?\s*:\s*\\*["']?([^"'\\,}]+)"""),
)
_HEAD = re.compile(
    r"""(?:SkullOwner|\bprofile)\\*["']?\s*[:=]\s*(?:\{[^{}\[\]]*?\bname\\*["']?\s*:\s*)?\\*["']?([A-Za-z0-9_]{3,16})\b""",
    re.IGNORECASE,
)
# 指令的對象直接寫名稱，而不是 @ 開頭的選擇器時，只能是玩家
_TARGET = re.compile(
    r"""(?:^\s*\$?|\brun\s+|/)(?:minecraft:)?(?:
        (?:give|tellraw|title|tell|msg|w|kick|ban|pardon|op|deop|clear|tp|teleport|kill|enchant|spectate|stopsound
          |attribute|damage|tag|ride|rotate|spawnpoint)
        |(?:effect|xp|experience|advancement|recipe|dialog|whitelist)\s+[a-z]+
        |gamemode\s+\w+|loot\s+give|loot\s+replace\s+entity|team\s+leave|team\s+join\s+\S+
        |item\s+(?:replace|modify)\s+entity|data\s+[a-z]+\s+entity|(?:playsound|transfer)\s+\S+\s+\S+
    )\s+([A-Za-z0-9_]{3,16})(?!\S)""",
    re.VERBOSE,
)
_EXECUTE = re.compile(r"\b(?:as|at|entity)\s+([A-Za-z0-9_]{3,16})(?!\S)")  # execute as 名稱、if entity 名稱
_TELEPORT_TO = re.compile(r"(?:^\s*\$?|\brun\s+|/)(?:minecraft:)?(?:tp|teleport)\s+\S+\s+([A-Za-z0-9_]{3,16})(?!\S)")
_SELECTED = re.compile(r"""@[apr]\[[^\]]*?\bname\s*=\s*!?["']?([A-Za-z0-9_]{3,16})\b""")
# 寫錯的選擇器，不是玩家；當成玩家的話，含有這些字的句子都不會翻譯
_MISTAKES = {"player", "players", "all", "everyone", "everybody", "self", "nearest", "random", "eyes", "feet"}


class Players:
    def __init__(self) -> None:
        self._sure: set[str] = set()
        self._scores: set[str] = set()  # 分數與隊伍成員，含開頭的符號
        self._fake: set[str] = set()  # 指令直接設定或讀取分數的名稱

    def add(self, name: str, source: str) -> None:
        if not (match := _NAME.fullmatch(name)):
            return
        plain = match[1].casefold()
        if source == SURE or _UNUSUAL.fullmatch(plain):
            self._sure.add(plain)
        elif source == SCORE and not plain.isdigit():
            self._scores.add(name.casefold())

    def read_command(self, command: str) -> None:
        if "score" in command:
            for pattern in _SCORES:
                self._fake.update(name.casefold() for name in pattern.findall(command))
        targets = [*_TARGET.findall(command), *_TELEPORT_TO.findall(command), *_SELECTED.findall(command)]
        if "execute " in command:
            targets += _EXECUTE.findall(command.partition(" run ")[0])
        for name in targets:
            if not name.isdigit() and name.casefold() not in _MISTAKES:
                self.add(name, SURE)
        # 有 properties 的多半是裝飾用的頭顱，名稱是物品的名字
        if "roperties" not in command:
            for name in _HEAD.findall(command):
                self.add(name, SURE)

    def may_be_player(self, name: str) -> bool:
        """分數的名稱會不會是真正的玩家；要在讀完全部的指令之後呼叫。"""
        if not (match := _NAME.fullmatch(name)):
            return False  # 有空白或冒號等玩家名稱不能用的字元
        plain = match[1].casefold()
        return plain in self._sure or _UNUSUAL.fullmatch(plain) is not None or name.casefold() not in self._fake

    def hide(self, records: list[Record]) -> None:
        """遮住文字與位置裡的玩家名稱；要在比對機關之後執行，因為機關需要原文。"""
        names = self._sure | {name.lstrip(".*") for name in self._scores - self._fake}
        if not names:
            return
        unusual = [name for name in names if _UNUSUAL.fullmatch(name)]

        def mentioned(text: str) -> bool:
            for word in _WORD.findall(PLACEHOLDER.sub(" ", text).casefold()):
                parts = {word, *word.split("_")}
                if not names.isdisjoint(parts | {part.removesuffix("s") for part in parts}):
                    return True
                if _UNUSUAL.fullmatch(word) and any(name in word for name in unusual):
                    return True
            return False

        for record in records:
            if mentioned(record.context_hint):
                record.context_hint = HIDDEN
            if mentioned(str(record.anchor.get("at", ""))):
                record.anchor["at"] = HIDDEN
            if mentioned(record.raw_text_joined):
                record.status, record.reason = MANUAL, PLAYER_NAME
                record.raw_text_joined, record.markup, record.placeholders = HIDDEN, "", []


def names_in(value) -> Iterator[tuple[str, str]]:
    """資料包裡的玩家頭顱與書的作者：（名稱, 來源）。"""
    if isinstance(value, list):
        for child in value:
            yield from names_in(child)
    elif isinstance(value, dict):
        for key, child in value.items():
            short = key.removeprefix("minecraft:")
            if short in ("SkullOwner", "profile") and (owner := head_name(child)):
                yield owner, SURE
            elif short == "author" and isinstance(child, str):
                yield child, AUTHOR
            yield from names_in(child)


def head_name(profile) -> str | None:
    """玩家頭顱的主人；裝飾用的頭顱回傳 None。

    真正玩家的材質資料裡有同一個名稱（profileName），裝飾用的只有圖片網址。
    """
    if isinstance(profile, str):
        return profile
    if not isinstance(profile, dict):
        return None
    name = profile.get("name", profile.get("Name"))
    if not isinstance(name, str):
        return None
    textures = [text for text in _strings(profile.get("properties", profile.get("Properties"))) if len(text) > 40]
    return name if not textures or any(_belongs_to(name, text) for text in textures) else None


def _belongs_to(name: str, texture: str) -> bool:
    try:
        content = base64.b64decode(texture + "==").decode("utf-8", "replace")
    except (binascii.Error, ValueError):
        return False
    return name.casefold() in content.casefold()


def _strings(value) -> list[str]:
    if isinstance(value, str):
        return [value]
    children = value.values() if isinstance(value, dict) else value if isinstance(value, list) else ()
    return [text for child in children for text in _strings(child)]
