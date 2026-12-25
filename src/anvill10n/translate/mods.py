"""模組翻譯的專案：建立、勾選模組、常用詞，以及模組改變後重新讀取。

    l10n/map.json       和地圖相同的格式，kind 是 mods；記下遊戲版本與來源
    l10n/mods.json      每個命名空間一項，以及有沒有勾選
    l10n/existing.json  已經有繁中的鍵：own（模組附的）、community（社群資源包）。只記鍵，不記文字
    l10n/removed.jsonl  移除的模組留下的譯文；模組裝回來時搬回去

每個要翻的鍵是 strings.jsonl 的一筆，編號只由鍵決定，模組更新、改檔名都接得上。沒有勾選的模組也
在裡面，狀態是 skip，所以不會發給 AI。
"""

import hashlib
import json
import re
from collections.abc import Collection, Iterable, Mapping
from dataclasses import dataclass
from pathlib import Path

from anvill10n.common.errors import WorkspaceError, WorkspaceExists
from anvill10n.common.files import read_shared, remove_tree, rename, temporary_folder
from anvill10n.extract.mods import Found, Mod, is_outdated, stamps
from anvill10n.extract.fragments import skip_reason
from anvill10n.profiles import RELEASES, Release
from anvill10n.textcomp.markup import plain_markup
from anvill10n.translate import glossary, guardrail
from anvill10n.translate.glossary import GLOSSARY, OfficialTerms
from anvill10n.translate.names import NOT_CHOSEN, SAME_ENGLISH, TERM_SKIPPED, is_kept
from anvill10n.translate.progress import Progress
from anvill10n.translate.state import STATE
from anvill10n.translate.terms import FIRST, LATER, common_terms
from anvill10n.workspace import FORMAT, MANIFEST, read_manifest, records, switch
from anvill10n.workspace.layout import RESERVED
from anvill10n.workspace.manifest import KIND_MODS, write_manifest
from anvill10n.workspace.records import MOD_KINDS, MOD_NAME, MOD_TEXT, PERSON, TERM, Record

MODS, EXISTING, REMOVED = "l10n/mods.json", "l10n/existing.json", "l10n/removed.jsonl"

_NAMED = re.compile(r"(?:item|block|entity|fluid|fluid_type|enchantment|effect|biome)\.[^.]+\.[^.]+|itemGroup\.[^.]+(?:\.[^.]+)?")

# 一個鍵的情形
MISSING, OWN, COMMUNITY, SAME, PLAIN = "missing", "own", "community", "same", "plain"


@dataclass(frozen=True)
class Text:
    """一個鍵。遊戲不分命名空間，所以出現在好幾個命名空間時也只有一筆。"""

    key: str
    english: str
    mods: tuple[Mod, ...]
    state: str

    @property
    def uid(self) -> str:
        return short_id(self.key)


def short_id(key: str) -> str:
    """只由鍵決定的編號。要短，因為 AI 每一筆都要讀一次、抄一次；51 個位元，二十萬筆也幾乎不會重複。"""
    number = int.from_bytes(hashlib.sha256(key.encode("utf-8", "surrogatepass")).digest()[:8]) >> 13
    digits = ""
    while number:
        number, digit = divmod(number, 36)
        digits = "0123456789abcdefghijklmnopqrstuvwxyz"[digit] + digits
    return f"m{digits}"


# ---------------------------------------------------------------- 整理成紀錄


