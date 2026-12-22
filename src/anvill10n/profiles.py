"""由 level.dat 的 DataVersion 判斷文字格式與存檔的資料夾結構。

DataVersion 來源：Mojang client jar 內的 version.json（1.19.3、1.21.4、1.21.7、1.21.8、
1.21.10、26.1 已在本機核對）；其餘版本取自 https://github.com/misode/mcmeta 的
summary 分支，該資料由各版本的 version.json 彙整而成（2026-12-22 查詢）。

pack format 的次版本只有 26.1 是由本機 jar 核對，之後的版本暫記為 0。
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
    Profile("legacy", "1.17～1.20.4", 2724, 3700, "json"),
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
class Release:
    name: str
    data_version: int
    data_format: tuple[int, int]  # 資料包與資源包的 pack format（主版本、次版本）
    resource_format: tuple[int, int]


RELEASES = tuple(
    Release(name, version, (data, minor), (resource, 0))
    for name, version, data, minor, resource in (
        ("1.17", 2724, 7, 0, 7),
        ("1.17.1", 2730, 7, 0, 7),
        ("1.18", 2860, 8, 0, 8),
        ("1.18.1", 2865, 8, 0, 8),
        ("1.18.2", 2975, 9, 0, 8),
        ("1.19", 3105, 10, 0, 9),
        ("1.19.1", 3117, 10, 0, 9),
        ("1.19.2", 3120, 10, 0, 9),
        ("1.19.3", 3218, 10, 0, 12),
        ("1.19.4", 3337, 12, 0, 13),
        ("1.20", 3463, 15, 0, 15),
        ("1.20.1", 3465, 15, 0, 15),
        ("1.20.2", 3578, 18, 0, 18),
        ("1.20.3", 3698, 26, 0, 22),
        ("1.20.4", 3700, 26, 0, 22),
        ("1.20.5", 3837, 41, 0, 32),
        ("1.20.6", 3839, 41, 0, 32),
        ("1.21", 3953, 48, 0, 34),
        ("1.21.1", 3955, 48, 0, 34),
        ("1.21.2", 4080, 57, 0, 42),
        ("1.21.3", 4082, 57, 0, 42),
        ("1.21.4", 4189, 61, 0, 46),
        ("1.21.5", 4325, 71, 0, 55),
        ("1.21.6", 4435, 80, 0, 63),
        ("1.21.7", 4438, 81, 0, 64),
        ("1.21.8", 4440, 81, 0, 64),
        ("1.21.9", 4554, 88, 0, 69),
        ("1.21.10", 4556, 88, 0, 69),
        ("1.21.11", 4671, 94, 0, 75),
        ("26.1", 4786, 101, 1, 84),
        ("26.1.1", 4788, 101, 1, 84),
        ("26.1.2", 4790, 101, 1, 84),
        ("26.2", 4903, 107, 0, 88),
        ("26.3", 5023, 121, 0, 97),
        ("26.4", 5136, 129, 0, 104),
        ("26.4.1", 5141, 129, 0, 104),
    )
)


def release_for(data_version: int) -> Release:
    """同一個版本，或它之前最近的正式版（地圖可能存於快照版）。"""
    detect(data_version)
    return [release for release in RELEASES if release.data_version <= data_version][-1]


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
