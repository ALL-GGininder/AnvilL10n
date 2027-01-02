"""名稱表：Minecraft 官方台灣譯名，以及每張地圖自己的名稱與專有名詞。

官方譯名由本機安裝的 Minecraft 讀取，不存進工作區。地圖的名稱存在 l10n/glossary.json，
每個名稱只有一個譯名（target），由程式套用到所有出現的地方，見 writing.Writing.apply_names。
使用者確認後鎖定（locked）；只有鎖定的譯名會強制要求其他譯文遵守。
"""

import json
import re
import zipfile
from collections import Counter, defaultdict
from collections.abc import Iterable
from dataclasses import asdict, dataclass, replace
from pathlib import Path

from anvill10n.common.files import read_shared
from anvill10n.common.game import MinecraftNotFound, minecraft_dir
from anvill10n.profiles import RELEASES, Release
from anvill10n.textcomp.markup import PLACEHOLDER
from anvill10n.workspace import records
from anvill10n.workspace.records import NAME_KINDS, Record

GLOSSARY = "l10n/glossary.json"


_CATEGORIES = {"item", "block", "entity", "biome", "effect", "enchantment"}
_NAME = r"[A-Z][A-Za-z\u00c0-\u024f'’\-]*"
_PHRASE = re.compile(rf"{_NAME}(?: (?:of (?:the )?)?{_NAME})*")
_SPEAKER = re.compile(rf"^\W*({_NAME}(?: {_NAME}){{0,3}})\W{{0,2}}:\s")
_SENTENCE_START = re.compile(r"(?:^|[.!?:…\n]|\]|\})\W*$")
_COMMON = set(
    "a an the i i'm i'll i've you your he she it we they this that these those my his her our their its "
    "who what when where why how yes no not and or but if then so as at by for from in into of on to up "
    "with is are was were be been do does did can could will would shall should may might must have has "
    "had go get take use click press open now here there welcome hello hi ok okay please thanks default".split()
)


# ---------------------------------------------------------------- 官方譯名


class OfficialTerms:
    """英文名稱 → 官方台灣譯名。同名但意思不同時有多個譯名，例如 Wither。"""

    def __init__(self, terms: dict[str, list[str]], version: str) -> None:
        self.version = version
        self._terms = terms
        self._by_lower = {source.lower(): source for source in terms}
        self._longest = max((source.count(" ") + 1 for source in terms), default=0)

    def lookup(self, name: str) -> list[str]:
        """查一個名稱，不分大小寫，也接受英文複數。"""
        for candidate in _singulars(name.lower()):
            if candidate in self._by_lower:
                return self._terms[self._by_lower[candidate]]
        return []

    def found_in(self, text: str) -> dict[str, list[str]]:
        """文字中出現的官方名稱；較長的名稱優先，例如 Diamond Sword 不會再列出 Diamond。

        單字的名稱常常只是一般用語（stone、map），所以只在首字母大寫時才算。
        """
        words = [(match[0], match.start(), match.end()) for match in re.finditer(r"[A-Za-z][A-Za-z'’\-]*", text)]
        found: dict[str, list[str]] = {}
        index = 0
        while index < len(words):
            for size in range(min(self._longest, len(words) - index), 0, -1):
                phrase = text[words[index][1] : words[index + size - 1][2]]
                if (size > 1 or phrase[0].isupper()) and (targets := self.lookup(phrase)):
                    found[phrase] = targets
                    index += size - 1
                    break
            index += 1
        return found


def _singulars(name: str) -> Iterable[str]:
    yield name
    if name.endswith("ies"):
        yield name[:-3] + "y"
    if name.endswith("ves"):
        yield name[:-3] + "f"
    if name.endswith("men"):
        yield name[:-3] + "man"
    if name.endswith("es"):
        yield name[:-2]
    if name.endswith("s"):
        yield name[:-1]


def official_terms(release: Release, known: OfficialTerms | None = None) -> OfficialTerms:
    """讀取本機 Minecraft 的語言檔；沒有同版本時用最接近的版本。

    known 是上次讀到的：只再試裝了卻還讀不到的更接近的版本（可能正在安裝），都不行就照用。
    """
    position = RELEASES.index(release)
    here = installed() if known else ()
    for candidate in sorted(RELEASES, key=lambda r: abs(RELEASES.index(r) - position)):
        if known and candidate.name == known.version:
            return known
        if known and candidate.name not in here:
            continue
        try:
            english, chinese = _language_files(candidate.name)
        except (OSError, KeyError, ValueError, zipfile.BadZipFile):
            continue
        return OfficialTerms(_pair(english, chinese), candidate.name)
    raise MinecraftNotFound("本機沒有可用的 Minecraft 語言檔，請先用啟動器安裝並執行任一支援的版本")


def installed() -> tuple[str, ...]:
    """這台電腦裝了哪些支援的版本。"""
    folder = minecraft_dir() / "versions"
    return tuple(release.name for release in RELEASES if (folder / release.name / f"{release.name}.jar").is_file())


