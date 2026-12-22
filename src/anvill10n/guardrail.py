"""譯文的硬性檢查。不合格的譯文不會寫進地圖。"""

import re
from collections import Counter
from collections.abc import Mapping

import mutf8

from anvill10n.glossary import NAME_KINDS, occurs
from anvill10n.textcomp.markup import MarkupError, split_markup, tags_of, visible_text

SIGN_LINES = 4
MAX_STRING_BYTES = 65_535  # NBT 字串的上限（Modified UTF-8）

# 這些類型由遊戲代入參數，% 有特殊意義
FORMAT_KINDS = {"lang", "fallback"}

_FORMAT = re.compile(r"%(?:(\d+)\$)?([A-Za-z%])")
_SECTION = re.compile(r"§.?", re.DOTALL)
_MACRO = re.compile(r"\$\([A-Za-z0-9_]+\)")
_SELECTOR = re.compile(r"@[praesn](?![A-Za-z0-9_])")
_CONTROL = re.compile(r"[\x00-\x08\x0b-\x1f\x7f-\x9f\u2028\u2029\ufeff\ufffd\ud800-\udfff]")
_PRIVATE_USE = re.compile("[\ue000-\uf8ff\U000f0000-\U0010ffff]")
_CHINESE = re.compile(r"[\u3400-\u9fff\uf900-\ufaff]")
_EDGES = re.compile(r"^(\s*)(.*?)(\s*)$", re.DOTALL)


def normalize(source: str, text: str) -> str:
    """統一換行，並讓開頭與結尾的空白和原文相同；這些差異不值得重新翻譯。"""
    text = text.replace("\r\n", "\n").replace("\r", "\n")
    before, _, after = _EDGES.match(source).groups()
    return before + text.strip() + after


def check(
    source: str,
    text: str,
    kind: str,
    locked: Mapping[str, str] | None = None,
    exact: str | None = None,
) -> list[str]:
    """回傳譯文的所有問題，沒有問題就是空清單。

    source 與 text 都是標記文字；locked 是已鎖定的譯名；exact 有值時，去掉標記後必須與它
    完全相同（同一個名稱的不同樣式）。
    """
    if not text.strip():
        return ["譯文是空的"]
    try:
        split_markup(text, tags_of(source))
    except MarkupError as error:
        return [str(error)]
    problems = [
        *_characters(source, text),
        *_placeholders(source, text, kind),
        *_layout(source, text, kind),
        *_language(source, text),
    ]
    original, plain = visible_text(source), visible_text(text)
    for term, target in (locked or {}).items():
        if occurs(term, original) and target not in plain:
            problems.append(f"「{term}」必須譯為「{target}」")
    if exact is not None and plain.strip() != exact.strip():
        problems.append(f"這個名稱在其他地方已譯為「{exact.strip()}」，必須相同")
    return problems


def _characters(source: str, text: str) -> list[str]:
    problems = []
    if added := set(_CONTROL.findall(text)) - set(source):
        problems.append(f"含有不允許的字元 U+{ord(min(added)):04X}")
    if added := set(_PRIVATE_USE.findall(text)) - set(source):
        problems.append(f"多出圖示字元 U+{ord(min(added)):04X}")
    if Counter(_PRIVATE_USE.findall(source)) - Counter(_PRIVATE_USE.findall(text)):
        problems.append("少了圖示字元")
    if len(mutf8.encode_modified_utf8(text)) > MAX_STRING_BYTES:
        problems.append("譯文太長，超過遊戲字串的上限")
    return problems


def _placeholders(source: str, text: str, kind: str) -> list[str]:
    problems = []
    if kind in FORMAT_KINDS:
        problems += format_arguments(source, text)
    for name, pattern in (("格式碼", _SECTION), ("變數", _MACRO), ("選擇器", _SELECTOR)):
        before, after = Counter(pattern.findall(source)), Counter(pattern.findall(text))
        if missing := before - after:
            problems.append(f"少了{name} {' '.join(sorted(missing))}")
        if added := after - before:
            problems.append(f"多出{name} {' '.join(sorted(added))}")
    return problems


def format_arguments(source: str, text: str) -> list[str]:
    """%s 依順序代入；語序改變時要寫成 %1$s，否則參數會放錯位置。"""

    def read(value: str) -> tuple[list[tuple[int, str]], bool, bool, int]:
        arguments, position, numbered, plain, percent = [], 0, False, False, 0
        for index, form in _FORMAT.findall(value):
            if form == "%":
                percent += 1
                continue
            if index:
                numbered = True
                arguments.append((int(index), form))
            else:
                plain = True
                position += 1
                arguments.append((position, form))
        return arguments, numbered, plain, percent

    before, _, _, percent_before = read(source)
    after, numbered, plain, percent_after = read(text)
    problems = []
    if percent_before != percent_after:
        problems.append("%% 的數量與原文不同")
    if numbered and plain:
        problems.append("%s 與 %1$s 不能混用")
    elif set(before) != set(after) or (plain and len(before) != len(after)):
        wanted = " ".join(f"%{index}${form}" for index, form in dict.fromkeys(before)) or "沒有參數"
        problems.append(f"參數與原文不同（原文：{wanted}）；語序改變時請用 %1$s 的寫法")
    return problems


def _layout(source: str, text: str, kind: str) -> list[str]:
    problems = []
    if kind == "picture":
        pass  # 圖片上的文字會重新排版
    elif kind == "sign":
        if text.count("\n") >= SIGN_LINES:
            problems.append(f"告示牌最多 {SIGN_LINES} 行")
    elif source.count("\n") != text.count("\n"):
        problems.append(f"換行數量不同（原文 {source.count(chr(10))} 個，譯文 {text.count(chr(10))} 個）")
    if "\\n" in text and "\\n" not in source:
        problems.append("把換行寫成了文字 \\n")
    if kind in NAME_KINDS and "\t" in text:
        problems.append("名稱不能有定位字元")
    return problems


def _language(source: str, text: str) -> list[str]:
    if not _CHINESE.search(text):
        return ["譯文沒有中文；不需要翻譯時請回傳 SKIP"]
    simplified = sorted({c for c in _CHINESE.findall(text) if c not in source and _is_simplified(c)})
    return [f"疑似簡體字：{''.join(simplified)}"] if simplified else []


def _is_simplified(character: str) -> bool:
    """台灣的 Big5 沒有、但中國的 GB2312 有的字。"""
    return not _encodes(character, "cp950") and _encodes(character, "gb2312")


def _encodes(character: str, encoding: str) -> bool:
    try:
        character.encode(encoding)
    except UnicodeEncodeError:
        return False
    return True
