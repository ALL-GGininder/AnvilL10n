import re
from dataclasses import dataclass, field

import pytest
from beet import Function
from hypothesis import given, settings
from hypothesis import strategies as st
from mecha import Mecha

from anvill10n.profiles import PROFILES
from anvill10n.textcomp import ComponentError, MarkupError, Message, dumps, json_codec, snbt_codec
from anvill10n.textcomp.model import Raw

CODECS = {"json": json_codec, "snbt": snbt_codec}
VERSIONS = {"legacy": "1.19.3", "component_json": "1.21.4", "component_snbt": "1.21.8"}
FORMATS = {profile.id: profile.text_format for profile in PROFILES if profile.id in VERSIONS}

# ---------------------------------------------------------------- 對照組
#
# 依遊戲 Component 類別的做法另外實作一次展開，不使用 anvill10n 的程式。

CONTENT_KEYS = {
    "text", "translate", "fallback", "with", "keybind", "score", "selector", "separator",
    "nbt", "interpret", "storage", "entity", "block", "source", "type", "extra",
    "sprite", "atlas", "player", "hat", "object",
}  # fmt: skip


@dataclass
class Node:
    content: object
    style: dict
    children: list["Node"] = field(default_factory=list)


def build(value) -> Node:
    if isinstance(value, list):
        node = build(value[0])
        node.children += [build(child) for child in value[1:]]
        return node
    if isinstance(value, dict):
        style = {key: item for key, item in value.items() if key not in CONTENT_KEYS}
        if "text" in value:
            content = build(value["text"]).content
        else:
            content = {key: item for key, item in value.items() if key in CONTENT_KEYS - {"extra"}}
        return Node(content, style, [build(child) for child in value.get("extra", [])])
    if isinstance(value, bool):
        return Node(str(value).lower(), {})
    return Node(value.text if isinstance(value, Raw) else value, {})


def canonical(value) -> str:
    """欄位順序不影響意義，比對前先排序。"""
    if isinstance(value, dict):
        return "{" + ", ".join(f"{key}: {canonical(value[key])}" for key in sorted(value)) + "}"
    if isinstance(value, list):
        return "[" + ", ".join(map(canonical, value)) + "]"
    return repr(value)


def visible(value) -> list[tuple]:
    """玩家看到的內容，拆成最小單位：（字元或非文字內容、生效中的 § 格式碼、樣式、字型能否閱讀）。"""
    found = []

    def visit(node: Node, inherited: dict) -> None:
        style = {**inherited, **node.style}
        # 附屬的元件（滑鼠提示等）也要展開後再比對
        key = canonical({name: expand(name, item) for name, item in style.items()})
        readable = style.get("font") != "quest:icons"
        if isinstance(node.content, str):
            codes = ""
            for part in re.findall(r"§.|.", node.content, re.DOTALL):
                if len(part) == 2:
                    codes += part
                else:
                    found.append((part, codes, key, readable))
        else:
            content = canonical({name: expand(name, item) for name, item in node.content.items()})
            found.append((content, "", key, readable))
        for child in node.children:
            visit(child, style)

    def expand(name: str, item):
        if name in ("hoverEvent", "hover_event"):
            for inner in ("contents", "value", "name"):
                if inner in item and item["action"] != "show_item":
                    nested = item[inner]
                    if item["action"] == "show_entity" and inner == "contents":
                        nested = {**nested, "name": visible(nested["name"])}
                    else:
                        nested = visible(nested)
                    item = {**item, inner: nested}
        elif name == "with":
            return [visible(argument) for argument in item]
        elif name == "separator":
            return visible(item)
        return item

    visit(build(value), {})
    return found


# ---------------------------------------------------------------- 隨機元件

texts = st.lists(
    st.sampled_from(
        ["a", "z", " ", "1", "<", ">", "/", "\\", '"', "'", "\n", "é", "中", "😀", "\ue001", "\U000f0001"]
        + ["<1>", "</1>", "<2/>", "\\<1>", "§l", "§6", "§r", "%s", "{", "}", "[", ",", ":"]
    ),
    max_size=6,
).map("".join)


