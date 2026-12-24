"""產生成品：每次都從原圖重新組出整張地圖，成功才換掉舊的。

輸入只有五樣：原圖、譯文、名稱表、確認過的重畫圖片、選擇的批次；同樣的輸入一定得到逐檔
相同的成品。成品只存和原圖不同的檔案，匯出時再和原圖合在一起。

檢查發現新問題、中斷或失敗時，舊的成品不變；留下的暫存資料夾由 workspace.build_lock 清掉。
"""

import errno
import json
import shutil
import time
from collections.abc import Callable, Collection
from dataclasses import dataclass, field
from pathlib import Path

from anvill10n import __version__
from anvill10n import workspace as workspaces
from anvill10n.build import snapshots
from anvill10n.build.checking import REPORT, Report, save_report, validate
from anvill10n.build.patch import BATCHES, Patcher, parse_pairs
from anvill10n.build.snapshots import Snapshot
from anvill10n.common.errors import WorkspaceError, explained
from anvill10n.common.files import remove, remove_tree, rename, temporary_folder
from anvill10n.extract import GRAPH
from anvill10n.media import pictures
from anvill10n.translate.progress import Progress
from anvill10n.workspace import BUILD, NEW, RESTORED, RESTORING, build_lock, lock, read_build, records
from anvill10n.workspace.records import STRINGS

Notify = Callable[[str, int], None]  # 說明、百分比
UNCHANGED = "舊的成品沒有變動"
MAX_SHOWN = 5  # 錯誤訊息最多列出幾個問題


class CheckFailed(WorkspaceError):
    """新的成品沒有通過檢查，沒有換上。"""

    def __init__(self, report: Report) -> None:
        self.report = report
        found = report.new_issues
        lines = [f"{issue.file}:{issue.line}：{issue.message}" for issue in found[:MAX_SHOWN]]
        more = [f"……另有 {len(found) - MAX_SHOWN} 個"] if len(found) > MAX_SHOWN else []
        super().__init__("\n".join([
            f"檢查發現 {len(found)} 個新問題，所以沒有換上新的成品，{UNCHANGED}。"
            f"請修改相關的譯文，或把它們改成不翻譯，再產生一次。完整報告在工作區的 {REPORT}",
            *lines, *more,
        ]))  # fmt: skip


@dataclass
class BuildResult:
    files: list[str]  # 和原圖不同的檔案
    written: int  # 寫入的譯文筆數
    kept_english: list[dict]  # 整組保留英文的名稱，以及放不回去的譯文：name、reason
    seconds: float
    report: Report
    snapshot: str  # 這次使用的快照
    batches: list[int]
    failed: list[str] = field(default_factory=list)  # 這次發現放不回去的 uid


def build(
    workspace: Path,
    batches: Collection[int] | None = None,
    *,
    wait: float = 0,
    cancelled: Callable[[], bool] = lambda: False,
    notify: Notify = lambda message, percent: None,
) -> BuildResult:
    """用目前的譯文產生成品，只包含選擇的批次。只在複製輸入時鎖住譯文，之後可以繼續翻譯。

    batches 省略時是全部；上次還原後還沒換上成品的話，沿用快照當時的批次，把還原做完。
    """
    if unknown := sorted(set(batches or ()) - set(BATCHES)):
        raise WorkspaceError(f"沒有第 {unknown[0]} 批；可用的是 {'、'.join(map(str, BATCHES))}")
    started = time.monotonic()
    with explained(UNCHANGED), build_lock(workspace, wait, cancelled):
        notify("核對原圖", 5)
        _check_before(workspace)
        with lock(workspace, wait, cancelled):
            if batches is None:
                restored = snapshots.restored_batches(workspace)
                batches = list(BATCHES) if restored is None else restored
            current = Progress(workspace)
            if current.apply_names():
                current.save()
            snapshot = snapshots.capture(workspace, set(batches), snapshots.BUILT, reuse=True)
            snapshots.prune(workspace)
        return _rebuild(workspace, snapshot, _read_inputs(workspace, snapshot), started, wait, cancelled, notify)


def restore(
    workspace: Path,
    name: str,
    *,
    wait: float = 0,
    cancelled: Callable[[], bool] = lambda: False,
    notify: Notify = lambda message, percent: None,
) -> BuildResult:
    """把譯文、名稱表、圖片與批次換回快照的內容，再重新產生成品。目前的狀態會先存成新的快照。"""
    started = time.monotonic()
    with explained(UNCHANGED), build_lock(workspace, wait, cancelled):
        snapshot = snapshots.get(workspace, name)
        notify("核對原圖", 5)
        _check_before(workspace)
        contents = _read_inputs(workspace, snapshot)  # 這份快照可能是最舊的，等一下就被擠掉
        with lock(workspace, wait, cancelled, finish=False):
            if (workspace / RESTORING).exists():
                try:
                    snapshots.finish_restore(workspace)
                except WorkspaceError:
                    pass  # 上次要還原的那一份不能用了；改成還原這一份
            batches = snapshots.restored_batches(workspace) or read_build(workspace)["batches"] or list(BATCHES)
            snapshots.replace_with(workspace, snapshot, batches)
        return _rebuild(workspace, snapshot, contents, started, wait, cancelled, notify)


