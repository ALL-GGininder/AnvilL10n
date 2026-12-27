"""表格的匯出與匯入（更新計畫 v3.5 的 4.4）。"""

import ctypes
import datetime
import hashlib
import io
import json
import random
import sys
import zipfile
from pathlib import Path

import pytest
import tables
from agents import agent, run, select, ui
from openpyxl import Workbook, load_workbook
from samples import record

from anvill10n.cli import main
from anvill10n.common.errors import WorkspaceError
from anvill10n.extract import extract
from anvill10n.translate import table
from anvill10n.translate.engines import FakeEngine
from anvill10n.translate.names import version_of
from anvill10n.translate.progress import Progress
from anvill10n.translate.table import CHECK, COLUMNS, NAMES, TEXTS, export_table, import_table
from anvill10n.workspace import FORMAT, records, scan
from anvill10n.workspace.records import AGENT, PERSON
from build_maps import build

ID, WHERE, SOURCE, TARGET, NOTE = range(5)


@pytest.fixture
def make(tmp_path):
    """只有自訂紀錄的工作區。"""

    def workspace(*found, name: str = "demo", format: int = FORMAT) -> Path:
        path = tmp_path / name
        (path / "l10n").mkdir(parents=True)
        (path / "l10n/map.json").write_text(json.dumps({"format": format, "data_version": 4440}))
        records.save(path, found)
        return path

    return workspace


def done(text, translation: str, kind: str = "tellraw", by: str = AGENT, **fields):
    return record(text, kind, status="translated", translation=translation, by=by, **fields)


def state(path: Path) -> dict[str, str]:
    """譯文檔與名稱表的雜湊；沒有變化就相同。"""
    files = (path / "l10n").iterdir()
    return {file.name: hashlib.sha256(file.read_bytes()).hexdigest() for file in files}


def translations(path: Path) -> dict[str, str | None]:
    return {r.raw_text_joined: r.translation for r in records.load(path)}


def exported(path: Path, name: str = "table.xlsx") -> Path:
    sheet = path.parent / name
    export_table(Progress(path), sheet)
    return sheet


def edited(path: Path, changes: dict[str, str], sheet: str = TEXTS) -> Path:
    """匯出後照「原文 → 譯文」修改。"""
    file = exported(path)

    def edit(book):
        for row in book[sheet].iter_rows(min_row=2):
            if row[SOURCE].value in changes:
                tables.put(row[TARGET], changes[row[SOURCE].value])

    tables.change(file, edit)
    return file


def apply(path: Path, file: Path) -> dict:
    """先預覽再套用；預覽不能改變任何檔案，內容要和套用的結果相同。"""
    before = state(path)
    preview = import_table(Progress(path), file, False)
    assert state(path) == before
    result = import_table(Progress(path), file, True)
    assert {**preview, "applied": True} == result and not preview["applied"]
    return result


def reasons(result: dict) -> list[str]:
    return [item["reason"] for item in result["skipped"]]


# ---------------------------------------------------------------- 原樣保留

# Excel 會自動轉換或另有意義的寫法
TRICKY = [
    "001", "1/2", "TRUE", "=1+1", "=SUM(A1:A2)", "+1", "-5", "@a", "1e5", "2026-12-23", "'quoted", "#N/A", "#REF!",
    "One\nTwo\n\nThree", "  spaced  ", "tab\there", "_x0041_", "_x005F_", "bell\x07", "\ue001 icon", "<1/> & \"x\"", "a\u2028b", "\U0001f600",
]  # fmt: skip


def test_nothing_changes_without_an_edit(make):
    """原文與譯文都包含這些寫法；匯出後直接匯入，檔案逐位元組相同。"""
    path = make(*(done(text, f"{text}中\n文" if "\n" in text else f"{text}中文", line=n) for n, text in enumerate(TRICKY)))
    file = exported(path)
    before = state(path)
    assert apply(path, file) == {"changes": [], "skipped": [], "notices": [], "applied": True}
    assert state(path) == before


def test_every_cell_is_text(make):
    path = make(*(done(text, f"{text}中文", line=n) for n, text in enumerate(TRICKY)))
    book = load_workbook(exported(path))
    assert book.sheetnames == [NAMES, TEXTS]
    assert [cell.value for cell in book[TEXTS][1]] == [*COLUMNS, CHECK]
    assert [name for name, column in book[TEXTS].column_dimensions.items() if column.hidden] == ["F"]  # 核對碼不給人看
    cells = [cell for row in book[TEXTS].iter_rows() for cell in row if cell.value is not None]
    assert len(cells) >= 5 + 4 * len(TRICKY)
    assert {cell.data_type for cell in cells} == {"s"} and {cell.number_format for cell in cells} == {"@"}
    assert {"001", "1/2", "TRUE", "=1+1", "One\nTwo\n\nThree"} <= {row[SOURCE].value for row in book[TEXTS].iter_rows()}


