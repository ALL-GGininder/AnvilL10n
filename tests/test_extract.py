import json
import zipfile
from pathlib import Path

import pytest
from build_maps import IDS, build, expected, zip_folder
from helpers import edit_zip
from hypothesis import given, settings
from hypothesis import strategies as st
from mecha import Mecha

from anvill10n.cli import main
from anvill10n.common.errors import WorkspaceError
from anvill10n.extract import extract, jsonfile, mcfunction, syntax
from anvill10n.extract.fragments import skip_reason
from anvill10n.profiles import RELEASES, release_for
from anvill10n.textcomp import ComponentError, json_codec
from anvill10n.workspace import export, map_files, read_original, records, scan

NEW, OLD = release_for(4440), release_for(3218)  # 1.21.8、1.19.3


def workspace_of(map_id: str, tmp_path: Path) -> Path:
    return scan(build(map_id, tmp_path / "source"), tmp_path / "workspaces", "demo").path


@pytest.fixture
def world(tmp_path):
    return build("snbt_1_21_8", tmp_path / "source")


@pytest.fixture
def run(world, tmp_path):
    """匯入並抽取修改過的測試地圖。"""

    def scan_and_extract():
        path = scan(world, tmp_path / "workspaces", "demo").path
        return extract(path)

    return scan_and_extract


def summary(record: records.Record) -> dict:
    fields = {
        "file": record.file,
        "line": record.line or None,
        "at": record.anchor.get("at"),
        "kind": record.kind,
        "key": record.anchor.get("key"),
        "text": record.raw_text_joined,
        "status": record.status,
        "reason": record.reason,
        "risk": record.risk if record.risk != "SAFE" else None,
    }
    return {key: value for key, value in fields.items() if value is not None}


def of_file(result, name: str) -> list[tuple]:
    return [(r.line, r.kind, r.status, r.raw_text_joined) for r in result.records if r.file.endswith(name)]


# ---------------------------------------------------------------- 與手寫清單比對


@pytest.mark.parametrize("map_id", IDS)
def test_matches_the_expected_list(map_id, tmp_path):
    result = extract(workspace_of(map_id, tmp_path))
    wanted = [{key: value for key, value in record.items() if key != "since"} for record in expected(map_id)]

    def order(record):
        return json.dumps(record, sort_keys=True)

    assert sorted(map(summary, result.records), key=order) == sorted(wanted, key=order)


@pytest.mark.parametrize("map_id", IDS)
def test_output_is_reproducible(map_id, tmp_path):
    path = workspace_of(map_id, tmp_path)
    extract(path)
    first = (path / records.STRINGS).read_bytes()
    extract(path)
    assert (path / records.STRINGS).read_bytes() == first


@pytest.mark.parametrize("map_id", IDS)
def test_spans_point_at_the_original_text(map_id, tmp_path):
    """依紀錄的位置切出原文，重新解析後要得到相同的單位。"""
    path = workspace_of(map_id, tmp_path)
    files = map_files(path)
    for record in extract(path).records:
        if not record.syntax or record.span is None:
            continue
        text = read_original(path, files[record.file]).decode()[slice(*record.span)]
        text = text.replace("\\\n    ", "")  # 續行
        unit = syntax.parse(record.syntax, text, _text_format(record)).units()[record.anchor["unit"]]
        assert (unit.markup, unit.text) == (record.markup, record.raw_text_joined)


def _text_format(record) -> str:
    return "json" if record.profile in ("legacy", "component_json") else "snbt"


# ---------------------------------------------------------------- 指令


def test_every_text_command_is_known():
    """mecha 認得的指令中，凡是帶有文字的都要列在抽取清單裡。"""
    ignored = {"datapack:create:id:description"}  # 建立資料包的說明，遊戲中看不到
    for release in (RELEASES[0], release_for(3700), release_for(4189), NEW, release_for(5023)):
        mecha = Mecha(version=release.name)
        for identifier, prototype in mecha.spec.prototypes.items():
            parsers = [
                str(mecha.spec.tree.get(prototype.get_argument(index).scope).parser)
                for index in range(len(prototype.arguments))
            ]
            if "minecraft:component" in parsers:
                assert identifier in mcfunction.COMPONENTS or identifier in ignored
                assert parsers[-1] == "minecraft:component"
            if "minecraft:message" in parsers:
                assert identifier in mcfunction.MESSAGES
                assert parsers[-1] == "minecraft:message"


