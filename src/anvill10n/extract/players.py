"""地圖裡的玩家名稱。文字與位置說明會送給模型，所以含有玩家名稱的都不送出，只記錄下來。

確定是玩家的：伺服器在玩家檔記下的名稱、玩家頭顱、指令或文字元件直接寫出的對象（give 名稱 …、
@a[name=名稱]；一般單字不算）。記分板的分數與隊伍成員也當成玩家；只有一般單字（words.COMMON）而且指令用過
它的分數時，才是計時器之類的假玩家。只看指令真正的參數，不看顯示的文字裡寫了什麼。

判斷錯的，使用者可以放行（Progress.set_status 的 release）。
"""

import base64
import binascii
import json
import re
from collections.abc import Callable, Collection, Iterable, Iterator
from pathlib import Path

from anvill10n.common.files import read_shared, write_atomic
from anvill10n.extract.words import COMMON
from anvill10n.textcomp import ComponentError, json_codec, snbt_codec
from anvill10n.textcomp.markup import PLACEHOLDER
from anvill10n.workspace import records as stored
from anvill10n.workspace.records import HIDDEN, SHOWN_AGAIN, Record

NAMES = "l10n/players.json"  # 找到的玩家名稱；只留在本機，用來檢查工作區的名稱

SURE, SCORE, AUTHOR = "sure", "score", "author"  # 名稱的來源
HOLDER = "holder"  # 指令的分數參數；不是玩家的證據，只用來認出假玩家

_NAME = re.compile(r"[.*]?([A-Za-z0-9_]{3,16})")  # 開頭的符號代表基岩版玩家（Floodgate）
_WORD = re.compile(r"[A-Za-z0-9_]+")
_UNUSUAL = re.compile(r"(?=.*[a-z])(?=.*[0-9_]).{5,}")  # 不會是一般單字，例如 Alex_77
_ADDS_ES = ("s", "x", "z", "ch", "sh", "o")  # 複數加 es 的字尾，例如 Marsh → Marshes；times 不是 Tim 的複數
_HEAD = re.compile(
    r"""(?:SkullOwner|\bprofile)\\*["']?\s*[:=]\s*(?:\{[^{}\[\]]*?\bname\\*["']?\s*:\s*)?
        (?:(\\*["'])([A-Za-z0-9_]{3,16})\1|([A-Za-z0-9_]{3,16})(?=\s*(?:[,}\]]|$)))""",
    re.IGNORECASE | re.VERBOSE,
)
# 選擇器只選得到玩家的條件
PLAYER_ONLY = {"gamemode", "level", "advancements"}

# 以下只用在語法樹解析不了的指令，例如 mecha 還不認得的寫法
_QUOTED = re.compile(r""""(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'""")
_NESTED = re.compile(r"\s*(?:minecraft:)?(execute|return)\s")
_TARGET = re.compile(
    r"""\s*(?:minecraft:)?(?:
        (?:give|tellraw|title|tell|msg|w|kick|ban|pardon|op|deop|clear|tp|teleport|kill|enchant|spectate|stopsound
          |attribute|damage|tag|ride|rotate|spawnpoint)
        |(?:effect|xp|experience|advancement|recipe|dialog|whitelist)\s+[a-z]+
        |gamemode\s+\w+|fetchprofile\s+name|loot\s+give|loot\s+replace\s+entity
        |item\s+(?:replace|modify)\s+entity|data\s+[a-z]+\s+entity|(?:playsound|transfer)\s+\S+\s+\S+
    )\s+([A-Za-z0-9_]{3,16})(?!\S)""",
    re.VERBOSE,
)
_EXECUTE = re.compile(r"\b(?:as|at|entity)\s+([A-Za-z0-9_]{3,16})(?!\S)")  # execute as 名稱、if entity 名稱
_TELEPORT_TO = re.compile(r"\s*(?:minecraft:)?(?:tp|teleport)\s+\S+\s+([A-Za-z0-9_]{3,16})(?!\S)")
_TEAM = re.compile(r"\s*(?:minecraft:)?team\s+(?:join\s+\S+|leave)\s+(.+)")
_CHAT = re.compile(r"\s*(?:minecraft:)?(?:say|me|teammsg|tm|(?:msg|tell|w)\s+\S+)\s")
_WORD_QUOTED = re.compile(r"""(["'])[\w.:+-]*\1""")
_SELECTOR = re.compile(r"@([aprsen])\[([^\]]*)\]")
_SELECTED = re.compile(r"""(?:^|,)\s*name\s*=\s*!?\s*(?:"([^"]*)"|'([^']*)'|([^\s,"']+))""")
_IS_PLAYER = re.compile(rf"(?:^|,)\s*(?:type\s*=\s*(?:minecraft:)?player\s*(?:,|$)|(?:{'|'.join(sorted(PLAYER_ONLY))})\s*=)")
_BY_PLAYER = re.compile(r"\bas\s+@[apr]\b")  # execute as @a …，之後的 @s 是玩家
_SELECTOR_FIELD = re.compile(rf"""(?:"selector"|'selector'|\bselector)\s*:\s*({_QUOTED.pattern})""")