@pytest.mark.parametrize("text", ["=開始", "+1 攻擊", "-5 生命", "@所有人", "001 號", "1/2 個", "TRUE 是真", "'引號", "  前後空白  "])
def test_edited_text_arrives_unchanged(make, text):
    path = make(record("Source"))
    result = apply(path, edited(path, {"Source": text}))
    assert [item["after"] for item in result["changes"]] == [text.strip()]
    [found] = records.load(path)
    assert (found.translation, found.by, found.confirmed, found.status) == (text.strip(), PERSON, True, "translated")


def test_line_breaks_arrive_unchanged(make):
    path = make(record("One\nTwo"))
    apply(path, edited(path, {"One\nTwo": "一_x000D_\n二"}))  # xlsx 裡 \r\n 的寫法
    assert translations(path) == {"One\nTwo": "一\n二"}


def test_a_real_map_does_not_change(tmp_path):
    """測試地圖：全部翻好後匯出再匯入，沒有變化。"""
    path = scan(build("snbt_1_21_8", tmp_path / "source"), tmp_path / "workspaces", "demo").path
    extract(path)
    for part in ("names", "text"):
        file = tmp_path / f"{part}.xlsx"
        result = export_table(Progress(path), file)
        assert result["names_only"] == (part == "names")
        known = {name.source: name.target for name in Progress(path).names.values() if name.target}
        tables.fill(file, lambda source: FakeEngine().text(source, known))
        assert apply(path, file)["skipped"] == []
    assert Progress(path).stage() == "done"
    before = state(path)
    assert apply(path, exported(path, "again.xlsx"))["changes"] == []
    assert state(path) == before


def test_long_text_is_listed_instead(make):
    """超過 Excel 一格的上限；表情符號算兩個字元。"""
    long, wide = "x" * 32_768, "\U0001f600" * 16_384
    path = make(record(long, line=1), record(wide, line=2), record("y" * 32_767, line=3), done("Short", "短" * 32_768, line=4))
    file = path.parent / "table.xlsx"
    result = export_table(Progress(path), file)
    found = {r.raw_text_joined[0]: r.uid for r in records.load(path)}
    assert [item["id"] for item in result["too_long"]] == [found["x"], found["\U0001f600"], found["S"]]
    assert result["rows"] == 1
    assert [len(row[SOURCE]) for row in tables.rows(file, TEXTS)] == [32_767]


# ---------------------------------------------------------------- 逐列檢查


def test_good_rows_are_applied_and_bad_ones_listed(make):
    path = make(record("Open", line=1), record("%s gave", "lang", line=2), record("Power", line=3), record("Close", line=4))
    result = apply(path, edited(path, {"Open": "打開", "%s gave": "給了", "Power": "体力不足", "Close": "關閉"}))
    assert [item["after"] for item in result["changes"]] == ["打開", "關閉"]
    assert [(item["row"], item["sheet"]) for item in result["skipped"]] == [(3, TEXTS), (4, TEXTS)]
    assert "參數與原文不同" in reasons(result)[0] and "体→體" in reasons(result)[1]
    assert translations(path) == {"Open": "打開", "%s gave": None, "Power": None, "Close": "關閉"}


def test_doubtful_characters_are_applied_with_a_notice(make):
    path = make(record("Queen"))
    result = apply(path, edited(path, {"Queen": "后"}))
    assert translations(path) == {"Queen": "后"}
    [notice] = result["notices"]
    assert notice["id"] == result["changes"][0]["id"] and "可能是簡體字" in notice["reason"]
    assert "可能是簡體字" in tables.rows(exported(path), TEXTS)[0][NOTE]


def test_blank_translation_keeps_the_old_one(make):
    path = make(done("Open", "打開", line=1), record("Close", line=2))
    for blank in ("", "  \n"):
        file = edited(path, {"Open": blank})
        before = state(path)
        result = apply(path, file)
        assert result["changes"] == [] and state(path) == before
        [reason] = reasons(result)  # 本來就沒有譯文的 Close 不必列
        assert "譯文是空白" in reason


def test_repeated_and_unknown_rows_are_listed(make):
    path = make(record("One", line=1), record("Two", line=2), record("Three", line=3))
    file = edited(path, {"One": "一", "Two": "二", "Three": "三"})

    def edit(book):
        sheet = book[TEXTS]
        for uid, text in ((sheet["A2"].value, "一"), ("other_123", "別的"), (None, "沒有編號")):
            sheet.append([uid, "", "", text, ""])

    tables.change(file, edit)
    result = apply(path, file)
    assert [item["after"] for item in result["changes"]] == ["二", "三"]
    assert [item["row"] for item in result["skipped"]] == [2, 5, 6, 7]
    first, again, unknown, missing = reasons(result)
    assert "出現 2 次" in first and "出現 2 次" in again and "沒有編號 other_123" in unknown and "沒有編號，" in missing
    assert translations(path)["One"] is None


def test_the_same_number_on_both_sheets_is_repeated(make):
    path = make(record("One"))
    file = edited(path, {"One": "一"})
    tables.change(file, lambda book: book[NAMES].append([book[TEXTS]["A2"].value, "", "One", "壹", ""]))
    result = apply(path, file)
    assert result["changes"] == [] and [(i["sheet"], i["row"]) for i in result["skipped"]] == [(NAMES, 2), (TEXTS, 2)]


