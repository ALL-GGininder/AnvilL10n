"""用 Excel 表格（.xlsx）翻譯：匯出、改「譯文」那一欄、再匯入，規則見更新計畫 v3.5 的 4.4。

匯入的譯文視同人改過的。隱藏的「核對碼」欄記著匯出當時的譯文，和它相同的列就是沒有動過，不管譯文
後來在別處怎麼改都不套用。別的工作區匯出的、或沒有核對碼的列，改和目前的譯文比較。
先用 import_table 預覽，確認後再套用；兩者走同一段程式，只差有沒有存檔。
"""

import hashlib
import io
import json
import os
import re
import zipfile
import zlib
from collections import Counter, defaultdict
from collections.abc import Collection, Iterable, Iterator
from dataclasses import dataclass, replace
from pathlib import Path
from xml.etree.ElementTree import ParseError

from openpyxl import Workbook, load_workbook
from openpyxl.styles import Alignment, Font, PatternFill
from openpyxl.utils.exceptions import InvalidFileException

from anvill10n.common.errors import WorkspaceError
from anvill10n.common.files import read_shared, write_atomic
from anvill10n.translate import guardrail
from anvill10n.translate.names import Entry, readable
from anvill10n.translate.progress import Progress
from anvill10n.translate.reading import DONE, TEXT
from anvill10n.translate.styling import restyle
from anvill10n.workspace import FORMAT, MANIFEST, records

NAMES, TEXTS = "名稱", "其他文字"  # 工作表
ID, WHERE, SOURCE, TARGET, NOTE = COLUMNS = ("編號", "位置", "原文", "譯文", "備註")
CHECK = "核對碼"  # 隱藏的第六欄：匯出時的譯文，見 _check_code
WIDTHS = (26, 36, 50, 50, 36, 20)
LIMIT = 32_767  # Excel 一格最多幾個字元（UTF-16）
MAX_BYTES = 300 * 1024**2  # 表格解壓縮後的上限
SKIP = "SKIP"  # 譯文填這個代表不翻譯，和 Agent 的寫法相同
CLOSE_FIRST = "檔案正被其他程式使用，請先在 Excel 關閉它再試：{}"

_ESCAPE = re.compile(r"_x([0-9A-Fa-f]{4})_")
_CONTROL = re.compile(r"[\x00-\x08\x0b-\x1f]")
# 內容損壞時，解壓縮與 openpyxl 可能丟出的例外；檔案已經讀進記憶體，所以 OSError 也是內容的問題
_UNREADABLE = (
    zipfile.BadZipFile, zlib.error, EOFError, OSError, InvalidFileException, ParseError, LookupError, ValueError,
    TypeError, AttributeError, RuntimeError,
)  # fmt: skip
_INVALID = re.compile(r"[\ud800-\udfff\ufffe\uffff]")  # XML 不能放的字元，只能用替代字元顯示


# ---------------------------------------------------------------- 匯出


def export_table(progress: Progress, path: Path, *, everything: bool = False) -> dict:
    """匯出成表格，取代已有的檔案。名稱還沒全部確認時只匯出名稱；everything 則全部匯出。"""
    _check_place(path)
    names_only = not everything and progress.stage() not in (TEXT, DONE)
    if not everything:
        progress.identify()  # 匯入時要認得出是不是這個工作區匯出的
    book, rows, too_long = Workbook(), 0, []
    book.remove(book.active)
    entries, known = progress.entries(), progress.names
    for title in (NAMES,) if names_only else (NAMES, TEXTS):
        sheet = book.create_sheet(title)
        _write_row(sheet, 1, (*COLUMNS, CHECK))
        _format(sheet)
        number = 1
        for entry in entries:
            if entry.is_name != (title == NAMES):
                continue
            view = progress.view(entry.main, known)
            values = (entry.main.uid, view["where"], entry.main.markup, _target(entry), _note(entry, view))
            if any(map(_is_too_long, values)):
                too_long.append({"id": view["id"], "where": view["where"], "length": max(map(_length, values))})
                continue
            number += 1
            code = _check_code(progress, entry.main.uid, _plain(_escape(values[COLUMNS.index(TARGET)])))
            _write_row(sheet, number, (*values, code))
        rows += number - 1
    data = io.BytesIO()
    book.save(data)
    try:
        write_atomic(path, data.getvalue())
    except PermissionError as error:
        raise WorkspaceError(_refused(path, error)) from error
    return {"rows": rows, "too_long": too_long, "names_only": names_only}


def _refused(path: Path, error: PermissionError) -> str:
    """不能寫入的原因；這幾種情況，Windows 都只說「存取被拒」。"""
    if error.filename2 is None:  # 還沒換上去，連暫存檔都寫不了
        return f"不能寫入這個資料夾，請換一個位置：{path.parent}"
    if not os.access(path, os.W_OK):
        return f"這個檔案是唯讀的，請換一個檔名，或先取消唯讀：{path}"
    return CLOSE_FIRST.format(path)