def components(text_format: str):
    old = text_format == "json"
    flag = st.booleans() if old else st.sampled_from([True, False, Raw("1b"), Raw("0b")])
    scalar = texts | st.sampled_from([Raw("5"), Raw("-1.50"), True]) if old else texts

    def extend(children):
        def event(**fields):
            return st.fixed_dictionaries(fields)

        uuid = st.just("00000000-0000-0000-0000-000000000001")
        entity = {"type" if old else "id": st.just("minecraft:pig"), "id" if old else "uuid": uuid}
        if old:
            hover = (
                event(action=st.just("show_text"), contents=children)
                | event(action=st.just("show_text"), value=children)
                | event(action=st.just("show_entity"), contents=event(**entity, name=children))
                | event(action=st.just("show_item"), contents=event(id=st.just("minecraft:stone")))
            )
            click = event(action=st.just("run_command"), value=st.just("/say z"))
        else:
            hover = (
                event(action=st.just("show_text"), value=children)
                | event(action=st.just("show_entity"), **entity, name=children)
                | event(action=st.just("show_item"), id=st.just("minecraft:stone"), count=st.just(Raw("2")))
            )
            click = event(action=st.just("run_command"), command=st.just("say z"))
        style = {
            "color": st.sampled_from(["red", "#12abef"]),
            "bold": flag,
            "italic": flag,
            "font": st.sampled_from(["minecraft:default", "minecraft:uniform", "quest:icons"]),
            "insertion": st.just("z"),
            "clickEvent" if old else "click_event": click,
            "hoverEvent" if old else "hover_event": hover,
        }
        extra = {"extra": st.lists(children, min_size=1, max_size=3)}
        contents = [
            ({"text": scalar}, {"type": st.just("text")}),
            (
                {"translate": st.just("quest.z")},
                {"fallback": texts, "with": st.lists(children, min_size=1, max_size=2)},
            ),
            ({"keybind": st.just("key.jump")}, {}),
            ({"score": st.just({"name": "@p", "objective": "z"})}, {}),
            ({"selector": st.just("@a")}, {"separator": children}),
            ({"nbt": st.just("z"), "storage": st.just("a:b")}, {"interpret": st.booleans()}),
        ]
        objects = [
            st.fixed_dictionaries(needed, optional={**optional, **style, **extra})
            for needed, optional in contents
        ]
        return st.lists(children, min_size=1, max_size=4) | objects[0] | st.one_of(objects)

    return st.recursive(scalar, extend, max_leaves=12)


@pytest.mark.parametrize("profile", VERSIONS)
def test_rebuilding_keeps_text_style_and_events(profile):
    text_format = FORMATS[profile]

    @settings(max_examples=500, deadline=None)
    @given(components(text_format))
    def check(value):
        message = Message.loads(dumps(value), text_format)
        rebuilt = dumps(message.rebuild([unit.markup for unit in message.units()]))
        assert visible(CODECS[text_format].loads(rebuilt)) == visible(value)

    check()


@pytest.mark.parametrize("profile", VERSIONS)
def test_translating_changes_only_the_text(profile):
    """把可以翻譯的 z 換成「譯」，其餘內容與樣式都不能變。"""
    text_format = FORMATS[profile]

    @settings(max_examples=500, deadline=None)
    @given(components(text_format))
    def check(value):
        message = Message(value, text_format)
        [own, *nested] = [unit.markup for unit in message.units()]
        assert visible(message.rebuild([own.replace("z", "譯"), *nested])) == [
            ("譯" if part == "z" and readable else part, codes, style, readable)
            for part, codes, style, readable in visible(value)
        ]

    check()


@pytest.mark.parametrize("profile", VERSIONS)
def test_rebuilt_components_are_valid_commands(profile):
    text_format = FORMATS[profile]
    mecha = Mecha(version=VERSIONS[profile])

    @settings(max_examples=100, deadline=None)
    @given(components(text_format))
    def check(value):
        message = Message(value, text_format)
        rebuilt = dumps(message.rebuild([unit.markup for unit in message.units()]))
        mecha.parse(Function(f"tellraw @a {rebuilt}"))

    check()


# ---------------------------------------------------------------- 標記文字的樣子


def units(text: str, text_format: str = "snbt") -> list[tuple[str, str]]:
    return [(unit.kind, unit.markup) for unit in Message.loads(text, text_format).units()]


def translated(text: str, *markups: str, text_format: str = "snbt") -> str:
    return dumps(Message.loads(text, text_format).rebuild(markups))


@pytest.mark.parametrize(
    ("component", "markup"),
    [
        ('"Plain"', "Plain"),
        ('{text: "Gold", color: gold}', "Gold"),  # 整則同一個樣式，不需要標記
        ('["", {text: "Mara", color: aqua}, ": The lantern went out."]', "<1>Mara</1>: The lantern went out."),
        ('["", {selector: "@p"}, " has ", {score: {name: "@p", objective: c}}, " coins."]', "<1/> has <2/> coins."),
        ('["a", {text: "b"}, {text: "c", extra: ["d"]}]', "abcd"),  # 樣式相同的相鄰文字合併
        ('[{text: "Red ", color: red}, "also red", {text: " blue", color: blue}]', "Red also red<1> blue</1>"),
        ('{text: "\ue001 Coins \ue002"}', "<1/> Coins <2/>"),
        ('["Go ", {text: "abc", font: "quest:icons"}]', "Go <1/>"),
        ('{text: "Go", font: "minecraft:uniform"}', "Go"),
        ('["Type <1> or \\\\<2/>", {text: "!", bold: true}]', "Type \\<1> or \\\\\\<2/><1>!</1>"),
        ('["<---- Sewers", {text: "\\\\"}, {text: "x", bold: true}]', "<---- Sewers\\\\<1>x</1>"),
        ('["§lBold", " text"]', "<1>§lBold</1> text"),  # § 的效果不能延伸到後面那段
        ('""', ""),
        ('{translate: "a.b"}', "<1/>"),
    ],
)
def test_markup(component, markup):
    assert units(component) == [("", markup)]


