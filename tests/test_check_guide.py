"""tools/check_guide.py 找得到該找的，不會把正常的寫法列出來。"""

import importlib.util
from pathlib import Path

SPEC = importlib.util.spec_from_file_location("check_guide", Path(__file__).resolve().parents[1] / "tools/check_guide.py")
guide = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(guide)

SOURCE = 'kit.button("匯出地圖"); kit.text(`還有 ${n} 筆沒翻好`); kit.button("連接其他 Agent")'


def found(text: str) -> list[str]:
    return guide.check("頁.md", text, SOURCE)


def test_buttons_that_are_not_in_the_program():
    assert found("按「匯出地圖」。說「還有 … 筆沒翻好」或「還有 3 筆沒翻好」。在檔案上選「解壓縮全部」。") == []
    assert found("第一行\n按「匯出世界」") == ["頁.md:2：程式裡找不到「匯出世界」"]


def test_words_are_checked_outside_of_buttons_code_and_links():
    assert found("按「連接其他 Agent」，看 [說明](連接Agent.md)，執行 `Agent`。\n```\nAgent\n```") == []
    assert found("```\n一\n二\n```\n問 Agent") == ["頁.md:5：「Agent」建議寫成AI 助理"]


def test_bold_that_github_does_not_render():
    assert found("**先備份**。再刪掉。\n**先備份。** 再刪掉。\n**先備份。**\n") == []
    assert found("**先備份**，再刪掉（一定要）。**最後**重開") == []
    assert found("**先備份。**再刪掉。") == ["頁.md:1：這段粗體不會生效：**先備份。**"]


def test_long_pages_and_long_lists():
    steps = "\n".join(f"{n}. 做一件事" for n in range(1, 9))
    assert found(f"{steps}\n\n## 另一節\n\n{steps}") == []
    assert found(f"{steps}\n9. 再一件") == ["頁.md:9：超過 8 步，考慮分成小節"]
    assert found("字" * 2001) == ["頁.md：2001 字，考慮拆開"]
    assert guide.check("命令列.md", "字" * 2001, SOURCE) == []
