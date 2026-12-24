"""測試用的紀錄。"""

import hashlib

from anvill10n.textcomp import Message
from anvill10n.textcomp.markup import PLACEHOLDER
from anvill10n.workspace.records import Record


def record(text: str, kind: str = "tellraw", file: str = "a.mcfunction", line: int = 1, **fields) -> Record:
    """text 可以是純文字，或已解析的文字元件。"""
    [unit, *_] = Message(text, "snbt").units()
    uid = hashlib.sha256(f"{file}:{line}:{kind}:{text}".encode()).hexdigest()[:12]
    defaults = {
        "uid": uid,
        "source_type": "mcfunction",
        "file": file,
        "anchor": {"line": line, "kind": kind, "unit": 0},
        "span": [line, line + 1],
        "file_sha256": "",
        "profile": "component_snbt",
        "syntax": "command",
        "risk": "SAFE",
        "context_hint": f"函式 {file}",
        "raw_text_joined": unit.text,
        "markup": unit.markup,
        "placeholders": PLACEHOLDER.findall(unit.markup),
    }
    return Record(**{**defaults, **fields})
