"""用 vanilla-mcdoc 逐版核對編譯器的標準答案，不需要啟動遊戲。

    python scripts/check_mcdoc.py <vanilla-mcdoc 資料夾>

vanilla-mcdoc（MIT）記錄每個元件欄位的型別、範圍，以及從哪一版開始或結束。核對時使用的版本：
https://github.com/SpyglassMC/vanilla-mcdoc/tree/9b28b3ec8ed0fb6df4da819bab14a8639ace774a

這支程式自己解析 mcdoc 與 SNBT，不使用編譯器的程式碼，兩邊才不會犯同樣的錯。
欄位多寫、少寫、型別不同、超出範圍，或用了那一版沒有的寫法，都會列出來。
不核對 ID 是否存在（編譯器用內附的版本資料檢查），也不核對遊戲的實際效果。
"""

import json
import re
import sys
from pathlib import Path

GOLDEN = Path(__file__).parent.parent / "crates/core/tests/golden/answers.json"
VERSIONS = (
    "1.20.5 1.20.6 1.21 1.21.1 1.21.2 1.21.3 1.21.4 1.21.5 1.21.6 1.21.7 1.21.8 1.21.9 1.21.10 1.21.11 "
    "26.1 26.1.1 26.1.2 26.2 26.3 26.4 26.4.1"
).split()


class Bad(Exception):
    """內容不符合格式。"""


def order(version):
    return [int(part) for part in version.split(".")]


# ---- SNBT ----

BARE = re.compile(r"[A-Za-z0-9_.+-]+")
ESCAPES = {"n": "\n", "t": "\t", "r": "\r", "b": "\b", "f": "\f", "s": " "}
NUMBERS = [
    ("byte", re.compile(r"[+-]?(0|[1-9]\d*)b", re.I)),
    ("short", re.compile(r"[+-]?(0|[1-9]\d*)s", re.I)),
    ("long", re.compile(r"[+-]?(0|[1-9]\d*)l", re.I)),
    ("float", re.compile(r"[+-]?(\d+\.?|\d*\.\d+)(e[+-]?\d+)?f", re.I)),
    ("double", re.compile(r"[+-]?(\d+\.?|\d*\.\d+)(e[+-]?\d+)?d", re.I)),
    ("int", re.compile(r"[+-]?(0|[1-9]\d*)")),
    ("double", re.compile(r"[+-]?(\d+\.|\d*\.\d+)(e[+-]?\d+)?", re.I)),
]


class Snbt:
    """讀成 (型別, 值)。型別是 byte、int、string、list、compound、int[] 等。"""

    def __init__(self, text, modern):
        self.text, self.modern, self.at = text, modern, 0

    def fail(self, message):
        raise Bad(f"{message}：{self.text[self.at:self.at + 20]!r}")

    def take(self, char):
        if not self.text.startswith(char, self.at):
            self.fail(f"應該是 {char}")
        self.at += 1

    def items(self, close, read):
        result = []
        while not self.text.startswith(close, self.at):
            result.append(read())
            if not self.text.startswith(close, self.at):
                self.take(",")
        self.take(close)
        return result

    def value(self):
        char = self.text[self.at:self.at + 1]
        if char == "{":
            self.at += 1
            return "compound", dict(self.items("}", self.entry))
        if char == "[":
            self.at += 1
            if self.text[self.at:self.at + 2] == "I;":
                self.at += 2
                return "int[]", self.items("]", self.value)
            values = self.items("]", self.value)
            if not self.modern and len({kind for kind, _ in values}) > 1:
                self.fail("1.21.4 以前清單不能混用型別")
            return "list", values
        if char in "'\"" and char:
            return "string", self.quoted()
        match = BARE.match(self.text, self.at)
        if not match:
            self.fail("應該是一個值")
        self.at = match.end()
        token = match[0]
        if token in ("true", "false"):
            return "byte", int(token == "true")
        for kind, pattern in NUMBERS:
            if pattern.fullmatch(token):
                return kind, float(token.rstrip("fdFDbBsSlL"))
        if self.modern and re.match(r"[0-9+.-]", token):
            self.fail(f"{token} 不是數字")
        return "string", token

    def entry(self):
        if self.text[self.at] in "'\"":
            key = self.quoted()
        else:
            match = BARE.match(self.text, self.at)
            if not match:
                self.fail("應該是欄位名稱")
            self.at, key = match.end(), match[0]
        self.take(":")
        return key, self.value()

    def quoted(self):
        quote, result = self.text[self.at], ""
        self.at += 1
        while True:
            char = self.text[self.at:self.at + 1]
            self.at += 1
            if not char:
                self.fail("字串沒有結尾")
            if char == quote:
                return result
            if char == "\\":
                char = self.text[self.at]
                self.at += 1
                if self.modern and char == "x":
                    code = self.text[self.at:self.at + 2]
                    if not re.fullmatch("[0-9A-Fa-f]{2}", code):
                        self.fail("\\x 後面要有兩位十六進位數字")
                    self.at += 2
                    char = chr(int(code, 16))
                elif char not in (quote, "\\"):
                    if not self.modern or char not in ESCAPES:
                        self.fail(f"不能用 \\{char}")
                    char = ESCAPES[char]
            elif ord(char) < 32 or char in "\x7f§":
                self.fail("字串裡有聊天欄打不出來的字元")
            result += char