@pytest.mark.parametrize(("column", "name"), [("A", "編號"), ("D", "譯文")])
def test_missing_columns_refuse_the_whole_file(make, column, name):
    path = make(record("One"))
    file = edited(path, {"One": "一"})
    tables.change(file, lambda book: book[TEXTS].delete_cols("ABCD".index(column) + 1))
    before = state(path)
    for confirmed in (False, True):
        with pytest.raises(WorkspaceError, match=f"少了「{name}」欄，整份都沒有匯入"):
            import_table(Progress(path), file, confirmed)
    assert state(path) == before


def test_other_files_are_refused(make, tmp_path):
    path = make(record("One"))
    empty, broken, text = tmp_path / "empty.xlsx", tmp_path / "broken.xlsx", tmp_path / "table.csv"
    Workbook().save(empty)
    broken.write_bytes(b"not a zip")
    text.write_text("編號,譯文", encoding="utf-8")
    for file, reason in ((empty, "不是匯出的表格"), (broken, "讀不懂"), (text, "只能匯入 .xlsx"), (tmp_path / "no.xlsx", "找不到檔案")):
        with pytest.raises(WorkspaceError, match=reason):
            import_table(Progress(path), file, True)


def test_only_number_and_translation_are_used(make):
    """欄位換順序、改備註、加自己的工作表都沒關係。"""
    path = make(record("One"))
    file = edited(path, {"One": "一"})

    def edit(book):
        sheet = book[TEXTS]
        book.create_sheet("我的筆記").append(["隨便寫"])
        values = [[cell.value for cell in row] for row in sheet.iter_rows()]
        for number, row in enumerate(values, 1):
            for column, value in enumerate([row[TARGET], "備註改了", "", row[SOURCE], row[ID]], 1):
                sheet.cell(number, column).value = value
        sheet["B1"], sheet["C1"] = "備註", "空"

    tables.change(file, edit)
    assert [item["after"] for item in apply(path, file)["changes"]] == ["一"]


def test_rows_out_of_step_with_the_original_are_listed(make):
    """只排序其中一欄時，譯文會對到別的編號。"""
    path = make(record("One", line=1), record("Two", line=2))
    file = edited(path, {"One": "一", "Two": "二"})

    def edit(book):
        sheet = book[TEXTS]
        sheet["A2"].value, sheet["A3"].value = sheet["A3"].value, sheet["A2"].value

    tables.change(file, edit)
    result = apply(path, file)
    assert result["changes"] == [] and all("原文和目前的地圖不同" in reason for reason in reasons(result))


@pytest.mark.parametrize(
    ("value", "what"), [(12, "數字"), (True, "TRUE"), (datetime.date(2026, 1, 2), "日期"), ("=A1", "公式")]
)
def test_cells_that_are_not_text_are_listed(make, value, what):
    path = make(record("One"))
    file = exported(path)

    def edit(book):
        cell = book[TEXTS]["D2"]
        cell.number_format = "General"
        cell.value = value

    tables.change(file, edit)
    result = apply(path, file)
    [reason] = reasons(result)
    assert result["changes"] == [] and what in reason and "文字格式" in reason


def test_text_that_cannot_be_changed_is_explained(make):
    locked = record("Key", "item_name", status="logic_bound", risk="LOGIC_BOUND")
    path = make(record("One", line=2), locked)
    file = exported(path)
    assert len(tables.rows(file, NAMES)) == 0
    tables.change(file, lambda book: book[NAMES].append([locked.uid, "", "Key", "鑰匙", ""]))
    [reason] = reasons(apply(path, file))
    assert "不能修改" in reason and "機關" in reason


@pytest.mark.skipif(sys.platform != "win32", reason="Windows 的檔案鎖")
def test_a_file_open_in_excel_asks_to_close_it_first(make):
    path = make(record("One"))
    file = edited(path, {"One": "一"})
    before = file.read_bytes()
    open_file = ctypes.windll.kernel32.CreateFileW
    open_file.restype = ctypes.c_void_p
    # 和 Excel 相同：讀寫開啟，只允許別人讀
    handle = ctypes.c_void_p(open_file(str(file), 0xC0000000, 1, None, 3, 0, None))
    try:
        with pytest.raises(WorkspaceError, match="先在 Excel 關閉"):
            import_table(Progress(path), file, False)
        with pytest.raises(WorkspaceError, match="先在 Excel 關閉"):
            export_table(Progress(path), file)
    finally:
        ctypes.windll.kernel32.CloseHandle(handle)
    assert file.read_bytes() == before and [p.name for p in file.parent.glob("*.tmp")] == []
    assert len(apply(path, file)["changes"]) == 1


# ---------------------------------------------------------------- 名稱


def named(make, **options) -> Path:
    return make(
        record("Old Key", "item_name", "a"),
        record("Old Key", "item_name", "b"),
        record(["", {"text": "Old", "color": "red"}, " Key"], "entity_name", "c"),
        record("Mara", "entity_name", "d"),
        record("Mara wants the Old Key", file="e"),
        **options,
    )  # fmt: skip


