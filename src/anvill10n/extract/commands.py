"""找出指令參數（物品、實體、方塊、data 的值）裡的文字，以及指令拿來比對的文字。"""

import re
from collections.abc import Iterator
from dataclasses import dataclass, replace

from mecha import AstNode
from mecha.ast import (
    AstBlock,
    AstCommand,
    AstItemPredicate,
    AstItemStack,
    AstMessage,
    AstNbtCompound,
    AstNbtList,
    AstNbtPath,
    AstNbtPathKey,
    AstNbtPathSubscript,
    AstNbtValue,
    AstResourceLocation,
    AstSelectorArgument,
)

from anvill10n.extract import content
from anvill10n.extract.content import Found
from anvill10n.extract.jsonfile import Node
from anvill10n.textcomp.model import Raw

# 選擇器的 name 條件；直接比對原文，連同藏在文字元件裡、多層跳脫的也找得到
_SELECTOR_NAME = re.compile(r"""[\[,]\s*name\s*=\s*!?\s*("[^"]*"|'[^']*'|[^,\]"'\s]+)""")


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


_REGISTRIES = {"loot_table": "loot_table", "loot_modifier": "item_modifier", "dialog": "dialog"}
_COPIED = {"CustomName", "custom_name", "item_name", "Name"}  # 名稱在 NBT 路徑裡的最後一段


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
        is_loot = name.startswith("loot:")
        for argument, parser in zip(command.arguments, self.parsers(name)):
            if is_loot and parser != "loot_table":
                continue  # 用來計算掉落物的工具，不是給玩家的物品
            if parser == "item_stack" and isinstance(argument, AstItemStack):
                yield from self._item(argument, text)
            elif parser == "block_state" and isinstance(argument, AstBlock) and argument.data_tags:
                node = nbt_node(argument.data_tags, text)
                yield from _with_unknown(node, content.find_texts(node.plain()))
            elif parser in _REGISTRIES and _is_nbt(argument):  # 直接寫在指令裡，和資料包的檔案結構相同
                node = nbt_node(argument, text)
                yield from _with_unknown(node, content.find_in_registry(_REGISTRIES[parser], node.plain()))
            elif parser in ("nbt_compound_tag", "nbt_tag") and _is_nbt(argument):
                yield from self._nbt(command, nbt_node(argument, text))

    def _item(self, stack: AstItemStack, text: str) -> Iterator[tuple[Node, Found]]:
        item = _path_of(stack.identifier)
        for component in stack.arguments:
            value = getattr(component, "value", None)
            if value is not None and _is_nbt(value):
                node = nbt_node(value, text)
                key = _path_of(component.key)
                found = list(content.find_texts({key: node.plain()}, item=item))
                unknown = content.unknown_texts({key: node.plain()}, found)
                yield from _locate(node, [replace(entry, path=entry.path[1:]) for entry in (*found, *unknown)])
        if stack.data_tags:
            node = nbt_node(stack.data_tags, text)
            yield from _with_unknown(node, content.find_texts(node.plain(), item=item))

    def _nbt(self, command: AstCommand, node: Node) -> Iterator[tuple[Node, Found]]:
        name, value = command.identifier, node.plain()
        if name.startswith("summon:"):
            entity = _path_of(command.arguments[0])
            found = list(content.find_texts(value, entity=entity))
            yield from _locate(node, [*found, *content.unknown_texts(value, found, entity=entity)])
        elif name.startswith("function:"):
            yield from _locate(node, _named("macro_argument", content.unknown_texts(value, [], free=True)))
        elif name.startswith(("data:merge:storage", "data:modify:storage")):
            found = list(content.find_in_storage(value))
            yield from _locate(node, found)
            yield from _locate(node, _named("storage_string", content.unknown_texts(value, found, free=True)))
        elif name.startswith(("data:merge:", "data:modify:")):
            entity = "text_display" if ":entity:" in name else ""
            keys = _path_keys(command) if name.startswith("data:modify:") else []
            if name.split(":")[-3:-1] in (["append", "value"], ["prepend", "value"]) or ":insert:" in name:
                keys = [*keys, 0]
            for key in reversed(keys):  # 補上路徑，才看得出這個值是什麼
                value = [value] if isinstance(key, int) else {key: value}
            found = list(content.find_texts(value, entity=entity))
            for entry in (*found, *content.unknown_texts(value, found)):
                if list(entry.path[: len(keys)]) == keys:
                    yield from _locate(node, [replace(entry, path=entry.path[len(keys) :])])

    # ------------------------------------------------------------ 拿來比對的文字

    def conditions(self, command: AstCommand, text: str) -> Iterator["Condition"]:
        """指令用來比對的 NBT 內容；選擇器的條件另外由 selector_conditions 處理。"""
        for argument, parser in zip(command.arguments, self.parsers(command.identifier)):
            if isinstance(argument, AstItemPredicate):
                item = _path_of(argument.identifier) if hasattr(argument, "identifier") else ""
                for node in walk(argument):
                    key, value = getattr(node, "key", None), getattr(node, "value", None)
                    if isinstance(key, AstResourceLocation) and _is_nbt(value):
                        yield Condition("item_predicate", nbt_node(value, text), _path_of(key), item)
                if argument.data_tags:
                    yield Condition("item_predicate", nbt_node(argument.data_tags, text), None, item)
            elif parser == "loot_table" and _is_nbt(argument):
                for node in content.conditions_in(nbt_node(argument, text)):
                    yield Condition("json_predicate", node)
            elif parser == "block_predicate" and isinstance(argument, AstBlock) and argument.data_tags:
                yield Condition("block_predicate", nbt_node(argument.data_tags, text))
            elif isinstance(argument, AstNbtPath):
                for node in argument.components:
                    value = node.index if isinstance(node, AstNbtPathSubscript) else node
                    if isinstance(value, AstNbtCompound):
                        yield Condition("data_condition", nbt_node(value, text))
            elif parser == "nbt_tag" and command.identifier.startswith("data:modify:storage") and _is_nbt(argument):
                # 存進 storage 的字串常用來和名稱比對
                node = nbt_node(argument, text)
                value = node.plain()
                for path, _ in content.uncovered(value, list(content.find_in_storage(value))):
                    yield Condition("string_literal", node.get(*path))

    # ------------------------------------------------------------ 其他用途

    def values(self, command: AstCommand, text: str) -> Iterator:
        """指令裡直接寫的物品、方塊、實體等資料；裡面可能還有指令。"""
        for argument in command.arguments:
            if isinstance(argument, AstItemStack):
                for component in argument.arguments:
                    if _is_nbt(value := getattr(component, "value", None)):
                        yield {_path_of(component.key): nbt_node(value, text).plain()}
            if tags := getattr(argument, "data_tags", None):
                yield nbt_node(tags, text).plain()
            elif _is_nbt(argument):
                yield nbt_node(argument, text).plain()

    def compared(self, command: AstCommand, text: str) -> Iterator:
        """指令拿來比對的物品、方塊與實體資料，以及 data modify 寫進的值（補上路徑）。"""
        for condition in self.conditions(command, text):
            yield {condition.key: condition.node.plain()} if condition.key else condition.node.plain()
        for argument in command.arguments:
            if not isinstance(argument, AstCommand):
                yield from (node.plain() for node in selector_conditions(argument, text)[1])
            if command.identifier.startswith("data:modify:") and _is_nbt(argument):
                value = nbt_node(argument, text).plain()
                for key in reversed(_path_keys(command)):
                    value = [value] if isinstance(key, int) else {key: value}
                yield value

    def copied_name(self, command: AstCommand) -> str | None:
        """data modify … 把名稱複製到別處時，新的欄位名稱；巨集之後可以用 $(欄位) 取用。"""
        if not re.match(r"data:modify:.*:set:(?:from|string):", command.identifier):
            return None
        paths = [argument for argument in command.arguments if isinstance(argument, AstNbtPath)]
        keys = [[str(n.value).removeprefix("minecraft:") for n in p.components if isinstance(n, AstNbtPathKey)] for p in paths]
        if len(keys) == 2 and keys[0] and keys[1] and keys[1][-1] in _COPIED:
            return keys[0][-1]
        return None