def loose_targets(command: str) -> Iterator[tuple[str, str]]:
    """語法樹解析不了的指令：只看真正執行的那一條的對象，不看引號裡和 say 之後的文字。"""
    # 只有一個單字的引號可能是名稱，其他的都是文字
    shown = _QUOTED.sub(lambda quoted: quoted[0] if _WORD_QUOTED.fullmatch(quoted[0]) else "\0" * len(quoted[0]), command)
    for letter, conditions in _SELECTOR.findall(shown):
        if letter in "apr" or _IS_PLAYER.search(conditions) or letter == "s" and _BY_PLAYER.search(shown):
            yield from (("".join(names), SURE) for names in _SELECTED.findall(conditions))
    for match in _SELECTOR_FIELD.finditer(command):
        if shown[match.start()] != "\0" and is_target(target := re.sub(r"\\(.)", r"\1", match[1][1:-1])):
            yield from loose_targets(f"kill {target}")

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
    if not _CHAT.match(command):
        yield from ((quoted or plain, SURE) for _, quoted, plain in _HEAD.findall(shown[len(shown) - len(command) :]))


def is_target(value) -> bool:
    """能不能當成指令的對象：選擇器，或直接寫出的名稱。"""
    return isinstance(value, str) and (value.startswith("@") or _NAME.fullmatch(value) is not None)


class Players:
    """每個名稱都記下第一次看到的地方（where），誤判時使用者才知道要看哪裡。"""

    def __init__(self) -> None:
        self._sure: dict[str, str] = {}
        self._scores: dict[str, str] = {}  # 分數與隊伍成員，含開頭的符號
        self._fake: set[str] = set()  # 指令直接設定或讀取過分數的名稱

    def add(self, name: str, source: str, where: str) -> None:
        if not (match := _NAME.fullmatch(name)):
            return
        plain = match[1].casefold()
        if source == SURE or _UNUSUAL.fullmatch(plain):
            self._sure.setdefault(plain, where)
        elif source == SCORE and not plain.isdigit():
            self._scores.setdefault(name.casefold(), where)

    def read_command(self, targets: Iterable[tuple[str, str]], where: str) -> None:
        """targets 是一條指令裡直接寫出的名稱與來源，見 CommandParser.targets。

        一般單字多半是寫錯的選擇器或地圖裡的角色，只憑指令不算玩家；真的有這個玩家時，玩家檔、記分板
        或頭顱會有同一個名稱。
        """
        for name, source in targets:
            if source == HOLDER:
                self._fake.add(name.casefold())
            elif not name.isdigit() and name.casefold() not in COMMON:
                self.add(name, source, where)

    def _is_fake(self, name: str) -> bool:
        """記分板與隊伍裡的名稱是不是假玩家。真正的玩家也常有指令設定分數，所以只有一般單字才算。"""
        return name.casefold() in self._fake and name.casefold() in COMMON

    def may_be_player(self, name: str) -> bool:
        """分數的名稱會不會是真正的玩家；要在讀完全部的指令之後呼叫。"""
        if not (match := _NAME.fullmatch(name)):
            return False  # 有空白或冒號等玩家名稱不能用的字元
        plain = match[1].casefold()
        if plain in self._sure or _UNUSUAL.fullmatch(plain):
            return True
        return name.casefold() in self._scores and not self._is_fake(name)

    @property
    def names(self) -> dict[str, str]:
        """玩家名稱（小寫，不含開頭的符號）→ 第一次看到的地方。"""
        return {name.lstrip(".*"): where for name, where in self._scores.items() if not self._is_fake(name)} | self._sure

    def hide(self, records: list[Record]) -> dict[str, dict]:
        """遮住文字與位置裡的玩家名稱；要在比對機關之後執行，因為機關需要原文。

        回傳遮住的文字：uid → 原本的欄位，使用者放行時用 records.show 放回去。
        """
        names = self.names
        if not names:
            return {}
        mentioned, hidden = finder(names), {}
        for record in records:
            if mentioned(record.context_hint):
                record.context_hint = HIDDEN
            if mentioned(str(record.anchor.get("at", ""))):
                record.anchor["at"] = HIDDEN
            if name := mentioned(record.raw_text_joined):
                hidden[record.uid] = {key: getattr(record, key) for key in SHOWN_AGAIN}
                stored.hide(record)
                record.anchor["player_from"] = HIDDEN if mentioned(names[name]) else names[name]
        return hidden


