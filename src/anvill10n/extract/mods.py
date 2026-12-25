"""讀取模組的語言檔：只讀檔案，不執行、不載入模組裡的任何程式。

來源可以是 mods 資料夾、整合包的資料夾，或好幾個 jar。包在 jar 裡面的 jar 也會讀。壞掉的只略過
那一個並寫進警告；全部都讀不到時才算失敗。
"""

import io
import json
import re
import tomllib
import zipfile
import zlib
from collections import defaultdict
from collections.abc import Callable, Iterable
from dataclasses import dataclass, field
from pathlib import Path

from anvill10n.common.errors import WorkspaceError
from anvill10n.extract.jsonfile import COMMENT, QUOTED
from anvill10n.profiles import RELEASES
from anvill10n.workspace.layout import is_usable

MAX_LANG = 20 * 1024**2  # 一個語言檔
MAX_LANGS = 100 * 1024**2  # 語言檔合起來
MAX_JAR = 200 * 1024**2  # 一個包在裡面的 jar
MAX_TOTAL = 4 * 1024**3  # 包在裡面的 jar 合起來
MAX_JARS = 20_000
MAX_DEPTH = 4  # 最多往裡面找幾層
MAX_TEXTS = 200_000
MAX_LISTED = 200  # 警告最多列幾項

ENGLISH, CHINESE = "en_us", "zh_tw"
KUBEJS = "kubejs"

_LANG = re.compile(rf"assets/([a-z0-9_.-]+)/lang/({ENGLISH}|{CHINESE})\.json")
_BROKEN = (zipfile.BadZipFile, zlib.error, EOFError, NotImplementedError, RuntimeError, OSError, UnicodeDecodeError)
_PLACE = re.compile(r"\$\{[^}]*\}")


@dataclass
class Mod:
    """一個命名空間的文字。同一個命名空間出現好幾次時已經合併。"""

    id: str
    name: str
    version: str
    jar: str  # 來自哪個檔案
    inside: list[str]  # 包在裡面時，一路經過的 jar
    english: dict[str, str] = field(default_factory=dict)
    chinese: dict[str, str] = field(default_factory=dict)


@dataclass
class Found:
    mods: list[Mod]
    version: str | None  # 遊戲版本；讀不到或不支援時是 None
    name: str
    jars: int  # 最外層的 jar
    files: list[Path]  # 讀了哪些檔案；之後用來發現有沒有改變
    warnings: list[str]


@dataclass
class _Part:
    """一個 jar 裡，一個命名空間的內容。"""

    space: str
    jar: str
    inside: tuple[str, ...]
    name: str
    version: str
    texts: dict[str, dict[str, str]]


class _Warnings:
    """同樣的問題合在一起說，才不會有幾百行。"""

    def __init__(self) -> None:
        self.lines: list[str] = []
        self.more = 0

    def add(self, line: str) -> None:
        if len(self.lines) < MAX_LISTED:
            self.lines.append(line)
        else:
            self.more += 1

    def all(self) -> list[str]:
        return self.lines + ([f"還有 {self.more} 個類似的問題沒有列出"] if self.more else [])


# ---------------------------------------------------------------- 來源


def _jars_in(folder: Path) -> list[Path]:
    return sorted((p for p in folder.iterdir() if p.suffix.lower() == ".jar" and p.is_file()), key=lambda p: p.name)


