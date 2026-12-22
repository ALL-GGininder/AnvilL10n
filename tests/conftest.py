"""所有測試共用的設定。"""

import pytest
from expected_failures import EXPECTED_FAILURES

_REASONS = {name: reason for reason, names in EXPECTED_FAILURES.items() for name in names}
# 準備一次要好幾秒的地圖；用到同一張的測試分給同一個程序，不必重做
_SHARED_MAPS = ("everything", "fragile", "shared", "shared_varied", "potions", "guarded")


def pytest_collection_modifyitems(items):
    for item in items:
        name = item.name.encode().decode("unicode_escape") if "\\u" in item.name else item.name
        if reason := _REASONS.get(name):
            item.add_marker(pytest.mark.xfail(strict=True, reason=reason))
        if used := [name for name in _SHARED_MAPS if name in item.fixturenames]:
            item.add_marker(pytest.mark.xdist_group(used[0]))