@pytest.mark.parametrize(
    ("command", "found"),
    [
        ("say Hi @a[name=\"x]\",limit=1] and @p!", [("say", 'Hi @a[name="x]",limit=1] and @p!')]),
        ("msg @a Hello there", [("say", "Hello there")]),
        ("kick @a Too slow", [("say", "Too slow")]),
        ('scoreboard players display name @a coins "Rich"', [("objective", '"Rich"')]),
        ('scoreboard objectives modify coins displayname {text:"C"}', [("objective", '{text:"C"}')]),
        ('team modify a suffix " [VIP]"', [("team", '" [VIP]"')]),
        ('execute as @a run execute at @s run title @s actionbar "Go"', [("actionbar", '"Go"')]),
        ("title @a times 1 2 3", []),
        ('data modify storage a:b text set value "hidden"', []),
        ('data modify storage a:b text set value "Hidden"', [("storage_string", '"Hidden"')]),  # 可能是名字，只列出來
        ("scoreboard players set @s coins 1", []),
    ],
)
def test_fragments(command, found):
    fragments = mcfunction.CommandParser(NEW).fragments(command)
    assert [(f.kind, command[f.start : f.end]) for f in fragments] == found


@pytest.mark.parametrize("command", ["nonsense", '/say hi', 'tellraw @a {"text":"a"', "say", 'tellraw @a "\\x41"'])
def test_invalid_commands_have_no_fragments(command):
    assert mcfunction.CommandParser(NEW).fragments(command) is None


def split(source: str, release=NEW) -> list[tuple[int, str]]:
    return [(line.number, line.text) for line in mcfunction.lines(source, release)]


def test_lines_follow_the_rules_of_the_game():
    source = "\ufeff# note\r\n\r\n  say a  \rsay b \\\n   c \\  \n\td\n# x \\\nsay hidden\nsay \u2028e\x0bf\nsay g"
    assert split(source) == [(3, "say a"), (4, "say b c d"), (9, "say \u2028e\x0bf"), (10, "say g")]
    # 1.20.2 以前沒有續行
    assert split("say b \\\n  c", OLD) == [(1, "say b \\"), (2, "c")]


def test_spans_across_continued_lines():
    source = 'say first\n  tellraw @a {"text":"one \\\n\t two"} \nsay last'
    [_, line, _] = mcfunction.lines(source, NEW)
    [fragment] = mcfunction.CommandParser(NEW).fragments(line.text)
    start, end = line.source_span(fragment.start, fragment.end)
    assert source[start:end] == '{"text":"one \\\n\t two"}'


@pytest.mark.parametrize(
    ("text", "found"),
    [
        ('$tellraw @s {"text":"Hi $(name)"}', "Hi $(name)"),
        ("$tellraw @s [{text:'It\\'s ',color:red},{\"text\":\"$(x)\"}]", "It's $(x)"),
        ('$title @a title "Level $(n)"', "Level $(n)"),
        ("$say Hello $(name)", "Hello $(name)"),
        ("$give @s stone[custom_name={text:\"Key $(n)\"}]", "Key $(n)"),
        ("$give @s stone[custom_name='Key']", "Key"),
        ("$scoreboard players set @s coins $(amount)", ""),
        ("$function $(name)", ""),
    ],
)
def test_loose_text_of_macros(text, found):
    assert mcfunction.loose_text(text) == found


# ---------------------------------------------------------------- say 等聊天訊息


def test_chat_messages_keep_selectors():
    source = 'Welcome @a[nbt={Tags:["x]"]},limit=1], see @p and me@home.com or @x'
    chat = syntax.parse(syntax.CHAT, source, "snbt")
    [unit] = chat.units()
    assert unit.markup == "Welcome <1/>, see <2/> and me@home.com or @x"
    assert chat.rebuild([unit.markup]) == source
    assert chat.rebuild(["<2/> 歡迎 <1/>"]) == '@p 歡迎 @a[nbt={Tags:["x]"]},limit=1]'


@pytest.mark.parametrize("markup", ["歡迎 <1/>\n換行", "歡迎 <1/> 與 @e"])
def test_chat_translations_cannot_break_the_command(markup):
    with pytest.raises(ComponentError):
        syntax.parse(syntax.CHAT, "Welcome @a", "snbt").rebuild([markup])


# ---------------------------------------------------------------- 語言檔與 pack.mcmeta


META = b'{"pack":{"pack_format":64,"description":"Pack"}}'