def test_names_have_to_be_finished_first(make):
    path = named(make)
    file = path.parent / "table.xlsx"
    result = export_table(Progress(path), file)
    assert result == {"rows": 3, "too_long": [], "names_only": True}
    assert load_workbook(file).sheetnames == [NAMES]
    assert [row[SOURCE] for row in tables.rows(file, NAMES)] == ["Old Key", "<1>Old</1> Key", "Mara"]  # 同名的只有一列
    assert "共 2 處" in tables.rows(file, NAMES)[0][NOTE]

    apply(path, edited(path, {"Old Key": "舊鑰匙"}, NAMES))  # 只有一部分
    assert Progress(path).stage() == "names"
    assert [r.translation for r in records.load(path) if r.name == "Old Key"][:2] == ["舊鑰匙", "舊鑰匙"]

    apply(path, edited(path, {"Mara": "瑪拉"}, NAMES))
    assert Progress(path).stage() == "names"  # 有樣式的那一處套不上去，仍要翻
    [reason] = reasons(apply(path, edited(path, {"<1>Old</1> Key": "<1>老</1>鑰匙"}, NAMES)))
    assert "舊鑰匙" in reason and "必須相同" in reason
    apply(path, edited(path, {"<1>Old</1> Key": "<1>舊</1>鑰匙"}, NAMES))
    assert Progress(path).stage() == "text"
    assert export_table(Progress(path), file) == {"rows": 4, "too_long": [], "names_only": False}


def test_plain_names_get_the_styles_of_the_original(make):
    """表格裡不寫標記也套得上去；同一份再匯入一次，沒有東西要改。"""
    bell = [{"text": "Harbor "}, {"text": "Bell", "color": "gold"}]
    path = make(record(bell, "entity_name"))
    assert [r.markup for r in records.load(path)] == ["Harbor <1>Bell</1>"]
    file = edited(path, {"Harbor <1>Bell</1>": "港灣之鐘"}, NAMES)
    assert [item["after"] for item in apply(path, file)["changes"]] == ["港灣<1>之鐘</1>"]
    before = state(path)
    for table in (file, exported(path)):
        assert apply(path, table) == {"changes": [], "skipped": [], "notices": [], "applied": True}
    assert state(path) == before


def test_a_refused_plain_name_is_not_an_edit(make):
    """Agent 交的純文字被退回後匯出；沒有動過的列不能因為補得上標記就當成使用者改的。"""
    bell = [{"text": "Harbor "}, {"text": "Bell", "color": "gold"}]
    path = make(record(bell, "entity_name", status="guard_failed", translation="港灣之鐘", by=AGENT))
    file = exported(path)
    before = state(path)
    assert apply(path, file)["changes"] == [] and state(path) == before
    change(file, {"Harbor <1>Bell</1>": "海港之鐘"})
    assert [item["after"] for item in apply(path, file)["changes"]] == ["海港<1>之鐘</1>"]
    change(file, {"Harbor <1>Bell</1>": "SKIP"})  # 代表不翻譯，不是譯名
    assert [item["after"] for item in apply(path, file)["changes"]] == ["SKIP"]


def test_a_whole_table_of_names_moves_on(make):
    """一次填完全部名稱（包括另一種樣式），套用後就進入下一階段；之後改名也一樣。"""
    path = named(make)
    apply(path, edited(path, {"Old Key": "舊鑰匙", "<1>Old</1> Key": "<1>舊</1>鑰匙", "Mara": "瑪拉"}, NAMES))
    assert Progress(path).stage() == "text"
    apply(path, edited(path, {"Old Key": "老鑰匙", "<1>Old</1> Key": "<1>老</1>鑰匙"}, NAMES))
    assert Progress(path).stage() == "text"
    assert [r.translation for r in records.load(path)][:3] == ["老鑰匙", "老鑰匙", "<1>老</1>鑰匙"]
    apply(path, edited(path, {"Old Key": "鑰匙"}, NAMES))  # 只改其中一種，另一種要跟著重寫
    assert Progress(path).stage() == "names"
    assert [row[TARGET] for row in tables.rows(exported(path), NAMES)] == ["鑰匙", "", "瑪拉"]


def test_names_translated_by_the_agent_still_need_a_person(make):
    """表格沒有改到的名稱不算確認過。"""
    path = make(done("Mara", "瑪拉", "entity_name"), record("Hello"))
    assert Progress(path).stage() == "waiting_for_person"
    file = exported(path)
    assert "還沒確認" in tables.rows(file, NAMES)[0][NOTE]
    apply(path, file)
    assert Progress(path).stage() == "waiting_for_person"
    Progress(path).confirm_names()
    assert Progress(path).stage() == "text"


