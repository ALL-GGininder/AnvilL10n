"""翻譯引擎：把一批批文字交給模型，取回譯文。

核心只有介面和離線測試用的 fake。會呼叫外部服務的引擎是選配，放在 optional/，用到時才載入；
沒有它們，其他流程（AI 助理、表格、自己翻）都不受影響。
"""

import hashlib
import importlib
import json
import re
from collections.abc import Sequence
from dataclasses import dataclass, field
from pathlib import Path
from typing import Protocol

OPTIONAL = {"gemini": "anvill10n.optional.gemini"}  # 選配的引擎：名稱 → 模組


class EngineError(Exception):
    """翻譯引擎無法使用；訊息直接顯示給使用者。"""


@dataclass(frozen=True)
class Batch:
    """交給模型的一批文字。"""

    strings: list[dict]  # uid、kind、where、text，重試時另有 previous 與 problems
    must_use: dict[str, str] = field(default_factory=dict)  # 一定要遵守的譯名
    reference: dict[str, list[str]] = field(default_factory=dict)  # 參考用的官方譯名
    attempt: int = 0  # 第幾次重送；只用來產生新的編號，不送給模型

    def payload(self) -> dict:
        content = {"must_use": self.must_use, "reference": self.reference, "strings": self.strings}
        # 重送時內容可能和上次一樣（例如模型又回傳同一句），編號不同才不會拿到上次的回覆
        identity = [content, self.attempt] if self.attempt else content
        digest = hashlib.sha256(json.dumps(identity, ensure_ascii=False).encode("utf-8", "surrogatepass"))
        return {"id": digest.hexdigest()[:16], **content}


@dataclass(frozen=True)
class Reply:
    skip: bool
    text: str


@dataclass(frozen=True)
class Replies:
    by_uid: dict[str, Reply]
    quota_exhausted: bool = False


class Engine(Protocol):
    name: str

    def prepare(self) -> None:
        """確認引擎可以使用，否則丟出 EngineError。"""

    def translate(self, batches: Sequence[Batch]) -> Replies: ...

    def forget(self) -> None:
        """之後不再沿用先前收到的回覆；重翻不合格的文字之前呼叫。"""


def create(name: str | None, work: Path, model: str | None = None) -> Engine:
    """依名稱建立引擎；work 是引擎存放中間檔的資料夾。"""
    if name is None:
        raise EngineError(
            "沒有指定翻譯引擎。不需要引擎也能翻譯：讓 AI 助理連線（serve），或用 export-table 匯出表格自己翻；"
            "要用選配的 Gemini 時加上 --engine gemini"
        )
    if name == "fake":
        return FakeEngine()
    try:
        module = importlib.import_module(OPTIONAL[name])
    except ModuleNotFoundError as error:
        raise EngineError(f"這個版本沒有附 {name}；請改用 AI 助理（serve）或表格（export-table）") from error
    return module.create(work, model)


# ---------------------------------------------------------------- 離線測試用


class FakeEngine:
    """不呼叫模型，把每個英文單字換成固定的中文字。只用來測試流程。"""

    name = "fake"
    _CHARACTERS = "天地玄黃宇宙洪荒日月盈昃辰宿列張寒來暑往秋收冬藏閏餘成歲律呂調陽雲騰致雨露結為霜金生麗水玉出崑岡劍號巨闕珠稱夜光果珍李柰菜重芥薑"
    _KEEP = re.compile(r"(\\?</?\d+/?>|%(?:\d+\$)?[A-Za-z%]|§.|\$\(\w+\)|@[praesn]\b)")

    def prepare(self) -> None:
        pass

    def forget(self) -> None:
        pass

    def translate(self, batches: Sequence[Batch]) -> Replies:
        return Replies(
            {
                item["uid"]: Reply(False, self.text(item["text"], batch.must_use))
                for batch in batches
                for item in batch.strings
            }
        )

    def text(self, source: str, must_use: dict[str, str]) -> str:
        for term in sorted(must_use, key=len, reverse=True):
            source = re.sub(rf"(?<![A-Za-z]){re.escape(term)}(?![A-Za-z])", must_use[term], source)
        parts = self._KEEP.split(source)
        parts[::2] = [re.sub(r"[A-Za-z\u00c0-\u024f'’]+", self._word, part) for part in parts[::2]]
        return "".join(parts)

    def _word(self, match: re.Match) -> str:
        digest = hashlib.sha256(match[0].lower().encode()).digest()
        return "".join(self._CHARACTERS[value % len(self._CHARACTERS)] for value in digest[:2])
