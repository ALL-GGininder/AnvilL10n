"""找出指令參數（物品、實體、方塊、data 的值）裡的文字，以及指令拿來比對的文字。"""

import re
from collections.abc import Iterator

from mecha import AstNode
from mecha.ast import (
    AstBlock,
    AstCommand,
    AstItemPredicate,
    AstItemStack,
    AstNbtCompound,
    AstNbtList,
    AstNbtPath,
    AstNbtPathKey,
    AstNbtPathSubscript,
    AstNbtValue,
    AstResourceLocation,
    AstSelector,
)

from anvill10n.extract import content
from anvill10n.extract.content import Found
from anvill10n.extract.jsonfile import Node
from anvill10n.textcomp.model import Raw

# 選擇器的 name 條件；直接比對原文，連同藏在文字元件裡、多層跳脫的也找得到
_SELECTOR_NAME = re.compile(r"""[\[,]\s*name\s*=\s*!?\s*("[^"]*"|'[^']*'|[^,\]"'\s]+)""")
_WORDS = re.compile(r"[A-Za-z]{2,}\s+[A-Za-z]{2,}")


def walk(node: AstNode) -> Iterator[AstNode]:
    yield node
    for child in node:
        yield from walk(child)


def nbt_node(node: AstNode, text: str) -> Node:
    """mecha 的 NBT 語法樹 → 帶有位置的值。"""
    start, end = node.location.pos, node.end_location.pos
    if isinstance(node, AstNbtCompound):
        return Node({entry.key.value: nbt_node(entry.value, text) for entry in node.entries}, start, end)
    if isinstance(node, AstNbtList):
        return Node([nbt_node(element, text) for element in node.elements], start, end)
    if isinstance(node, AstNbtValue) and isinstance(node.value, str):
        return Node(str(node.value), start, end)
    return Node(Raw(text[start:end]), start, end)


def _is_nbt(node) -> bool:
    return isinstance(node, (AstNbtCompound, AstNbtList, AstNbtValue))