def test_names_from_the_glossary_command_are_ready_for_the_table(make):
    """先用 glossary 決定全部名稱的人，匯出時就會有其他文字，不必在表格裡再填一次。"""
    path = make(record("Mara", "entity_name", line=1), record("Old Key", "item_name", line=2), record("Hello", line=3))
    assert main(["glossary", str(path), "--set", "Mara", "瑪拉", "--lock"]) == 0
    assert [row[TARGET] for row in tables.rows(exported(path), NAMES)] == ["瑪拉", ""]  # 只決定一部分
    assert Progress(path).stage() == "names"
    assert main(["glossary", str(path), "--set", "Old Key", "舊鑰匙", "--lock"]) == 0
    file = exported(path)
    assert Progress(path).stage() == "text"
    assert [row[TARGET] for row in tables.rows(file, NAMES)] == ["瑪拉", "舊鑰匙"]
    assert [row[SOURCE] for row in tables.rows(file, TEXTS)] == ["Hello"]
    assert apply(path, file)["changes"] == []


def test_other_texts_wait_until_the_names_are_confirmed(make):
    path = make(record("Mara", "entity_name", line=1), record("Tom", "entity_name", line=2), record("Hello", line=3))
    file = path.parent / "table.xlsx"
    export_table(Progress(path), file, everything=True)

    def edit(texts):
        def change(book):
            for row in (row for sheet in book for row in sheet.iter_rows(min_row=2)):
                if row[SOURCE].value in texts:
                    tables.put(row[TARGET], texts[row[SOURCE].value])

        tables.change(file, change)

    edit({"Mara": "瑪拉", "Hello": "你好"})
    result = apply(path, file)
    assert [item["after"] for item in result["changes"]] == ["瑪拉"]
    [reason] = reasons(result)
    assert "名稱還沒全部確認" in reason
    assert translations(path)["Hello"] is None and Progress(path).stage() == "names"

    edit({"Tom": "湯姆"})  # 這次名稱全部決定了，其他文字一起匯入
    assert [item["after"] for item in apply(path, file)["changes"]] == ["湯姆", "你好"]
    assert Progress(path).stage() == "done"


def test_renaming_follows_the_same_rules_as_the_interface(make):
    path = make(
        record("Mara", "entity_name", line=1),
        done("Mara is here", "瑪拉在這裡", line=2),
        done("Mara is gone", "瑪拉走了", by=PERSON, line=3),
        done("Nobody", "沒有人", line=4),
    )
    apply(path, edited(path, {"Mara": "瑪拉"}, NAMES))
    result = apply(path, edited(path, {"Mara": "瑪菈"}, NAMES))
    assert len(result["changes"]) == 1
    found = {r.raw_text_joined: (r.status, r.reason) for r in records.load(path)}
    assert found["Mara is here"] == ("pending", None)
    assert found["Mara is gone"] == ("translated", "name_changed")
    assert found["Nobody"] == ("translated", None)


def change(file: Path, texts: dict[str, str]) -> None:
    """照「原文 → 譯文」修改已經匯出的表格。"""

    def edit(book):
        for row in (row for sheet in book for row in sheet.iter_rows(min_row=2)):
            if row[SOURCE].value in texts:
                tables.put(row[TARGET], texts[row[SOURCE].value])

    tables.change(file, edit)


def person_edits(path: Path, source: str, translation: str) -> None:
    progress = Progress(path)
    [found] = [r for r in progress.found if r.raw_text_joined == source]
    progress.edit(found.uid, translation, version_of(found))


def renamed_table(make) -> tuple[Path, Path]:
    """名稱已經確認、句子由 Agent 翻好，然後匯出表格。"""
    path = make(record("Mara", "entity_name", line=1), done("Mara is here", "瑪拉在這裡", line=2), record("Open", line=3))
    apply(path, edited(path, {"Mara": "瑪拉"}, NAMES))
    return path, exported(path)


def test_importing_the_same_table_again_does_not_bring_back_the_old_name(make):
    """改名的同時有一列不合格；修正那一列後再匯入同一個檔案，沒有動過的句子不能寫回舊譯名。"""
    path, file = renamed_table(make)
    change(file, {"Mara": "瑪菈", "Open": "体力"})
    assert [item["after"] for item in apply(path, file)["changes"]] == ["瑪菈"]
    assert translations(path) == {"Mara": "瑪菈", "Mara is here": None, "Open": None}

    change(file, {"Open": "打開"})
    result = apply(path, file)
    assert [item["after"] for item in result["changes"]] == ["打開"] and result["skipped"] == result["notices"] == []
    assert translations(path) == {"Mara": "瑪菈", "Mara is here": None, "Open": "打開"}
    assert Progress(path).stage() == "text"  # 退回的句子仍要翻
    before = state(path)
    assert apply(path, file)["changes"] == [] and state(path) == before


def test_a_sentence_written_with_the_old_name_waits_for_a_person(make):
    path, file = renamed_table(make)
    change(file, {"Mara": "瑪菈", "Mara is here": "瑪拉來了"})
    result = apply(path, file)
    assert [item["after"] for item in result["changes"]] == ["瑪菈", "瑪拉來了"]
    assert ["改名之前的譯名" in item["reason"] for item in result["notices"]] == [True]
    [found] = [r for r in records.load(path) if r.raw_text_joined == "Mara is here"]
    assert (found.status, found.reason, found.by) == ("translated", "name_changed", PERSON)
    assert Progress(path).summary()["person"] == 1

    change(file, {"Mara is here": "瑪菈來了"})
    assert apply(path, file)["notices"][0]["reason"].startswith("匯出之後")
    assert Progress(path).summary()["person"] == 0