def _check_before(workspace: Path) -> None:
    workspaces.check_space(workspace, workspaces.verify_original(workspace))


def _read_inputs(workspace: Path, snapshot: Snapshot) -> dict[str, bytes]:
    if STRINGS not in snapshot.files:
        raise WorkspaceError("還沒有抽取文字，請先執行 extract")
    return snapshots.read_all(workspace, snapshot)


def _rebuild(
    workspace: Path, snapshot: Snapshot, contents: dict[str, bytes], started: float,
    wait: float, cancelled: Callable[[], bool], notify: Notify,
) -> BuildResult:  # fmt: skip
    new = workspace / NEW
    if new.exists() and read_build(workspace, new)["inputs"] == _identity(workspace, snapshot):
        report = validate(workspace, new, records.parse(contents[STRINGS]))  # 上次做好了，只是沒換上
    else:
        remove_tree(new)
        report = _write(workspace, snapshot, contents, notify)
    save_report(workspace, report)
    if report.new_issues:
        remove_tree(new)
        raise CheckFailed(report)
    notify("換上新的成品", 95)
    workspaces.swap_in(workspace)
    with explained("新的成品已經換上，但後續的紀錄沒有存好"):
        remove(workspace / RESTORED)
        info = read_build(workspace)
        if info["failed"]:
            with lock(workspace, wait, cancelled):
                _mark_failed(workspace, info["failed"], contents[STRINGS])
    return BuildResult(
        list(info["files"]), len(info["written"]), info["kept_english"],
        round(time.monotonic() - started, 1), report, snapshot.id, info["batches"], info["failed"],
    )  # fmt: skip


def _write(workspace: Path, snapshot: Snapshot, contents: dict[str, bytes], notify: Notify) -> Report:
    """在暫存資料夾組出成品並檢查，完成後放到 built.new。"""
    found = records.parse(contents[STRINGS])
    patcher = Patcher(workspace, found, parse_pairs(contents[GRAPH]) if GRAPH in contents else {})
    folder = temporary_folder(workspace)
    try:
        notify("寫入譯文", 15)
        composed = patcher.compose(snapshot.batches)
        images = pictures.approved(contents.get(pictures.LIST), contents.get, patcher.extractor)
        files = dict(sorted({**composed.files, **images}.items()))
        for stored, data in files.items():
            _put(folder / stored, data)
        info = {
            "inputs": _identity(workspace, snapshot),
            "batches": snapshot.batches,
            "written": composed.written,
            "kept_english": composed.kept_english,
            "failed": [record.uid for record in composed.failed],
            "files": {stored: records.sha256(data) for stored, data in files.items()},
        }
        text = json.dumps(info, ensure_ascii=False, indent=1)
        _put(folder / BUILD, f"{text}\n".encode())
        notify("檢查", 60)
        report = validate(workspace, folder, found)
        rename(folder, workspace / NEW)
    except OSError as error:
        if shutil.disk_usage(workspace).free < 1024**2:  # 磁碟滿時不一定回報空間不足
            raise OSError(errno.ENOSPC, "No space left on device") from error
        raise
    finally:
        remove_tree(folder)
    return report


def _put(path: Path, data: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)


def _identity(workspace: Path, snapshot: Snapshot) -> str:
    """這些輸入的代號；程式版本也算，新版組出來的結果可能不同。"""
    source = workspaces.read_manifest(workspace)["source"]["sha256"]
    return records.sha256("\0".join((__version__, source, snapshot.digest)).encode())


def _mark_failed(workspace: Path, uids: Collection[str], before: bytes) -> None:
    """放不回去的譯文留給人處理；建置期間已經改過的不動。"""
    old = {record.uid: record.translation for record in records.parse(before)}
    found = records.load(workspace)
    chosen = set(uids)
    for record in found:
        if record.uid in chosen and record.status == records.TRANSLATED and record.translation == old.get(record.uid):
            record.status, record.reason = records.MANUAL, records.REBUILD_FAILED
    records.save(workspace, found)


def not_built(workspace: Path) -> int:
    """已有譯文、但成品裡沒有或不同的筆數。"""
    written = read_build(workspace)["written"]
    return sum(r.status == records.TRANSLATED and written.get(r.uid) != r.translation for r in records.load(workspace))