def test_keys_already_translated_are_skipped(world, run):
    edit_zip(world / "resources.zip", {
        "pack.mcmeta": META,
        "assets/quest/lang/en_us.json": b'{"a": "One", "b": "Two"}',
        "assets/quest/lang/zh_tw.json": '{"a": "一"}'.encode(),
        "assets/other/lang/en_us.json": b'{"a": "Three"}',
        "assets/quest/lang/de_de.json": b'{"a": "Eins"}',
    })  # fmt: skip
    found = [(r.raw_text_joined, r.status, r.reason) for r in run().records if r.source_type == "lang"]
    assert found == [("Three", "pending", None), ("One", "skip", "has_zh_tw"), ("Two", "pending", None)]


def test_odd_language_files(world, run):
    edit_zip(world / "resources.zip", {
        "pack.mcmeta": META,
        "assets/a/lang/en_us.json": b'\xef\xbb\xbf{\r\n"x": "With BOM",\r\n"n": 5, "x": "Last \\u0077ins"\r\n}',
        "assets/b/lang/en_us.json": b'{\n"x": "a"\n"y": "b"}',
        "assets/c/lang/en_us.json": b'{"x": "\xff"}',
        "assets/d/lang/en_us.json": b"[]",
    })  # fmt: skip
    found = [(r.file[21:22], r.line, r.status, r.reason, r.raw_text_joined) for r in run().records
             if r.source_type == "lang"]  # fmt: skip
    assert found == [
        ("a", 3, "pending", None, "Last wins"),
        ("b", 3, "unparsed", "syntax_error", ""),
        ("c", 1, "unparsed", "not_utf8", ""),
    ]


@pytest.mark.parametrize(
    ("meta", "found"),
    [
        (b'{"pack":{"pack_format":81}}', []),
        (b'{"pack":{"pack_format":81,"description":""}}', []),
        (b'{"pack":{"description":["",{"text":"A","color":"red"}," pack"]}}', [("pending", "A pack")]),
        (b'{"pack":{"description":{"color":"red"}}}', [("unparsed", '{"color":"red"}')]),
        (b'{"pack":', [("unparsed", "")]),
    ],
)
def test_pack_descriptions(meta, found, world, run):
    (world / "datapacks/extras/pack.mcmeta").write_bytes(meta)
    result = run()
    assert [(s, t) for _, _, s, t in of_file(result, "extras/pack.mcmeta")] == found


# ---------------------------------------------------------------- 有作用的檔案


def test_only_files_used_by_this_version(world, run):
    pack = world / "datapacks/extras"
    files = {
        "pack.mcmeta": json.dumps({
            "pack": {"pack_format": 48, "description": "Many versions"},
            "overlays": {"entries": [
                {"directory": "old", "formats": [15, 41]},
                {"directory": "both", "formats": {"min_inclusive": 60, "max_inclusive": 90}},
                {"directory": "top", "min_format": 81, "max_format": [81, 0]},
                {"directory": "next", "min_format": [81, 1], "max_format": 99},
                {"directory": "bad", "formats": "x"},
            ]},
        }),
        "data/a/functions/plural.mcfunction": "say plural",
        "data/a/function/base.mcfunction": "say base",
        "data/a/function/both.mcfunction": "say shadowed",
        "old/data/a/function/old.mcfunction": "say old",
        "both/data/a/function/both.mcfunction": "say both shadowed",
        "both/data/a/function/extra.mcfunction": "say extra",
        "top/data/a/function/both.mcfunction": "say top",
        "next/data/a/function/next.mcfunction": "say next",
        "bad/data/a/function/bad.mcfunction": "say bad",
    }  # fmt: skip
    for name, text in files.items():
        (pack / name).parent.mkdir(parents=True, exist_ok=True)
        (pack / name).write_text(text)
    (world / "datapacks/not_a_pack/data/a/function").mkdir(parents=True)
    (world / "datapacks/not_a_pack/data/a/function/x.mcfunction").write_text("say not a pack")
    result = run()
    texts = {r.raw_text_joined for r in result.records if "/data/a/" in r.file}
    assert texts == {"base", "extra", "top"}
    assert {name.removeprefix("datapacks/extras/") for name in result.ignored} == {
        "data/a/functions/plural.mcfunction",
        "data/a/function/both.mcfunction",
        "old/data/a/function/old.mcfunction",
        "both/data/a/function/both.mcfunction",
        "next/data/a/function/next.mcfunction",
        "bad/data/a/function/bad.mcfunction",
    }