def test_untouched_rows_do_not_undo_later_changes(make):
    """匯出之後在介面改過的、Agent 翻好的，都不受表格影響，也不會列成有問題的列。"""
    path = make(done("Open", "打開", line=1), record("Close", line=2), *(record(f"Text {n}", line=n) for n in range(3, 7)))
    file = exported(path)
    person_edits(path, "Open", "開啟大門")
    progress = Progress(path)
    batch = progress.next_batch(40, None)
    items = [item for item in batch["items"] if item["text"].startswith("Text")]
    assert len(progress.submit(batch["batch"], [{"id": item["id"], "text": "譯文"} for item in items])["accepted"]) == 4
    change(file, {"Close": "關閉"})
    result = apply(path, file)
    assert [item["after"] for item in result["changes"]] == ["關閉"] and result["skipped"] == result["notices"] == []
    assert translations(path) == {"Open": "開啟大門", "Close": "關閉", **{f"Text {n}": "譯文" for n in range(3, 7)}}


def test_replacing_a_later_change_is_mentioned(make):
    """兩邊都改了：以表格為準，但預覽就會說明，沒有確認之前不會套用。"""
    path = make(done("Open", "打開"))
    file = exported(path)
    person_edits(path, "Open", "開啟大門")
    change(file, {"Open": "開門"})
    result = apply(path, file)
    assert result["changes"] == [{"id": records.load(path)[0].uid, "before": "開啟大門", "after": "開門"}]
    [notice] = result["notices"]
    assert "在別處改過（開啟大門）" in notice["reason"]


def test_a_table_from_another_workspace_is_compared_with_the_current_text(make):
    """換到另一個工作區時，表格裡的譯文都要能搬過去；蓋掉人決定過的會說明。"""
    old = make(done("Open", "打開", line=1), done("Close", "關閉", line=2), name="old")
    new = make(record("Open", line=1), done("Close", "關上", by=PERSON, line=2), name="new")
    file = exported(old)
    result = apply(new, file)
    assert [item["after"] for item in result["changes"]] == ["打開", "關閉"]
    assert ["已經由人決定過（關上）" in item["reason"] for item in result["notices"]] == [True]


def test_a_table_without_the_check_column_still_works(make):
    """其他程式重新產生的表格可能沒有隱藏的欄位。"""
    path = make(done("Open", "打開", line=1), record("Close", line=2))
    file = edited(path, {"Close": "關閉"})
    tables.change(file, lambda book: book[TEXTS].delete_cols(6))
    assert [item["after"] for item in apply(path, file)["changes"]] == ["關閉"]


def test_another_style_cannot_be_skipped_alone(make):
    """同一次匯入：名稱翻譯了，另一種樣式填 SKIP，不能把整組改回英文。"""
    path = named(make)
    for _ in range(2):  # 名稱先前就決定好的時候也一樣
        result = apply(path, edited(path, {"Old Key": "舊鑰匙", "<1>Old</1> Key": "SKIP", "Mara": "瑪拉"}, NAMES))
        [reason] = reasons(result)
        assert "已譯為「舊鑰匙」" in reason
        assert [r.translation for r in records.load(path)][:4] == ["舊鑰匙", "舊鑰匙", None, "瑪拉"]
        assert Progress(path).terms["Old Key"].target == "舊鑰匙" and Progress(path).stage() == "names"
    apply(path, edited(path, {"Old Key": "SKIP"}, NAMES))  # 主要的那一列可以決定整組不翻譯
    assert [r.status for r in records.load(path)][:3] == ["skip"] * 3
    assert reasons(apply(path, edited(path, {"<1>Old</1> Key": "SKIP"}, NAMES))) == []


def test_a_person_can_keep_words_that_look_simplified(make, capsys):
    """規則不可能沒有誤判：人看過原因之後可以保留，其他不合格的仍然退回。"""
    path = make(record("Tai", "entity_name", line=1), record("Go Tai", line=2), record("Power", line=3), record("Wins", line=4))
    apply(path, edited(path, {"Tai": "体育"}, NAMES))
    assert translations(path)["Tai"] is None
    name, _, power, _ = (r.uid for r in records.load(path))
    file = edited(path, {"Tai": "体育"}, NAMES)
    result = import_table(Progress(path), file, True, [name])
    assert [item["after"] for item in result["changes"]] == ["体育"] and "由人決定保留" in result["notices"][0]["reason"]

    file = edited(path, {"Power": "体力", "Wins": "胜利"})
    assert main(["import-table", str(path), str(file), "--apply"]) == 0
    assert "--keep-simplified" in capsys.readouterr().out
    assert main(["import-table", str(path), str(file), "--apply", "--keep-simplified", power]) == 0
    assert (translations(path)["Power"], translations(path)["Wins"]) == ("体力", None)
    [row] = [row for row in tables.rows(exported(path), TEXTS) if row[SOURCE] == "Power"]
    assert "由人決定保留" in row[NOTE]

    assert main(["glossary", str(path), "--set", "Tai", "体育館", "--lock"]) == 0
    assert "由人決定保留" in capsys.readouterr().out and translations(path)["Tai"] == "体育館"
    assert main(["glossary", str(path), "--set", "Tai", "体育", "--lock"]) == 0

    progress = Progress(path)  # 確認過的譯名一定要照用，Agent 不會因此被退回
    batch = progress.next_batch(40, None)
    [item] = [item for item in batch["items"] if item["text"] == "Go Tai"]
    assert progress.submit(batch["batch"], [{"id": item["id"], "text": "体育加油"}])["rejected"] == []