def is_old(workspace: Path) -> bool:
    """舊版程式建立的工作區：只能匯出表格，再匯入重新建立的工作區。"""
    try:
        manifest = json.loads(read_shared(workspace / MANIFEST))
    except FileNotFoundError as error:
        raise WorkspaceError(f"這不是工作區：{workspace}") from error
    return manifest.get("format", 0) < FORMAT


def _check_place(path: Path) -> None:
    if path.suffix.lower() != ".xlsx":
        raise WorkspaceError(f"表格的檔名要以 .xlsx 結尾：{path.name}")
    if not path.parent.is_dir():
        raise WorkspaceError(f"沒有這個資料夾，請先建立或換一個位置：{path.parent}")
    for folder in path.resolve().parents:
        if (folder / MANIFEST).is_file():
            raise WorkspaceError(f"表格不能放在工作區裡面，請換一個位置：{path}")


def _target(entry: Entry) -> str:
    """譯文那一格的內容；還沒有譯文時是空白。"""
    if entry.is_kept:
        return SKIP
    if entry.main.translation:
        return entry.main.translation
    # 主要的那一處還沒寫入時，名稱可能已經有譯名；有標記的不能直接用
    name = entry.name
    return name.target if name and name.target and "<" not in entry.main.markup else ""


def _note(entry: Entry, view: dict) -> str:
    notes = []
    if entry.name:
        if entry.is_variant:
            notes.append("和同名的樣式不同，譯名要相同")
        shown = {readable(r.translation).strip() for r in entry.name.records if r.translation}
        if len(shown) > 1:
            notes.append(f"各處的譯名不同：{'、'.join(sorted(shown))}")
        if entry.name.separate:
            notes.append("例外：和同名的其他地方分開")
        if entry.name.target:
            notes.append("已確認" if entry.name.confirmed else "還沒確認")
    if len(entry.records) > 1:
        notes.append(f"共 {len(entry.records)} 處")
    if view["reason"]:
        notes.append(view["reason"])
    return "；".join(notes)


def _write_row(sheet, number: int, values: Iterable[str]) -> None:
    for column, value in enumerate(values, 1):
        cell = sheet.cell(number, column)
        cell.value = _escape(value)
        if value:
            cell.data_type = "s"  # 以 = 開頭的也是文字，不是公式
        cell.number_format = "@"  # 文字格式：001、1/2、TRUE 不會被 Excel 改掉
        cell.alignment = Alignment(wrap_text=True, vertical="top")


def _format(sheet) -> None:
    sheet.freeze_panes = "A2"
    for cell, width in zip(sheet[1], WIDTHS):
        cell.font = Font(bold=True)
        cell.fill = PatternFill("solid", start_color="FFFFF2CC" if cell.value == TARGET else "FFE7E6E6")
        sheet.column_dimensions[cell.column_letter].width = width
        sheet.column_dimensions[cell.column_letter].hidden = cell.value == CHECK


def _check_code(progress: Progress, uid: str, target: str) -> str:
    """工作區的識別碼，加上這一筆譯文的雜湊。"""
    digest = hashlib.sha256(f"{uid}\0{target}".encode("utf-8", "surrogatepass")).hexdigest()
    return f"{progress.state.id}:{digest[:16]}"


def _length(text: str) -> int:
    return len(text.encode("utf-16-le", "surrogatepass")) // 2


def _is_too_long(text: str) -> bool:
    return max(_length(text), len(_escape(text))) > LIMIT


def _escape(text: str) -> str:
    """xlsx 用 _x0007_ 表示控制字元；原本就長這樣的文字也要改寫，才不會被當成控制字元。"""
    text = _ESCAPE.sub(r"_x005F_x\1_", text)
    text = _CONTROL.sub(lambda match: f"_x{ord(match[0]):04X}_", text)
    return _INVALID.sub("\ufffd", text)


def _plain(text: str) -> str:
    """一格的文字；Excel 存檔時可能換掉換行與控制字元的寫法，統一之後才能比較。"""

    def character(match: re.Match) -> str:
        code = int(match[1], 16)
        return "_" if code == 0x5F else chr(code) if code < 0x20 else match[0]

    text = _INVALID.sub("\ufffd", _ESCAPE.sub(character, text))
    return text.replace("\r\n", "\n").replace("\r", "\n")


# ---------------------------------------------------------------- 匯入


