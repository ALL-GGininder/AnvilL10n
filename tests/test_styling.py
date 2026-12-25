"""把純文字的譯名分配到原文的各種樣式。"""

import re
import time

import pytest
from hypothesis import example, given, settings
from hypothesis import strategies as st
from samples import record

from anvill10n.textcomp import Message
from anvill10n.textcomp.markup import PLACEHOLDER, has_marks, split_markup, tags_of, visible_text
from anvill10n.textcomp.snbt_codec import loads
from anvill10n.translate import guardrail
from anvill10n.translate.styling import restyle, spans
from anvill10n.workspace import records

BELL = [{"text": "Harbor "}, {"text": "Bell", "color": "gold"}]


def named(*parts, **fields):
    return record(["", *parts], "entity_name", **fields)  # 清單的第一項是空的，其他各段才不會繼承它的樣式


def test_the_cut_never_splits_a_unit():
    """格式碼要和後面的字在一起；%s 與英文單字不從中間切開。"""
    name = named(*BELL)
    assert restyle(name, "§a港灣§b之鐘") == "§a港灣<1>§b之鐘</1>"
    assert restyle(name, "%1$s鐘") == "%1$s<1>鐘</1>"
    assert restyle(name, "Old 鐘") == "Old <1>鐘</1>"
    assert restyle(name, "Bell") is not None  # 整個都是英文時只好切開；沒有中文由 guardrail 決定
    assert restyle(name, "鐘") is None
    assert restyle(name, "§a鐘") is None  # 格式碼不是看得到的字
    assert restyle(name, "鐘\u2764\ufe0f") == "鐘<1>\u2764\ufe0f</1>"  # 表情符號是兩個字元
    assert restyle(name, "\u2764\ufe0f") is None
    assert restyle(name, "鐘\U0001f468\u200d\U0001f469") == "鐘<1>\U0001f468\u200d\U0001f469</1>"


@pytest.mark.parametrize(
    "text",
    [
        "", " \n ", "<1>港灣</1>之鐘", "<9>港灣", "\\<2>港灣之鐘", "a<1>b",
        # 沒有寫好的標記：當成文字存檔的話，遊戲裡會看得到
        "<1 港灣之鐘", "< 1>港灣</ 1>之鐘", "港灣＜1＞之鐘＜/1＞", "港灣<1/ 之鐘", "港灣<１>之鐘", "港灣1>之鐘", "港灣/1>之鐘", "港灣</1之鐘",
    ],
)  # fmt: skip
def test_what_is_left_to_the_guardrail(text):
    assert restyle(named(*BELL), text) is None


RED, GOLD = {"color": "red"}, {"color": "gold"}


