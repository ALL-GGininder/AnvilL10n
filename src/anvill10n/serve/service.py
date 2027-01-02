"""兩種模式共用的狀態：目前的工作區、鎖、背景工作與錯誤訊息。"""

import json
import re
import threading
import traceback
from collections.abc import Callable
from dataclasses import dataclass, field
from pathlib import Path

from anvill10n import workspace as workspaces
from anvill10n.common.errors import Busy, WorkspaceError, describe
from anvill10n.common.files import read_shared, write_atomic
from anvill10n.common.game import MinecraftNotFound
from anvill10n.extract import players
from anvill10n.profiles import UnsupportedVersion
from anvill10n.translate.estimating import Estimator
from anvill10n.translate.progress import Progress
from anvill10n.translate.reading import Reading, contents_key

NAME = "anvill10n"
PROTOCOL = 1
SELECTED = "selected.json"  # 工具包目前選的工作區；agent 模式每次呼叫都重讀
WAIT = 30  # 工作區被占用時最多等幾秒；MCP 用戶端通常 60 秒逾時
CLEANING = 8  # 關閉時最多等匯出清理幾秒；主程式等 10 秒就會強制結束

NOT_SELECTED = "請先在工具包裡選一張地圖"
NO_PROJECT = "請先在工具包的「模組翻譯」選一個專案"
PRIVATE_NAME = "（名稱可能含有玩家名稱，不顯示）"
_EXPECTED = (WorkspaceError, UnsupportedVersion, MinecraftNotFound)


class WorkspaceChanged(WorkspaceError):
    """目前選的不是呼叫的人以為的那張地圖。"""

    code = "workspace_changed"

    def __init__(self, wanted: str, selected: str, what: str = "地圖") -> None:
        super().__init__(f"目前選的{what}是「{selected}」，不是「{wanted}」，所以沒有寫入任何內容。請重新整理，選回「{wanted}」再試")
        self.workspace = selected


@dataclass
class Job:
    """背景執行的工作：匯入、產生地圖、匯出、還原。"""

    state: str = "running"
    message: str = "準備中"
    percent: int = 0
    result: dict | None = None
    error: str | None = None
    code: str | None = None  # 錯誤的固定代碼；workspace 是和錯誤有關的工作區
    workspace: str | None = None

    def report(self, message: str, percent: int) -> None:
        self.message, self.percent = message, percent

    def view(self) -> dict:
        content = {"state": self.state, "message": self.message, "percent": self.percent}
        return content | {key: value for key in ("result", "error", "code", "workspace") if (value := getattr(self, key)) is not None}