@dataclass(frozen=True)
class Line:
    """表格的一列。"""

    sheet: str
    number: int
    id: str
    target: str
    source: str | None  # 沒有原文那一欄時不核對
    code: str  # 匯出時的核對碼；沒有時是空字串
    problem: str | None  # 譯文那一格不是文字

    def skipped(self, reason: str) -> dict:
        return {"sheet": self.sheet, "row": self.number, "id": self.id, "reason": f"「{self.sheet}」工作表：{reason}"}


def import_table(progress: Progress, path: Path, apply: bool, keep_simplified: Collection[str] = ()) -> dict:
    """讀取表格裡改過的譯文；apply 是 False 時只預覽，不存檔。套用時要先鎖住工作區。

    keep_simplified 是人看過退回的原因之後，確認要保留像簡體字的寫法的編號。
    """
    entries = {record.uid: entry for entry in progress.entries() for record in entry.records}
    lines = _read(path)
    before = {entry.main.uid: _target(entry) for entry in entries.values()}
    skipped: list[dict] = []
    changed: dict[str, list[Line]] = defaultdict(list)  # 代表的編號 → 改了它的列
    replaced: dict[str, str] = {}  # 代表的編號 → 會蓋掉別處修改的提醒
    times = Counter(line.id for line in lines if line.id)
    for line in lines:
        entry = entries.get(line.id)
        shown = _plain(_escape(before[entry.main.uid])) if entry else ""
        if entry and times[line.id] == 1 and not line.problem and line.target == shown:
            continue  # 和現在相同
        code = line.code if line.code.startswith(f"{progress.state.id}:") else ""
        if entry and times[line.id] == 1 and not line.problem and code == _check_code(progress, line.id, line.target):
            continue  # 匯出之後沒有動過
        if entry and line.target.strip() != SKIP and (markup := restyle(progress.by_uid[line.id], line.target, progress.styles)):
            line = replace(line, target=_plain(_escape(markup)))
            if times[line.id] == 1 and not line.problem and line.target == shown:
                continue  # 補上標記之後和現在相同，例如同一份表格再匯入一次
        if reason := _refusal(progress, line, times[line.id], entry, shown):
            skipped.append(line.skipped(reason))
        elif line.target.strip():
            changed[entry.main.uid].append(line)
            if shown.strip() and (code != _check_code(progress, line.id, shown) if code else _is_by_person(entry)):
                since = "匯出之後，這一筆在別處改過" if code else "這一筆已經由人決定過"
                replaced[entry.main.uid] = f"{since}（{_short(shown)}），會換成表格裡的譯文"

    changes, notices, is_ready, renamed = [], [], None, []
    # 名稱先套用：全部確認之後，其他文字才能匯入
    for uid in sorted(changed, key=lambda uid: (not entries[uid].is_name, entries[uid].is_variant)):
        first, *others = changed[uid]
        if any(line.target != first.target for line in others):
            numbers = "、".join(f"「{line.sheet}」第 {line.number} 列" for line in changed[uid])
            skipped += [line.skipped(f"這幾列是同一段文字，譯文卻不同，都沒有套用：{numbers}") for line in changed[uid]]
            continue
        if not entries[uid].is_name:
            if is_ready is None:
                is_ready, renamed = progress.stage() in (TEXT, DONE), progress.renamed()
            if not is_ready:
                skipped += [line.skipped("名稱還沒全部確認，先不匯入其他文字；確認名稱之後再匯入一次") for line in changed[uid]]
                continue
        record, follow = progress.by_uid[first.id], entries[uid].is_variant
        if first.target.strip() == SKIP and record.markup.strip() != SKIP:
            problems = progress.keep(record, follow=follow)
        else:
            keep = first.id in keep_simplified
            problems = progress.decide(record, first.target, follow=follow, keep_simplified=keep)
        if problems:
            skipped += [line.skipped("；".join(problems)) for line in changed[uid]]
            continue
        after = SKIP if record.status == records.SKIP else record.translation
        changes.append({"id": first.id, "before": before[uid] or None, "after": after})
        reasons = [replaced[uid]] if uid in replaced else []
        if not entries[uid].is_name and record.status == records.TRANSLATED and progress.mark_old_names(record, renamed):
            reasons.append("用到改名之前的譯名，標成待人確認")
        reasons += guardrail.notices(record.markup, after)
        notices += [{"id": first.id, "reason": reason} for reason in reasons]
    if apply and changes:
        progress.save()
    order = {name: number for number, name in enumerate(dict.fromkeys(line.sheet for line in lines))}
    skipped.sort(key=lambda item: (order[item["sheet"]], item["row"]))
    return {"changes": changes, "skipped": skipped, "notices": notices, "applied": apply}


