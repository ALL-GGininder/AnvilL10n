"""譯文的硬性檢查。不合格的譯文不會寫進地圖。"""

import re
from collections import Counter
from collections.abc import Mapping

import mutf8

from anvill10n.textcomp.markup import MarkupError, split_markup, tags_of, visible_text
from anvill10n.translate import hans
from anvill10n.translate.glossary import mentioned
from anvill10n.workspace.records import MOD_KINDS, NAME_KINDS

SIGN_LINES = 4
MAX_STRING_BYTES = 65_535  # NBT 字串的上限（Modified UTF-8）

# 這些類型由遊戲代入參數，% 有特殊意義
FORMAT_KINDS = {"lang", "fallback", "translate_key"}

_FORMAT = re.compile(r"%(?:(\d+)\$)?([A-Za-z%])")
_SECTION = re.compile(r"§.?", re.DOTALL)
_MACRO = re.compile(r"\$\([A-Za-z0-9_]+\)")
_SELECTOR = re.compile(r"@[praesn](?![A-Za-z0-9_])")
# 模組的語言檔（只用在 MOD_KINDS）。遊戲載入時會把 %d、%.2f 換成 %s，其他的寫法留給模組自己處理
_LOADED = re.compile(r"%(\d+\$)?[\d.]*[df]")
_ARGUMENT = re.compile(r"%(?:(\d+)\$)?s|%%")
_OTHER = re.compile(r"%(?:\d+\$)?[-#+,(0]*\d*(?:\.\d+)?[bBhHcCdoxXeEfgGaAsS](?![A-Za-z])")
_BOOK = re.compile(r"\$\([^()\n]*\)")
_BRACES = re.compile(r"\{[A-Za-z0-9_.]*\}")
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
    *,
    keep_simplified: bool = False,
) -> list[str]:
    """回傳譯文的所有問題，沒有問題就是空清單。

    source 與 text 都是標記文字；locked 是已鎖定的譯名；exact 有值時，去掉標記後必須與它
    完全相同（同一個名稱的不同樣式）。keep_simplified 是人確認過，要保留像簡體字的寫法。
    """
    if not text.strip():
        return ["譯文是空的"]
    try:
        split_markup(text, tags_of(source))
    except MarkupError as error:
        return [str(error)]
    original, plain = visible_text(source), visible_text(text)
    terms = mentioned(locked or {}, original)
    problems = [
        *_characters(source, text),
        *_placeholders(source, text, kind),
        *_layout(source, text, kind),
    ]
    if not _CHINESE.search(text):
        problems.append("譯文沒有中文；不需要翻譯時請回傳 SKIP")
    elif not keep_simplified:
        problems += _simplified(source, plain, [*(locked[term] for term in terms), *([exact.strip()] if exact else [])])
    for term in terms:
        if locked[term] not in plain:
            problems.append(f"「{term}」必須譯為「{locked[term]}」")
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
    patterns = (("格式碼", _SECTION), ("變數", _MACRO), ("選擇器", _SELECTOR))
    if kind in FORMAT_KINDS:
        problems += format_arguments(source, text)
    elif kind in MOD_KINDS:
        problems += mod_arguments(source, text)
        patterns = (("格式碼", _SECTION), ("記號", _BOOK), ("變數", _BRACES))
    for name, pattern in patterns:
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


def _loaded(value: str) -> tuple[str, list[str], str]:
    """遊戲載入之後的樣子：換過的文字、遊戲不換而要照抄的參數，以及拿掉所有參數之後剩下的文字。"""
    shown = _LOADED.sub(lambda match: f"%{match[1] or ''}s", value)
    rest = _ARGUMENT.sub(" ", shown)
    return shown, _OTHER.findall(rest), _OTHER.sub(" ", rest)


def is_template(value: str) -> bool:
    """遊戲會代入參數。有一個 % 不是參數（例如「50% chance」）時，遊戲整句照原樣顯示。"""
    return "%" not in _loaded(value)[2]


def mod_arguments(source: str, text: str) -> list[str]:
    """模組語言檔的參數。%d 和 %s 在遊戲裡相同，所以可以互換。"""
    if not is_template(source):
        return []  # 原文就不是合法的寫法，只提醒，見 notices
    before, others, _ = _loaded(source)
    after, added, rest = _loaded(text)
    if "%" in rest:
        return ["有一個 % 不是參數，遊戲會整句顯示錯誤；要顯示百分號請寫成 %%"]
    problems = format_arguments(before, after)
    if Counter(others) != Counter(added):
        problems.append(f"參數要照抄：{' '.join(sorted(set(others) | set(added)))}")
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
    if kind == "say" and _continues(text) and not _continues(source):
        problems.append("結尾不能是反斜線，否則遊戲會把下一行指令接進這段訊息")
    if kind in NAME_KINDS and "\t" in text:
        problems.append("名稱不能有定位字元")
    return problems


def _continues(line: str) -> bool:
    """遊戲會去掉行尾的空白，再看最後一個字是不是反斜線。"""
    return line.rstrip().endswith("\\")


SIMPLIFIED = "含有簡體字："


def _simplified(source: str, shown: str, decided: list[str]) -> list[str]:
    """譯文裡的簡體字；已經決定的譯名（decided）一定要照用，所以不再檢查。"""
    for target in decided:
        shown = shown.replace(target, " ")
    found = _added(source, hans.simplified(shown))
    return [SIMPLIFIED + "、".join(found)] if found else []


def notices(source: str, text: str, kind: str = "") -> list[str]:
    """不影響合格與否的提醒，請人看一下。合格的譯文還有簡體字，代表是人決定保留的。"""
    odd = kind in MOD_KINDS and "%" in source and not is_template(visible_text(source))
    shown = visible_text(text)
    kept, found = _added(source, hans.simplified(shown)), _added(source, hans.suspicious(shown))
    return [
        *([f"{SIMPLIFIED}{'、'.join(kept)}，由人決定保留"] if kept else []),
        *([f"可能是簡體字：{'、'.join(found)}，請確認"] if found else []),
        *(["原文的 % 不是遊戲認得的寫法，會照原樣顯示；沒有檢查參數"] if odd else []),
    ]


def _added(source: str, found: list[str]) -> list[str]:
    """原文就有的不算。"""
    return [item for item in found if item.partition("→")[0] not in source]
