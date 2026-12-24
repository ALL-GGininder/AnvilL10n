"""文字的樣式：把沒有標記的譯名分配到原文的各種樣式，以及畫面上要顯示的顏色。"""

import re
from collections.abc import Mapping

from anvill10n.textcomp.markup import (
    BASE, PLACEHOLDER, MarkupError, Piece, has_marks, join_markup, split_markup, tags_of, visible_text,
)  # fmt: skip
from anvill10n.workspace import records
from anvill10n.workspace.records import NAME_KINDS, Record

# 附在前一個字上的符號：聲調、表情符號的變體與膚色、連接符號
_ATTACHED = r"[\u0300-\u036f\u20e3\ufe00-\ufe0f\U0001f3fb-\U0001f3ff\U000e0020-\U000e007f]"
_FLAG = r"[\U0001f1e6-\U0001f1ff]{2}"  # 兩個字元合成的國旗
# 不能從中間切開的最小單位：格式碼要和後面的字在一起，%s 與 $(名稱) 是一個
_ATOM = re.compile(rf"(?:§.)*(?:{PLACEHOLDER.pattern}|{_FLAG}|.){_ATTACHED}*(?:\u200d.{_ATTACHED}*)*", re.DOTALL)
_UNSEEN = re.compile(rf"§.|\u200d|{_ATTACHED}", re.DOTALL)
_WORD = re.compile(r"[^\W_\u2e80-\U0010ffff]")  # 英文單字的字母與數字；中文每個字都可以切開
_BRACKETS = dict(zip("([{（［｛「『【〔《〈", ")]}）］｝」』】〕》〉"))
_AFTER = {*_BRACKETS.values(), *"!,.:;?！，。：；？、…"}  # 要和前面的字在一起
_LABEL = re.compile(r"\{[a-z]+\}")
# 沒有寫好的標記，例如 <1、< 1>、＜1＞、/1>；當成文字存檔的話，遊戲裡會看得到
_SECTION = re.compile(r"§.", re.DOTALL)
_BROKEN = re.compile(r"[<＜]\s*[/／]?\s*\d|\d\s*[/／]?\s*[>＞]")


def restyle(record: Record, text: str, styles: Mapping[str, dict] | None = None) -> str | None:
    """使用者替有好幾種樣式的名稱打了純文字：照原文的樣式補上標記。不需要或沒有把握時回傳 None。

    文字一個都不改，包括中間的空白；圖示、裝飾用的符號和原文頭尾的空白留在原位，其餘照原文各段的字數
    比例切開。只負責補標記，合不合格仍由 guardrail 決定。
    """
    tags = tags_of(record.markup)
    text = text.replace("\r\n", "\n").replace("\r", "\n").strip()
    if record.kind not in NAME_KINDS or not (tags.pairs or tags.singles) or not text:
        return None
    if has_marks(text) or _BROKEN.search(_SECTION.sub("", text)):  # §6> 的 6 是格式碼，不是標記的編號
        return None
    pieces = split_markup(record.markup, tags)
    scrambled = _scrambled(pieces, None if styles is None else styles.get(record.uid, {}))
    if record.status == records.TRANSLATED and visible_text(record.translation).strip() == text:
        shown = {piece.tag: piece.text.strip() for piece in split_markup(record.translation, tags)}
        if all(shown.get(piece.tag) == piece.text.strip() for piece in pieces if piece.tag in scrambled):
            return record.translation  # 只差標記：留著調整過的樣式
    labels = _labels(record)
    if any(label in text for label in labels.values()):  # 照著畫面打了 {icon}
        return None if tags.pairs else _with_labels(text, labels)
    result = _fill(text, pieces, scrambled)
    if not result:
        return None
    markup = join_markup(result)
    return markup if visible_text(markup).strip() == text else None


def _scrambled(pieces: list[Piece], looks: Mapping[str, dict] | None) -> set[int | None]:
    """遊戲會一直換字的亂碼。還沒有顏色資料時看不出來，先把「aaaa」這種重複同一個字的當成亂碼。"""
    if looks is not None:
        return {piece.tag for piece in pieces if not piece.single and looks.get(_name(piece.tag), {}).get("obfuscated")}
    return {piece.tag for piece in pieces if piece.tag is not None and re.fullmatch(r"\s*(\S)\1+\s*", piece.text)}


def _with_labels(text: str, labels: dict[int, str]) -> str | None:
    """{icon} 換成標記；每一個都要在，而且順序和原文相同。"""
    wanted = list(labels.items())
    if [label for label in _LABEL.findall(text) if label in labels.values()] != [label for _, label in wanted]:
        return None
    pieces, rest = [], text
    for tag, label in wanted:
        before, _, rest = rest.partition(label)
        pieces += [Piece(None, before), Piece(tag, single=True)]
    return join_markup([piece for piece in (*pieces, Piece(None, rest)) if piece.single or piece.text])


