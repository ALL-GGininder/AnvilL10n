"""圖片裡的英文：列出 → 校正 → 翻譯 → 產生候選圖 → 使用者逐張確認 → 產生地圖時寫入。

所有資料在 l10n/media/：pictures.json 是清單（source 可以手動校正 OCR 認錯的字），
<編號>.png 是候選圖，<編號>.preview.png 把原圖與候選圖放在一起方便比較。沒有經過使用者確認
的圖片不會寫入；確認之後又重新產生的，要再確認一次。
"""

import hashlib
import io
import json
from collections.abc import Callable, Collection, Sequence
from dataclasses import asdict, dataclass, field
from pathlib import Path

from PIL import Image

from anvill10n.common.errors import WorkspaceError
from anvill10n.common.files import write_atomic
from anvill10n.extract import Extractor
from anvill10n.media import mapart
from anvill10n.media.redraw import Block, redraw
from anvill10n.media.visual import TODO, map_colors, open_texture
from anvill10n.nbt import parse as parse_nbt
from anvill10n.nbt import write as write_nbt
from anvill10n.nbt.container import NbtFile
from anvill10n.translate import glossary
from anvill10n.translate.chunking import Chunk, Task
from anvill10n.translate.engines import Engine
from anvill10n.translate.glossary import OfficialTerms
from anvill10n.translate.private import private_in, sendable
from anvill10n.translate.session import Session
from anvill10n.workspace import records
from anvill10n.workspace.records import sha256

FOLDER = "l10n/media"
LIST = f"{FOLDER}/pictures.json"
KIND = "picture"
FONT = "C:/Windows/Fonts/msjhbd.ttc"  # 預設的字型；可以在設定檔 anvill10n.toml 的 [media] 改


@dataclass
class Text:
    """圖片裡的一段文字。"""

    source: str  # OCR 認出的英文，可以手動校正
    box: list[int]
    line_height: int
    centered: bool
    translation: str | None = None


@dataclass
class PictureItem:
    id: str
    file: str
    is_map: bool
    texts: list[Text] = field(default_factory=list)
    note: str | None = None  # 不能自動處理的原因
    warning: str | None = None  # 候選圖要特別注意的地方
    candidate: str | None = None  # 候選圖的 SHA-256
    approved: str | None = None  # 使用者確認過的候選圖的 SHA-256

    @property
    def is_approved(self) -> bool:
        return self.approved is not None and self.approved == self.candidate


def load(workspace: Path) -> list[PictureItem]:
    path = workspace / LIST
    if not path.exists():
        raise WorkspaceError("還沒有圖片清單，請先執行 media prepare")
    return parse(path.read_bytes())


def parse(data: bytes) -> list[PictureItem]:
    """pictures.json 的內容。"""
    items = json.loads(data)
    return [PictureItem(**{**item, "texts": [Text(**text) for text in item["texts"]]}) for item in items]


def save(workspace: Path, items: Sequence[PictureItem]) -> None:
    text = json.dumps([asdict(item) for item in items], ensure_ascii=False, indent=1)
    write_atomic(workspace / LIST, f"{text}\n".encode())


def prepare(workspace: Path) -> list[PictureItem]:
    """由視覺待辦建立清單；先前校正過或翻譯過的保留。"""
    todo = workspace / TODO
    if not todo.exists():
        raise WorkspaceError("還沒有視覺待辦，請先執行 visual")
    content = json.loads(todo.read_text(encoding="utf-8"))
    old = {item.file: item for item in load(workspace)} if (workspace / LIST).exists() else {}
    animated = {
        file for pack in Extractor(workspace).packs for name, file in pack.files.items() if f"{name}.mcmeta" in pack.files
    }  # fmt: skip
    items = []
    for is_map, picture in [(False, p) for p in content["textures"]] + [(True, p) for p in content["maps"]]:
        file = picture["file"]
        if file in old:
            items.append(old[file])
            continue
        name = hashlib.sha256(file.encode()).hexdigest()[:8]
        note = "動畫貼圖有多個影格，請用繪圖軟體處理" if file in animated else None
        items.append(PictureItem(name, file, is_map, group_lines(picture["texts"]), note))
    save(workspace, items)
    return items


