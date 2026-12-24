"""模組的常用詞：怎麼挑（計畫 P4-U5 的 4.4、7.3）。"""

import random

from build_mods import WORDS

from anvill10n.translate.glossary import OfficialTerms
from anvill10n.translate.terms import FIRST, common_terms

OFFICIAL = OfficialTerms({"Copper": ["銅"], "Iron Rod": ["鐵棒"]}, "test")


def terms(names, official=None, **more):
    return {source: count for source, count, _ in common_terms(names, official, **more)}


def test_picks_words_that_many_names_share():
    names = [f"{first} Gear" for first in WORDS[0]] + ["Lonely Thing", "Gear of the Deep"]
    assert terms(names) == {"Gear": len(WORDS[0]) + 1}
    [(source, count, example)] = common_terms(names, None)
    assert (source, count) == ("Gear", 13) and "Gear" in example and example != "Gear"


def test_a_word_that_only_appears_inside_a_longer_one_is_left_out():
    names = [f"Zero Point {word}" for word in WORDS[1]]
    assert set(terms(names)) == {"Zero Point"}
    # 其他地方也常用時，兩個都列。
    assert set(terms(names + [f"{word} Point" for word in WORDS[0]])) == {"Zero Point", "Point"}


def test_official_and_decided_terms_are_not_listed_again():
    names = [f"Copper {word}" for word in WORDS[1]] + [f"{word} Casing" for word in WORDS[0]]
    assert set(terms(names, OFFICIAL)) == {"Casing"}
    assert set(terms(names, OFFICIAL, known={"casing"})) == set()


def test_small_words_and_rare_words_do_not_count():
    names = [f"Bag of {word}" for word in WORDS[0]] + [f"The {word}" for word in WORDS[1]] + ["Rare One"] * 9
    assert set(terms(names)) == {"Bag"}  # 相同的名稱只算一個


def test_the_same_names_give_the_same_terms_and_there_is_a_limit():
    names = [f"{a} {b} {c}" for a in WORDS[0] for b in WORDS[1] for c in ("One", "Two", "Three", "Four", "Five", "Six")]
    first = common_terms(names, None)
    random.Random(7).shuffle(names)
    assert common_terms(names, None) == first
    big = [f"Word{chr(65 + n // 26)}{chr(97 + n % 26)} {kind}" for n in range(400) for kind in ("Gear", "Rod", "Lamp", "Coil", "Lens")]
    assert len(common_terms(big, None)) == FIRST
    assert len(common_terms(big, None, limit=50)) == 50