def _sources(paths: Iterable[Path]) -> tuple[list[Path], Path | None]:
    """要讀的 jar，以及整合包的資料夾（沒有時是 None）。"""
    jars, instance = [], None
    for path in paths:
        if path.is_file():
            if path.suffix.lower() != ".jar":
                raise WorkspaceError(f"這不是模組：{path.name}。請選 .jar 檔案，或放模組的 mods 資料夾")
            jars.append(path)
            if path.parent.name.lower() == "mods":
                instance = instance or path.parent.parent
            continue
        if not path.is_dir():
            raise WorkspaceError(f"找不到：{path}")
        # 有的啟動器把遊戲本體的 jar 和 mods 放在同一個資料夾，所以先看裡面有沒有 mods
        candidates = [path / name for name in ("mods", ".minecraft/mods", "minecraft/mods")]
        candidates.insert(0 if path.name.lower() == "mods" else len(candidates), path)
        folder = next((c for c in candidates if c.is_dir() and _jars_in(c)), None)
        if folder is None:
            raise WorkspaceError(f"這個資料夾裡沒有模組（.jar）：{path}。請選放模組的 mods 資料夾，或整合包的資料夾")
        jars += _jars_in(folder)
        instance = folder.parent if folder != path or folder.name.lower() == "mods" else None
    unique = list(dict.fromkeys(path.resolve() for path in jars))
    if not unique:
        raise WorkspaceError("沒有選模組。請選 .jar 檔案，或放模組的 mods 資料夾")
    return unique, instance


def _game_version(instance: Path | None) -> str | None:
    """整合包寫的遊戲版本。只認得支援的版本，不自己猜。"""
    if instance is None:
        return None
    for folder in (instance, instance.parent):  # Prism 的設定在 .minecraft 的上一層
        for name, read in _VERSION_FILES.items():
            try:
                content = json.loads((folder / name).read_text(encoding="utf-8-sig"))
                version = read(content)
            except (OSError, ValueError, KeyError, TypeError, AttributeError, StopIteration):
                continue
            if any(release.name == version for release in RELEASES):
                return version
    return None


_VERSION_FILES: dict[str, Callable[[dict], str]] = {
    "mmc-pack.json": lambda c: next(part["version"] for part in c["components"] if part["uid"] == "net.minecraft"),
    "minecraftinstance.json": lambda c: c.get("gameVersion") or c["baseModLoader"]["minecraftVersion"],
    "modrinth.index.json": lambda c: c["dependencies"]["minecraft"],
}


# ---------------------------------------------------------------- 讀 jar