def read_snbt(text, modern):
    reader = Snbt(text, modern)
    value = reader.value()
    if reader.at != len(text):
        reader.fail("後面有多餘的內容")
    return value


def read_argument(text, modern):
    """`物品[元件=值,…]` → 元件的字典。"""
    match = re.match(r"([a-z0-9_:]+)(?:\[|$)", text)
    if not match:
        raise Bad("物品參數的開頭不正確")
    reader, components = Snbt(text, modern), {}
    if match.end() == len(text) and not text.endswith("["):
        return components
    reader.at = match.end()

    def component():
        match = re.compile(r"(!?[a-z0-9_:/]+)(=?)").match(text, reader.at)
        if not match or (match[1][0] == "!") == bool(match[2]):
            reader.fail("元件的寫法不正確")
        reader.at = match.end()
        return match[1], ("compound", {}) if match[1][0] == "!" else reader.value()

    components = dict(reader.items("]", component))
    if reader.at != len(text):
        reader.fail("後面有多餘的內容")
    return components


def from_json(value):
    if isinstance(value, bool):
        return "byte", int(value)
    if isinstance(value, (int, float)):
        return "double", value
    if isinstance(value, str):
        return "string", value
    if isinstance(value, list):
        return "list", [from_json(item) for item in value]
    return "compound", {key: from_json(item) for key, item in value.items()}


# ---- mcdoc ----

TOKEN = re.compile(
    r"\s+|//[^\n]*|(?P<string>\"(?:\\.|[^\"\\])*\")|(?P<word>[A-Za-z_%][\w%]*)|(?P<number>-?\d+(?:\.\d+)?[bsLf]?)"
    r"|(?P<sign>\.\.\.|\.\.|::|#\[|[{}\[\]()<>|:,?=@;.<])"
)
SIMPLE = {"string", "boolean", "byte", "short", "int", "long", "float", "double", "any"}


