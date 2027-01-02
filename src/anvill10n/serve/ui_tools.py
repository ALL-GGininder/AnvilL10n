"""只有工具包介面能用的工具。"""

from pathlib import Path
from typing import Annotated, Any, Literal

from pydantic import Field

from anvill10n import workspace as workspaces
from anvill10n.build import REPORT, BuildResult, Report, build, not_built, patch, restore, snapshots, validate
from anvill10n.common.errors import WorkspaceError
from anvill10n.extract import extract, extract_styles
from anvill10n.serve.service import WAIT, Job, Service
from anvill10n.translate import table
from anvill10n.translate.progress import Progress
from anvill10n.translate.reading import NAMES
from anvill10n.workspace import records

MAX_LIMIT = 500

# 寫入的工具都可以指定；介面顯示的地圖和目前選的不同時（例如另一個視窗換了地圖），不會寫錯張
Expected = Annotated[str | None, Field(description="要寫入的工作區名稱；目前選的不是它時拒絕，不寫入。省略時不核對")]


def add_ui_tools(tool, service: Service) -> None:
    @tool
    def list_workspaces() -> dict[str, Any]:
        """已匯入的地圖。"""
        return {"workspaces": listed(service)}

    @tool
    def select_workspace(name: str) -> dict[str, Any]:
        """換成另一張地圖；AI 助理下一次呼叫也會跟著換。"""
        service.select(name)
        return {"workspace": name}

    @tool
    def import_map(path: str, name: str | None = None, resource_pack: str | None = None) -> dict[str, Any]:
        """匯入地圖（世界資料夾或 zip）並抽取文字。原始地圖不會被修改。"""

        def work(job: Job) -> dict:
            def prepare(building: Path) -> None:
                job.report("抽取文字", 50)
                extract(building)

            job.report("複製地圖", 10)
            packs = [Path(resource_pack)] if resource_pack else []
            result = workspaces.scan(Path(path), service.root, name, packs, prepare)
            level, warnings = result.level, list(result.warnings)
            if level.profile.experimental:
                warnings.append("這個版本的支援是實驗性的")
            return {
                "workspace": result.path.name, "map_name": level.name, "version": level.version,
                "total": Progress(result.path).summary()["counts"]["total"], "warnings": warnings,
            }  # fmt: skip

        return {"job": service.start(work).name}

    @tool
    def add_styles(workspace: Expected = None) -> dict[str, Any]:
        """替舊版建立的地圖補上顏色（progress 的 styles 是 missing 時）。只重新讀取原始地圖，不改變譯文。"""
        path = service.selected(workspace)

        def work(job: Job) -> dict:
            job.report("讀取原始地圖的顏色", 20)
            return {"styles": extract_styles(path)}

        return {"job": service.start(work).name}

    @tool
    def list_texts(
        filter: Literal["all", "pending", "person", "failed", "translated", "skipped", "hidden"] = "all",
        kind: Literal["name", "text"] | None = None,
        query: str = "",
        offset: int = 0,
        limit: int = 100,
    ) -> dict[str, Any]:
        """文字清單，可以篩選與搜尋。hidden 是因為玩家名稱沒有送給 AI 的；只有介面看得到原文。"""
        return service.read().texts(filter, kind, query, offset, limited(limit), revealed=True)

    @tool
    def edit_text(
        id: str, translation: str, base_version: str, keep_simplified: bool = False, workspace: Expected = None
    ) -> dict[str, Any]:
        """使用者修改一筆譯文；base_version 是看到的那一筆的 version。

        名稱有好幾種樣式時可以只給純文字，標記會照原文補上，並回傳 restyled。因為簡體字被退回，而使用者
        確認用字正確時，keep_simplified 填 true 再存一次。
        """
        return service.change(lambda current: current.edit(id, translation, base_version, keep_simplified), workspace)

    @tool
    def set_status(
        ids: list[str],
        action: Literal["confirm", "release", "skip", "unskip", "separate", "join"],
        allow_names: bool = False,
        workspace: Expected = None,
    ) -> dict[str, Any]:
        """confirm 同意譯文；release 交還給 Agent 重翻；skip 不翻譯；unskip 恢復翻譯。

        separate 把這幾處名稱標成例外（同名但意思不同，各自有譯名）；join 併回同名的。
        release 遇到含有玩家名稱的：使用者自己填過的只會遮回去，hidden 是筆數；還遮著的不會改變，names 是筆數，
        使用者確認可以把名稱交給 AI 之後，加上 allow_names 再呼叫一次。
        """

        def change(current: Progress) -> dict:
            if action == "release":
                return current.release(ids, allow_names=allow_names)
            return {"changed": current.set_status(ids, action)}

        return service.change(change, workspace)

    @tool
    def confirm_names(ids: list[str] | None = None, all: bool = False, workspace: Expected = None) -> dict[str, Any]:
        """確認名稱的譯名；全部確認後才會開始翻譯其他文字。"""
        if not ids and not all:
            raise WorkspaceError("請指定要確認的名稱，或用 all 確認全部")

        def confirm(current: Progress) -> dict:
            return {"confirmed": current.confirm_names(None if all else ids), "stage": current.stage()}

        return service.change(confirm, workspace)

    @tool
    def list_names(offset: int = 0, limit: int = 100, query: str = "") -> dict[str, Any]:
        """名稱清單；同名的只列一次。"""
        return service.read().name_list(query, offset, limited(limit))

    @tool
    def _build(batches: list[int] | None = None, workspace: Expected = None) -> dict[str, Any]:
        """從原始地圖重新產生：寫入指定的批次，檢查沒有新問題才換掉舊的。

        batches 省略時是全部；上次還原沒有做完時，是還原的那幾批。
        """
        if unknown := sorted(set(batches or ()) - set(patch.BATCHES)):
            raise WorkspaceError(f"沒有第 {unknown[0]} 批；可用的是 {'、'.join(map(str, patch.BATCHES))}")
        path = service.selected(workspace)  # 工作開始後固定在這張地圖，之後換地圖也不影響

        def work(job: Job) -> dict:
            return _built(build(path, batches, wait=WAIT, cancelled=service.closing.is_set, notify=job.report))

        return {"job": service.start(work).name}

    @tool
    def check() -> dict[str, Any]:
        """檢查最近一次產生的地圖。leftovers 是殘留英文清單：程式無法翻譯、會留在地圖裡的英文與原因。"""
        path = service.selected()
        with service.building(path):
            report = validate(path)
            return {**_problems(report), "leftovers": report.leftovers}

    @tool
    def export(path: str, replace: bool = False, workspace: Expected = None) -> dict[str, Any]:
        """把最近一次產生的地圖匯出成原本的形式（資料夾或 zip）。

        不會覆蓋已有的東西；使用者同意取代時，replace 填 true，只能取代 zip 檔，不能是原始地圖。
        """
        source, target = service.selected(workspace), Path(path)
        if not target.is_absolute():
            raise WorkspaceError("匯出位置要用完整路徑")

        def work(job: Job) -> dict:
            job.report("匯出", 20)
            out = workspaces.export(source, target, WAIT, replace=replace, cancelled=service.closing.is_set)
            files = sum(item.is_file() for item in out.rglob("*")) if out.is_dir() else 1
            return {"path": str(out), "files": files, "not_built": not_built(source)}

        service.exporting = service.start(work)
        return {"job": service.exporting.name}

    @tool
    def export_table(path: str, workspace: Expected = None) -> dict[str, Any]:
        """把要翻譯的文字匯出成 Excel 表格（.xlsx），取代已有的檔案。名稱還沒全部確認時只有名稱（names_only）。"""
        target = absolute(path)
        return service.change(lambda current: table.export_table(current, target), workspace)

    @tool
    def import_table(
        path: str, apply: bool = False, keep_simplified: list[str] | None = None, workspace: Expected = None
    ) -> dict[str, Any]:
        """匯入改過譯文的表格。apply 是 false 時只預覽會改變哪些；套用後視同使用者改過的譯文。

        keep_simplified 是因為簡體字被退回，而使用者確認用字正確的那幾筆的 id。
        """
        target = absolute(path)
        if not apply:
            current = Progress(service.selected(workspace))  # 預覽也會改動內容，只是不存檔，所以不能用 read
            return table.import_table(current, target, False, keep_simplified or ())
        return service.change(lambda current: table.import_table(current, target, True, keep_simplified or ()), workspace)

    @tool
    def list_snapshots() -> dict[str, Any]:
        """每次產生地圖時保存的狀態，新的在前。"""
        found = snapshots.list_all(service.selected())
        return {"snapshots": [{"id": s.id, "time": s.time, "note": s.note, "translated": s.translated} for s in found]}

    @tool
    def _restore(id: str, workspace: Expected = None) -> dict[str, Any]:
        """換回快照當時的譯文、名稱、圖片與批次，並重新產生地圖；目前的狀態會先存成新的快照。"""
        path = service.selected(workspace)
        snapshots.get(path, id)

        def work(job: Job) -> dict:
            return _built(restore(path, id, wait=WAIT, cancelled=service.closing.is_set, notify=job.report))

        return {"job": service.start(work).name}

    @tool
    def job_status(job: str) -> dict[str, Any]:
        """匯入、寫入、匯出等工作的進度與結果。"""
        if job not in service.jobs:
            raise WorkspaceError(f"沒有這個工作：{job}；元件重新啟動後，先前的工作不會保留")
        return service.jobs[job].view()


