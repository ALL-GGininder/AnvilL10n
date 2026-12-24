import pytest
from samples import record

from anvill10n.translate.width import check, page_lines, width
from anvill10n.workspace import records


def translated(source: str, translation: str, kind: str, at: str = "") -> records.Record:
    found = record(source, kind, status=records.TRANSLATED, translation=translation)
    found.anchor["at"] = at
    return found


@pytest.mark.parametrize(
    ("text", "pixels"),
    [("", 0), ("Hello", 6 + 6 + 3 + 3 + 6), ("ill", 2 + 3 + 3), ("中文", 18), ("§6中§r文", 18), ("a\nbbb\nc", 18), ("「你…」", 36)],
)
def test_width(text, pixels):
    assert width(text) == pixels


@pytest.mark.parametrize(
    ("source", "translation", "kind", "at", "reason"),
    [
        ("Gate", "通往\n大門", "sign", "oak_sign（1 2 3）", None),
        ("Gate", "一二三四五六七八九十", "sign", "oak_sign（1 2 3）", None),
        ("Gate", "一二三四五六七八九十一", "sign", "oak_sign（1 2 3）", "90 像素"),
        ("Gate", "一二三四五六七", "sign", "oak_hanging_sign（1 2 3）", "60 像素"),
        ("OK", "確定", "lang", "", None),
        ("OK", "按這裡確定並離開", "lang", "", "倍"),
        ("OK", "<1>按這裡</1>確定並離開", "lang", "", "倍"),
        ("OK", "按這裡確定並離開", "tellraw", "", None),  # 聊天訊息會自動換行
        ("Page", "字" * 160, "book", "", None),
        ("Page", "字" * 180, "book", "", "14 行"),
    ],
)
def test_overflow(source, translation, kind, at, reason):
    source = [{"text": "O", "bold": True}, "K"] if "<1>" in translation else source
    found = check(translated(source, translation, kind, at))
    if reason is None:
        assert found is None
    else:
        assert reason in found.reason


def test_untranslated_texts_are_not_checked():
    assert check(record("OK", "lang")) is None


def test_page_lines():
    assert page_lines("字" * 12) == 1
    assert page_lines("字" * 13) == 2
    assert page_lines("a\n\nb") == 3
    assert page_lines("word " * 5) == 2  # 英文不會從單字中間斷開


def test_a_broken_tag_left_by_the_agent_does_not_stop_the_check():
    text = {"text": "", "extra": [{"text": "Harbor", "color": "gold"}, " Bell"]}
    assert check(record(text, "item_name", status=records.GUARD_FAILED, translation="<1>港灣之鐘")) is None
