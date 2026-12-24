"""從地圖找出所有要翻譯的文字。"""

from anvill10n import nbtlib_light  # 要在 mecha 之前載入  # noqa: F401
from anvill10n.extract.carry import GRAPH, extract, extract_styles  # noqa: F401
from anvill10n.extract.extractor import Extractor  # noqa: F401
from anvill10n.extract.fragments import PAIR_FORMS  # noqa: F401
