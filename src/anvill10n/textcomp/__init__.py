"""文字元件：解析、轉成標記文字、由譯文重建。"""

from anvill10n.textcomp.markup import MarkupError, Message, Unit
from anvill10n.textcomp.model import ComponentError, dumps

__all__ = ["ComponentError", "MarkupError", "Message", "Unit", "dumps"]