def survey(
    mods: Iterable[Mod], community: Mapping[str, Collection[str]] | None = None
) -> tuple[list[Text], list[str]]:
    """每個鍵要不要翻，以及警告。community 是社群資源包已經翻好的鍵：命名空間 → 鍵。"""
    holders: dict[str, list[Mod]] = {}
    mods = list(mods)
    for mod in mods:
        for key in mod.english:
            holders.setdefault(key, []).append(mod)
    differ = 0
    texts = []
    for mod in mods:
        own = [key for key in mod.english if holders[key][0] is mod]
        for key in sorted(own, key=lambda key: _NAMED.fullmatch(key) is None):  # 名稱在前，其餘照原本的順序
            owners = holders[key]
            english = mod.english[key]
            differ += any(owner.english[key] != english for owner in owners)
            chinese = [text for owner in owners if (text := owner.chinese.get(key, "")).strip()]
            if skip_reason(english) is not None:
                state = PLAIN
            elif any(text != english for text in chinese):
                state = OWN
            elif any(key in (community or {}).get(owner.id, ()) for owner in owners):
                state = COMMUNITY
            else:
                state = SAME if chinese else MISSING
            texts.append(Text(key, english, tuple(owners), state))
    if len({text.uid for text in texts}) != len(texts):
        raise WorkspaceError("有兩個鍵的編號剛好相同，不能一起翻譯。請少選幾個模組再試")
    warnings = [f"有 {differ} 個鍵同時出現在好幾個模組，英文卻不同；遊戲只會顯示其中一個，用同一個譯文"] if differ else []
    return texts, warnings


def community_done(texts: Mapping[str, Mapping[str, str]], mods: Iterable[Mod]) -> dict[str, list[str]]:
    """社群資源包真的翻好的鍵；內容和英文相同的不算。"""
    return {
        mod.id: sorted(key for key, text in texts.get(mod.id, {}).items() if text.strip() and text != mod.english.get(key))
        for mod in mods
        if mod.id in texts
    }


def _record(text: Text) -> Record:
    first = text.mods[0]
    return Record(
        uid=text.uid,
        source_type="mod_lang",
        file=f"assets/{first.id}/lang/en_us.json",
        anchor={
            "line": 0, "kind": MOD_NAME if _NAMED.fullmatch(text.key) else MOD_TEXT, "unit": 0,
            "key": text.key, "spaces": [mod.id for mod in text.mods],
        } | ({"same": True} if text.state == SAME else {}),
        span=None,
        file_sha256="",
        profile=KIND_MODS,
        syntax="plain",
        risk="SAFE",
        context_hint=f"{first.name}：{text.key}",
        raw_text_joined=text.english,
        markup=plain_markup(text.english),
        status=records.SKIP,
        reason=SAME_ENGLISH if text.state == SAME else NOT_CHOSEN,
    )  # fmt: skip


def spaces(record: Record) -> list[str]:
    return record.anchor["spaces"]


def _describe(mods: Iterable[Mod], texts: Iterable[Text], chosen: Collection[str]) -> list[dict]:
    counts: dict[str, dict[str, int]] = {}
    for text in texts:
        for mod in text.mods:
            states = counts.setdefault(mod.id, dict.fromkeys((MISSING, OWN, COMMUNITY, SAME, PLAIN), 0))
            states[text.state] += 1
    return [
        {
            "id": mod.id, "name": mod.name, "version": mod.version, "jar": mod.jar, "inside": mod.inside,
            "sha256": records.sha256(json.dumps(mod.english, sort_keys=True).encode()),
            "keys": len(mod.english), "own": counts[mod.id][OWN], "community": counts[mod.id][COMMUNITY],
            "same": counts[mod.id][SAME], "missing": counts[mod.id][MISSING], "chosen": mod.id in chosen,
        }
        for mod in mods
    ]  # fmt: skip


# ---------------------------------------------------------------- 專案的檔案


def load_mods(workspace: Path) -> dict:
    """mods.json：include_same、讀取時每個檔案的大小與時間、mods 清單，以及移除時有勾選的模組（away）。"""
    try:
        content = json.loads(read_shared(workspace / MODS))
        return {
            "include_same": bool(content["include_same"]), "stamps": dict(content["stamps"]), "mods": list(content["mods"]),
            "away": list(content.get("away", [])),
        }  # fmt: skip
    except (OSError, ValueError, KeyError, TypeError) as error:
        raise records.damaged(MODS, error) from error


def _existing(workspace: Path) -> dict[str, dict[str, list[str]]]:
    try:
        return json.loads(read_shared(workspace / EXISTING))
    except (OSError, ValueError) as error:
        raise records.damaged(EXISTING, error) from error


def _existing_file(texts: Iterable[Text], community: Mapping[str, Collection[str]]) -> bytes:
    own: dict[str, list[str]] = {}
    for text in texts:
        if text.state == OWN:
            for mod in text.mods:
                own.setdefault(mod.id, []).append(text.key)
    content = {
        "own": {space: sorted(keys) for space, keys in sorted(own.items())},
        "community": {space: sorted(keys) for space, keys in sorted(community.items())},
    }
    return records.json_file(content)