def test_skip_keeps_the_original(make):
    path = make(record("jeb_", "entity_name", line=1), record("v1.2 beta", line=2))
    apply(path, edited(path, {"jeb_": "SKIP"}, NAMES))
    assert Progress(path).stage() == "text"
    assert [item["after"] for item in apply(path, edited(path, {"v1.2 beta": "SKIP"}))["changes"]] == ["SKIP"]
    assert [(r.status, r.reason) for r in records.load(path)] == [("skip", "person_skip")] * 2
    assert apply(path, exported(path))["changes"] == []
    apply(path, edited(path, {"v1.2 beta": "測試版 1.2"}))  # 之後還是可以翻譯
    assert translations(path)["v1.2 beta"] == "測試版 1.2"


def test_equal_descriptions_are_one_row(make):
    path = make(record("Heals you.", "item_lore", "a"), record("Heals you.", "item_lore", "b"), record("Heals you.", file="c"))
    file = edited(path, {"Heals you.": "恢復生命。"})
    assert [row[NOTE] for row in tables.rows(file, TEXTS)] == ["共 2 處", ""]
    assert len(apply(path, file)["changes"]) == 2
    assert {r.translation for r in records.load(path)} == {"恢復生命。"}


# ---------------------------------------------------------------- 舊的譯文檔


def old_format(path: Path) -> None:
    """改成 A2 之前的格式：沒有 by、confirmed、separate，寫入過的另外標記。"""
    lines = []
    for item in records.load(path):
        content = {key: value for key, value in item.__dict__.items() if key not in ("by", "confirmed", "separate")}
        content["status"] = "patched" if item.status == "translated" and item.kind != "tellraw" else item.status
        lines.append(json.dumps(content, ensure_ascii=False))
    (path / records.STRINGS).write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    for extra in ("revision", "progress.json", "glossary.json"):
        (path / "l10n" / extra).unlink(missing_ok=True)


def test_old_translations_move_to_a_new_workspace(tmp_path, capsys):
    world = build("snbt_1_21_8", tmp_path / "source")
    old, new = (scan(world, tmp_path / "workspaces", name).path for name in ("old", "new"))
    for path in (old, new):
        extract(path)
    assert main(["translate", str(old), "--engine", "fake"]) == 0
    expected = {r.uid: r.translation for r in records.load(old) if r.status == "translated"}
    found = records.load(old)
    found += [record("Gone from the map", status="translated", translation="地圖裡已經沒有了")]
    records.save(old, found)
    old_format(old)
    manifest = json.loads((old / "l10n/map.json").read_text(encoding="utf-8"))
    (old / "l10n/map.json").write_text(json.dumps({**manifest, "format": 1}), encoding="utf-8")
    before = state(old)

    file = tmp_path / "old.xlsx"
    capsys.readouterr()
    assert main(["build", str(old)]) == 1  # 舊的工作區除了匯出表格都不能用
    assert main(["export-table", str(old), str(file)]) == 0
    assert "舊版程式建立" in capsys.readouterr().out
    assert state(old) == before
    assert main(["import-table", str(new), str(file), "--apply"]) == 0
    output = capsys.readouterr().out
    assert "沒有套用 1 列" in output and "這張地圖沒有編號" in output
    moved = {r.uid: r.translation for r in records.load(new) if r.status == "translated"}
    assert moved == expected and len(moved) > 50
    assert Progress(new).stage() == "done"


def test_old_table_is_finished_after_the_new_names_are_decided(make):
    """舊版不能翻的名稱，現在可能可以：先擋住其他文字，補上名稱之後再匯入一次同一個表格。"""
    line = "Bring the Old Key"
    old = make(record("Old Key", "item_name", status="logic_bound", risk="LOGIC_BOUND"), done(line, "帶舊鑰匙來"), name="old", format=1)
    old_format(old)
    new = make(record("Old Key", "item_name"), record(line), name="new")
    file = old.parent / "old.xlsx"
    assert main(["export-table", str(old), str(file)]) == 0
    result = apply(new, file)
    assert result["changes"] == [] and "名稱還沒全部確認" in reasons(result)[0]
    assert main(["glossary", str(new), "--set", "Old Key", "舊鑰匙", "--lock"]) == 0
    assert [item["after"] for item in apply(new, file)["changes"]] == ["帶舊鑰匙來"]
    assert Progress(new).stage() == "done"