class ArgumentReader:
    """依 mecha 的指令規格，判斷每個參數的用途。"""

    def __init__(self, mecha) -> None:
        self._mecha = mecha
        self._parsers: dict[str, list[str]] = {}

    def parsers(self, identifier: str) -> list[str]:
        if identifier not in self._parsers:
            prototype = self._mecha.spec.prototypes.get(identifier)
            count = len(prototype.arguments) if prototype else 0
            self._parsers[identifier] = [
                str(self._mecha.spec.tree.get(prototype.get_argument(index).scope).parser).removeprefix("minecraft:")
                for index in range(count)
            ]
        return self._parsers[identifier]

    # ------------------------------------------------------------ 要翻譯的文字

    def texts(self, command: AstCommand, text: str) -> Iterator[tuple[Node, Found]]:
        """（文字所在的節點, 說明）。"""
        name = command.identifier
        if name.startswith("loot:"):
            return  # 參數是用來計算掉落物的工具
        for argument, parser in zip(command.arguments, self.parsers(name)):
            if parser == "item_stack" and isinstance(argument, AstItemStack):
                yield from self._item(argument, text)
            elif parser == "block_state" and isinstance(argument, AstBlock) and argument.data_tags:
                node = nbt_node(argument.data_tags, text)
                yield from _locate(node, content.find_texts(node.plain()))
            elif parser == "loot_modifier" and _is_nbt(argument):
                node = nbt_node(argument, text)
                yield from _locate(node, content.find_in_registry("item_modifier", node.plain()))
            elif parser == "dialog" and _is_nbt(argument):
                node = nbt_node(argument, text)
                yield from _locate(node, content.find_in_registry("dialog", node.plain()))
            elif parser in ("nbt_compound_tag", "nbt_tag") and _is_nbt(argument):
                yield from self._nbt(command, nbt_node(argument, text))

    def _item(self, stack: AstItemStack, text: str) -> Iterator[tuple[Node, Found]]:
        item = _path_of(stack.identifier)
        for component in stack.arguments:
            value = getattr(component, "value", None)
            if value is not None and _is_nbt(value):
                node = nbt_node(value, text)
                wrapped = {_path_of(component.key): node.plain()}
                for found in content.find_texts(wrapped, item=item):
                    yield from _locate(node, [Found(found.kind, found.path[1:], found.form)])
        if stack.data_tags:
            node = nbt_node(stack.data_tags, text)
            yield from _locate(node, content.find_texts(node.plain(), item=item))

    def _nbt(self, command: AstCommand, node: Node) -> Iterator[tuple[Node, Found]]:
        name, value = command.identifier, node.plain()
        if name.startswith("summon:"):
            yield from _locate(node, content.find_texts(value, entity=_path_of(command.arguments[0])))
        elif name.startswith("function:"):
            yield from _loose_strings(node, "macro_argument")
        elif name.startswith(("data:merge:storage", "data:modify:storage")):
            found = list(content.find_in_storage(value))
            yield from _locate(node, found)
            covered = [item.path for item in found]
            yield from _loose_strings(node, "storage_string", covered)
        elif name.startswith(("data:merge:", "data:modify:")):
            entity = "text_display" if ":entity:" in name else ""
            keys = _path_keys(command) if name.startswith("data:modify:") else []
            if name.split(":")[-3:-1] in (["append", "value"], ["prepend", "value"]) or ":insert:" in name:
                keys = [*keys, 0]
            for key in reversed(keys):  # 補上路徑，才看得出這個值是什麼
                value = [value] if isinstance(key, int) else {key: value}
            for found in content.find_texts(value, entity=entity):
                if list(found.path[: len(keys)]) == keys:
                    yield from _locate(node, [Found(found.kind, found.path[len(keys) :], found.form)])

    # ------------------------------------------------------------ 拿來比對的文字

    def conditions(self, command: AstCommand, text: str) -> Iterator[tuple[str, object, str]]:
        """（原因, 值, 物品名稱）：指令用來比對的 NBT 內容。"""
        for argument, parser in zip(command.arguments, self.parsers(command.identifier)):
            if isinstance(argument, AstItemPredicate):
                item = _path_of(argument.identifier) if hasattr(argument, "identifier") else ""
                for node in walk(argument):
                    key, value = getattr(node, "key", None), getattr(node, "value", None)
                    if isinstance(key, AstResourceLocation) and _is_nbt(value):
                        yield "item_predicate", {_path_of(key): nbt_node(value, text).plain()}, item
                if argument.data_tags:
                    yield "item_predicate", nbt_node(argument.data_tags, text).plain(), item
            elif parser == "block_predicate" and isinstance(argument, AstBlock) and argument.data_tags:
                yield "block_predicate", nbt_node(argument.data_tags, text).plain(), ""
            elif isinstance(argument, AstNbtPath):
                for node in argument.components:
                    value = node.index if isinstance(node, AstNbtPathSubscript) else node
                    if isinstance(value, AstNbtCompound):
                        yield "data_condition", nbt_node(value, text).plain(), ""
            elif isinstance(argument, AstSelector):
                for option in argument.arguments:
                    if option.key.value == "nbt" and _is_nbt(option.value):
                        yield "selector_nbt", nbt_node(option.value, text).plain(), ""
            elif parser == "nbt_tag" and command.identifier.startswith("data:modify:storage") and _is_nbt(argument):
                # 存進 storage 的字串常用來和名稱比對
                node = nbt_node(argument, text)
                covered = [found.path for found in content.find_in_storage(node.plain())]
                for path, child in node.walk():
                    if isinstance(child.value, str) and not _inside(path, covered):
                        yield "string_literal", child.value, ""


def selector_names(text: str) -> Iterator[str]:
    for candidate in {text, text.replace("\\", "")}:
        for match in _SELECTOR_NAME.finditer(candidate):
            yield match[1].strip("\"'")


def _path_of(node) -> str:
    return node.path if isinstance(node, AstResourceLocation) else ""


def _path_keys(command: AstCommand) -> list:
    path = next((argument for argument in command.arguments if isinstance(argument, AstNbtPath)), None)
    keys: list = []
    for node in path.components if path else ():
        if isinstance(node, AstNbtPathKey):
            keys.append(node.value)
        elif isinstance(node, AstNbtPathSubscript):
            keys.append(0)
    return keys


def _locate(node: Node, found: Iterator[Found] | list[Found]) -> Iterator[tuple[Node, Found]]:
    for item in found:
        target = node.get(*item.path)
        if target is not None:
            yield target, item


def _inside(path: tuple, covered: list[tuple]) -> bool:
    return any(path[: len(prefix)] == prefix for prefix in covered)


def _loose_strings(node: Node, kind: str, covered: list[tuple] = ()) -> Iterator[tuple[Node, Found]]:
    """用途不明、但看起來像句子的字串；只記錄，讓使用者判斷。"""
    for path, child in node.walk():
        if isinstance(child.value, str) and _WORDS.search(child.value) and not _inside(path, covered):
            yield child, Found(kind, path, "")