def _removed(workspace: Path) -> list[Record]:
    path = workspace / REMOVED
    return records.parse(read_shared(path)) if path.exists() else []


def release_named(version: str) -> Release:
    release = next((release for release in RELEASES if release.name == version), None)
    if release is None:
        raise WorkspaceError(f"不支援 Minecraft {version}。支援 {RELEASES[0].name} 到 {RELEASES[-1].name}")
    return release


def _manifest(found: Found, paths: Iterable[Path], release: Release, name: str, warnings: list[str]) -> dict:
    return {
        "format": FORMAT, "kind": KIND_MODS, "name": name, "version": release.name, "data_version": release.data_version,
        "profile": KIND_MODS,
        "source": {
            "name": name, "kind": KIND_MODS, "sha256": "", "root": "", "comment": "",
            "paths": [str(Path(path).resolve()) for path in paths],
        },
        "files": [], "packs": [], "warnings": warnings,
    }  # fmt: skip


def outdated(workspace: Path) -> bool:
    """模組改變了，還沒有重新讀取。"""
    # 時間戳和文字一起放在 mods.json：還原到重新讀取之前時會一起換回去，才看得出和現在的模組不同
    return is_outdated(read_manifest(workspace)["source"]["paths"], load_mods(workspace)["stamps"])


# ---------------------------------------------------------------- 建立


def create(
    found: Found, paths: Iterable[Path], root: Path, release: Release,
    name: str | None = None, community: Mapping[str, Mapping[str, str]] | None = None,
) -> Path:  # fmt: skip
    """建立新的專案。預設一個模組都沒有勾選。中途失敗時不留下任何東西。"""
    done = community_done(community or {}, found.mods)
    texts, warnings = survey(found.mods, done)
    if not any(text.state in (MISSING, SAME) for text in texts):
        raise WorkspaceError("這些模組都已經有繁體中文，沒有缺少的文字")
    target = root / (_checked(name) if name else _slug(found))
    if target.exists():
        raise WorkspaceExists(target)
    root.mkdir(parents=True, exist_ok=True)
    building = temporary_folder(root)
    try:
        write_manifest(building, _manifest(found, paths, release, found.name, [*found.warnings, *warnings]))
        content = {"include_same": False, "stamps": stamps(found.files), "mods": _describe(found.mods, texts, ())}
        (building / MODS).write_bytes(records.json_file(content))
        (building / EXISTING).write_bytes(_existing_file(texts, done))
        records.save(building, [_record(text) for text in texts if text.state in (MISSING, SAME)])
        try:
            rename(building, target)
        except OSError as error:
            if target.exists():  # 另一個程序先建立了同名的專案
                raise WorkspaceExists(target) from error
            raise
    except BaseException:
        remove_tree(building)
        raise
    return target


def _checked(name: str) -> str:
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]{0,63}", name) or RESERVED.fullmatch(name):
        raise WorkspaceError(f"專案名稱只能用英文字母、數字、_ 與 -：{name}")
    return name


def _slug(found: Found) -> str:
    slug = re.sub(r"[^a-z0-9]+", "-", found.name.lower()).strip("-")[:40].strip("-")
    if len(slug) >= 3 and slug != "mods" and not RESERVED.fullmatch(slug):
        return slug
    return f"mods-{hashlib.sha256(found.name.encode()).hexdigest()[:8]}"


# ---------------------------------------------------------------- 修改


