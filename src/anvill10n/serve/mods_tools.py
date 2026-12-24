"""模組翻譯的介面工具（serve --kind mods --mode ui）。

譯文的清單、修改、確認與表格和地圖用同一套程式，只有說明不同。
"""

from pathlib import Path
from typing import Annotated, Any, Literal

from pydantic import Field

from anvill10n.build import snapshots
from anvill10n.build.pack import build_pack as make_pack
from anvill10n.common.errors import WorkspaceError
from anvill10n.extract.mods import community_texts, read_mods
from anvill10n.profiles import RELEASES, release_for
from anvill10n.serve.agent_tools import official_for
from anvill10n.serve.service import Job, Service
from anvill10n.serve.ui_tools import absolute, limited, listed
from anvill10n.translate import mods as projects
from anvill10n.translate import table
from anvill10n.translate.mods import ModProject
from anvill10n.translate.progress import Progress
from anvill10n.translate.reading import Reading
from anvill10n.workspace import read_manifest

Expected = Annotated[str | None, Field(description="要寫入的專案名稱；目前選的不是它時拒絕，不寫入。省略時不核對")]


def versions() -> list[str]:
    """可以選的遊戲版本，新的在前。"""
    return [release.name for release in reversed(RELEASES)]


def add_mods_tools(tool, service: Service) -> None:
    def progress_of(job: Job, first: int, last: int):
        def notify(done: int, total: int) -> None:
            job.report(f"讀取模組（{done}／{total}）", first + (last - first) * done // max(total, 1))

        return notify

    @tool
    def list_workspaces() -> dict[str, Any]:
        """模組翻譯的專案。"""
        return {"workspaces": listed(service)}

    @tool
    def select_workspace(name: str) -> dict[str, Any]:
        """換成另一個專案；AI 助理下一次呼叫也會跟著換。"""
        service.select(name)
        return {"workspace": name}

    @tool
    def inspect_mods(paths: list[str]) -> dict[str, Any]:
        """看看選的模組，不建立專案。paths 是 mods 資料夾、整合包的資料夾，或好幾個 jar。"""

        def work(job: Job) -> dict:
            found = read_mods((absolute(path, "模組的位置") for path in paths), progress_of(job, 0, 95))
            texts, _ = projects.survey(found.mods)
            return {
                "version": found.version, "name": found.name, "jars": found.jars, "mods": len(found.mods),
                "missing": sum(text.state == projects.MISSING for text in texts), "versions": versions(),
            }  # fmt: skip

        return {"job": service.start(work).name}

    @tool
    def import_mods(
        paths: list[str], version: str, name: str | None = None, community_pack: str | None = None
    ) -> dict[str, Any]:
        """讀取模組並建立專案；不會改到模組。version 是遊戲版本。

        community_pack 是社群的繁中資源包（例如 RPMTW），只用來知道哪些已經有人翻好，不會放進成品。
        """

        def work(job: Job) -> dict:
            release = projects.release_named(version)
            community = community_texts(absolute(community_pack, "資源包的位置")) if community_pack else None
            sources = [absolute(path, "模組的位置") for path in paths]
            found = read_mods(sources, progress_of(job, 0, 70))
            job.report("整理文字", 75)
            path = projects.create(found, sources, service.root, release, name, community)
            mods = projects.load_mods(path)["mods"]
            return {
                "workspace": path.name, "map_name": found.name, "version": release.name, "mods": len(mods),
                "missing": sum(mod["missing"] for mod in mods), "warnings": read_manifest(path)["warnings"],
            }  # fmt: skip

        return {"job": service.start(work).name}

    @tool
    def reload_mods(
        paths: list[str] | None = None, version: str | None = None, community_pack: str | None = None, workspace: Expected = None
    ) -> dict[str, Any]:
        """模組增加、更新或移除之後重新讀取。英文沒變的譯文都留著；不用 AI。

        省略的項目照原來的。中途失敗時專案維持原狀。
        """
        path = service.selected(workspace)

        def work(job: Job) -> dict:
            manifest = read_manifest(path)
            release = projects.release_named(version or manifest["version"])
            community = community_texts(absolute(community_pack, "資源包的位置")) if community_pack else None
            sources = [absolute(item, "模組的位置") for item in paths or manifest["source"]["paths"]]
            found = read_mods(sources, progress_of(job, 0, 60))
            job.report("和之前的譯文比對", 65)
            with service.locked(path):
                snapshots.capture(path, (), snapshots.BEFORE_RELOAD, reuse=True)
                return ModProject(path).reload(found, sources, release, official_for(path), community)

        return {"job": service.start(work).name}

    @tool
    def mods_source() -> dict[str, Any]:
        """模組的位置、遊戲版本和可以換的版本。outdated 是模組改變了，還沒有重新讀取。"""
        path = service.selected()
        manifest = read_manifest(path)
        return {
            "paths": manifest["source"]["paths"], "version": manifest["version"], "versions": versions(),
            "outdated": projects.outdated(path),
        }  # fmt: skip

    @tool
    def list_mods(query: str = "", offset: int = 0, limit: int = 100) -> dict[str, Any]:
        """每個模組缺多少、有沒有勾選。"""
        current = service.read()
        found = projects.list_mods(current.workspace, current.found, query)
        start = max(0, offset)
        return {
            "total": len(found), "items": found[start : start + limited(limit)],
            "include_same": projects.load_mods(current.workspace)["include_same"],
        }  # fmt: skip

    @tool
    def choose_mods(
        ids: list[str] | None = None, top: int | None = None, all: bool = False, include_same: bool | None = None,
        preview: bool = False, workspace: Expected = None,
    ) -> dict[str, Any]:  # fmt: skip
        """換成勾選這些模組：ids 是完整的清單；top 是缺最多的幾個；all 是全部。已經翻好的都留著。

        include_same 是連附了繁中、內容卻還是英文的也要翻；省略時照原來的。
        preview 是只看會有幾筆、大約幾批，不改變任何東西。
        """
        path = service.selected(workspace)
        with service.locked(path):
            service.selected(path.name)
            project = ModProject(path)
            answer = project.choose(official_for(path), ids, top, all, include_same, preview)
            return answer | {"batches": service.estimator.batches(project, official_for(path))}

    @tool
    def skip_terms(workspace: Expected = None) -> dict[str, Any]:
        """還沒確認的常用詞都不用，直接翻其他文字。"""
        path = service.selected(workspace)
        with service.locked(path):
            service.selected(path.name)
            project = ModProject(path)
            return {"skipped": project.skip_terms(), "stage": project.stage()}

    @tool
    def list_texts(
        filter: Literal["all", "pending", "person", "failed", "translated", "skipped"] = "all",
        kind: Literal["name", "text"] | None = None,
        query: str = "",
        offset: int = 0,
        limit: int = 100,
        mod: str | None = None,
    ) -> dict[str, Any]:
        """文字清單，可以篩選與搜尋。kind 是 name 時是常用詞；mod 只列出這個模組的。沒有勾選的模組不列。"""
        return service.read().texts(filter, kind, query, offset, limited(limit), mod=mod)

    @tool
    def edit_text(
        id: str, translation: str, base_version: str, keep_simplified: bool = False, workspace: Expected = None
    ) -> dict[str, Any]:
        """使用者修改一筆譯文；base_version 是看到的那一筆的 version。英文相同的名稱會一起改。

        因為簡體字被退回，而使用者確認用字正確時，keep_simplified 填 true 再存一次。
        """
        return service.change(lambda current: current.edit(id, translation, base_version, keep_simplified), workspace)

    @tool
    def set_status(
        ids: list[str],
        action: Literal["confirm", "release", "skip", "unskip", "separate", "join"],
        workspace: Expected = None,
    ) -> dict[str, Any]:
        """confirm 同意譯文；release 交還給 Agent 重翻；skip 不翻譯；unskip 恢復翻譯。

        separate 讓這幾個名稱單獨翻譯，不和英文相同的一起改；join 併回去。
        """
        return service.change(lambda current: {"changed": current.set_status(ids, action)}, workspace)

    @tool
    def confirm_names(ids: list[str] | None = None, all: bool = False, workspace: Expected = None) -> dict[str, Any]:
        """確認常用詞的譯法；全部確認（或略過）後才會開始翻譯其他文字。"""
        if not ids and not all:
            raise WorkspaceError("請指定要確認的常用詞，或用 all 確認全部")

        def confirm(current: Progress) -> dict:
            return {"confirmed": current.confirm_names(None if all else ids), "stage": current.stage()}

        return service.change(confirm, workspace)

    @tool
    def list_names(offset: int = 0, limit: int = 100, query: str = "") -> dict[str, Any]:
        """常用詞清單。"""
        return service.read().name_list(query, offset, limited(limit))

    @tool
    def build_pack(path: str, replace: bool = False, workspace: Expected = None) -> dict[str, Any]:
        """把翻好的文字做成資源包（.zip）。還沒翻的不會放進去，遊戲裡會顯示英文。

        已經有同名檔案，而使用者同意取代時，replace 填 true。
        """
        source, target = service.selected(workspace), absolute(path, "資源包的位置")

        def work(job: Job) -> dict:
            job.report("整理譯文", 20)
            with service.locked(source):
                snapshots.capture(source, (), snapshots.PACKED, reuse=True)
                snapshots.prune(source)
            current = Reading(source)
            manifest = read_manifest(source)
            names = {mod["id"]: mod["name"] for mod in projects.load_mods(source)["mods"]}
            job.report("寫入資源包", 60)
            done = make_pack(current.found, release_for(manifest["data_version"]), manifest["name"], names, target, replace=replace)
            return {"path": str(done.path), "mods": done.mods, "entries": done.entries, "untranslated": done.untranslated}

        return {"job": service.start(work).name}

    @tool
    def export_table(path: str, workspace: Expected = None) -> dict[str, Any]:
        """把要翻譯的文字匯出成 Excel 表格（.xlsx），取代已有的檔案。常用詞還沒全部確認時只有常用詞（names_only）。"""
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
        """每次建立資源包、重新讀取模組時保存的狀態，新的在前。"""
        found = snapshots.list_all(service.selected())
        return {"snapshots": [{"id": s.id, "time": s.time, "note": s.note, "translated": s.translated} for s in found]}

    @tool
    def restore(id: str, workspace: Expected = None) -> dict[str, Any]:
        """換回當時的譯文與勾選；目前的狀態會先存成新的一份。之後要再建立一次資源包。"""
        path = service.selected(workspace)
        snapshots.get(path, id)

        def work(job: Job) -> dict:
            job.report("換回當時的譯文", 30)
            with service.locked(path):
                snapshots.restore_texts(path, id)
            return {"translated": Reading(path).summary()["counts"]["translated"]}

        return {"job": service.start(work).name}

    @tool
    def job_status(job: str) -> dict[str, Any]:
        """匯入、重新讀取、建立資源包等工作的進度與結果。"""
        if job not in service.jobs:
            raise WorkspaceError(f"沒有這個工作：{job}；元件重新啟動後，先前的工作不會保留")
        return service.jobs[job].view()