def _fill(text: str, pieces: list[Piece], scrambled: set[int | None]) -> list[Piece]:
    """把文字放進原文的各段；放不進去時回傳空清單。"""
    shown = [index for index, piece in enumerate(pieces) if piece.text.strip()]
    # 沒有字母與數字的（「✦」「||」）和遊戲裡的亂碼字是裝飾，不能放譯名的字，要照原樣出現
    fixed = {i for i in shown if pieces[i].tag in scrambled or not _has_words(pieces[i].text)}
    words = [index for index in shown if index not in fixed]
    if not words:
        return []
    places = _find_fixed(text, pieces, [i for i in shown if i in fixed], words)
    if places is None:
        return []
    chunk: list[int] = []
    start = 0
    for index in (*shown, None):
        if index is not None and index not in fixed:
            chunk.append(index)
            continue
        end = len(text) if index is None else places[index][0]
        if chunk:
            sizes = [len("".join(pieces[i].text.split())) for i in chunk]
            found = _divide(text, start, end, sizes)
            if not found:
                return []
            places |= zip(chunk, found)
        elif text[start:end].strip():
            return []  # 兩個裝飾之間多了字
        chunk, start = [], end if index is None else places[index][1]
    return _placed(text, pieces, shown, places)


def _has_words(text: str) -> bool:
    return any(character.isalnum() for character in PLACEHOLDER.sub("", text))


def _find_fixed(text: str, pieces: list[Piece], fixed: list[int], words: list[int]) -> dict[int, tuple[int, int]] | None:
    """裝飾在輸入裡的位置：最後一段字之前的從左邊找，之後的從右邊找。"""
    places, start, end = {}, 0, len(text)
    for index in (i for i in fixed if i < words[-1]):
        if not (match := _loosely(pieces[index].text).search(text, start)):
            return None
        places[index], start = match.span(), match.end()
    for index in reversed([i for i in fixed if i > words[-1]]):
        found = [match for match in _loosely(pieces[index].text).finditer(text, start, end)]
        if not found:
            return None
        places[index] = found[-1].span()
        end = found[-1].start()
    return places


def _loosely(fixed: str) -> re.Pattern:
    """裝飾的寫法：表情符號後面有沒有看不見的變體字元都算。"""
    kept = re.sub("[\ufe00-\ufe0f]", "", fixed).strip() or fixed.strip()
    # 連續的空白合成一個 \s+；各寫一個的話，比對失敗時會試遍所有分法
    words = ("".join(f"{re.escape(c)}[\ufe00-\ufe0f]?" for c in word) for word in kept.split())
    return re.compile(r"\s+".join(words))


def _divide(text: str, start: int, end: int, sizes: list[int]) -> list[tuple[int, int]]:
    """把 text[start:end] 照 sizes 的比例切成幾段，每段都有看得到的字；回傳不含頭尾空白的位置，不夠分時是空的。"""
    atoms = [match for match in _ATOM.finditer(text, start, end)]
    seen = [index for index, atom in enumerate(atoms) if _UNSEEN.sub("", atom[0]).strip()]
    if len(seen) < len(sizes):
        return []
    needed = len(sizes) - 1

    def after_space(cut: int) -> bool:
        return seen[cut] - seen[cut - 1] > 1

    def splits_word(cut: int) -> bool:
        before, after = atoms[seen[cut - 1]][0], atoms[seen[cut]][0]
        return not after_space(cut) and bool(_WORD.search(before[-1]) and _WORD.search(after[-1]))

    cuts = list(range(1, len(seen)))
    spaces = [cut for cut in cuts if after_space(cut)]
    whole = [cut for cut in cuts if not splits_word(cut)]
    # 「[頭目]港灣」不從括號裡面切開，也不讓標點和前面的字分開；位置不夠時才放寬
    letters = [_UNSEEN.sub("", atoms[index][0]) for index in seen]
    neat = [cut for cut in whole if letters[cut] not in _AFTER and letters[cut - 1] not in _BRACKETS]
    inside = _inside_brackets(letters)
    outside = [cut for cut in neat if cut not in inside]
    cuts = next((found for found in (outside, neat, whole) if len(found) >= needed), cuts)
    # 使用者自己用空白分好了；「>> 港灣」的空白只是裝飾，不算
    parts = [letters[begin:stop] for begin, stop in zip([0, *spaces], [*spaces, len(seen)])]
    if len(spaces) == needed and set(spaces) <= set(cuts) and all(_has_words("".join(part)) for part in parts):
        cuts = spaces
    chosen, first, done = [], 0, 0
    for number, size in enumerate(sizes[:-1]):
        done += size
        ideal = len(seen) * done / sum(sizes)
        last = len(cuts) - (needed - 1 - number)  # 後面的每一刀至少要留一個位置
        best = min(range(first, last), key=lambda index: abs(cuts[index] - ideal))
        chosen.append(cuts[best])
        first = best + 1
    # 沒有看得到的字的單位（例如只有格式碼）歸給前面那一段
    result = []
    for begin, stop in zip([0, *chosen], [*chosen, len(seen)]):
        left = 0 if begin == 0 else seen[begin]
        right = len(atoms) if stop == len(seen) else seen[stop]
        part = text[atoms[left].start() : atoms[right - 1].end()]
        at = atoms[left].start() + len(part) - len(part.lstrip())
        result.append((at, at + len(part.strip())))
    return result


