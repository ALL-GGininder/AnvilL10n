// 產生一個自製的假遊戲：一個正式版、中文語言檔、幾個物品的模型與貼圖。內容全部自編，沒有任何官方檔案。
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { crc32 } from "node:zlib";
import { PNG } from "pngjs";

export const FAKE_VERSION = "98.1";

/** 沒有壓縮的 zip。 */
export function zip(files: Record<string, Buffer>): Buffer {
  const parts: Buffer[] = [];
  const index: Buffer[] = [];
  let at = 0;
  for (const [name, data] of Object.entries(files)) {
    const title = Buffer.from(name);
    // 本機標頭和目錄共用的欄位：版本、旗標、壓縮、時間、日期、CRC、大小、檔名長度、額外欄位長度。
    const common = Buffer.alloc(26);
    common.writeUInt16LE(20, 0);
    common.writeUInt16LE(0x21, 8);
    common.writeUInt32LE(crc32(data), 10);
    common.writeUInt32LE(data.length, 14);
    common.writeUInt32LE(data.length, 18);
    common.writeUInt16LE(title.length, 22);
    const local = Buffer.concat([Buffer.from("PK\x03\x04"), common, title, data]);
    const rest = Buffer.alloc(14);
    rest.writeUInt32LE(at, 10);
    index.push(Buffer.concat([Buffer.from("PK\x01\x02\x14\x00"), common, rest, title]));
    parts.push(local);
    at += local.length;
  }
  const directory = Buffer.concat(index);
  const end = Buffer.alloc(22);
  end.write("PK\x05\x06", 0, "latin1");
  end.writeUInt16LE(index.length, 8);
  end.writeUInt16LE(index.length, 10);
  end.writeUInt32LE(directory.length, 12);
  end.writeUInt32LE(at, 16);
  return Buffer.concat([...parts, directory, end]);
}

/** `paint` 回傳每個點的顏色，`null` 是透明。 */
function picture(paint: (x: number, y: number) => [number, number, number] | null): Buffer {
  const png = new PNG({ width: 16, height: 16 });
  for (let y = 0; y < 16; y++) {
    for (let x = 0; x < 16; x++) {
      const color = paint(x, y);
      png.data.set(color ? [...color, 255] : [0, 0, 0, 0], (y * 16 + x) * 4);
    }
  }
  return PNG.sync.write(png);
}

const json = (value: unknown) => Buffer.from(JSON.stringify(value));

export const LANG = {
  "item.minecraft.iron_sword": "鐵劍", "item.minecraft.diamond_sword": "測試鑽石劍", "item.minecraft.potion": "測試藥水",
  "block.minecraft.stone": "測試石頭", "block.minecraft.chest": "測試箱子",
  "enchantment.minecraft.sharpness": "測試鋒利", "enchantment.minecraft.smite": "測試剋星", "enchantment.minecraft.unbreaking": "測試耐久",
  "enchantment.level.3": "III", "enchantment.level.5": "V",
  "item.modifiers.mainhand": "測試：在慣用手時", "attribute.modifier.equals.0": "%s %s", "attribute.modifier.plus.0": "+%s %s",
  "attribute.name.attack_damage": "測試傷害", "attribute.name.attack_speed": "測試速度", "attribute.name.max_health": "測試生命",
  "item.unbreakable": "測試無法破壞",
  "item.minecraft.emerald": "測試寶石", "entity.minecraft.zombie": "測試殭屍", "entity.minecraft.skeleton": "測試骷髏", "entity.minecraft.villager.cleric": "測試牧師",
  "effect.minecraft.speed": "測試加速", "attribute.name.movement_speed": "測試移動",
};

/** 在 `root` 建立假遊戲資料夾，回傳 `root`。 */
export function writeFakeGame(root: string): string {
  const item = (id: string, model: object, texture: Buffer, folder = "item") => ({
    [`assets/minecraft/items/${id}.json`]: json({ model: { type: "minecraft:model", model: `minecraft:${folder}/${id}` } }),
    [`assets/minecraft/models/${folder}/${id}.json`]: json(model),
    [`assets/minecraft/textures/${folder}/${id}.png`]: texture,
  });
  const flat = (id: string) => ({ parent: "minecraft:item/generated", textures: { layer0: `minecraft:item/${id}` } });
  // 只有左半邊的長條，轉到背面會跑到右半邊。
  const bar = (color: [number, number, number]) => picture((x, y) => (x >= 2 && x < 6 && y >= 1 && y < 15 ? color : null));
  const jar = zip({
    "assets/minecraft/models/item/generated.json": json({ parent: "builtin/generated" }),
    ...item("iron_sword", flat("iron_sword"), bar([40, 220, 60])),
    ...item("diamond_sword", flat("diamond_sword"), bar([30, 90, 230])),
    ...item("stone", { parent: "minecraft:block/cube_all", textures: { all: "minecraft:block/stone" } }, picture(() => [200, 40, 40]), "block"),
    "assets/minecraft/models/block/cube_all.json": json({ elements: [{ from: [0, 0, 0], to: [16, 16, 16] }], textures: { north: "#all" } }),
    // 介面材質只給一張，其他的由內建的補上。
    "assets/minecraft/textures/item/enchanted_book.png": picture((x, y) => (x > 1 && x < 14 && y > 2 && y < 13 ? [150, 60, 160] : null)),
  });
  const version = join(root, "versions", FAKE_VERSION);
  const hash = "0123456789abcdef0123456789abcdef01234567";
  mkdirSync(version, { recursive: true });
  mkdirSync(join(root, "assets/indexes"), { recursive: true });
  mkdirSync(join(root, "assets/objects/01"), { recursive: true });
  writeFileSync(join(version, `${FAKE_VERSION}.json`), json({ id: FAKE_VERSION, type: "release", releaseTime: "2030-01-01T00:00:00+00:00", assetIndex: { id: "9" } }));
  writeFileSync(join(version, `${FAKE_VERSION}.jar`), jar);
  writeFileSync(join(root, "assets/indexes/9.json"), json({ objects: { "minecraft/lang/zh_tw.json": { hash, size: 1 } } }));
  writeFileSync(join(root, "assets/objects/01", hash), json(LANG));
  return root;
}
