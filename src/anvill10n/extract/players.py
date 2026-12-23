"""地圖裡的玩家名稱。文字與位置說明會送給模型，所以含有玩家名稱的都不送出，只記錄下來。

確定是玩家的：伺服器在玩家檔記下的名稱、玩家頭顱、指令直接寫出的對象（give 名稱 …；一般單字不算）。記分板的分數與
隊伍成員也可能是玩家，但地圖常用一般單字當計時器之類的假玩家；指令直接設定過分數的單字不算。

判斷錯的，使用者可以放行（Progress.set_status 的 release）。
"""

import base64
import binascii
import re
from collections.abc import Iterable, Iterator

from anvill10n.extract.words import COMMON
from anvill10n.records import MANUAL, PLACEHOLDER, PLAYER_NAME, SHOWN_AGAIN, Record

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
    r"""(?:SkullOwner|\bprofile)\\*["']?\s*[:=]\s*(?:\{[^{}\[\]]*?\bname\\*["']?\s*:\s*)?
        (?:(\\*["'])([A-Za-z0-9_]{3,16})\1|([A-Za-z0-9_]{3,16})(?=\s*(?:[,}\]]|$)))""",
    re.IGNORECASE | re.VERBOSE,
)
# 名稱要整個符合；引號內有空白的是實體或物品的名稱，例如 name="The Guard"
_SELECTED = re.compile(r"""@[apr]\[[^\]]*?\bname\s*=\s*!?\s*(?:"([^"]*)"|'([^']*)'|([^\s,\]"']+))""")

# 以下只用在語法樹解析不了的指令，例如 mecha 還不認得的寫法
_QUOTED = re.compile(r""""(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'""")
_NESTED = re.compile(r"\s*(?:minecraft:)?(execute|return)\s")
_TARGET = re.compile(
    r"""\s*(?:minecraft:)?(?:
        (?:give|tellraw|title|tell|msg|w|kick|ban|pardon|op|deop|clear|tp|teleport|kill|enchant|spectate|stopsound
          |attribute|damage|tag|ride|rotate|spawnpoint)
        |(?:effect|xp|experience|advancement|recipe|dialog|whitelist)\s+[a-z]+
        |gamemode\s+\w+|loot\s+give|loot\s+replace\s+entity
        |item\s+(?:replace|modify)\s+entity|data\s+[a-z]+\s+entity|(?:playsound|transfer)\s+\S+\s+\S+
    )\s+([A-Za-z0-9_]{3,16})(?!\S)""",
    re.VERBOSE,
)
_EXECUTE = re.compile(r"\b(?:as|at|entity)\s+([A-Za-z0-9_]{3,16})(?!\S)")  # execute as 名稱、if entity 名稱
_TELEPORT_TO = re.compile(r"\s*(?:minecraft:)?(?:tp|teleport)\s+\S+\s+([A-Za-z0-9_]{3,16})(?!\S)")
_TEAM = re.compile(r"\s*(?:minecraft:)?team\s+(?:join\s+\S+|leave)\s+(.+)")


def loose_targets(command: str) -> Iterator[tuple[str, str]]:
    """語法樹解析不了的指令：只看真正執行的那一條的對象，不看引號裡和 say 之後的文字。"""
    command = _QUOTED.sub(lambda quoted: "\0" * len(quoted[0]), command)
    while match := _NESTED.match(command):
        before, _, command = command.partition(" run ")
        if match[1] == "execute":
            yield from ((name, SURE) for name in _EXECUTE.findall(before))
    for pattern in (_TARGET, _TELEPORT_TO):
        if match := pattern.match(command):
            yield match[1], SURE
    if match := _TEAM.match(command):
        yield from ((name, SCORE) for name in match[1].split())


class Players:
    """每個名稱都記下第一次看到的地方（where），誤判時使用者才知道要看哪裡。"""

    def __init__(self) -> None:
        self._sure: dict[str, str] = {}
        self._scores: dict[str, str] = {}  # 分數與隊伍成員，含開頭的符號
        self._fake: set[str] = set()  # 指令直接設定或讀取分數的名稱

    def add(self, name: str, source: str, where: str) -> None:
        if not (match := _NAME.fullmatch(name)):
            return
        plain = match[1].casefold()
        if source == SURE or _UNUSUAL.fullmatch(plain):
            self._sure.setdefault(plain, where)
        elif source == SCORE and not plain.isdigit():
            self._scores.setdefault(name.casefold(), where)

    def read_command(self, command: str, targets: Iterable[tuple[str, str]], where: str) -> None:
        """targets 是指令的對象裡直接寫出的名稱與來源，見 CommandParser.targets。

        一般單字多半是寫錯的選擇器或地圖裡的角色，只憑指令不算玩家；真的有這個玩家時，玩家檔、記分板
        或頭顱會有同一個名稱。
        """
        if "score" in command:
            for pattern in _SCORES:
                self._fake.update(name.casefold() for name in pattern.findall(command))
        found = [(name, source) for name, source in targets if not name.isdigit()]
        found += [("".join(names), SURE) for names in _SELECTED.findall(command.replace("\\", ""))]
        # 有 properties 的多半是裝飾用的頭顱，名稱是物品的名字
        if "roperties" not in command:
            found += [(quoted or plain, SURE) for _, quoted, plain in _HEAD.findall(command)]
        for name, source in found:
            if name.casefold() not in COMMON:
                self.add(name, source, where)

    def may_be_player(self, name: str) -> bool:
        """分數的名稱會不會是真正的玩家；要在讀完全部的指令之後呼叫。"""
        if not (match := _NAME.fullmatch(name)):
            return False  # 有空白或冒號等玩家名稱不能用的字元
        plain = match[1].casefold()
        return plain in self._sure or _UNUSUAL.fullmatch(plain) is not None or name.casefold() not in self._fake

    def hide(self, records: list[Record]) -> dict[str, dict]:
        """遮住文字與位置裡的玩家名稱；要在比對機關之後執行，因為機關需要原文。

        回傳遮住的文字：uid → 原本的欄位，使用者放行時用 records.show 放回去。
        """
        names = {name.lstrip(".*"): where for name, where in self._scores.items() if name not in self._fake} | self._sure
        if not names:
            return {}
        unusual = [name for name in names if _UNUSUAL.fullmatch(name)]

        def mentioned(text: str) -> str | None:
            """文字裡的第一個玩家名稱。"""
            for word in _WORD.findall(PLACEHOLDER.sub(" ", text).casefold()):
                for part in (word, *word.split("_")):
                    for name in (part, part.removesuffix("s")):
                        if name in names:
                            return name
                if _UNUSUAL.fullmatch(word) and (name := next((name for name in unusual if name in word), None)):
                    return name
            return None

        hidden = {}
        for record in records:
            if mentioned(record.context_hint):
                record.context_hint = HIDDEN
            if mentioned(str(record.anchor.get("at", ""))):
                record.anchor["at"] = HIDDEN
            if name := mentioned(record.raw_text_joined):
                hidden[record.uid] = {key: getattr(record, key) for key in SHOWN_AGAIN}
                record.status, record.reason = MANUAL, PLAYER_NAME
                record.raw_text_joined, record.markup, record.placeholders = HIDDEN, "", []
                record.anchor["player_from"] = HIDDEN if mentioned(names[name]) else names[name]
        return hidden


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