@dataclass
class Service:
    """兩種模式共用的狀態。root 是工作區的上層資料夾；fixed 固定使用其中一個工作區。"""

    mode: str
    root: Path
    fixed: str | None = None
    jobs: dict[str, Job] = field(default_factory=dict)
    starting: threading.Lock = field(default_factory=threading.Lock)
    closing: threading.Event = field(default_factory=threading.Event)
    exporting: threading.Thread | None = None
    reading: threading.Lock = field(default_factory=threading.Lock)
    latest: tuple[tuple, Reading] | None = None  # 上次查詢讀到的內容，以及當時檔案的樣子
    kind: str = "map"  # map 或 mods；兩種的 root 不同，各自只看得到自己的
    estimator: Estimator = field(default_factory=Estimator)

    def __post_init__(self) -> None:
        self.root = self.root.resolve()

    @property
    def is_mods(self) -> bool:
        return self.kind == "mods"

    # ------------------------------------------------------------ 工作區

    def path_of(self, name: str) -> Path:
        if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]{0,63}", name):
            raise WorkspaceError(f"工作區名稱不正確：{name}")
        path = self.root / name
        # 連結可能指到別的地方，不跟著走
        if path.resolve() != path or not (path / workspaces.MANIFEST).is_file():
            raise WorkspaceError(f"找不到工作區：{name}；請重新整理清單，或重新匯入{'模組' if self.is_mods else '地圖'}")
        if workspaces.is_mods(path) != self.is_mods:  # 使用者把兩種放在同一個資料夾
            raise WorkspaceError(f"這不是{'模組翻譯的專案' if self.is_mods else '地圖'}：{name}")
        return path

    def selected_name(self) -> str | None:
        if self.fixed:
            return self.fixed
        try:
            name = json.loads(read_shared(self.root / SELECTED))["workspace"]
        except (OSError, ValueError, KeyError, TypeError):
            return None
        return name if isinstance(name, str) else None

    def selected(self, expected: str | None = None) -> Path:
        """目前的工作區；給了 expected 而不是同一個時拒絕。"""
        name = self.selected_name()
        try:
            path = self.path_of(name) if name else None
        except WorkspaceError:
            path = None
        if path is None:
            raise WorkspaceError(NO_PROJECT if self.is_mods else NOT_SELECTED)
        if expected is not None and path.name.casefold() != expected.casefold():
            raise WorkspaceChanged(expected, path.name, "專案" if self.is_mods else "地圖")
        return path

    def select(self, name: str) -> None:
        self.path_of(name)
        write_atomic(self.root / SELECTED, f"{json.dumps({'workspace': name})}\n".encode())

    def locked(self, path: Path):
        """讀寫譯文時使用。"""
        return workspaces.lock(path, WAIT, self.closing.is_set)

    def building(self, path: Path):
        """讀取成品時使用。"""
        return workspaces.build_lock(path, WAIT, self.closing.is_set)

    def read(self, expected: str | None = None) -> Reading:
        """只查詢時不用等別人；檔案都是整份替換，讀到的一定完整。

        大地圖重讀一次要 0.3 秒，而介面每秒都會查詢，所以檔案沒有改變時用上次讀好的。同一份會給
        好幾個呼叫使用，不能修改；要修改時用 change，或自己建立 Progress。
        """
        path = self.selected(expected)
        with self.reading:
            key = contents_key(path)
            if key is not None and self.latest and self.latest[0] == key:
                return self.latest[1]
            self.latest = None
            current = Reading(path)
            current.names, current.styles, current.hidden_texts, current.private  # 先整理好，之後就不會再改變
            if key is not None and contents_key(path) == key:  # 讀的時候有人寫入，就不留下
                self.latest = key, current
            return current

    def change(self, action: Callable[[Progress], dict], expected: str | None = None) -> dict:
        path = self.selected(expected)
        with self.locked(path):
            if expected is not None:
                self.selected(expected)  # 等的時候可能換了地圖
            return action(Progress(path))

    # ------------------------------------------------------------ 背景工作

    def start(self, work: Callable[[Job], dict]) -> threading.Thread:
        with self.starting:
            if any(job.state == "running" for job in self.jobs.values()):
                raise WorkspaceError("另一個工作還在執行，請等它完成再試")
            name = f"job-{len(self.jobs) + 1}"
            job = self.jobs[name] = Job()
        thread = threading.Thread(target=self._work, args=(job, work), name=name, daemon=True)
        thread.start()
        return thread

    def finish(self) -> None:
        """關閉前等匯出停下來，把留在使用者資料夾裡的暫存清掉；其他工作中斷後，下次開啟會處理。"""
        if self.exporting:
            self.exporting.join(CLEANING)

    def _work(self, job: Job, work: Callable[[Job], dict]) -> None:
        try:
            result = work(job)
        except Exception as error:
            job.error = job.message = self.explain(error)
            if isinstance(error, WorkspaceError):
                job.code, job.workspace = error.code, error.workspace
            job.state = "failed"
        else:
            job.result = result
            job.report("完成", 100)
            job.state = "done"

    # ------------------------------------------------------------ 錯誤訊息

    def explain(self, error: Exception) -> str:
        """給人看的原因；沒料到的錯誤把細節寫進記錄。"""
        if isinstance(error, Busy):
            return f"這{'個專案' if self.is_mods else '張地圖'}正在使用中（例如正在寫入），等了 {WAIT} 秒還沒結束。沒有寫入任何內容，請稍後再試"
        if isinstance(error, _EXPECTED):
            message = str(error)
        elif isinstance(error, OSError):
            traceback.print_exception(error)
            message = describe(error)
        else:
            traceback.print_exception(error)
            message = f"發生沒有預期的錯誤，請再試一次；仍然失敗時請回報（{type(error).__name__}：{error}）"
        if self.mode == "agent":  # 本機路徑含有使用者的帳號名稱，不必讓模型知道
            for folder in (self.root, Path.home()):
                message = message.replace(str(folder), "…").replace(str(folder).replace("\\", "\\\\"), "…")
            name = self.selected_name()
            if name and (shown := self.shown_name(self.root / name)) != name:
                message = re.sub(re.escape(name), shown, message, flags=re.IGNORECASE)
        return message

    def shown_name(self, path: Path) -> str:
        """回傳內容裡的工作區名稱；名稱常取自檔名，可能含有玩家名稱，不必讓模型知道。"""
        return PRIVATE_NAME if self.mode == "agent" and players.in_workspace_name(path) else path.name
