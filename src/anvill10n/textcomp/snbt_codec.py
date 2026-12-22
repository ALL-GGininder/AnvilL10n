"""解析 SNBT 格式的文字元件（1.21.5 以後的指令）。"""

import re
import unicodedata

from anvill10n.textcomp.model import ComponentError, Node, Raw

MAX_DEPTH = 256

_SPACE = re.compile(r"\s*")
_BARE = re.compile(r"[0-9A-Za-z_.+\-]+")
_NUMBER = re.compile(
    r"[+-]?(0[xX][0-9a-fA-F_]+|0[bB][01_]+|[0-9][0-9_]*)([uUsS]?[bBsSiIlL])?"
    r"|[+-]?([0-9][0-9_]*(\.[0-9_]*)?|\.[0-9][0-9_]*)([eE][+-]?[0-9][0-9_]*)?[fFdD]?"
)
_ARRAY = re.compile(r"\[\s*[BIL]\s*;[^\]]*\]")
_SIMPLE_ESCAPES = {
    "b": "\b", "s": " ", "t": "\t", "n": "\n", "f": "\f", "r": "\r", "\\": "\\", "'": "'", '"': '"',
}  # fmt: skip
_HEX_ESCAPES = {"x": 2, "u": 4, "U": 8}


def loads(text: str):
    return _parse(text, positions=False)


def loads_node(text: str) -> Node:
    """解析並保留每個值的位置。"""
    return _parse(text, positions=True)


def _parse(text: str, *, positions: bool):
    parser = _Parser(text, positions)
    value = parser.value(0)
    parser.skip_space()
    if parser.pos != len(text):
        parser.fail("後面有多餘的內容")
    return value


class _Parser:
    def __init__(self, text: str, positions: bool) -> None:
        self.text = text
        self.pos = 0
        self.positions = positions

    def fail(self, reason: str):
        raise ComponentError(f"SNBT 格式錯誤（第 {self.pos + 1} 個字元）：{reason}")

    def skip_space(self) -> None:
        self.pos = _SPACE.match(self.text, self.pos).end()

    def peek(self) -> str:
        self.skip_space()
        return self.text[self.pos : self.pos + 1]

    def take(self, character: str) -> bool:
        if self.peek() != character:
            return False
        self.pos += 1
        return True

    def value(self, depth: int):
        self.skip_space()
        start = self.pos
        value = self._value(depth)
        return Node(value, start, self.pos) if self.positions else value

    def _value(self, depth: int):
        if depth > MAX_DEPTH:
            self.fail("巢狀太深")
        character = self.peek()
        if character == "{":
            return self.compound(depth)
        if character == "[":
            if array := _ARRAY.match(self.text, self.pos):
                self.pos = array.end()
                return Raw(array[0])
            return self.list(depth)
        if character and character in "\"'":
            return self.quoted()
        return self.bare(depth)

    def compound(self, depth: int) -> dict:
        self.pos += 1
        values = {}
        while not self.take("}"):
            key = self.quoted() if self.peek() in ('"', "'") else self.word()
            if not self.take(":"):
                self.fail("缺少冒號")
            values[key] = self.value(depth + 1)
            if not self.take(",") and self.peek() != "}":
                self.fail("缺少逗號或 }")
        return values

    def list(self, depth: int) -> list:
        self.pos += 1
        values = []
        while not self.take("]"):
            values.append(self.value(depth + 1))
            if not self.take(",") and self.peek() != "]":
                self.fail("缺少逗號或 ]")
        return values

    def word(self) -> str:
        match = _BARE.match(self.text, self.pos)
        if match is None:
            self.fail("缺少內容" if self.pos == len(self.text) else "出現不允許的字元")
        self.pos = match.end()
        return match[0]

    def bare(self, depth: int):
        start = self.pos
        word = self.word()
        if self.text[self.pos : self.pos + 1] == "(":  # bool(…)、uuid(…)
            self.pos += 1
            while not self.take(")"):
                self.value(depth + 1)
                if not self.take(",") and self.peek() != ")":
                    self.fail("缺少逗號或 )")
            return Raw(self.text[start : self.pos])
        if word in ("true", "false"):
            return word == "true"
        if _NUMBER.fullmatch(word):
            return Raw(word)
        if word[0] in "0123456789+-.":
            self.pos = start
            self.fail("沒有引號的字串不能以數字或符號開頭")
        return word

    def quoted(self) -> str:
        quote = self.text[self.pos]
        plain = re.compile(rf"[^\\{quote}]*")
        self.pos += 1
        parts = []
        while True:
            match = plain.match(self.text, self.pos)
            parts.append(match[0])
            self.pos = match.end() + 1
            if self.pos > len(self.text):
                self.fail("字串沒有結束")
            if self.text[self.pos - 1] == quote:
                break
            parts.append(self.escape())
        # \ud83d\ude00 這樣的代理對要合成一個字元
        return "".join(parts).encode("utf-16-le", "surrogatepass").decode("utf-16-le", "surrogatepass")

    def escape(self) -> str:
        kind = self.text[self.pos : self.pos + 1]
        self.pos += 1
        if kind in _SIMPLE_ESCAPES:
            return _SIMPLE_ESCAPES[kind]
        if kind in _HEX_ESCAPES:
            digits = self.text[self.pos : self.pos + _HEX_ESCAPES[kind]]
            if re.fullmatch(f"[0-9a-fA-F]{{{_HEX_ESCAPES[kind]}}}", digits) and int(digits, 16) < 0x110000:
                self.pos += len(digits)
                return chr(int(digits, 16))
        elif kind == "N" and (name := re.compile(r"\{([^{}]+)\}").match(self.text, self.pos)):
            self.pos = name.end()
            try:
                return unicodedata.lookup(name[1])
            except KeyError:
                pass
        self.fail(f"無效的跳脫字元 \\{kind}")
