"""docs/changelog.md 要夠短，只讀前 100 行就看得到交接與最近的修改。規則在 docs/dev/命名規則.md。"""

import re
from pathlib import Path

DOCS = Path(__file__).resolve().parents[1] / "docs"
HEADING = re.compile(r"### (\d{4}-\d{2})-\d{2}｜[\w-]+｜\S.*")


def entries(path: Path) -> list[tuple[int, list[str]]]:
    """每一則修改記錄：（標題的行號，內容）。"""
    lines = path.read_text(encoding="utf-8").splitlines()
    start = lines.index("## 修改記錄") if path.name == "changelog.md" else 0
    found = [number for number in range(start, len(lines)) if lines[number].startswith("### ")]
    ends = [*found[1:], len(lines)]
    return [(at + 1, "\n".join(lines[at:end]).rstrip().splitlines()) for at, end in zip(found, ends)]


def test_changelog_is_short_enough():
    recent = entries(DOCS / "changelog.md")
    assert 1 <= len(recent) <= 10, "太多則：把最舊的 5 則移到 docs/archive/"
    for number, text in recent:
        assert len(text) <= 12, f"第 {number} 行的這一則太長"
    number, text = recent[:3][-1]
    assert number + len(text) - 1 <= 100, "「交接中」和最近 3 則要在前 100 行裡"


def test_entries_have_a_date_and_an_author_newest_first():
    for path in [DOCS / "changelog.md", *(DOCS / "archive").glob("changelog-*.md")]:
        titles = [text[0] for _, text in entries(path)]
        assert all(HEADING.fullmatch(title) for title in titles), path.name
        dates = [title[4:14] for title in titles]
        assert dates == sorted(dates, reverse=True), path.name
        if path.name != "changelog.md":
            assert {f"changelog-{date[:7]}.md" for date in dates} == {path.name}
