"""簡體字規則（更新計畫 v3.5 的 4.4）；測試報告列出的案例在 gaps/test_gaps.py。"""

import json

import pytest

from anvill10n.common.game import MinecraftNotFound
from anvill10n.profiles import RELEASES
from anvill10n.translate import glossary, guardrail, hans

# 繁體的正確用字，包括拆開看會像簡體的詞
PROPER = """
咔嗒 哐噹 嘣 噔噔 噼啪 蝰蛇 烏桕 糍粑 酶 胜肽 多胜肽 胜鍵 叱咤風雲 山峰 床鋪 爐灶 秘密 粽子 人群 雇用 發霉
皇后面前 王后來了 太后代為出面 蜂后 后土 后冠 茶几 窗明几淨 老么 么兒 丰采 張三丰 人云亦云 拮据 洒家 高适 夸父 夸克 蜡祭
限制造成的傷害 控制成本 管制品 體制 精采集錦 神采 興高采烈 不准備份 批准 若干事項 天干 干擾 能干預 才干涉 欄干
四面包圍 裡面包含 表面粉刷 前面條件 地面 武松開門 松鼠 小丑女 丑時 漏斗 北斗 山谷物產 峽谷 出征求勝 遠征 余光中
馬拉松開始 馬拉松開跑了 蒼松開枝 路面條紋 正面條件 畫面條紋 平面條碼 背面粉紅色 封面條列 矽谷物產 鹿谷倉庫 十里面積 方圓十里面目全非
第叁章 叁號 筑波 雅筑 夸脫 書云 不知所云 高几 固定制度 特制定辦法 二進制作業 不干你的事 豆干 烏干達 舉手表決 歌后 阿里面前
相關系統 有關系列 公里 里程 鄰里 阿里面對 里斯本 里奧 千里 范恩 朴子 復辟 馥郁 占卜 台灣 后羿
""".split()
SIMPLIFIED = """
体力不足 胜利 龙 听他的 怀念 后面有虫 异界之塔 适合 价位 几滴 洒水 后台 万能 与你 什么 白云 丰富 根据 极限 柜子
皇宫 这里 這里 里面 夜里 干净 饼干 樹干 若不干活 面包 拉面 輕松 松开 戰斗 决斗 稻谷 丑陋 制造 复制 标准 瞄准 准备 采集 开采
关系 由于 终于 其余 多余 范围 规范 特征 防御 开辟 忧郁 簡朴 许愿 吃面包 一碗面條 賣谷物 建筑 糊涂 僵尸 窗帘 内部 脚步 户外 岛屿
""".split()


@pytest.mark.parametrize("text", PROPER)
def test_proper_characters_pass(text):
    assert hans.simplified(text) == []
    assert guardrail.check("Some words", text, "tellraw") == []


@pytest.mark.parametrize("text", SIMPLIFIED)
def test_simplified_characters_are_refused(text):
    [problem] = guardrail.check("Some words", text, "tellraw")
    assert problem.startswith("含有簡體字：")


def test_the_word_decides_each_place_separately():
    assert hans.simplified("胜肽幫助胜利") == ["胜→勝"]
    assert hans.simplified("皇后站在后面") == ["后面"]
    assert guardrail.check("a", "后<1>面</1>", "tellraw") != []  # 標記隔開的也算同一個詞


@pytest.mark.parametrize("text", ["后", "兩只狗", "庄", "看着", "旅游", "挂上", "森林里", "箱子里", "背包里", "城里的人", "三天后", "吃面", "采掘", "采蘑菇", "計划", "划分", "魔王面包"])
def test_uncertain_characters_are_only_mentioned(text):
    assert guardrail.check("Some words", text, "tellraw") == []
    [notice] = guardrail.notices("Some words", text)
    assert "可能是簡體字" in notice


@pytest.mark.parametrize("text", ["皇后", "他只有一個", "一只有兩個", "他用手表示同意", "天干地支", "于先生", "你好", "克里斯", "公里", "天后", "皇天后土", "划船", "精采"])
def test_ordinary_words_are_not_mentioned(text):
    assert guardrail.notices("Some words", text) == []


def test_characters_of_the_original_are_not_counted():
    assert guardrail.check("台湾 text", "台湾文字", "tellraw") == []


def test_the_problem_names_the_right_character():
    assert guardrail.check("Dragon", "龙", "tellraw") == ["含有簡體字：龙→龍"]


def test_official_translations_pass():
    """遊戲的官方台灣譯名約 8,000 句，一句都不能誤擋。"""
    try:
        chinese = next(filter(None, map(_official, reversed(RELEASES))))
    except StopIteration:
        pytest.skip("這台電腦沒有安裝 Minecraft")
    assert len(chinese) > 5000
    assert {text: found for text in chinese if (found := hans.simplified(text) + hans.suspicious(text))} == {}


def _official(release) -> list[str] | None:
    try:
        _, chinese = glossary._language_files(release.name)
    except (OSError, KeyError, ValueError, json.JSONDecodeError, MinecraftNotFound):
        return None
    return list(chinese.values())