def group_lines(lines: Sequence[dict]) -> list[Text]:
    """把上下相鄰、大小相近的行合成一段；同一句話常被拆成好幾行。"""
    groups: list[list[dict]] = []
    for line in sorted(lines, key=lambda line: (line["box"][1], line["box"][0])):
        left, top, right, bottom = line["box"]
        height = bottom - top
        for group in groups:
            before = group[-1]["box"]
            tall = before[3] - before[1]
            close = -height // 2 <= top - before[3] <= 1.3 * max(height, tall)
            overlap = min(right, before[2]) - max(left, before[0])
            if close and overlap > 0 and 0.5 <= height / max(1, tall) <= 2:
                group.append(line)
                break
        else:
            groups.append([line])
    return [_text(group) for group in groups]


def _text(group: Sequence[dict]) -> Text:
    boxes = [line["box"] for line in group]
    left, right = min(box[0] for box in boxes), max(box[2] for box in boxes)
    heights = sorted(box[3] - box[1] for box in boxes)
    height = max(1, heights[len(heights) // 2])
    centers = [(box[0] + box[2]) / 2 for box in boxes]
    lefts = [box[0] for box in boxes]
    # 各行的中心比左緣更對齊，就是置中；只有一行時也當作置中
    centered = len(group) == 1 or max(centers) - min(centers) <= max(lefts) - min(lefts)
    return Text(
        " ".join(line["text"] for line in group),
        [left, min(box[1] for box in boxes), right, max(box[3] for box in boxes)],
        height, centered,
    )  # fmt: skip


def translate(workspace: Path, engine: Engine, official: OfficialTerms | None) -> tuple[int, int]:
    """翻譯還沒有譯文的圖片文字；回傳這次完成的段數，以及因為有玩家名稱而沒有送出的段數。"""
    items, found = load(workspace), records.load(workspace)
    private = private_in(workspace, found)
    untranslated = {
        f"{item.id}_{index}": text
        for item in items if item.note is None
        for index, text in enumerate(item.texts) if text.translation is None and text.source.strip()
    }  # fmt: skip
    waiting = {uid: text for uid, text in untranslated.items() if text.source not in private}
    kept = len(untranslated) - len(waiting)
    if not waiting:
        return 0, kept
    engine.prepare()
    session = Session(engine, glossary.locked(sendable(glossary.load(workspace), private)), official, found, lambda message: None)
    tasks = [Task(uid, KIND, "圖片上的文字，由 OCR 辨識", text.source, [uid]) for uid, text in waiting.items()]
    session.run([Chunk(tasks[start : start + 30]) for start in range(0, len(tasks), 30)], lambda outcomes: None)
    done = 0
    for uid, text in waiting.items():
        outcome = session.outcomes.get(uid)
        if outcome and outcome.status == records.TRANSLATED:
            text.translation = outcome.text
            done += 1
    save(workspace, items)
    return done, kept


def render(workspace: Path, font: str) -> list[PictureItem]:
    """替有譯文的圖片產生候選圖，回傳有候選圖的項目。"""
    if not Path(font).is_file():
        raise WorkspaceError(f"找不到字型 {font}，請在 anvill10n.toml 的 [media] 設定 font")
    items, extractor, result = load(workspace), Extractor(workspace), []
    for item in items:
        texts = [text for text in item.texts if text.translation]
        if item.note is not None or not texts:
            continue
        original = _original(extractor, item)
        blocks = [
            (Block(tuple(text.box), text.line_height, text.centered), text.translation) for text in texts
        ]  # fmt: skip
        for number, (block, _) in enumerate(blocks, 1):
            left, top, right, bottom = block.box
            if not (max(left, 0) < min(right, original.width) and max(top, 0) < min(bottom, original.height)):
                raise WorkspaceError(
                    f"{item.file} 第 {number} 段的 box {list(block.box)} 不在圖片裡（{original.width}×{original.height}），"
                    "請修改 pictures.json 再執行一次"
                )
        candidate, crowded = redraw(original, blocks, font)
        item.warning = None
        if crowded:
            item.warning = f"第 {'、'.join(str(index + 1) for index in crowded)} 段放不進原本的範圍，請縮短譯文或調整 box"
        elif len(texts) < len(item.texts):
            item.warning = "還有沒翻譯的段落，會留著英文"
        if item.is_map:  # 地圖畫只有固定的顏色，候選圖要和遊戲裡看到的一樣
            colors = map_colors(extractor.read_bytes(item.file))
            candidate = mapart.decode(mapart.encode(candidate, colors))
        data = _png(candidate)
        write_atomic(workspace / FOLDER / f"{item.id}.png", data)
        preview = Image.new("RGBA", (original.width * 2 + 8, original.height), "#808080")
        preview.paste(original, (0, 0), original)
        preview.paste(candidate, (original.width + 8, 0), candidate)
        write_atomic(workspace / FOLDER / f"{item.id}.preview.png", _png(preview))
        item.candidate = sha256(data)
        result.append(item)
    save(workspace, items)
    return result


def approve(workspace: Path, ids: Collection[str]) -> list[PictureItem]:
    """記錄使用者確認過的候選圖；要逐一指定編號。"""
    items = load(workspace)
    known = {item.id: item for item in items if item.candidate}
    if unknown := set(ids) - known.keys():
        raise WorkspaceError(f"沒有這些候選圖：{'、'.join(sorted(unknown))}")
    for name in ids:
        path = workspace / FOLDER / f"{name}.png"
        known[name].candidate = known[name].approved = sha256(path.read_bytes())  # 使用者可能自己修過
    save(workspace, items)
    return [known[name] for name in ids]


def candidates(workspace: Path) -> dict[str, bytes]:
    """所有候選圖與預覽圖：工作區裡的位置 → 內容；快照要一起保存。"""
    if not (workspace / LIST).exists():
        return {}
    names = [f"{FOLDER}/{item.id}{end}" for item in load(workspace) if item.candidate for end in (".png", ".preview.png")]
    return {name: (workspace / name).read_bytes() for name in names if (workspace / name).exists()}


def approved(listing: bytes | None, read: Callable[[str], bytes | None], extractor: Extractor) -> dict[str, bytes]:
    """使用者確認過的圖片：存放的位置 → 要寫進成品的內容。

    listing 是 pictures.json 的內容；read 讀取候選圖，參數是工作區裡的位置。
    """
    outputs = {}
    for item in parse(listing) if listing else []:
        if not item.is_approved:
            continue
        data = read(f"{FOLDER}/{item.id}.png")
        if data is None or sha256(data) != item.approved:
            raise WorkspaceError(f"候選圖 {item.id} 在確認之後又改過或不見了，請重新確認")
        original = extractor.read_bytes(item.file)
        image = Image.open(io.BytesIO(data)).convert("RGBA")
        if image.size != _open(item, original).size:
            raise WorkspaceError(f"候選圖 {item.id} 的尺寸和原圖不同，請修改後重新確認")
        outputs[extractor.files[item.file]] = _map_file(original, image) if item.is_map else data
    return outputs


def _original(extractor: Extractor, item: PictureItem) -> Image.Image:
    return _open(item, extractor.read_bytes(item.file))


def _open(item: PictureItem, data: bytes) -> Image.Image:
    return mapart.decode(map_colors(data)) if item.is_map else open_texture(data, animated=False)


def _map_file(original: bytes, image: Image.Image) -> bytes:
    container = NbtFile(original)
    [(index, content)] = container.items()
    name, root = parse_nbt(content)
    colors = root.get("data").get("colors")
    colors.value = mapart.encode(image, colors.value)
    return container.write({index: write_nbt(name, root)})[0]


def _png(image: Image.Image) -> bytes:
    buffer = io.BytesIO()
    image.save(buffer, "PNG", optimize=True)
    return buffer.getvalue()