def test_old_names_with_different_translations_are_mentioned(make):
    path = make(done("Mara", "瑪拉", "entity_name", line=1), done("Mara", "馬拉", "entity_name", line=2), format=1)
    old_format(path)
    file = path.parent / "old.xlsx"
    assert export_table(Progress(path), file, everything=True)["rows"] == 1
    [row] = tables.rows(file, NAMES)
    assert row[TARGET] == "瑪拉" and "各處的譯名不同：瑪拉、馬拉" in row[NOTE]


# ---------------------------------------------------------------- 指令與 MCP


def test_commands(make, capsys):
    path = make(record("One", line=1), record("Two", line=2))
    file = path.parent / "table.xlsx"
    assert main(["export-table", str(path), str(file)]) == 0
    assert "匯出 2 列" in capsys.readouterr().out
    assert main(["export-table", str(path), str(file)]) == 1  # 可能已經改過，不直接蓋掉
    assert "--overwrite" in capsys.readouterr().err
    assert main(["export-table", str(path), str(file), "--overwrite"]) == 0
    tables.fill(file, lambda source: {"One": "一", "Two": "胜利"}[source])
    before = state(path)
    capsys.readouterr()
    assert main(["import-table", str(path), str(file)]) == 0
    output = capsys.readouterr().out
    assert "會改變 1 筆" in output and "→ 一" in output and "第 3 列" in output and "--apply" in output
    assert state(path) == before
    assert main(["import-table", str(path), str(file), "--apply"]) == 0
    assert "已套用 1 筆" in capsys.readouterr().out
    assert translations(path) == {"One": "一", "Two": None}


@pytest.mark.parametrize("name", ["demo/inside.xlsx", "demo/l10n/inside.xlsx", "table.csv", "missing/table.xlsx"])
def test_bad_places_are_refused(make, name):
    path = make(record("One"))
    before = state(path)
    with pytest.raises(WorkspaceError):
        export_table(Progress(path), path.parent / name)
    assert state(path) == before


def test_tools(make, tmp_path):
    path = make(record("One", line=1), record("Two", line=2))
    select(tmp_path)
    file = tmp_path / "table.xlsx"

    async def scenario(person, helper):
        assert await person("export_table", path=str(file)) == {"rows": 2, "too_long": [], "names_only": False}
        tables.fill(file, lambda source: {"One": "一", "Two": "胜利"}[source])
        before = state(path)
        preview = await person("import_table", path=str(file), apply=False)
        assert state(path) == before
        assert [(c["before"], c["after"]) for c in preview["changes"]] == [(None, "一")]
        assert [(s["row"], "勝" in s["reason"]) for s in preview["skipped"]] == [(3, True)]
        assert await person("import_table", path=str(file), apply=True) == {**preview, "applied": True}
        assert "完整路徑" in await person.error("import_table", path="table.xlsx", apply=True)
        [item] = (await person("list_texts", filter="translated"))["items"]
        assert (item["translation"], item["by"], item["confirmed"]) == ("一", PERSON, True)
        for tool in ("export_table", "import_table"):
            assert (await helper.client.call_tool(tool, {"path": str(file)})).is_error

    run(scenario, ui(tmp_path), agent(tmp_path))


def test_damaged_files_are_explained(make, capsys):
    """下載或同步不完整：任何位置損壞，都只能是讀得懂或說明原因。"""
    path = make(record("One", line=1), record("Two", line=2))
    file = edited(path, {"One": "一"})
    good, seen, numbers = file.read_bytes(), 0, random.Random(1)
    for _ in range(400):
        data = bytearray(good)
        for _ in range(numbers.randint(1, 6)):
            data[numbers.randrange(len(data))] = numbers.randrange(256)
        file.write_bytes(data)
        try:
            import_table(Progress(path), file, False)
        except WorkspaceError:
            seen += 1
    assert seen > 100

    entry = zipfile.ZipFile(io.BytesIO(good)).getinfo("xl/worksheets/sheet2.xml")
    data = bytearray(good)
    data[entry.header_offset + 80 : entry.header_offset + 110] = b"\xff" * 30
    file.write_bytes(data)
    capsys.readouterr()
    assert main(["import-table", str(path), str(file)]) == 1
    assert "讀不懂這個表格" in capsys.readouterr().err


def test_a_name_with_a_broken_tag_can_still_be_exported(make):
    """Agent 三次都漏寫 </1>：留下的壞標記不能讓整份表格匯出失敗。"""
    name = record({"text": "", "extra": [{"text": "Harbor", "color": "gold"}, " Bell"]}, "item_name")
    path = make(name)
    for _ in range(3):
        progress = Progress(path)
        batch = progress.next_batch(10, None)
        progress.submit(batch["batch"], [{"id": item["id"], "text": "<1>港灣之鐘"} for item in batch["items"]])
    assert Progress(path).by_uid[name.uid].status == records.GUARD_FAILED
    rows = load_workbook(exported(path))[NAMES].iter_rows(min_row=2, values_only=True)
    assert [row[TARGET] for row in rows] == ["<1>港灣之鐘"]


def test_a_huge_file_is_refused(make, monkeypatch):
    path = make(record("One"))
    file = exported(path)
    monkeypatch.setattr(table, "MAX_BYTES", 100)
    with pytest.raises(WorkspaceError, match="太大"):
        import_table(Progress(path), file, False)