def _refusal(progress: Progress, line: Line, times: int, entry: Entry | None, shown: str) -> str | None:
    """這一列不能套用的原因。"""
    if not line.id:
        return "沒有編號，不知道是哪一段文字"
    if times > 1:
        return f"編號 {line.id} 出現 {times} 次，這幾列都沒有套用；請只留一列"
    if not entry:
        if line.id in progress.by_uid:
            reason = progress.view(progress.by_uid[line.id])["reason"]
            return f"這段文字不能修改：{reason}" if reason else "這段文字不需要翻譯"
        return f"這張地圖沒有編號 {line.id}；可能是別張地圖、舊版的表格，或編號被改過"
    if line.problem:
        return line.problem
    if not line.target.strip():
        return "譯文是空白，保留原有的譯文" if shown else None
    current = progress.by_uid[line.id].markup
    if line.source is not None and _squeezed(line.source) != _squeezed(_plain(_escape(current))):
        return "原文和目前的地圖不同，可能是排序時錯開了，或地圖改版過；請重新匯出再改"
    return None


def _is_by_person(entry: Entry) -> bool:
    return entry.main.by == records.PERSON or entry.main.confirmed or bool(entry.name and entry.name.confirmed)


def _short(text: str) -> str:
    text = _squeezed(text)
    return f"{text[:30]}…" if len(text) > 30 else text


def _squeezed(text: str) -> str:
    return " ".join(text.split())


def _read(path: Path) -> list[Line]:
    if path.suffix.lower() != ".xlsx":
        raise WorkspaceError(f"只能匯入 .xlsx；其他格式請先在 Excel 另存成 Excel 活頁簿（.xlsx）：{path.name}")
    data = _read_file(path)
    try:
        with zipfile.ZipFile(io.BytesIO(data)) as file:
            if sum(item.file_size for item in file.infolist()) > MAX_BYTES:
                raise WorkspaceError(f"表格太大，沒有匯入：{path.name}")
        book = load_workbook(io.BytesIO(data), read_only=True)
        found = {sheet.title: _rows(sheet) for sheet in book.worksheets}
    except _UNREADABLE as error:
        raise WorkspaceError(f"讀不懂這個表格，請用 Excel 開啟後另存成 .xlsx 再試：{path.name}") from error
    lines, is_table = [], False
    for title, rows in found.items():
        header = [_text(value) for value, _ in rows[0]] if rows else []
        missing = [column for column in (ID, TARGET) if column not in header]
        if missing and title not in (NAMES, TEXTS):
            continue  # 使用者自己加的工作表
        if missing:
            columns = "、".join(f"「{column}」" for column in missing)
            raise WorkspaceError(f"「{title}」工作表的第一列少了{columns}欄，整份都沒有匯入；請重新匯出再改")
        if repeated := [column for column in (ID, TARGET) if header.count(column) > 1]:
            raise WorkspaceError(f"「{title}」工作表有兩個「{repeated[0]}」欄，整份都沒有匯入；請只留一個")
        is_table = True
        lines += _lines(title, header, rows)
    if not is_table:
        raise WorkspaceError(f"這個檔案沒有「{ID}」和「{TARGET}」欄，不是匯出的表格：{path.name}")
    return lines


def _read_file(path: Path) -> bytes:
    try:
        if path.is_file() and path.stat().st_mode & 0o200:
            with path.open("r+b"):  # Excel 開著時還讀得到，但內容可能不是最新的
                pass
        return path.read_bytes()
    except FileNotFoundError as error:
        raise WorkspaceError(f"找不到檔案：{path}") from error
    except PermissionError as error:
        raise WorkspaceError(CLOSE_FIRST.format(path)) from error


def _rows(sheet) -> list[list[tuple[object, str]]]:
    """每一格的內容與型別；空的列也保留，列號才會和 Excel 相同。"""
    sheet.reset_dimensions()  # 有些程式寫的範圍不正確
    return [[(cell.value, cell.data_type if cell.value is not None else "s") for cell in row] for row in sheet.iter_rows()]


def _lines(title: str, header: list[str], rows: list) -> Iterator[Line]:
    columns = {name: header.index(name) for name in (ID, SOURCE, TARGET, CHECK) if name in header}
    for number, row in enumerate(rows[1:], 2):
        cells = {name: row[index] if index < len(row) else (None, "s") for name, index in columns.items()}
        uid, (target, kind) = _text(cells[ID][0]).strip(), cells[TARGET]
        if not uid and not _text(target).strip():
            continue
        problem = None
        if kind != "s":
            what = {"n": "數字", "d": "日期", "b": "TRUE 或 FALSE", "f": "公式"}.get(kind, "錯誤值")
            problem = f"譯文那一格變成了{what}，請設成文字格式再重新輸入"
        source = _text(cells[SOURCE][0]) if SOURCE in cells else None
        code = _text(cells[CHECK][0]) if CHECK in cells else ""
        yield Line(title, number, uid, _text(target), source, code, problem)


def _text(value: object) -> str:
    return "" if value is None else _plain(str(value))