class Mcdoc:
    """只支援核對元件會用到的語法。"""

    def __init__(self, root):
        self.root, self.names, self.dispatch, self.loaded = Path(root), {}, {}, set()
        for path in ("java/world/component/item", "java/world/component/mod", "java/world/item/mod"):
            self.load(path)

    def load(self, module):
        if module in self.loaded:
            return
        self.loaded.add(module)
        path = self.root / f"{module}.mcdoc"
        if not path.exists():
            path = self.root / module / "mod.mcdoc"
        self.tokens, self.at, self.module = self.scan(path.read_text(encoding="utf-8")), 0, module
        while self.at < len(self.tokens):
            self.statement()

    @staticmethod
    def scan(text):
        tokens, at = [], 0
        while at < len(text):
            match = TOKEN.match(text, at)
            if not match:
                raise SystemExit(f"看不懂的 mcdoc：{text[at:at + 40]!r}")
            if match.lastgroup:
                tokens.append((match.lastgroup, match[0]))
            at = match.end()
        return tokens

    def peek(self, ahead=0):
        return self.tokens[self.at + ahead][1] if self.at + ahead < len(self.tokens) else None

    def next(self):
        self.at += 1
        return self.tokens[self.at - 1][1]

    def eat(self, text):
        found = self.peek() == text
        self.at += found
        return found

    def need(self, text):
        if not self.eat(text):
            around = " ".join(t for _, t in self.tokens[max(0, self.at - 8):self.at + 4])
            raise SystemExit(f"{self.module}：應該是 {text}，在「{around}」")

    def literal(self):
        kind, text = self.tokens[self.at]
        self.at += 1
        return json.loads(text) if kind == "string" else float(text.rstrip("bsLf"))

    def attributes(self):
        """只留下版本與 JSON 字串的標示。"""
        found = {}
        while self.eat("#["):
            depth, inside = 1, []
            while depth:
                token = self.next()
                depth += token in ("[", "#[", "(", "{")
                depth -= token in ("]", ")", "}")
                inside.append(token)
            name = inside[0]
            if name in ("since", "until"):
                found[name] = json.loads(inside[2])
            elif name == "text_component":
                found["json"] = True
        return found

    def path(self):
        parts = []
        while True:
            self.eat("::")
            parts.append(self.next())
            if self.peek() != "::":
                return parts

    def statement(self):
        self.attributes()
        word = self.next()
        if word == "use":
            *module, name = self.path()
            self.names[(self.module, name)] = ("import", "/".join(module), name)
        elif word == "type":
            name = self.next()
            parameters = self.parameters()
            self.need("=")
            self.names[(self.module, name)] = ("alias", parameters, self.type())
        elif word in ("struct", "enum"):
            self.at -= 1
            self.type()
        elif word == "dispatch":
            registry = self.next() + self.next() + self.next()
            self.need("[")
            keys = [self.key()]
            while self.eat(","):
                keys.append(self.key())
            self.need("]")
            self.parameters()
            self.need("to")
            kind = self.type()
            for key in keys:
                self.dispatch[(registry, key)] = (self.module, kind)
        else:
            raise SystemExit(f"{self.module}：不支援 {word}")

    def key(self):
        key = self.next()
        while self.peek() in (":", ".", "/"):
            key += self.next() + self.next()
        return key

    def parameters(self):
        names = []
        if self.eat("<"):
            while not self.eat(">"):
                names.append(self.next())
                self.eat(",")
        return names

    def range(self):
        if not self.eat("@"):
            return None
        number = lambda: float(self.next()) if self.tokens[self.at][0] == "number" else None
        low = number()
        above = self.eat("<")  # `0<..`：不含 0
        if not self.eat(".."):
            return low, low, False, False
        below = self.eat("<")
        return low, number(), above, below

    def type(self):
        marks = self.attributes()
        kind = self.bare_type()
        while self.peek() == "[" and self.peek(1) in ("]", "["):
            if self.peek(1) == "[":  # 由內容決定的型別，例如 minecraft:data_component[[%key]]
                while self.next() != "]" or self.peek() == "]":
                    pass
                kind = ("any",)
            else:
                self.at += 2
                kind = ("array", kind)
        limit = self.range()
        return ("marked", marks, limit, kind)

    def bare_type(self):
        if self.eat("("):
            options = []
            while not self.eat(")"):
                options.append(self.type())
                self.eat("|")
            return "union", options
        if self.eat("["):
            inner = self.type()
            self.need("]")
            return "list", inner
        if self.tokens[self.at][0] in ("string", "number"):
            return "literal", self.literal()
        word = self.peek()
        if word == "struct":
            self.next()
            name = self.next() if self.peek() != "{" else None
            kind = ("struct", self.fields())
            if name:
                self.names[(self.module, name)] = ("alias", [], kind)
            return kind
        if word == "enum":
            self.next(), self.need("("), self.next(), self.need(")")
            name = self.next() if self.peek() != "{" else None
            self.need("{")
            values = []
            while not self.eat("}"):
                marks = self.attributes()
                self.next(), self.need("=")
                values.append((marks, self.literal()))
                self.eat(",")
            kind = ("enum", values)
            if name:
                self.names[(self.module, name)] = ("alias", [], kind)
            return kind
        if word in SIMPLE:
            return (self.next(),)
        name = self.path()[-1]
        while self.peek() == ":" and self.peek(1) not in (":", None):
            self.at += 2
        arguments = []
        if self.eat("<"):
            while not self.eat(">"):
                arguments.append(self.type())
                self.eat(",")
        return "name", self.module, name, arguments

    def fields(self):
        self.need("{")
        fields = []
        while not self.eat("}"):
            marks = self.attributes()
            if self.eat("..."):
                fields.append((marks, "spread", None, self.type()))
            else:
                if self.eat("["):
                    name = ("pattern", self.type())
                    self.need("]")
                else:
                    name = self.next().strip('"')
                optional = self.eat("?")
                self.need(":")
                fields.append((marks, name, optional, self.type()))
            self.eat(",")
        return fields