def test_separate_resource_pack(world, tmp_path):
    folder = tmp_path / "pack"
    (folder / "assets/quest/lang").mkdir(parents=True)
    (folder / "pack.mcmeta").write_bytes(META)
    (folder / "assets/quest/lang/en_us.json").write_text('{"a": "Outside"}')
    packed = zip_folder(folder, tmp_path / "Quest Pack.zip")
    result = scan(world, tmp_path / "workspaces", "demo", [packed, folder])
    found = {r.file: r.raw_text_joined for r in extract(result.path).records if r.file.startswith("@packs/")}
    assert found["@packs/Quest Pack.zip/assets/quest/lang/en_us.json"] == "Outside"
    assert found["@packs/pack/assets/quest/lang/en_us.json"] == "Outside"

    out = export(result.path, tmp_path / "result" / "map")
    with zipfile.ZipFile(packed) as before, zipfile.ZipFile(out.parent / "Quest Pack.zip") as after:
        assert [(i.filename, before.read(i)) for i in before.infolist()] == [
            (i.filename, after.read(i)) for i in after.infolist()
        ]
    assert (out.parent / "pack/assets/quest/lang/en_us.json").read_text() == '{"a": "Outside"}'


def test_several_unreadable_texts_on_one_line(world, run):
    (world / "datapacks/extras/data/extras/function/broken.mcfunction").write_text(
        'give @s stone[custom_name={color:"red"},lore=[{},{}]]\ntellraw @a {color:"red"}\n'
    )
    assert [(line, status) for line, _, status, _ in of_file(run(), "broken.mcfunction")] == [
        (1, "unparsed"), (2, "unparsed"),
    ]  # fmt: skip


def test_language_files_may_have_comments(world, tmp_path):
    """遊戲讀語言檔時接受註解，位置要和檔案相同；其他 JSON 照舊。"""
    folder = tmp_path / "pack"
    (folder / "assets/quest/lang").mkdir(parents=True)
    (folder / "pack.mcmeta").write_bytes(META)
    text = '{ // "x": 說明\n  "a": "Good // Thing", /* 另一\n  種 */ "b": "Two # Things" # 結尾\n}'
    (folder / "assets/quest/lang/en_us.json").write_bytes(text.encode())
    path = scan(world, tmp_path / "workspaces", "demo", [folder]).path
    found = [r for r in extract(path).records if r.file.startswith("@packs/")]
    assert {r.anchor.get("key"): (r.raw_text_joined, r.line) for r in found if r.kind == "lang"} == {
        "a": ("Good // Thing", 2), "b": ("Two # Things", 3),
    }  # fmt: skip
    assert all(text[slice(*r.span)] == json.dumps(r.raw_text_joined) for r in found if r.kind == "lang")
    assert not [r for r in found if r.status == records.UNPARSED]
    with pytest.raises(ComponentError):
        jsonfile.parse(text)
    with pytest.raises(ComponentError):
        jsonfile.parse_lang('{"a": "b", // 少了右邊')


def test_a_resource_pack_with_capital_letters(world, tmp_path):
    """世界裡的資源包寫成 Resources.zip，Windows 上遊戲一樣找得到。"""
    [pack] = world.glob("resources.zip")
    before = extract(scan(world, tmp_path / "one", "demo").path).records
    pack.rename(world / "Resources.zip")
    after = extract(scan(world, tmp_path / "two", "demo").path).records
    count = [sum("resources.zip/" in r.file.lower() for r in found) for found in (before, after)]
    assert count[0] and count[0] == count[1]


def test_bad_resource_packs_are_refused(world, tmp_path):
    (tmp_path / "empty").mkdir()
    for pack in (tmp_path / "missing.zip", tmp_path / "empty"):
        with pytest.raises(WorkspaceError):
            scan(world, tmp_path / "workspaces", "demo", [pack])
    assert list((tmp_path / "workspaces").iterdir()) == []


# ---------------------------------------------------------------- 重新抽取


def test_translations_survive_another_extraction(tmp_path):
    path = workspace_of("snbt_1_21_8", tmp_path)
    found = extract(path).records
    pending = [record for record in found if record.status == records.PENDING]
    for record, status in zip(pending, (records.TRANSLATED, records.TRANSLATED, records.GUARD_FAILED)):
        record.status, record.translation = status, "譯文"
    records.save(path, found)

    again = {record.uid: record for record in extract(path).records}
    assert [again[r.uid].status for r in pending[:4]] == ["translated", "translated", "guard_failed", "pending"]
    assert [again[r.uid].translation for r in pending[:4]] == ["譯文", "譯文", "譯文", None]