def finder(names: Collection[str]) -> Callable[[str], str | None]:
    """找出文字裡第一個玩家名稱的函式；名稱都是小寫。"""
    unusual = [name for name in names if _UNUSUAL.fullmatch(name)]

    def mentioned(text: str) -> str | None:
        for word in _WORD.findall(PLACEHOLDER.sub(" ", text).casefold()):
            for part in (word, *word.split("_")):
                stem = part.removesuffix("es")
                for name in (part, part.removesuffix("s"), stem if stem.endswith(_ADDS_ES) else part):
                    if name in names:
                        return name
            if _UNUSUAL.fullmatch(word) and (name := next((name for name in unusual if name in word), None)):
                return name
        return None

    return mentioned


def load_names(workspace: Path) -> set[str] | None:
    """找到的玩家名稱；沒有名單（模組專案）、不見或損壞時是 None，和「沒有玩家」不同。"""
    try:
        names = json.loads(read_shared(workspace / NAMES))
    except (OSError, ValueError):
        return None
    return set(names) if isinstance(names, list) and all(isinstance(name, str) for name in names) else None


def save_names(workspace: Path, names: Iterable[str]) -> None:
    write_atomic(workspace / NAMES, f"{json.dumps(sorted(names))}\n".encode())


def in_workspace_name(workspace: Path) -> bool:
    """工作區的名稱裡會不會有玩家名稱；沒有名單、無法判斷時也算有。"""

    def letters(name: str) -> str:  # 由檔名取的工作區名稱，_ 等符號都換成了 -
        return re.sub(r"[^a-z0-9]", "", name.casefold())

    if (names := load_names(workspace)) is None:
        return True
    return any(part in letters(workspace.name) for name in names if (part := letters(name)))


def names_in(value) -> Iterator[tuple[str, str]]:
    """資料裡的玩家頭顱與書的作者：（名稱, 來源）。"""
    if isinstance(value, list):
        for child in value:
            yield from names_in(child)
    elif isinstance(value, dict):
        for key, child in value.items():
            short = key.removeprefix("minecraft:")
            if short in ("SkullOwner", "profile") and (owner := head_name(child)):
                yield owner, SURE
            elif short == "player" and value.get("object") == "player" and (owner := head_name(child)):
                yield owner, SURE  # 文字元件裡的玩家頭像
            elif short == "author" and isinstance(child, str):
                yield child, AUTHOR
            elif short in ("tag", "value") and isinstance(child, str) and "SkullOwner" in child:
                try:  # 1.20.4 以前，滑鼠提示的物品是字串
                    child = snbt_codec.loads(child)
                except ComponentError:
                    pass
            yield from names_in(child)


def targets_in(value) -> Iterator[str]:
    """文字元件裡的選擇器，例如 {"selector":"@a[name=名稱]"}；也可以直接寫名稱。"""
    if isinstance(value, list):
        for child in value:
            yield from targets_in(child)
    elif isinstance(value, dict):
        score = value.get("score")
        found = [value.get("selector"), value.get("entity") if "nbt" in value else None]
        found += [name] if isinstance(score, dict) and str(name := score.get("name")).startswith("@") else []
        yield from filter(is_target, found)
        for key, child in value.items():
            if key != "text":
                yield from targets_in(child)
    elif isinstance(value, str) and "selector" in value and value.lstrip()[:1] in ("{", "["):
        try:  # 1.21.4 以前，文字元件是內含 JSON 的字串
            yield from targets_in(json_codec.loads(value))
        except ComponentError:
            pass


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