class ModProject(Progress):
    """模組專案的修改。和 Progress 一樣，假設呼叫者已經鎖住專案。"""

    def __init__(self, workspace: Path) -> None:
        super().__init__(workspace)
        content = load_mods(workspace)
        self.include_same: bool = content["include_same"]
        self.stamps: dict = content["stamps"]
        self.mods: list[dict] = content["mods"]
        self.away: list[str] = content["away"]

    def choose(
        self, official: OfficialTerms | None, ids: Collection[str] | None = None, top: int | None = None,
        every: bool = False, include_same: bool | None = None, preview: bool = False,
    ) -> dict:  # fmt: skip
        """換成勾選這些模組。已經翻好的都留著，取消勾選也一樣。preview 是只算結果，不存檔。"""
        if include_same is not None:
            self.include_same = include_same
        if every:
            wanted = {mod["id"] for mod in self.mods if self._wanting(mod)}
        elif top is not None:
            ranked = sorted((mod for mod in self.mods if self._wanting(mod)), key=lambda mod: (-self._wanting(mod), mod["id"]))
            wanted = {mod["id"] for mod in ranked[: max(0, top)]}
        elif ids is not None:
            wanted = set(ids)
            if unknown := wanted - {mod["id"] for mod in self.mods}:
                raise WorkspaceError(f"沒有這個模組：{min(unknown)}；清單可能已經更新，請重新整理")
        else:
            wanted = {mod["id"] for mod in self.mods if mod["chosen"]}
        self.mods = [mod | {"chosen": mod["id"] in wanted} for mod in self.mods]
        self._apply_choice()
        added = self._find_terms(official)
        self.apply_names()
        if not preview:
            self._store()
        return {"chosen": sorted(wanted), "missing": self.pending_texts, "new_terms": added}

    def _wanting(self, mod: dict) -> int:
        return mod["missing"] + (mod["same"] if self.include_same else 0)

    @property
    def pending_texts(self) -> int:
        return sum(record.status == records.PENDING and record.kind in MOD_KINDS for record in self.found)

    def _apply_choice(self) -> None:
        """勾選的變成待翻，沒勾選的不發出。"""
        chosen = {mod["id"] for mod in self.mods if mod["chosen"]}
        for record in self.found:
            if record.kind not in MOD_KINDS:
                continue
            is_same = record.anchor.get("same", False)
            wanted = not chosen.isdisjoint(spaces(record)) and (self.include_same or not is_same)
            if wanted and record.status == records.SKIP and record.reason in (NOT_CHOSEN, SAME_ENGLISH):
                record.status, record.reason = records.PENDING, record.anchor.pop("note", None)
            elif not wanted and record.status == records.PENDING:
                if record.reason:
                    record.anchor["note"] = record.reason  # 再勾選時還看得到之前的譯文
                record.status, record.reason = records.SKIP, SAME_ENGLISH if is_same else NOT_CHOSEN
                self.state.forget(record.uid)
        self._share()

    def _share(self) -> None:
        """英文相同的名稱已經有譯文時直接套用，不必再翻一次。"""
        known = {
            record.markup: record for record in self.found
            if record.kind == MOD_NAME and record.status == records.TRANSLATED and not record.separate
        }  # fmt: skip
        for record in self.found:
            if record.kind == MOD_NAME and record.status == records.PENDING and not record.separate:
                if same := known.get(record.markup):
                    self._accept(record, same.translation, same.by, confirmed=same.confirmed)

    def _agree(self, returned: set[str]) -> None:
        """裝回來的名稱和現在同名的譯文不同時改成一樣：移除的期間可能改過譯名。

        以現在的為準；只有它是 AI 翻的、裝回來的是人決定的時候相反。
        """
        for record in self.found:
            if record.uid not in returned or record.kind != MOD_NAME or record.status != records.TRANSLATED:
                continue
            others = [r for r in self._group(record) if r.status == records.TRANSLATED and r.uid not in returned]
            if record.separate or all(other.translation == record.translation for other in others):
                continue
            keeps = record.by == PERSON and others[0].by != PERSON
            source, targets = (record, others) if keeps else (others[0], [record])
            for target in targets:
                self._accept(target, source.translation, source.by, confirmed=source.confirmed)

    def _find_terms(self, official: OfficialTerms | None) -> int:
        """從勾選的模組裡還沒翻的名稱算常用詞。

        一個都還沒決定時全部重新算。決定過之後，只從還沒算過的名稱（新勾選或新加入的）找，
        否則每勾選一次都會冒出幾個排名在後面的，把 AI 擋住。
        """
        self.apply_names()
        decided = {
            record.uid for name in self.names.values() if name.confirmed or name.target for record in name.records
        } | {record.uid for record in self.found if record.kind == TERM and record.reason == TERM_SKIPPED}  # fmt: skip
        kept = [record for record in self.found if record.kind == TERM and record.uid in decided]
        texts = [record for record in self.found if record.kind != TERM]
        waiting = [record for record in texts if record.kind == MOD_NAME and record.status == records.PENDING]
        known = {record.raw_text_joined for record in kept}
        before = {record.uid: record.raw_text_joined for record in self.found if record.kind == TERM}

        def terms(of: Iterable[Record], limit: int) -> list[tuple[str, int, str]]:
            return common_terms((record.raw_text_joined.strip() for record in of), official, known, limit)

        if kept:
            undecided = set(before.values()) - known
            found = [term for term in terms(waiting, FIRST) if term[0] in undecided]  # 還用得到的才留
            known |= undecided
            found += terms((record for record in waiting if not record.anchor.get("counted")), LATER)
        else:
            found = terms(waiting, FIRST)
        for record in waiting:
            record.anchor["counted"] = True
        new = [_term(*item) for item in found]
        self.found = [*kept, *new, *texts]
        self.by_uid = {record.uid: record for record in self.found}
        present = {record.raw_text_joined for record in [*kept, *new]}
        self.terms = {source: term for source, term in self.terms.items() if source in present or term.locked}
        return sum(record.uid not in before for record in new)

    def skip_terms(self) -> int:
        """還沒決定的常用詞都不用，直接翻其他文字。"""
        count = 0
        for name in list(self.names.values()):
            if name.confirmed:
                continue
            for record in name.records:
                self._reopen(record)
                record.status, record.reason, record.by = records.SKIP, TERM_SKIPPED, PERSON
                count += 1
            self.terms.pop(name.source, None)
        if count:
            self._save(terms=True)
        return count

    def _store(self, **more: bytes) -> None:
        """一次換掉全部的檔案，中斷也不會只換一半。"""
        files = {
            records.STRINGS: records.lines(self.found),
            GLOSSARY: glossary.file_of(self.terms.values()),
            STATE: self.state.file(),
            MODS: records.json_file({
                "include_same": self.include_same, "stamps": self.stamps, "mods": self.mods, "away": self.away,
            }),
            records.REVISION: str(self.revision + 1).encode(),
        }
        switch(self.workspace, files | more)
        self.revision += 1

    # ------------------------------------------------------------ 重新讀取

    def reload(
        self, found: Found, paths: Iterable[Path], release: Release, official: OfficialTerms | None,
        community: Mapping[str, Mapping[str, str]] | None = None,
    ) -> dict:  # fmt: skip
        """模組增加、更新或移除之後，和現在的紀錄逐鍵比對。已經翻好、英文沒變的都不必重翻。"""
        done = _existing(self.workspace)["community"] if community is None else community_done(community, found.mods)
        texts, warnings = survey(found.mods, done)
        old = {record.uid: record for record in self.found if record.kind in MOD_KINDS}
        gone = {record.uid: record for record in _removed(self.workspace)}
        chosen = {mod["id"] for mod in self.mods if mod["chosen"]} | set(self.away)
        states = {text.uid: text.state for text in texts}
        result = dict.fromkeys(("added", "changed", "removed", "restored", "provided", "dropped"), 0)
        is_stale = False
        returned = set()

        kept = []
        for text in texts:
            if text.state not in (MISSING, SAME):
                continue
            record = _record(text)
            before = old.get(text.uid)
            back = gone.pop(text.uid, None) if before is None else None
            result["added"] += before is None and back is None
            if (prior := before or back) is not None:
                kind = _carry(prior, record)
                result["changed"] += kind == "changed"
                if record.status == records.TRANSLATED and (back is not None or kind == "recovered"):
                    returned.add(record.uid)
                if kind != "same":
                    self.state.forget(record.uid)
                    is_stale = True
            kept.append(record)
        for uid, record in old.items():
            if states.get(uid) in (MISSING, SAME):
                continue
            self.state.forget(uid)
            if record.status == records.TRANSLATED or is_kept(record) or "past" in record.anchor:
                gone[uid] = record
            if record.status != records.TRANSLATED:
                result["dropped"] += 1
                continue
            result["provided" if states.get(uid) in (OWN, COMMUNITY) else "removed"] += 1

        self.found = [*(record for record in self.found if record.kind == TERM), *kept]
        self.by_uid = {record.uid: record for record in self.found}
        if is_stale:  # 手上的批次是照舊的英文翻的，不能收
            self.state.restores += 1
        self.stamps = stamps(found.files)
        self.mods = _describe(found.mods, texts, chosen)
        self.away = sorted(chosen - {mod["id"] for mod in self.mods})
        self._apply_choice()
        self._agree(returned)
        result["restored"] = len(returned)
        result["new_terms"] = self._find_terms(official)
        name = read_manifest(self.workspace)["name"]
        warnings = [*found.warnings, *warnings]
        self._store(**{
            EXISTING: _existing_file(texts, done),
            REMOVED: records.lines(sorted(gone.values(), key=lambda record: record.uid)),
            MANIFEST: records.json_file(_manifest(found, paths, release, name, warnings)),
        })  # fmt: skip
        return result | {"warnings": warnings}