class Checker:
    """拿一個值和一個版本的格式比對。"""

    def __init__(self, docs, version):
        self.docs, self.version, self.skipped = docs, version, set()

    def active(self, marks):
        now = order(self.version)
        return order(marks.get("since", "0")) <= now and ("until" not in marks or now < order(marks["until"]))

    def resolve(self, kind, scope):
        """展開名稱，直到不是別名為止。"""
        while kind[0] == "name":
            _, module, name, arguments = kind
            if name in scope:
                return scope[name]
            entry = self.docs.names.get((module, name))
            while entry and entry[0] == "import":
                self.docs.load(entry[1])
                entry = self.docs.names.get((entry[1], entry[2]))
            if not entry:
                self.skipped.add(name)
                return ("any",), {}
            scope = {key: (argument, scope) for key, argument in zip(entry[1], arguments)}
            kind = entry[2]
        return kind, scope

    def check(self, value, kind, where, scope=None):
        kind, scope = self.resolve(kind, scope or {})
        actual, content = value
        if kind[0] == "marked":
            _, marks, limit, inner = kind
            if marks.get("json"):
                if actual != "string":
                    raise Bad(f"{where} 要是 JSON 字串")
                return self.check(from_json(json.loads(content)), ("name", "java/util/text", "Text", []), where)
            self.check(value, inner, where, scope)
            if limit:
                size = content if isinstance(content, (int, float)) else len(content)
                low, high, above, below = limit
                if low is not None and (size < low or above and size == low) or (
                    high is not None and (size > high or below and size == high)
                ):
                    raise Bad(f"{where} 的 {size} 超出範圍 {low}～{high}")
            return
        if kind[0] == "union":
            problems = []
            for option in kind[1]:
                if option[0] == "marked" and not self.active(option[1]):
                    continue
                try:
                    return self.check(value, option, where, scope)
                except Bad as problem:
                    problems.append(str(problem))
            raise Bad(f"{where} 不符合任何一種寫法（{'；'.join(problems) or '這一版沒有'}）")
        if kind[0] == "any":
            return
        if kind[0] == "struct":
            return self.struct(value, kind, where, scope)
        expected = {
            "string": ("string",), "boolean": ("byte",), "enum": ("string",), "list": ("list",),
            "array": ("int[]",), "literal": ("string",),
        }.get(kind[0], ("byte", "short", "int", "long", "float", "double"))
        if kind[0] == "list" and actual == "int[]":
            expected = ("int[]",)
        if actual not in expected:
            raise Bad(f"{where} 應該是 {kind[0]}，卻是 {actual}")
        if kind[0] in ("byte", "short", "int", "long") and content != int(content):
            raise Bad(f"{where} 應該是整數，卻是 {content}")
        if kind[0] == "boolean" and content not in (0, 1):
            raise Bad(f"{where} 應該是 true 或 false")
        if kind[0] == "literal" and content != kind[1]:
            raise Bad(f"{where} 應該是 {kind[1]}")
        if kind[0] == "enum" and content not in [name for marks, name in kind[1] if self.active(marks)]:
            raise Bad(f"{where} 沒有 {content} 這個值")
        if kind[0] == "list":
            for at, item in enumerate(content):
                self.check(item, kind[1], f"{where}[{at}]", scope)

    def fields(self, kind, scope):
        for marks, name, optional, inner in kind[1]:
            if not self.active(marks):
                continue
            if name != "spread":
                yield name, optional, inner, scope
                continue
            while inner[0] in ("marked", "name"):
                inner, scope = (inner[3], scope) if inner[0] == "marked" else self.resolve(inner, scope)
            if inner[0] == "struct":
                yield from self.fields(inner, scope)
            else:
                yield ("pattern", None), True, ("any",), scope

    def struct(self, value, kind, where, scope):
        if value[0] != "compound":
            raise Bad(f"{where} 應該是 {{…}}，卻是 {value[0]}")
        patterns, known = [], set()
        for name, optional, inner, inside in self.fields(kind, scope):
            if isinstance(name, tuple):
                patterns.append((inner, inside))
                continue
            known.add(name)
            if name in value[1]:
                self.check(value[1][name], inner, f"{where}.{name}", inside)
            elif not optional:
                raise Bad(f"{where} 少了 {name}")
        for name, content in value[1].items():
            if name in known:
                continue
            if not patterns:
                raise Bad(f"{where} 沒有 {name} 這個欄位")
            self.check(content, patterns[0][0], f"{where}.{name}", patterns[0][1])

    def components(self, components):
        for name, value in components.items():
            if name.startswith("!"):
                if value != ("compound", {}):
                    raise Bad(f"{name} 的值要是 {{}}")
                continue
            entry = self.docs.dispatch.get(("minecraft:data_component", name))
            if not entry:
                raise Bad(f"mcdoc 沒有 {name} 這個元件")
            self.check(value, entry[1], name)

    def stack(self, text, modern):
        value = read_snbt(text, modern)
        self.check(value, ("name", "java/world/item/mod", "ItemStack", []), "物品")
        return value[1].get("components", ("compound", {}))[1]