@pytest.mark.parametrize(
    ("parts", "markup", "typed", "stored"),
    [
        # 空白自成一段：有打空白才放，沒有打時移到最後面，中間不會多出來
        (["Harbor", {"text": " ", **RED}, {"text": "Bell", **GOLD}], "Harbor<1> </1><2>Bell</2>", "港灣 之鐘", "港灣<1> </1><2>之鐘</2>"),
        (["Harbor", {"text": " ", **RED}, {"text": "Bell", **GOLD}], "Harbor<1> </1><2>Bell</2>", "港灣之鐘", "港灣<2>之鐘</2><1> </1>"),
        (["Harbor", {"text": "\n", **RED}, {"text": "Bell", **GOLD}], "Harbor<1>\n</1><2>Bell</2>", "港灣\n之鐘", "港灣<1>\n</1><2>之鐘</2>"),
        (["Harbor", {"text": "\n", **RED}, {"text": "Bell", **GOLD}], "Harbor<1>\n</1><2>Bell</2>", "港灣之鐘", None),
        # 用空白分好的，照空白切
        (["Harbor ", {"text": "Bell", **GOLD}], "Harbor <1>Bell</1>", "老港灣村 鐘", "老港灣村 <1>鐘</1>"),
        # 圖示在中間：不多出空白
        (["Harbor \ue001 Bell"], "Harbor <1/> Bell", "港灣 之鐘", "港灣<1/> 之鐘"),
        # 照著畫面打的說明換成標記；數量或順序不同時不猜
        (["\ue001 Harbor Bell"], "<1/> Harbor Bell", "{icon} 港灣之鐘", "<1/> 港灣之鐘"),
        (["\ue001 Harbor \ue002"], "<1/> Harbor <2/>", "{icon} 港灣 {icon}", "<1/> 港灣 <2/>"),
        (["\ue001 Harbor \ue002"], "<1/> Harbor <2/>", "{icon} 港灣", None),
        (["\ue001 Harbor ", {"text": "Bell", **GOLD}], "<1/> Harbor <2>Bell</2>", "{icon} 港灣之鐘", None),
        # 成對的括號與標點不切開
        ([{"text": "[Boss]", **RED}, " Harbor Bell"], "<1>[Boss]</1> Harbor Bell", "[頭目]港灣之鐘", "<1>[頭目]</1>港灣之鐘"),
        ([{"text": "[Boss]", **RED}, " Harbor Bell"], "<1>[Boss]</1> Harbor Bell", "【首領】 港灣 之鐘", "<1>【首領】</1> 港灣 之鐘"),
        ([{"text": "[Boss]", **RED}, " Harbor ", {"text": "Bell", **GOLD}], "<1>[Boss]</1> Harbor <2>Bell</2>", "[首領] 港灣之鐘", "<1>[首領]</1> 港灣<2>之鐘</2>"),
        (["Harbor ", {"text": "(Old)", **RED}], "Harbor <1>(Old)</1>", "港灣(舊)", "港灣<1>(舊)</1>"),
        (["(Harbor ", {"text": "Bell)", **RED}], "(Harbor <1>Bell)</1>", "(港灣之鐘)", "(港灣<1>之鐘)</1>"),
        # 格式碼的數字不是標記的編號
        (["\u00a76>> Harbor ", {"text": "Bell", **GOLD}], "\u00a76>> Harbor <1>Bell</1>", "\u00a76>> 港灣之鐘", "\u00a76>> 港灣<1>之鐘</1>"),
        # 裝飾用的符號：有照著打才放，不能拿來放譯名的字
        ([{"text": "||", **RED}, " Harbor ", {"text": "||", **GOLD}], "<1>||</1> Harbor <2>||</2>", "|| 港灣 ||", "<1>||</1> 港灣 <2>||</2>"),
        ([{"text": "||", **RED}, " Harbor ", {"text": "||", **GOLD}], "<1>||</1> Harbor <2>||</2>", "港灣", None),
        ([{"text": "||", **RED}, " Harbor ", {"text": "||", **GOLD}], "<1>||</1> Harbor <2>||</2>", "老||港灣||", None),
        (["Potion ", {"text": "\u2764", **RED}], "Potion <1>\u2764</1>", "藥水\u2764\ufe0f", "藥水<1>\u2764\ufe0f</1>"),
        (["Old ", {"text": "Harbor", **RED}, " - ", {"text": "Bell", **GOLD}], "Old <1>Harbor</1> - <2>Bell</2>", "老港灣 - 鐘", "老<1>港灣</1> - <2>鐘</2>"),
    ],
)  # fmt: skip
def test_the_name_is_stored_exactly_as_typed(parts, markup, typed, stored):
    name = named(*parts)
    assert name.markup == markup
    assert restyle(name, typed) == stored


def test_scrambled_letters_are_decoration():
    """遊戲裡的亂碼字一直在變；把譯名放進去就讀不到了。"""
    name = named({"text": "aa", "obfuscated": True}, " Harbor ", {"text": "bb", "obfuscated": True})
    [unit] = Message(["", {"text": "aa", "obfuscated": True}, " Harbor ", {"text": "bb", "obfuscated": True}], "snbt").units()
    styles = {name.uid: unit.looks}
    assert unit.looks == {"1": {"obfuscated": True}, "2": {"obfuscated": True}}
    assert restyle(name, "老港灣", styles) is None
    assert restyle(name, "aa 老港灣 bb", styles) == "<1>aa</1> 老港灣 <2>bb</2>"


def test_scrambled_letters_without_color_data():
    """舊版建立的工作區看不出哪些是亂碼字：像亂碼的不放譯名；補上顏色之後，放錯的也不沿用。"""
    parts = [{"text": "aaaa", "obfuscated": True}, " Harbor Bell ", {"text": "bbbb", "obfuscated": True}]
    name = named(*parts)
    assert restyle(name, "老港灣之鐘") is None
    assert restyle(name, "aaaa 老港灣之鐘 bbbb") == "<1>aaaa</1> 老港灣之鐘 <2>bbbb</2>"
    [unit] = Message(["", *parts], "snbt").units()
    name.status, name.translation = records.TRANSLATED, "<1>老</1>港灣之<2>鐘</2>"
    assert restyle(name, "老港灣之鐘", {name.uid: unit.looks}) is None


def test_long_blanks_do_not_hang():
    """連續空白很多、結尾又對不上時，也要馬上有答案。"""
    name = named("Harbor of the Morning", {"text": "|" + " " * 14 + "|", "color": "red"}, "Bell")
    started = time.perf_counter()
    assert restyle(name, "港灣|" + " " * 40 + "！鐘") is None
    assert time.perf_counter() - started < 1
    assert restyle(name, "港灣| |鐘") == "港灣<1>| |</1>鐘"  # 空白的數量不必相同