def listed(service: Service) -> list[dict[str, Any]]:
    """這個資料夾裡的地圖，或模組翻譯的專案。"""
    selected = service.selected_name()
    found = []
    for manifest in sorted(service.root.glob(f"*/{workspaces.MANIFEST}")):
        path = manifest.parents[1]
        try:
            service.path_of(path.name)
            info = workspaces.read_manifest(path)
        except (WorkspaceError, OSError, ValueError, TypeError, KeyError):
            continue  # 不是這個工具建立的
        summary, problem = {"stage": NAMES, "counts": {"translated": 0, "total": 0}}, None
        try:
            summary = Progress(path).summary()
        except WorkspaceError as error:
            if not (path / records.STRINGS).exists():
                continue  # 還沒有抽取文字
            problem = str(error)  # 紀錄損壞；仍然列出來，才能還原
        except (OSError, ValueError, TypeError, KeyError):
            continue
        found.append(
            {
                "name": path.name, "map_name": info["name"], "version": info["version"], "form": info["source"]["kind"],
                "stage": summary["stage"],
                "translated": summary["counts"]["translated"], "total": summary["counts"]["total"],
                "selected": path.name == selected, "problem": problem,
            }
        )  # fmt: skip
    return found


def absolute(path: str, what: str = "表格的位置") -> Path:
    target = Path(path)
    if not target.is_absolute():
        raise WorkspaceError(f"{what}要用完整路徑：{path}")
    return target


def limited(limit: int) -> int:
    return max(1, min(limit, MAX_LIMIT))


def _built(result: BuildResult) -> dict:
    return {
        "written": result.written,
        "kept_english": result.kept_english,
        "changed_files": len(result.files),
        "seconds": result.seconds,
        "report": _problems(result.report),
    }


def _problems(report: Report) -> dict:
    existing = len(report.issues) - len(report.new_issues)
    warnings = list(report.notices)
    if existing:
        warnings.append(f"原圖就有 {existing} 個問題，不是翻譯造成的；細節在工作區的 {REPORT}")
    return {
        "errors": [f"{issue.file}:{issue.line}：{issue.message}" for issue in report.new_issues],
        "warnings": warnings,
    }
