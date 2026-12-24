import pytest

from anvill10n.extract import syntax
from anvill10n.textcomp import ComponentError
from anvill10n.translate.guardrail import check, normalize, notices

# （原文, 譯文, 類型）；每條規則各有合格與不合格的例子
GOOD = [
    ("Hello", "你好", "tellraw"),
    ("<1>Mara</1>: Hi <2/>!", "<2/>，<1>瑪拉</1>說嗨！", "tellraw"),
    ("Type \\<1> here", "在此輸入 \\<1>", "tellraw"),
    ("%s gave %s", "%s 給了 %s", "lang"),
    ("%s gave %s", "%2$s 收到 %1$s 的禮物", "lang"),
    ("%1$s and %2$s, %1$s", "%2$s 和 %1$s", "lang"),
    ("%d%% done", "完成 %d%%", "lang"),
    ("Save 50%s", "省下 50%", "tellraw"),  # 不是語言檔，% 沒有特殊意義
    ("§6Gold §lbold", "§l粗體§6金色", "tellraw"),
    ("Hi $(name) @p", "嗨 @p $(name)", "say"),
    ("One\nTwo", "一\n二", "tellraw"),
    ("A\\nB", "甲\\n乙", "tellraw"),
    ("\ue001 Coins", "\ue001 金幣", "lang"),
    ("Press X", "按 X 鍵", "tellraw"),
    ("One\u2028Two", "一\u2028二", "tellraw"),  # 原文就有的特殊字元可以保留
    ("Taiwan 台湾 text", "台湾文字", "tellraw"),  # 原文就有的字不算
    ("Silent Archive\nof Tides", "潮汐寂靜檔案館", "sign"),  # 告示牌可以重新分行
    ("Gate", "通往\n大門", "sign"),
    ("x" * 1000, "字" * 21_845, "book"),
]
BAD = [
    ("Hello", "", "空的"),
    ("Hello", " \n ", "空的"),
    ("<1>Mara</1>: Hi", "瑪拉：嗨", "缺少標記"),
    ("<1>a</1> b", "<1>甲</1> 乙 <1>丙</1>", "重複"),
    ("<1>a</1> <2>b</2>", "<1>甲<2>乙</1></2>", "沒有對應的開頭"),
    ("<1/> a", "<1>甲</1>", "形式與原文不同"),
    ("a", "甲 <1/>", "原文沒有標記"),
    ("%s gave %s", "%s 給了", "參數與原文不同"),
    ("%s gave %s", "%1$s 給了 %1$s", "參數與原文不同"),
    ("%s gave %s", "%1$s 給了 %s", "不能混用"),
    ("%s", "甲 %d", "參數與原文不同"),
    ("100%%", "百分之百", "%% 的數量"),
    ("a", "甲 %s", "參數與原文不同"),
    ("§6Gold", "金色", "少了格式碼 §6"),
    ("Gold", "§6金色", "多出格式碼 §6"),
    ("Hi $(name)", "嗨 $(nme)", "少了變數"),
    ("Hi", "嗨 @a", "多出選擇器 @a"),
    ("One\nTwo", "一 二", "換行數量不同"),
    ("One", "一\n", None),  # 結尾的空白由 normalize 處理
    ("One\nTwo", "一\\n二", "換行"),
    ("One\nTwo", "一\n二\\n", "寫成了文字"),
    ("Hi", "嗨\ufeff", "U+FEFF"),
    ("Hi", "嗨\x07", "U+0007"),
    ("Hi", "嗨\ud83d", "U+D83D"),
    ("Hi", "嗨\ufffd", "U+FFFD"),
    ("Hi", "嗨\ue001", "多出圖示字元"),
    ("\ue001 Hi", "嗨", "少了圖示字元"),
    ("Hi", "字" * 21_846, "太長"),
    ("Hello there", "Hello there", "沒有中文"),
    ("Dragon", "龙", "簡體字：龙"),
]


@pytest.mark.parametrize(("source", "text", "kind"), GOOD)
def test_good_translations_pass(source, text, kind):
    assert check(source, text, kind) == []


@pytest.mark.parametrize(("source", "text", "problem"), BAD)
def test_bad_translations_are_refused(source, text, problem):
    problems = check(source, normalize(source, text) if problem is None else text, "lang")
    if problem is None:
        assert problems == []
    else:
        assert problem in "\n".join(problems)