def test_settled_decisions_survive_another_extraction(tmp_path):
    path = workspace_of("snbt_1_21_8", tmp_path)
    found = extract(path).records
    pending = [record for record in found if record.status == records.PENDING]
    decisions = [(records.SKIP, "model_skip"), (records.MANUAL, "server_error"), (records.MANUAL, "rebuild_failed")]
    for record, (status, reason) in zip(pending, decisions):
        record.status, record.reason = status, reason
    records.save(path, found)
    again = {record.uid: record for record in extract(path).records}
    assert [(again[r.uid].status, again[r.uid].reason) for r in pending[:3]] == decisions


def test_files_of_older_versions_can_be_read(tmp_path):
    """舊版把寫進地圖的譯文標成 patched。"""
    path = workspace_of("snbt_1_21_8", tmp_path)
    found = extract(path).records
    record = next(record for record in found if record.status == records.PENDING)
    record.status, record.translation = "patched", "譯文"
    records.save(path, found)
    lines = (path / records.STRINGS).read_text(encoding="utf-8")
    assert '"patched"' in lines
    (path / records.STRINGS).write_text(lines.replace('"separate":false,', ""), encoding="utf-8", newline="\n")
    [after] = [r for r in records.load(path) if r.uid == record.uid]
    assert (after.status, after.translation, after.separate) == ("translated", "譯文", False)
    [again] = [r for r in extract(path).records if r.uid == record.uid]
    assert (again.status, again.translation) == ("translated", "譯文")


def test_a_changed_map_is_refused(tmp_path):
    path = workspace_of("snbt_1_21_8", tmp_path)
    file = path / "original/map/datapacks/extras/pack.mcmeta"
    file.chmod(0o600)
    file.write_text("x")
    with pytest.raises(WorkspaceError, match="pack.mcmeta"):
        extract(path)


def test_command_line(tmp_path, capsys):
    path = workspace_of("snbt_1_21_8", tmp_path)
    assert main(["extract", str(path)]) == 0
    output = capsys.readouterr().out
    assert "broken.mcfunction:2：Missing brace" in output
    assert "macro.mcfunction:1：Welcome back, $(name)!" in output


# ---------------------------------------------------------------- 工具


@pytest.mark.parametrize(
    ("text", "reason"),
    [
        ("Hello", None),
        ("x", None),
        ("Élan", None),
        ("按 Shift 跳躍", "already_chinese"),
        ("按下按鍵", "already_chinese"),
        ("Say 你好 to the old man", None),
        ("%s / %1$s §a$(name) 100%", "no_letters"),
        ("{selector}: {score}", "no_letters"),
        ("{font} {selector}", "custom_font"),
        ("{name}", None),
        ("★ 1.0 ★", "no_letters"),
    ],
)
def test_skip_reasons(text, reason):
    assert skip_reason(text) == reason


json_values = st.recursive(
    st.none() | st.booleans() | st.integers() | st.floats(allow_nan=False, allow_infinity=False) | st.text(max_size=5),
    lambda children: st.lists(children, max_size=4) | st.dictionaries(st.text(max_size=4), children, max_size=4),
    max_leaves=15,
)


@settings(max_examples=300, deadline=None)
@given(json_values, st.sampled_from([None, 1, "\t"]), st.booleans())
def test_json_positions(value, indent, ascii_only):
    text = " \r\n" + json.dumps(value, indent=indent, ensure_ascii=ascii_only) + "\n"
    root = jsonfile.parse(text)
    assert root.plain() == json_codec.loads(text)
    for path, node in root.walk():
        assert root.get(*path) is node
        assert json_codec.loads(text[node.start : node.end]) == node.plain()


@pytest.mark.parametrize(
    ("text", "position"),
    [("", 0), ('{"a":1,}', 7), ("[1 2]", 3), ('{"a" 1}', 5), ('"\\q"', 1), ("[1]]", 3), ("{a:1}", 1), ('["', 1), ("[" * 999, 257)],
)  # fmt: skip
def test_json_errors_have_a_position(text, position):
    with pytest.raises(jsonfile.JsonError) as error:
        jsonfile.parse(text)
    assert error.value.position == position


def test_line_numbers():
    line = jsonfile.LineIndex("a\nb\r\nc\rd")
    assert [line(position) for position in range(8)] == [1, 1, 2, 2, 2, 3, 3, 4]
