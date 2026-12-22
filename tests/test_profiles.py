import gzip
import struct

import pytest
from build_maps import IDS, build, description, save_level

from anvill10n.nbt import NbtError, read, read_gzip
from anvill10n.profiles import UnsupportedVersion, detect, read_level

PROFILE_OF = {
    "legacy_1_17_1": "legacy",
    "legacy_1_19_3": "legacy",
    "json_1_21_4": "component_json",
    "snbt_1_21_8": "component_snbt",
    "modern_26_1": "modern_layout",
}


@pytest.mark.parametrize("map_id", IDS)
def test_sample_maps_are_recognised(map_id, tmp_path):
    world = build(map_id, tmp_path)
    info = description(map_id)
    level = read_level((world / "level.dat").read_bytes())
    assert (level.name, level.version, level.data_version) == (
        info["level_name"],
        info["version"],
        info["data_version"],
    )
    profile = level.profile
    assert profile.id == PROFILE_OF[map_id]
    assert profile.experimental == (map_id == "modern_26_1")
    # 版本設定裡的路徑要對得上存檔實際的位置
    assert (world / profile.resource_pack).is_file()
    assert (world / profile.scoreboard).is_file()
    assert (world / profile.overworld / "region").is_dir()


@pytest.mark.parametrize(
    ("data_version", "profile"),
    [
        (2724, "legacy"),  # 1.17
        (2730, "legacy"),  # 1.17.1
        (3218, "legacy"),  # 1.19.3
        (3700, "legacy"),  # 1.20.4
        (3837, "component_json"),  # 1.20.5
        (4189, "component_json"),  # 1.21.4
        (4325, "component_snbt"),  # 1.21.5
        (4440, "component_snbt"),  # 1.21.8
        (4671, "component_snbt"),  # 1.21.11
        (4786, "modern_layout"),  # 26.1
        (5141, "modern_layout"),  # 26.4.1
    ],
)
def test_release_boundaries(data_version, profile):
    assert detect(data_version).id == profile


@pytest.mark.parametrize(
    ("data_version", "reason"),
    [
        (2723, "太舊"),
        (3819, "快照版"),  # 24w09a，物品元件剛加入
        (4298, "快照版"),  # 25w02a，文字元件改成 SNBT
        (4774, "快照版"),  # 26.1-snapshot-6
        (5142, "還新"),
    ],
)
def test_other_versions_are_refused(data_version, reason):
    with pytest.raises(UnsupportedVersion, match=reason) as error:
        detect(data_version)
    assert str(data_version) in str(error.value)


def test_missing_data_version_is_refused(tmp_path):
    save_level(tmp_path / "level.dat", "Old", None)
    with pytest.raises(UnsupportedVersion, match="DataVersion"):
        read_level((tmp_path / "level.dat").read_bytes())


@pytest.mark.parametrize("data", [b"", b"not gzip", gzip.compress(b""), gzip.compress(b"\x0a\x00\x00")])
def test_broken_level_dat_is_refused(data):
    with pytest.raises(UnsupportedVersion, match="無法讀取"):
        read_level(data)


# ---------------------------------------------------------------- NBT


def tag(kind: int, name: str, payload: bytes) -> bytes:
    raw = name.encode()
    return struct.pack(">BH", kind, len(raw)) + raw + payload


def compound(*tags: bytes) -> bytes:
    return b"\x0a\x00\x00" + b"".join(tags) + b"\x00"


def test_reads_every_tag_type():
    data = compound(
        tag(1, "byte", b"\xff"),
        tag(2, "short", b"\x01\x00"),
        tag(3, "int", b"\x00\x01\x00\x00"),
        tag(4, "long", b"\xff" * 8),
        tag(5, "float", struct.pack(">f", 1.5)),
        tag(6, "double", struct.pack(">d", -2.25)),
        tag(7, "bytes", b"\x00\x00\x00\x02\x01\xff"),
        # Modified UTF-8：NUL 是 C0 80，表情符號是兩個三位元組的代理對
        tag(8, "string", b"\x00\x0b\xc0\x80\xe4\xbd\xa0\xed\xa0\xbd\xed\xb8\x80"),
        tag(9, "list", b"\x01\x00\x00\x00\x02\x05\x06"),
        tag(9, "empty", b"\x00\x00\x00\x00\x00"),
        tag(10, "compound", tag(1, "x", b"\x07") + b"\x00"),
        tag(11, "ints", b"\x00\x00\x00\x01\x00\x00\x00\x09"),
        tag(12, "longs", b"\x00\x00\x00\x01" + b"\x00" * 7 + b"\x08"),
    )
    assert read(data) == {
        "byte": -1,
        "short": 256,
        "int": 65536,
        "long": -1,
        "float": 1.5,
        "double": -2.25,
        "bytes": (1, -1),
        "string": "\0你😀",
        "list": [5, 6],
        "empty": [],
        "compound": {"x": 7},
        "ints": (9,),
        "longs": (8,),
    }
    assert read_gzip(gzip.compress(data)) == read(data)


@pytest.mark.parametrize(
    "data",
    [
        b"",
        b"\x08\x00\x00\x00\x00",  # 根標籤不是 compound
        compound(tag(1, "x", b"\x01"))[:-2],  # 中途截斷
        compound(tag(8, "x", b"\x00\x09ab")),  # 字串長度超出範圍
        compound(tag(7, "x", b"\x7f\xff\xff\xff")),  # 陣列長度超出範圍
        compound(tag(9, "x", b"\x0a\x7f\xff\xff\xff")),  # 清單長度超出範圍
        compound(tag(13, "x", b"")),  # 未知的標籤
        b"\x0a\x00\x00" + tag(10, "x", b"") * 600,  # 巢狀太深
    ],
)
def test_malformed_nbt_is_an_error(data):
    with pytest.raises(NbtError):
        read(data)