def test_messages_must_not_swallow_the_next_command():
    """遊戲看到行尾的反斜線，會把下一行接上來。"""
    assert "反斜線" in "".join(check("Hello there", "你好\\", "say"))
    assert "反斜線" in "".join(check("Hello there", "你好\\ ", "say"))
    assert check("Hello there", "你好\\呀", "say") == []
    assert check("Hello there", "你好\\", "tellraw") == []
    with pytest.raises(ComponentError, match="反斜線"):
        syntax.parse(syntax.CHAT, "Hello there", "snbt", None).rebuild(["你好\\"])


def test_signs_have_at_most_four_lines():
    assert check("a", "一\n二\n三\n四", "sign") == []
    assert check("a", "一\n二\n三\n四\n五", "sign") == ["告示牌最多 4 行"]


def test_locked_terms_must_be_used():
    locked = {"Mara": "瑪拉", "Sun Shard": "太陽碎片"}
    assert check("Mara's <1>Sun</1> Shard", "瑪拉的<1>太陽</1>碎片", "tellraw", locked) == []
    assert check("Maraschino", "櫻桃", "tellraw", locked) == []
    assert check("Mara has the Sun Shard", "馬拉有太陽碎片", "tellraw", locked) == ["「Mara」必須譯為「瑪拉」"]


def test_same_name_with_other_style_must_match():
    assert check("<1>Old</1> Key", "<1>舊</1>鑰匙", "item_name", exact="舊鑰匙") == []
    [problem] = check("<1>Old</1> Key", "<1>老</1>鑰匙", "item_name", exact="舊鑰匙")
    assert "舊鑰匙" in problem


@pytest.mark.parametrize(
    ("source", "text", "result"),
    [
        ("[Guard] ", "【守衛】", "【守衛】 "),
        ("  - Blood\n", "- 血 ", "  - 血\n"),
        ("a\nb", "甲\r\n乙\r", "甲\n乙"),
    ],
)
def test_outer_spaces_follow_the_original(source, text, result):
    assert normalize(source, text) == result


# 模組的語言檔：遊戲載入時把 %d、%.2f 換成 %s
MOD_GOOD = [
    ("Turns at %d rpm", "每分鐘 %d 轉"),
    ("Turns at %d rpm", "每分鐘 %s 轉"),
    ("Fuel left: %.2f", "剩餘燃料：%.2f"),
    ("%2$.1f of %1$s", "%1$s 的 %2$.1f"),
    ("%s gave %d", "%2$s 個是 %1$s 給的"),
    ("Speed: %d%%", "速度：%d%%"),
    ("50% chance to drop", "50% 機率掉落"),
    ("50% chance to drop", "50%% 機率掉落"),
    ("100%", "百分之百"),
    ("Total: %,d", "總計：%,d"),
    ("Read $(item)this$(br)$(l:base/intro)page$(/l)", "閱讀$(item)這個$(br)$(l:base/intro)頁面$(/l)"),
    ("Holds {0} of {name}", "裝了 {name} 的 {0}"),
    ("§6Gold §rtext", "§6金色§r文字"),
    ("One\nTwo", "一\n二"),
    ("Mail admin@place", "寄信給管理員"),
]
MOD_BAD = [
    ("Turns at %d rpm", "每分鐘轉", "參數與原文不同"),
    ("%.2f of %s", "%s", "參數與原文不同"),
    ("%1$s and %2$s", "%1$s 和 %1$s", "參數與原文不同"),
    ("Speed: %d%%", "速度：%d", "%% 的數量"),
    ("Speed: %d%%", "速度：%d%", "寫成 %%"),
    ("Half", "50%", "寫成 %%"),
    ("Total: %,d", "總計：%d", "參數"),
    ("Read $(item)this", "閱讀這個", "少了記號 $(item)"),
    ("Holds {0}", "裝了", "少了變數 {0}"),
    ("Holds {0}", "裝了 {1}", "少了變數 {0}"),
    ("§6Gold", "金色", "少了格式碼"),
    ("One\nTwo", "一二", "換行數量不同"),
    ("Gear", "Gear", "沒有中文"),
]


@pytest.mark.parametrize("source, text", MOD_GOOD)
@pytest.mark.parametrize("kind", ["mod_name", "mod_text"])
def test_good_mod_translations_pass(source, text, kind):
    assert check(source, text, kind) == []


@pytest.mark.parametrize("source, text, problem", MOD_BAD)
def test_bad_mod_translations_are_refused(source, text, problem):
    assert any(problem in line for line in check(source, text, "mod_text")), check(source, text, "mod_text")


def test_odd_percent_signs_are_only_mentioned():
    assert any("%" in line for line in notices("50% chance", "50% 機率", "mod_text"))
    assert notices("Speed: %d%%", "速度：%d%%", "mod_text") == []
    assert notices("50% chance", "50% 機率", "lang") == [], "地圖的不受影響"