class _Reader:
    def __init__(self, notify: Callable[[int, int], None]) -> None:
        self.warnings = _Warnings()
        self.notify = notify
        self.total = 0
        self.languages = 0
        self.jars = 0
        self.parts: list[tuple[int, _Part]] = []  # 第幾層、內容

    def files(self, jars: list[Path]) -> None:
        for number, path in enumerate(jars):
            self.notify(number, len(jars))
            try:
                self._jar(path, path.name, ())
            except _BROKEN as error:
                self.warnings.add(f"{path.name} 打不開，已略過（{type(error).__name__}）")

    def _jar(self, source, jar: str, inside: tuple[str, ...]) -> None:
        self.jars += 1
        if self.jars > MAX_JARS:
            raise WorkspaceError(f"包在裡面的 jar 超過 {MAX_JARS:,} 個，拒絕讀取")
        label = " → ".join((jar, *inside))
        with zipfile.ZipFile(source) as archive:
            texts: dict[str, dict[str, dict[str, str]]] = defaultdict(dict)
            for info in archive.infolist():
                if match := _LANG.fullmatch(info.filename):
                    if match[1] in (".", "..") or not is_usable(match[1]):
                        self.warnings.add(f"{label} 的「{match[1]}」不能當成名稱，已略過")
                    elif (found := self._lang(archive, info, label)) is not None:
                        texts[match[1]][match[2]] = found
            if texts:
                names = _metadata(archive)
                first = next(iter(names.values()), (Path(jar if not inside else inside[-1]).stem, ""))
                for space, languages in texts.items():
                    name, version = names.get(space, first)
                    self.parts.append((len(inside), _Part(space, jar, inside, _line(name), _line(version), languages)))
            for info in archive.infolist():
                if info.filename.lower().endswith(".jar") and not info.is_dir():
                    self._inner(archive, info, jar, inside, label)

    def _inner(self, archive: zipfile.ZipFile, info: zipfile.ZipInfo, jar: str, inside: tuple[str, ...], label: str) -> None:
        name = info.filename.rpartition("/")[2]
        if len(inside) >= MAX_DEPTH:
            self.warnings.add(f"{label} 裡面的 {name} 包得太深（超過 {MAX_DEPTH} 層），已略過")
            return
        try:
            data = _read(archive, info, MAX_JAR)
            self.total += len(data)
            if self.total > MAX_TOTAL:
                raise WorkspaceError(f"包在裡面的 jar 合起來超過 {MAX_TOTAL // 1024**3} GB，拒絕讀取")
            self._jar(io.BytesIO(data), jar, (*inside, name))
        except _TooBig:
            self.warnings.add(f"{label} 裡面的 {name} 太大，已略過")
        except _BROKEN as error:
            self.warnings.add(f"{label} 裡面的 {name} 打不開，已略過（{type(error).__name__}）")

    def _lang(self, archive: zipfile.ZipFile, info: zipfile.ZipInfo, label: str) -> dict[str, str] | None:
        try:
            return self.texts(_read(archive, info, MAX_LANG), f"{label} 的 {info.filename}")
        except _TooBig:
            self.warnings.add(f"{label} 的 {info.filename} 太大，已略過")
        except _BROKEN as error:
            self.warnings.add(f"{label} 的 {info.filename} 讀不了，已略過（{type(error).__name__}）")
        return None

    def texts(self, data: bytes, label: str) -> dict[str, str] | None:
        """一個語言檔的內容；讀不懂時寫進警告並回傳 None。"""
        self.languages += len(data)
        if self.languages > MAX_LANGS:
            raise WorkspaceError(f"語言檔合起來超過 {MAX_LANGS // 1024**2} MB，拒絕讀取。請分幾次選模組")
        try:
            content = read_json(data)
        except (ValueError, RecursionError) as error:  # 一層包一層的壞檔會超過 Python 的上限
            where = f"第 {error.lineno} 行" if isinstance(error, json.JSONDecodeError) else "巢狀太深"
            self.warnings.add(f"{label} {'是空的' if not data.strip() else f'格式錯誤（{where}）'}，已略過")
            return None
        if not isinstance(content, dict):
            self.warnings.add(f"{label} 不是語言檔的格式，已略過")
            return None
        found = {key: value for key, value in content.items() if isinstance(value, str)}
        if wrong := len(content) - len(found):
            self.warnings.add(f"{label} 有 {wrong} 筆不是文字，已略過")
        return found


def _line(text: str) -> str:
    """名稱與版本由作者填，會顯示在清單和給 AI 的說明裡：只留一行，也不能太長。"""
    return " ".join(text.split())[:80]


class _TooBig(Exception):
    pass


def _read(archive: zipfile.ZipFile, info: zipfile.ZipInfo, limit: int) -> bytes:
    """不相信檔頭寫的大小，實際讀到超過上限就停。"""
    if info.file_size > limit:
        raise _TooBig
    with archive.open(info) as stream:
        data = stream.read(limit + 1)
    if len(data) > limit:
        raise _TooBig
    return data


def read_json(data: bytes):
    """遊戲讀得懂的寫法比標準寬：可以有 BOM、註解；作者也常多寫結尾的逗號。

    不是 UTF-8 的位元組換成「�」，和 Java 讀檔時相同，不必因此放棄整個檔案。
    """
    text = data.decode("utf-8-sig", "replace")
    try:
        return json.loads(text, strict=False)
    except ValueError:
        return json.loads(_plain_json(text), strict=False)


_COMMA = re.compile(rf"{QUOTED}|,(?=\s*+[}}\]])", re.DOTALL)


def _plain_json(text: str) -> str:
    """拿掉註解和結尾多餘的逗號；字串裡面的不動。"""
    for part in (COMMENT, _COMMA):
        text = part.sub(lambda match: match[0] if match[0].startswith('"') else " ", text)
    return text


