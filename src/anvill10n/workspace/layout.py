"""工作區裡每個檔案的位置與名稱。

工作區的結構：

    workspaces/<名稱>/
      original/       匯入時的唯讀複本，永遠不改；底下是 map、outer、packs
        map/          世界資料夾的內容；資料包與資源包的 zip 解開成同名資料夾
        outer/        來源 zip 中，世界資料夾以外的檔案
        packs/        不在存檔裡、另外指定的資源包
      built/          最近一次產生的成品：只放和原圖不同的檔案，加上 build.json
      l10n/map.json   每個檔案的 SHA-256，以及還原成原本形式需要的資訊
      snapshots/      譯文、名稱表、圖片與選項的快照，見 build/snapshots.py
      out/            匯出結果
      .lock           正在讀寫譯文的程序會鎖住它
      .build.lock     正在產生或讀取成品的程序會鎖住它

檔案的位置都寫成 map/…、outer/…、packs/…，依序到 built、original 裡找。原始地圖只讀取，不寫入。
"""

import re
from pathlib import Path

FORMAT = 2
RAW = "__raw__"  # 檔名無法直接放在磁碟上的檔案，改以編號存放
MANIFEST = "l10n/map.json"
LOCK = ".lock"
BUILD_LOCK = ".build.lock"
ORIGINAL = "original"
BUILT = "built"
NEW, OLD = "built.new", "built.old"  # 做好但還沒換上的成品、正要換掉的成品
EXPORTING = "exporting.json"  # 正在匯出的暫存資料夾在哪裡，見 locks.py 的 _clear_export
EXPORTED = "exported.json"  # 匯出過的資源包，見 exporting.py 的 _exported
RESTORING = "restoring.json"  # 還原到一半的記號，見 build/snapshots.py
SWITCHING = "switching.json"  # 正在一次換掉好幾個檔案，見 switching.py
RESTORED = "restored.json"  # 還原的批次；譯文已經換回去，但成品還沒換上
BUILD = "build.json"  # 成品的說明，放在成品資料夾裡，和成品一起換

RESERVED = re.compile(r"(con|prn|aux|nul|com[0-9¹²³]|lpt[0-9¹²³])(\..*)?", re.IGNORECASE)
_ILLEGAL = re.compile(r'[<>:"|?*\\\x00-\x1f]')


def is_usable(part: str) -> bool:
    """這個名稱能否直接當成檔名。"""
    return not (
        part in ("", ".")
        or part.casefold() == RAW
        or part[-1] in " ."
        or _ILLEGAL.search(part)
        or RESERVED.fullmatch(part)
    )


def locate(workspace: Path, stored: str, built: Path | None = None) -> Path:
    """檔案的位置：成品 built 裡有就用它，否則用原圖。"""
    if built is not None and (path := built / stored).is_file():
        return path
    return workspace / ORIGINAL / stored


def read_original(workspace: Path, stored: str) -> bytes:
    return (workspace / ORIGINAL / stored).read_bytes()