def test_translation_keys_and_arguments_inherit_colors():
    """名稱直接寫成翻譯鍵，或放在參數裡時，遊戲會套用外層的顏色。"""
    argument = [{"text": "Bell"}, {"text": "x", "bold": True}, {"text": "y", "color": "red", "italic": False}]
    units = Message({"translate": "Boss Key", "color": "gold", "italic": True, "with": [argument]}, "snbt").units()
    looks = {unit.kind: (unit.markup, unit.looks) for unit in units}
    gold = {"color": "gold", "italic": True}
    assert looks["translate_key"] == ("Boss Key", {"base": gold})
    assert looks["argument"] == ("Bell<1>x</1><2>y</2>", {"base": gold, "1": {**gold, "bold": True}, "2": {"color": "red"}})
    hover = {"text": "A", "color": "gold", "hover_event": {"action": "show_text", "value": "Tip"}}
    assert [unit.looks for unit in Message(hover, "snbt").units()] == [{"base": {"color": "gold"}}, {}]  # 滑鼠提示不繼承


def test_only_names_with_styles_are_changed():
    assert restyle(record("Harbor Bell", "entity_name"), "港灣之鐘") is None
    assert restyle(record(BELL, "tellraw"), "港灣之鐘") is None


def test_colors_of_the_preview():
    name = named("\ue001 Bell ", {"text": "II", "color": "red"})
    styles = {name.uid: {"1": {"color": "white"}, "2": {"color": "red"}, "base": {"color": "gold"}}}
    markup = name.markup
    assert markup == "<1/> Bell <2>II</2>"
    gold, red = {"text": " Bell ", "color": "gold"}, {"text": "II", "color": "red"}
    assert spans(name, markup, styles) == [{"text": "{icon}", "color": "white"}, gold, red]
    assert spans(name, "<2>二</2>之鐘<1/>", styles)[-1] == {"text": "{icon}", "color": "white"}  # 順序由譯文決定
    assert spans(name, "<9>鐘</9>", styles) is spans(name, markup, {}) is spans(name, markup, None) is spans(name, None, styles) is None


def test_every_way_to_write_bold():
    """NBT 裡的真假值是數字；0b 是關掉。"""
    text = '["A ",{text:"Bell",bold:1b,italic:true,underlined:0b,strikethrough:false,color:gold},{text:"!!",bold:0b}]'
    [unit] = Message(loads(text), "snbt").units()
    assert (unit.markup, unit.looks) == ("<1>A </1>Bell<2>!!</2>", {"base": {"color": "gold", "bold": True, "italic": True}})


TEXT = st.text(st.sampled_from("港灣之鐘老鑰匙ab1 　§\\</>%s|✦❤\ufe0f\n"), max_size=14)
PART = st.one_of(
    st.builds(lambda text, color: {"text": text, "color": color}, TEXT, st.sampled_from(["red", "gold", "aqua"])),
    TEXT.map(lambda text: {"text": text}),
    st.just({"text": "\ue001"}),
)


@settings(max_examples=3000, deadline=None)
@example([{"text": "111", "color": "red"}, {"text": "%%s", "color": "gold"}], "11")
@given(st.lists(PART, min_size=1, max_size=5), TEXT)
def test_the_text_never_changes(parts, text):
    """不論原文和輸入是什麼：除了頭尾的空白，存進去的和打的完全相同；標記合格，再分配一次結果也相同。"""
    try:
        name = named(*parts)
    except ValueError:  # 沒有文字
        return
    if (markup := restyle(name, text)) is None:
        return
    assert visible_text(markup).strip() == text.strip() and not has_marks(text)
    tags = tags_of(name.markup)
    pieces = split_markup(markup, tags)  # 標記不合格時會丟出 MarkupError
    originals = {piece.tag: piece for piece in split_markup(name.markup, tags) if piece.tag is not None}
    for piece in (piece for piece in pieces if piece.tag is not None and not piece.single):
        old = originals[piece.tag].text
        assert bool(piece.text.strip()) == bool(old.strip())
        # 裝飾照原樣。「%%s」是一個百分號加上字母 s，不是要填入的地方，所以不算裝飾
        if old.strip() and not any(c.isalnum() for c in re.sub(f"§.|{PLACEHOLDER.pattern}", "", old)):
            assert "".join(piece.text.split()).replace("\ufe0f", "") == "".join(old.split()).replace("\ufe0f", "")
    assert not any("標記" in problem for problem in guardrail.check(name.markup, markup, name.kind))
    name.status, name.translation = records.TRANSLATED, markup
    assert restyle(name, text) == markup