def _metadata(archive: zipfile.ZipFile) -> dict[str, tuple[str, str]]:
    """modid → （名稱，版本）。讀不到時是空的，由呼叫者用檔名。"""
    names = set(archive.namelist())

    def content(name: str) -> str | None:
        if name not in names:
            return None
        try:
            return _read(archive, archive.getinfo(name), MAX_LANG).decode("utf-8-sig", "replace")
        except (_TooBig, *_BROKEN):
            return None

    found: dict[str, tuple[str, str]] = {}
    for name in ("META-INF/neoforge.mods.toml", "META-INF/mods.toml"):
        if (text := content(name)) is None:
            continue
        try:
            mods = tomllib.loads(text).get("mods", [])
        except (tomllib.TOMLDecodeError, RecursionError):
            continue
        for mod in mods if isinstance(mods, list) else ():
            if isinstance(mod, dict) and isinstance(mod.get("modId"), str):
                version = str(mod.get("version", ""))
                if _PLACE.search(version):  # ${file.jarVersion}：建置時才填進 MANIFEST.MF
                    match = re.search(r"^Implementation-Version:\s*(\S+)", content("META-INF/MANIFEST.MF") or "", re.MULTILINE)
                    version = match[1] if match else ""
                found.setdefault(mod["modId"], (str(mod.get("displayName") or mod["modId"]), version))
        if found:
            return found
    for name, pick in (("fabric.mod.json", _fabric), ("quilt.mod.json", _quilt)):
        if (text := content(name)) is None:
            continue
        try:
            modid, title, version = pick(read_json(text.encode()))
        except (ValueError, KeyError, TypeError, AttributeError, RecursionError):
            continue
        return {modid: (title or modid, version)}
    return found


def _fabric(content: dict) -> tuple[str, str, str]:
    return str(content["id"]), str(content.get("name") or ""), str(content.get("version", ""))


def _quilt(content: dict) -> tuple[str, str, str]:
    loader = content["quilt_loader"]
    return str(loader["id"]), str(loader.get("metadata", {}).get("name") or ""), str(loader.get("version", ""))


# ---------------------------------------------------------------- 合併


def read_mods(paths: Iterable[Path], notify: Callable[[int, int], None] = lambda done, total: None) -> Found:
    """讀取模組；notify 收到讀了幾個、共幾個。"""
    jars, instance = _sources([Path(path) for path in paths])
    reader = _Reader(notify)
    reader.files(jars)
    files = list(jars)
    if instance is not None:
        files += _kubejs(reader, instance / KUBEJS / "assets")
    mods = _merge(reader)
    if not mods:
        why = f"：{reader.warnings.lines[0]}" if reader.warnings.lines else ""
        raise WorkspaceError(f"這些模組裡找不到英文語言檔，沒有可以翻譯的文字{why}")
    if (total := sum(len(mod.english) for mod in mods)) > MAX_TEXTS:
        raise WorkspaceError(f"共有 {total:,} 筆文字，超過 {MAX_TEXTS:,} 筆的上限。請分幾次選模組")
    name = instance.name if instance is not None else jars[0].stem
    if name.lower() in (".minecraft", "minecraft") and instance is not None:
        name = instance.parent.name
    return Found(mods, _game_version(instance), name, len(jars), files, reader.warnings.all())


def _kubejs_files(assets: Path) -> list[Path]:
    return [
        path for path in sorted(assets.glob("*/lang/*.json"))
        if _LANG.fullmatch(path.relative_to(assets.parent).as_posix()) and path.is_file()
    ]  # fmt: skip


