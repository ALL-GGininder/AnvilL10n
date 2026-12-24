"""模組的常用詞：很多物品名稱都用到的字，先決定譯法，前後才會一致。

一個整合包有上萬個物品名稱，不能像地圖那樣逐一確認。確認過的常用詞附在之後的批次裡當參考，
不強制：同一個英文在不同的詞裡，中文可能不同。
"""

import re
from collections import Counter, defaultdict
from collections.abc import Collection, Iterable

from anvill10n.translate.glossary import OfficialTerms

FIRST = 300  # 第一次最多幾個
LATER = 50  # 已經決定過之後，一次最多加幾個
LEAST = 5  # 至少在幾個名稱裡出現
LONGEST = 3  # 最多幾個字
COVERED = 0.8  # 短的詞有這麼多都出現在同一個較長的詞裡時，只留長的

_WORD = re.compile(r"[A-Za-z\u00c0-\u024f][A-Za-z\u00c0-\u024f'’\-]*")
_SMALL = set("a an and at by for from in into of on or the to with de la le du".split())


def common_terms(
    names: Iterable[str], official: OfficialTerms | None, known: Collection[str] = (), limit: int = FIRST
) -> list[tuple[str, int, str]]:
    """常用詞、出現在幾個名稱、其中一個例子；最值得先決定的在前。同樣的輸入結果相同。

    known 是已經決定過的詞，不再列出。
    """
    counts: Counter[str] = Counter()
    written: dict[str, Counter[str]] = defaultdict(Counter)
    examples: dict[str, str] = {}
    inside: dict[str, Counter[str]] = defaultdict(Counter)  # 短的詞 → 它所在的長詞 → 次數
    for name in sorted(set(names)):
        words = _WORD.findall(name)
        phrases = {}
        for size in range(1, LONGEST + 1):
            for start in range(len(words) - size + 1):
                part = words[start : start + size]
                if part[0].lower() in _SMALL or part[-1].lower() in _SMALL or len("".join(part)) < 3:
                    continue
                text = " ".join(part)
                phrases[text.lower()] = (text, start, start + size)
        for key, (text, start, end) in phrases.items():
            counts[key] += 1
            written[key][text] += 1
            examples[key] = min(examples.get(key, name), name, key=lambda n: (len(n) <= len(text), len(n), n))
            for other, (_, first, last) in phrases.items():
                if first <= start and end <= last and last - first > end - start:
                    inside[key][other] += 1

    skipped = {word.lower() for word in known}
    often = {key for key, count in counts.items() if count >= LEAST}
    chosen = []
    for key in often - skipped:
        text = max(written[key], key=lambda t: (written[key][t], t))
        if official and official.lookup(text):
            continue
        longer = ((other, count) for other, count in inside[key].items() if other in often and other not in skipped)
        if any(count >= COVERED * counts[key] for _, count in longer):
            continue
        chosen.append((text, counts[key], examples[key]))
    chosen.sort(key=lambda item: (-item[1] * len(item[0]), item[0]))
    return chosen[:limit]
