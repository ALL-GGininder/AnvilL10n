"""重建 workspaces/demo_* 測試工作區；已存在的 demo 工作區會先刪除。"""

import tempfile
from pathlib import Path

from build_maps import IDS, build

from anvill10n.workspace import remove_tree, scan

WORKSPACES = Path(__file__).resolve().parent.parent / "workspaces"


def main() -> None:
    for map_id in IDS:
        name = "demo_" + map_id.split("_", 1)[1]
        remove_tree(WORKSPACES / name)
        with tempfile.TemporaryDirectory() as folder:
            result = scan(build(map_id, Path(folder)), WORKSPACES, name)
        print(f"{result.path.name}：{result.level.version}（{result.level.profile.id}），{result.files} 個檔案")


if __name__ == "__main__":
    main()