def _term(source: str, count: int, example: str) -> Record:
    return Record(
        uid=f"term_{hashlib.sha256(source.lower().encode()).hexdigest()[:16]}",
        source_type=TERM, file="terms", anchor={"line": 0, "kind": TERM, "unit": 0}, span=None, file_sha256="",
        profile=KIND_MODS, syntax="plain", risk="SAFE", context_hint=f"出現 {count} 次，例如 {example}",
        raw_text_joined=source, markup=plain_markup(source),
    )  # fmt: skip


def _carry(prior: Record, record: Record) -> str:
    """把之前的決定搬到新的紀錄。

    回傳 same（英文沒變）、changed（譯文要重翻）、recovered（英文改回來了，用之前的譯文）或 new。
    """
    before, now = prior.raw_text_joined, record.raw_text_joined
    past = prior.anchor.get("past")
    if before.strip() != now.strip():
        is_done = prior.status == records.TRANSLATED
        latest = {
            "english": before, "translation": prior.translation, "by": prior.by, "confirmed": prior.confirmed,
        } if is_done else past  # fmt: skip
        if latest:
            record.anchor["past"] = latest
        if past and past["english"].strip() == now.strip():
            record.status, record.by, record.confirmed = records.TRANSLATED, past["by"], past["confirmed"]
            record.translation, record.reason = guardrail.normalize(record.markup, past["translation"]), None
            return "recovered"
        if latest:
            record.anchor["note"] = f"英文改過了，之前的譯文是：{latest['translation']}"
        return "changed" if is_done else "new"
    if past:
        record.anchor["past"] = past
    record.separate, record.confirmed, record.by = prior.separate, prior.confirmed, prior.by
    if prior.anchor.get("counted"):
        record.anchor["counted"] = True
    if prior.status == records.TRANSLATED:
        # 只差頭尾的空白時，譯文照新的調整
        record.status, record.reason = records.TRANSLATED, prior.reason
        record.translation = guardrail.normalize(record.markup, prior.translation)
    elif prior.status in (records.GUARD_FAILED, records.MANUAL):
        record.status, record.reason, record.translation = prior.status, prior.reason, prior.translation
    elif prior.status == records.SKIP and prior.reason not in (NOT_CHOSEN, SAME_ENGLISH):
        record.status, record.reason = prior.status, prior.reason
    elif note := prior.anchor.get("note") or (prior.reason if prior.status == records.PENDING else None):
        record.anchor["note"] = note
    return "same"


def list_mods(workspace: Path, found: Iterable[Record], query: str = "") -> list[dict]:
    """mods.json 的每一項，加上翻好幾筆。"""
    translated: dict[str, int] = {}
    for record in found:
        if record.kind in MOD_KINDS and record.status == records.TRANSLATED:
            for space in spaces(record):
                translated[space] = translated.get(space, 0) + 1
    needle = query.casefold()
    return [
        mod | {"translated": translated.get(mod["id"], 0)}
        for mod in load_mods(workspace)["mods"]
        if needle in mod["name"].casefold() or needle in mod["id"]
    ]