@dataclass(frozen=True)
class Condition:
    reason: str
    node: Node
    key: str | None = None  # node 是物品的哪個元件，例如 custom_name
    item: str = ""


def selector_conditions(command: AstNode, text: str) -> tuple[list[Node], list[Node]]:
    """指令裡所有選擇器的（name 條件, nbt 條件）。

    聊天訊息裡的選擇器不列入：那一段會隨譯文重組，位置不固定。
    """
    names, tags, pending = [], [], [command]
    while pending:
        node = pending.pop()
        if isinstance(node, AstMessage):
            continue
        pending += node
        if isinstance(node, AstSelectorArgument) and node.value is not None:
            if node.key.value == "name" and isinstance(getattr(node.value, "value", None), str):
                names.append(Node(str(node.value.value), node.value.location.pos, node.value.end_location.pos))
            elif node.key.value == "nbt" and _is_nbt(node.value):
                tags.append(nbt_node(node.value, text))
    return names, tags


def selector_names(text: str) -> list[str]:
    """文字中所有像是 [name=…] 的條件，包括藏在文字元件裡、經過跳脫的。"""
    return [match[1].strip("\"'") for match in _SELECTOR_NAME.finditer(text.replace("\\", ""))]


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


def _with_unknown(node: Node, found: Iterator[Found]) -> Iterator[tuple[Node, Found]]:
    """認得的文字，再加上其他看起來像英文的字串。"""
    known = list(found)
    yield from _locate(node, [*known, *content.unknown_texts(node.plain(), known)])


def _named(kind: str, found: Iterator[Found]) -> Iterator[Found]:
    return (replace(item, kind=kind) for item in found)