def test_only_backslashes_right_before_a_tag_are_doubled():
    message = Message([{"text": "a\\\n"}, {"text": "b\\", "bold": True}], "json")
    [unit] = message.units()
    assert unit.markup == "a\\\n<1>b\\\\</1>"
    assert message.rebuild([unit.markup]) == ["", "a\\\n", {"text": "b\\", "bold": True}]


def test_visible_text_marks_what_cannot_be_translated():
    message = Message.loads('["", {selector: "@p"}, " has \ue001 ", {text: "x", font: "a:b"}]', "snbt")
    assert message.units()[0].text == "{selector} has {icon} {font}"


def test_translation_may_move_and_nest_tags():
    source = '["Give ", {selector: "@p"}, " the ", {text: "red gem", color: red}, "!"]'
    assert units(source) == [("", "Give <1/> the <2>red gem</2>!")]
    assert translated(source, "把<2>紅寶石</2>交給 <1/>！") == (
        '["","把",{"text":"紅寶石","color":"red"},"交給 ",{"selector":"@p"},"！"]'
    )
    assert translated(source, "<2>紅<1/>寶石</2>") == (
        '["",{"text":"紅","color":"red"},{"selector":"@p"},{"text":"寶石","color":"red"}]'
    )


def test_text_outside_tags_uses_the_main_style():
    source = '[{text: "Hi", bold: true}, {text: " there, traveler", color: gray}]'
    assert units(source) == [("", "<1>Hi</1> there, traveler")]
    assert translated(source, "旅人，<1>你好</1>") == (
        '["",{"text":"旅人，","bold":true,"color":"gray"},{"text":"你好","bold":true}]'
    )


@pytest.mark.parametrize(
    "markup",
    [
        "沒有標記",
        "<1>少了一個</1>",
        "<1>a</1><2/><2/>",
        "<1>a</1><2/><3/>",
        "<1>a<2/>",
        "<1>a</2><2/>",
        "a</1><2/>",
        "<1/><2/>",
        "<1>a</1><2>b</2>",
        "<1></1><2/>",
        "<1><2/></1>a",
        "<1>a</1><2/><" + "9" * 5000 + ">",
    ],
)
def test_wrong_tags_are_refused(markup):
    with pytest.raises(MarkupError):
        translated('[{text: "Hello", bold: true}, " dear ", {selector: "@p"}]', markup)


# ---------------------------------------------------------------- 附屬的文字


@pytest.mark.parametrize(
    ("text_format", "component"),
    [
        ("json", '{"text":"Go","hoverEvent":{"action":"show_text","contents":{"text":"Tip","color":"red"}}}'),
        ("json", '{"text":"Go","hoverEvent":{"action":"show_text","value":{"text":"Tip","color":"red"}}}'),
        ("json", '{"text":"Go","hoverEvent":{"action":"show_entity","contents":{"id":"0","name":"Tip"}}}'),
        ("snbt", '{"text":"Go","hover_event":{"action":"show_text","value":{"text":"Tip","color":"red"}}}'),
        ("snbt", '{"text":"Go","hover_event":{"action":"show_entity","uuid":"0","name":"Tip"}}'),
    ],
)
def test_hover_text_is_a_separate_unit(text_format, component):
    assert units(component, text_format) == [("", "Go"), ("hover", "Tip")]
    expected = component.replace("Go", "走").replace("Tip", "提示")
    assert translated(component, "走", "提示", text_format=text_format) == expected


def test_event_names_follow_the_version():
    """舊版欄位在新版沒有作用，裡面的文字玩家看不到。"""
    component = '{"text":"Go","hoverEvent":{"action":"show_text","contents":"Tip"}}'
    assert units(component, "snbt") == [("", "Go")]


def test_translatable_fallback_and_arguments():
    component = '{"translate":"quest.a","fallback":"Hi %s <1>","with":[{"text":"Bob","color":"red"},5]}'
    assert units(component) == [("", "<1/>"), ("fallback", "Hi %s \\<1>"), ("argument", "Bob")]
    assert translated(component, "<1/>", "嗨 %s \\<1>", "鮑伯") == (
        '{"translate":"quest.a","fallback":"嗨 %s <1>","with":[{"text":"鮑伯","color":"red"},5]}'
    )