def _inside_brackets(letters: list[str]) -> set[int]:
    """會落在成對括號裡面的切點。"""
    inside: set[int] = set()
    opened: list[int] = []
    for index, letter in enumerate(letters):
        if letter in _BRACKETS:
            opened.append(index)
        elif opened and letter == _BRACKETS[letters[opened[-1]]]:
            inside.update(range(opened.pop() + 1, index + 1))
    return inside


def _placed(text: str, pieces: list[Piece], shown: list[int], places: dict[int, tuple[int, int]]) -> list[Piece]:
    """組回各段：中間的空白照輸入的放，頭尾的空白照原文的放。"""
    result = {index: Piece(piece.tag, piece.text, piece.single) for index, piece in enumerate(pieces)}
    for index in shown:
        result[index] = Piece(pieces[index].tag, text[slice(*places[index])])
    unused: list[int] = []
    for left, right in zip(shown, shown[1:]):
        space = text[places[left][1] : places[right][0]]
        blanks = [index for index in range(left + 1, right) if not pieces[index].single]
        for index in blanks:
            result[index] = Piece(pieces[index].tag, "")
        if blanks and space:
            result[blanks[0]] = Piece(pieces[blanks[0]].tag, space)
        elif pieces[left].text[-1].isspace() and not pieces[right].text[0].isspace():
            result[left] = Piece(pieces[left].tag, result[left].text + space)
        else:
            result[right] = Piece(pieces[right].tag, space + result[right].text)
        unused += [index for index in blanks if not result[index].text and pieces[index].tag is not None]
    first, last = pieces[shown[0]].text, pieces[shown[-1]].text
    result[shown[0]] = Piece(result[shown[0]].tag, first[: len(first) - len(first.lstrip())] + result[shown[0]].text)
    result[shown[-1]] = Piece(result[shown[-1]].tag, result[shown[-1]].text + last[len(last.rstrip()) :])
    if any("\n" in pieces[index].text for index in unused):
        return []  # 換行少了，由 guardrail 說明
    # 標記裡不能是空的；沒有用到的空白移到最後面，看不出來
    kept = [piece for piece in result.values() if piece.single or piece.text]
    return [*kept, *(pieces[index] for index in unused)]


def _name(tag: int | None) -> str:
    return BASE if tag is None else str(tag)


def spans(record: Record, text: str | None, styles: Mapping[str, dict] | None) -> list[dict] | None:
    """一段原文或譯文（標記文字）要顯示的顏色：[{text, color, bold…}]。沒有樣式或標記不合格時是 None。"""
    looks = (styles or {}).get(record.uid)
    if not looks or not text or not record.markup:
        return None
    try:
        pieces = split_markup(text, tags_of(record.markup))
    except MarkupError:
        return None
    labels = _labels(record)
    found: list[dict] = []
    for piece in pieces:
        look = looks.get(_name(piece.tag), {})
        shown = labels.get(piece.tag, "") if piece.single else piece.text
        if found and {key: value for key, value in found[-1].items() if key != "text"} == look:
            found[-1]["text"] += shown
        elif shown:
            found.append({"text": shown, **look})
    return found


def _labels(record: Record) -> dict[int, str]:
    """單獨的標記在畫面上顯示的樣子，例如 {icon}；依原文的順序。"""
    labels, at = {}, 0
    for piece in split_markup(record.markup, tags_of(record.markup)):
        if not piece.single:
            at += len(piece.text)
        elif match := _LABEL.match(record.raw_text_joined, at):
            labels[piece.tag], at = match[0], match.end()
    return labels
