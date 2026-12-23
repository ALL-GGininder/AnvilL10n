"""測試用：像使用者一樣改匯出的表格。"""

from pathlib import Path

from openpyxl import load_workbook


def rows(path: Path, sheet: str) -> list[list]:
    """工作表的內容，不含標題列；空白是空字串。"""
    book = load_workbook(path)
    return [[value or "" for value in row] for row in book[sheet].iter_rows(min_row=2, values_only=True)]


def change(path: Path, edit) -> None:
    """edit 收到整本活頁簿，改完存回去。"""
    book = load_workbook(path)
    edit(book)
    book.save(path)


def put(cell, text: str) -> None:
    """填入文字；以 = 開頭的也當成文字，和文字格式的儲存格相同。"""
    cell.value = text
    cell.data_type = "s"


def fill(path: Path, translate) -> None:
    """用 translate（原文 → 譯文）填滿每一列還沒有譯文的格子。"""

    def edit(book):
        for sheet in book:
            for row in sheet.iter_rows(min_row=2):
                if not row[3].value:
                    put(row[3], translate(row[2].value))

    change(path, edit)