def _language_files(version: str) -> tuple[dict, dict]:
    game = minecraft_dir()
    folder = game / "versions" / version
    index_id = json.loads((folder / f"{version}.json").read_text(encoding="utf-8"))["assetIndex"]["id"]
    index = json.loads((game / f"assets/indexes/{index_id}.json").read_text(encoding="utf-8"))
    digest = index["objects"]["minecraft/lang/zh_tw.json"]["hash"]
    chinese = json.loads((game / "assets/objects" / digest[:2] / digest).read_text(encoding="utf-8"))
    with zipfile.ZipFile(folder / f"{version}.jar") as jar:
        english = json.loads(jar.read("assets/minecraft/lang/en_us.json"))
    return english, chinese


def _pair(english: dict, chinese: dict) -> dict[str, list[str]]:
    terms: dict[str, list[str]] = defaultdict(list)
    for key, source in english.items():
        parts = key.split(".")
        if len(parts) == 3 and parts[0] in _CATEGORIES and key in chinese:
            if chinese[key] not in terms[source]:
                terms[source].append(chinese[key])
    return dict(terms)


# ---------------------------------------------------------------- 地圖的專有名詞


@dataclass
class Term:
    source: str
    target: str | None = None
    locked: bool = False
    count: int = 0  # 在待翻文字中出現的次數
    previous: str | None = None  # 上一個譯名
    changed: int = 0  # 改成目前譯名時的版本編號，見 records.revision


def load(workspace: Path) -> list[Term]:
    path = workspace / GLOSSARY
    return parse(read_shared(path)) if path.exists() else []


def parse(data: bytes) -> list[Term]:
    try:
        return [Term(**term) for term in json.loads(data)["terms"]]
    except (ValueError, TypeError, KeyError) as error:
        raise records.damaged(GLOSSARY, error) from error


def save(workspace: Path, terms: list[Term]) -> None:
    records.save_versioned(workspace, GLOSSARY, file_of(terms))


def file_of(terms: Iterable[Term]) -> bytes:
    """glossary.json 的內容，parse 的相反。"""
    return records.json_file({"terms": [asdict(term) for term in terms]})


def locked(terms: Iterable[Term]) -> dict[str, str]:
    return {term.source: term.target for term in terms if term.locked and term.target}


def update(workspace: Path, official: OfficialTerms | None) -> list[Term]:
    """重新統計候選名詞；已填的譯名與使用者自己加的名詞都保留。"""
    old = {term.source: term for term in load(workspace)}
    counts = candidates(records.load(workspace), official)
    terms = [
        replace(old[source], count=count) if source in old else Term(source, count=count)
        for source, count in counts.items()
    ]
    terms += [term for source, term in old.items() if source not in counts and (term.target or term.previous)]
    save(workspace, terms)
    return terms


def candidates(found: Iterable[Record], official: OfficialTerms | None) -> dict[str, int]:
    """可能是專有名詞的詞與出現次數，由多到少排列。

    名稱類的文字與說話者的名字一律列入；內文裡首字母大寫的詞要出現兩次以上，而且至少
    有一次不在句首。官方已有譯名的不列。
    """
    counts: Counter[str] = Counter()
    certain, middle = set(), set()
    for record in found:
        if record.status not in (records.PENDING, records.TRANSLATED, records.GUARD_FAILED) or record.has_player:
            continue
        text = PLACEHOLDER.sub(" ", record.raw_text_joined)
        if record.kind in NAME_KINDS and _PHRASE.fullmatch(name := text.strip()):
            certain.add(name)
        if speaker := _SPEAKER.match(text):
            certain.add(speaker[1])
        for match in _PHRASE.finditer(text):
            at_start = bool(_SENTENCE_START.search(text[: match.start()]))
            phrase = _trim(match[0], at_start)
            if phrase:
                counts[phrase] += 1
                if not at_start or " " in phrase:
                    middle.add(phrase)
    chosen = {
        phrase: count
        for phrase, count in counts.items()
        if (phrase in certain or (count >= 2 and phrase in middle)) and not (official and official.lookup(phrase))
    }
    return dict(sorted(chosen.items(), key=lambda item: (-item[1], item[0])))


def _trim(phrase: str, at_start: bool) -> str:
    """去掉開頭的一般用語，例如 The Lost Lantern → Lost Lantern。"""
    words = phrase.split(" ")
    while words and words[0].lower().replace("’", "'") in _COMMON:
        words.pop(0)
    while words and words[-1].lower().replace("’", "'") in _COMMON:
        words.pop()
    return " ".join(words)


def occurs(term: str, text: str) -> bool:
    """名詞是否以完整的詞出現在文字中；接受所有格與複數。"""
    return term in text and _whole_word(term).search(text) is not None


def mentioned(terms: Iterable[str], text: str) -> list[str]:
    """文字中出現的名詞；較長的優先，例如 Old Key 裡面的 Key 不另外算。"""
    found = []
    for term in sorted((term for term in terms if term and term in text), key=len, reverse=True):
        rest = _whole_word(term).sub("\0", text)
        if rest != text:
            found.append(term)
            text = rest
    return found


def _whole_word(term: str) -> re.Pattern:
    return re.compile(rf"(?<![A-Za-z]){re.escape(term)}(?:s|es|'s|’s)?(?![A-Za-z])")