def _kubejs(reader: _Reader, assets: Path) -> list[Path]:
    """整合包自己加的文字。資源包的位置在模組上面，所以蓋過模組的。"""
    texts: dict[str, dict[str, dict[str, str]]] = defaultdict(dict)
    found = _kubejs_files(assets)
    for path in found:
        match = _LANG.fullmatch(path.relative_to(assets.parent).as_posix())
        if path.stat().st_size > MAX_LANG:
            reader.warnings.add(f"{KUBEJS} 的 {match[0]} 太大，已略過")
        elif (content := reader.texts(path.read_bytes(), f"{KUBEJS} 的 {match[0]}")) is not None:
            texts[match[1]][match[2]] = content
    for space, languages in texts.items():
        reader.parts.append((-1, _Part(space, KUBEJS, (), f"整合包的文字（{space}）", "", languages)))
    return found


def _merge(reader: _Reader) -> list[Mod]:
    """同一個命名空間合成一個：外層的優先於包在裡面的，同一層是檔名在後面的優先。"""
    groups: dict[str, list[tuple[int, _Part]]] = defaultdict(list)
    for level, part in reader.parts:
        groups[part.space].append((level, part))
    mods = []
    for space, parts in groups.items():
        # 後面的蓋過前面的
        ordered = [part for _, part in sorted(parts, key=lambda item: (-item[0], item[1].jar, item[1].inside))]
        # 名稱用模組自己的；整合包加的文字只是補充
        owner = next((part for part in reversed(ordered) if part.jar != KUBEJS), ordered[-1])
        mod = Mod(space, owner.name, owner.version, owner.jar, list(owner.inside))
        differ = 0
        for part in ordered:
            english = part.texts.get(ENGLISH, {})
            differ += sum(mod.english.get(key, value) != value for key, value in english.items())
            mod.english |= english
            mod.chinese |= part.texts.get(CHINESE, {})
        if differ and owner.jar != KUBEJS and all(part.jar != KUBEJS for part in ordered):
            reader.warnings.add(f"「{space}」在好幾個 jar 裡都有，其中 {differ} 筆英文不同，用外層的")
        if mod.english:
            mods.append(mod)
    return sorted(mods, key=lambda mod: (mod.name.casefold(), mod.id))


def community_texts(path: Path) -> dict[str, dict[str, str]]:
    """社群資源包的內容。只能在記憶體裡比對，不能寫進專案或成品（授權不同）。"""
    reader = _Reader(lambda done, total: None)
    try:
        with zipfile.ZipFile(path) as archive:
            names = [info for info in archive.infolist() if (m := _LANG.fullmatch(info.filename)) and m[2] == CHINESE]
            if "pack.mcmeta" not in archive.namelist() or not names:
                raise WorkspaceError(f"這不是有繁體中文的資源包：{path.name}")
            found = {}
            for info in names:
                if (content := reader._lang(archive, info, path.name)) is not None:
                    found[_LANG.fullmatch(info.filename)[1]] = content
            return found
    except _BROKEN as error:
        raise WorkspaceError(f"資源包打不開：{path.name}（{type(error).__name__}）") from error



# ---------------------------------------------------------------- 有沒有改變


def stamps(files: Iterable[Path]) -> dict[str, list[int]]:
    """每個檔案的大小與修改時間；不見的不列。"""
    found = {}
    for path in files:
        try:
            info = path.stat()
        except OSError:
            continue
        found[str(path)] = [info.st_size, info.st_mtime_ns]
    return found


def is_outdated(paths: Iterable[str], before: dict[str, list[int]]) -> bool:
    """模組增加、更新或移除過。來源整個不見了（例如隨身碟拔掉）不算，讀不到不代表有改變。"""
    try:
        jars, instance = _sources([Path(path) for path in paths])
        added = _kubejs_files(instance / KUBEJS / "assets") if instance else []
    except (WorkspaceError, OSError):
        return False
    known = {path for path in before if path.lower().endswith(".jar")}
    if {str(path) for path in jars} != known or len(added) != len(before) - len(known):
        return True
    return stamps(Path(path) for path in before) != before