def check(docs, version, argument, stack):
    """回傳沒有核對到的型別名稱；不符合時丟出 `Bad`。"""
    checker = Checker(docs, version)
    modern = order(version) >= [1, 21, 5]
    components = read_argument(argument, modern)
    if "!" in argument and any(name.startswith("!") for name in components) and order(version) < [1, 21]:
        raise Bad("1.21 起的指令才能移除元件")
    checker.components(components)
    if stack:
        inside = checker.stack(stack, modern)
        if inside != components:
            raise Bad("兩種寫法的元件不同")
        checker.components(inside)
    return checker.skipped


def self_test(docs):
    """故意寫錯的內容都要被抓出來，否則這支程式沒有意義。"""
    uuid = 'type:"generic.luck",uuid:[I;1,2,3,4],name:"a",amount:1,operation:"add_value"'
    good = [
        ("1.20.6", f"stick[attribute_modifiers={{modifiers:[{{{uuid}}}]}}]"),
        ("1.21.3", "stick[custom_model_data=5]"),
        ("26.4.1", 'stick[custom_name=["a",{text:"b",bold:true}]]'),
    ]
    wrong = [
        ("1.21", f"stick[attribute_modifiers={{modifiers:[{{{uuid}}}]}}]"),
        ("1.21.4", "stick[custom_model_data=5]"),
        ("1.21.3", "stick[custom_model_data={floats:[5]}]"),
        ("1.21.4", 'stick[custom_name={text:"a"}]'),
        ("1.21.4", "stick[custom_name='{\"text\":\"a\",\"bold\":\"yes\"}']"),
        ("1.21.4", "stick[custom_name='{\"txt\":\"a\"}']"),
        ("26.4.1", 'stick[custom_name={text:"a",color:5}]'),
        ("26.4.1", "stick[enchantments={levels:{sharpness:5}}]"),
        ("26.4.1", "stick[enchantments={sharpness:256}]"),
        ("26.4.1", "stick[unbreakable={show_in_tooltip:false}]"),
        ("26.4.1", "stick[max_stack_size=100]"),
        ("26.4.1", "stick[attribute_modiifers=[]]"),
        ("26.4.1", 'stick[attribute_modifiers=[{type:"luck",id:"a",amount:1}]]'),
        ("26.4.1", 'stick[attribute_modifiers=[{type:"luck",id:"a",amount:1,operation:"add"}]]'),
        ("1.21.4", 'stick[attribute_modifiers=[{type:"luck",id:"a",amount:1,operation:"add_value",slot:"saddle"}]]'),
        ("1.21.4", "stick[custom_data={a:[1,'b']}]"),
        ("1.20.6", "stick[!lore]"),
        ("26.4.1", 'stick[custom_name="§6a"]'),
        ("26.4.1", 'stick[custom_name="\\x4"]'),
        ("1.21.4", "stick[custom_name='\"\\xa7a\"']"),
    ]
    for version, argument in good:
        check(docs, version, argument, "")
    for version, argument in wrong:
        try:
            check(docs, version, argument, "")
        except Bad:
            continue
        raise SystemExit(f"自我測試失敗：{version} 的 {argument} 沒有被抓出來")
    print(f"自我測試：{len(good)} 個正確的寫法通過，{len(wrong)} 個錯誤的寫法都被抓出來")


def main():
    if len(sys.argv) != 2:
        raise SystemExit(__doc__)
    sys.stdout.reconfigure(encoding="utf-8")
    docs = Mcdoc(sys.argv[1])
    self_test(docs)
    answers, count, failures, skipped = json.loads(GOLDEN.read_text(encoding="utf-8")), 0, [], set()
    for answer in answers:
        covered = []
        for output in answer["outputs"]:
            for version in output["versions"]:
                covered.append(version)
                count += 1
                try:
                    skipped |= check(docs, version, output["argument"], output["stack_snbt"])
                except Bad as problem:
                    failures.append(f"{version}　{answer['name']}：{problem}")
        if sorted(covered, key=order) != VERSIONS:
            failures.append(f"{answer['name']}：沒有涵蓋 21 個版本")
    print(f"標準答案：{len(answers)} 個物品 × {len(VERSIONS)} 版，核對 {count} 個輸出（兩種寫法），{len(failures)} 個不符")
    if skipped:
        print("沒有核對內容的型別：" + "、".join(sorted(skipped)))
    print("\n".join(failures))
    raise SystemExit(bool(failures))


if __name__ == "__main__":
    main()
