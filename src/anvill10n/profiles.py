"""由 level.dat 的 DataVersion 判斷文字格式與存檔的資料夾結構。

DataVersion 來源：Mojang client jar 內的 version.json（1.19.3、1.21.4、1.21.7、1.21.8、
1.21.10、26.1 已在本機核對）；其餘版本取自 https://github.com/misode/mcmeta 的
summary 分支，該資料由各版本的 version.json 彙整而成（2026-12-22 查詢）。

26.1 的資料夾結構取自 26.1 client jar 的 LevelResource 與 util.filefix 類別。
"""

from dataclasses import dataclass
from typing import Literal

from anvill10n.nbt import NbtError, read_gzip


class UnsupportedVersion(Exception):
    """地圖版本不在支援範圍，或無法辨識。"""


@dataclass(frozen=True)
class Profile:
    id: str
    releases: str
    first: int  # 第一個與最後一個支援的 DataVersion，都包含在內
    last: int
    text_format: Literal["json", "snbt"]
    resource_pack: str = "resources.zip"
    scoreboard: str = "data/scoreboard.dat"
    player_data: str = "playerdata"
    overworld: str = ""  # region、entities 所在的資料夾；空字串代表世界根目錄
    experimental: bool = False


PROFILES = (
    Profile("legacy", "1.19.3～1.20.4", 3218, 3700, "json"),
    Profile("component_json", "1.20.5～1.21.4", 3837, 4189, "json"),
    Profile("component_snbt", "1.21.5～1.21.11", 4325, 4671, "snbt"),
    Profile(
        "modern_layout",
        "26.1～26.4.1",
        4786,
        5141,
        "snbt",
        resource_pack="resourcepacks/resources.zip",
        scoreboard="data/minecraft/scoreboard.dat",
        player_data="players/data",
        overworld="dimensions/minecraft/overworld",
        experimental=True,
    ),
)


@dataclass(frozen=True)
class LevelInfo:
    name: str
    version: str
    data_version: int
    profile: Profile


def detect(data_version: int) -> Profile:
    for profile in PROFILES:
        if profile.first <= data_version <= profile.last:
            return profile
    if data_version < PROFILES[0].first:
        reason = "版本太舊"
    elif data_version > PROFILES[-1].last:
        reason = "版本比這個工具認識的還新"
    else:
        reason = "這是兩種格式之間的快照版"
    supported = "、".join(profile.releases for profile in PROFILES)
    raise UnsupportedVersion(f"{reason}（DataVersion {data_version}）。支援的版本：{supported}")


def read_level(data: bytes) -> LevelInfo:
    """讀取 level.dat 的內容。"""
    try:
        level = read_gzip(data).get("Data")
    except NbtError as error:
        raise UnsupportedVersion(f"level.dat 無法讀取：{error}") from error
    if not isinstance(level, dict):
        raise UnsupportedVersion("level.dat 沒有 Data，可能不是 Java 版地圖")
    data_version = level.get("DataVersion")
    if not isinstance(data_version, int):
        raise UnsupportedVersion("level.dat 沒有 DataVersion，地圖版本早於 1.9 或檔案損壞")
    version = level.get("Version")
    return LevelInfo(
        name=str(level.get("LevelName", "")),
        version=str(version.get("Name", "")) if isinstance(version, dict) else "",
        data_version=data_version,
        profile=detect(data_version),
    )