def test_inherited_hover_text_is_listed_once():
    hover = 'hover_event: {action: show_text, value: "Tip"}'
    component = f'{{text: "One ", {hover}, extra: [{{text: "two", bold: true}}]}}'
    assert units(component) == [("", "One <1>two</1>"), ("hover", "Tip")]
    assert translated(component, "一<1>二</1>", "提示").count('"value":"提示"') == 2


def test_a_translation_equal_to_another_original_is_not_replaced_again():
    def part(text, tip):
        return f'{{text: "{text}", hover_event: {{action: show_text, value: "{tip}"}}}}'

    component = f'["", {part("One", "x")}, {part("Two", "y")}]'
    result = translated(component, "一<1>二</1>", "y", "z")
    assert re.findall('"value":"(.)"', result) == ["y", "z"]


def test_hover_text_inside_hover_text():
    inner = '{text: "Outer tip", hover_event: {action: show_text, value: "Inner tip"}}'
    component = f'{{text: "Go", hover_event: {{action: show_text, value: {inner}}}}}'
    assert units(component) == [("", "Go"), ("hover", "Outer tip"), ("hover", "Inner tip")]
    result = translated(component, "走", "外", "內")
    assert [unit.markup for unit in Message.loads(result, "snbt").units()] == ["走", "外", "內"]


@pytest.mark.parametrize("markups", [[], ["a", "b"]])
def test_wrong_number_of_translations(markups):
    with pytest.raises(ValueError, match="數量"):
        Message("Hi", "json").rebuild(markups)


def test_plain_strings_stay_plain():
    source = "Press \ue001 or <1>"
    message = Message(source, "json", plain=True)
    [unit] = message.units()
    assert unit.markup == "Press \ue001 or \\<1>"
    assert message.rebuild([unit.markup]) == source
    with pytest.raises(ComponentError):
        Message({"text": "x"}, "json", plain=True)


# ---------------------------------------------------------------- 語法


@pytest.mark.parametrize(
    ("text", "value"),
    [
        (r"""'it\'s "ok"'""", 'it\'s "ok"'),
        (r'"\b\s\t\n\f\r\\\"\x41\u00e9\U0001F600\ud83d\ude00\N{Snowman}"', '\b \t\n\f\r\\"Aé😀😀☃'),
        ("{a: gray, 'b c': [x, {}, [],], }", {"a": "gray", "b c": ["x", {}, []]}),
        ("[1b, -2, 0xFF, 1_000L, 1.5f, .5, 1e3, true]",
         [*map(Raw, ("1b", "-2", "0xFF", "1_000L", "1.5f", ".5", "1e3")), True]),
        ("[I; 1, 2]", Raw("[I; 1, 2]")),
        ("{b: bool(1), u: uuid('a, )')}", {"b": Raw("bool(1)"), "u": Raw("uuid('a, )')")}),
    ],
)  # fmt: skip
def test_snbt_syntax(text, value):
    assert snbt_codec.loads(text) == value


@pytest.mark.parametrize(
    "text",
    ["", "{", "[", '"a', "'a\\'", "{a}", "{a:}", "{a:1 b:2}", "[a b]", "a b", "1x", "+", r'"\q"', r'"\x4"',
     r'"\U00110000"', r'"\N{No Such Name}"', "bool(1", "{a:b}}", "[" * 5000],
)  # fmt: skip
def test_bad_snbt_is_an_error(text):
    with pytest.raises(ComponentError):
        snbt_codec.loads(text)


@pytest.mark.parametrize("text", ["", "{", "{'a':1}", "[1,]", "NaN", '"a', "[" * 100_000])
def test_bad_json_is_an_error(text):
    with pytest.raises(ComponentError):
        json_codec.loads(text)


@pytest.mark.parametrize(
    "value",
    [[], {}, {"color": "red"}, {"extra": ["a"]}, None, {"text": None}, {"text": ["a"]}, {"text": "a", "extra": "b"}],
)
@pytest.mark.parametrize("text_format", ["json", "snbt"])
def test_invalid_components_are_an_error(value, text_format):
    with pytest.raises(ComponentError):
        Message(value, text_format)


def test_very_deep_components_are_an_error():
    value = "a"
    for _ in range(5000):
        value = {"text": "", "extra": [value]}
    with pytest.raises(ComponentError):
        Message(value, "json")


def test_values_are_written_back_exactly():
    source = '{"text":"a","shadow_color":[1.50,0.0,1e2,1],"bold":true,"x":null}'
    assert dumps(json_codec.loads(source)) == source
    assert dumps("單獨的代理字元 \ud83d") == '"單獨的代理字元 \\ud83d"'
