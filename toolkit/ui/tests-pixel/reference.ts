// 標準圖：直接讀遊戲的原檔與點陣字，照遊戲的規則一點一點畫。
// 刻意不使用 crates/theme 選好的材質、樣式表與字型檔，這樣兩邊畫得一樣才有意義。
// 內建風格的材質沒有原檔，只能用 crates/theme 畫的那一份；這裡核對的是縮放和版面。
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { inflateRawSync } from "node:zlib";
import { PNG } from "pngjs";
import type { Part } from "../gallery/cases";
import type { Line } from "../gallery/texts";

type Color = [number, number, number, number];
/** 名稱對應到哪張材質，另外寫的一份，不是被測程式匯出的。 */
const PATHS: Record<string, string> = JSON.parse(readFileSync(join(import.meta.dirname, "../../crates/theme/tests/textures.json"), "utf8"));

type Scaling = { type: "stretch" } | { type: "nine"; border: [number, number, number, number]; stretch: boolean };
/** 一個字：有點的位置，單位是半個 GUI 像素，`shadow` 是陰影位移幾個單位。 */
interface Glyph { dots: [number, number][]; advance: number; shadow: 1 | 2 }

export const rgb = (hex: string): Color => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16)).concat(255) as Color;

/** 讀 zip 裡的第一個 .hex。 */
function readHex(path: string): Map<number, string> {
  const zip = readFileSync(path);
  const found = new Map<number, string>();
  for (let at = zip.indexOf("PK\u0001\u0002", 0, "latin1"); at >= 0 && zip.readUInt32LE(at) === 0x02014b50;) {
    const [size, name, extra, comment] = [zip.readUInt32LE(at + 20), zip.readUInt16LE(at + 28), zip.readUInt16LE(at + 30), zip.readUInt16LE(at + 32)];
    if (zip.toString("utf8", at + 46, at + 46 + name).endsWith(".hex")) {
      const local = zip.readUInt32LE(at + 42);
      const start = local + 30 + zip.readUInt16LE(local + 26) + zip.readUInt16LE(local + 28);
      const data = zip.subarray(start, start + size);
      const text = (zip.readUInt16LE(at + 10) === 0 ? data : inflateRawSync(data)).toString();
      for (const line of text.split("\n")) if (line.includes(":")) found.set(parseInt(line, 16), line.trim().split(":")[1]);
    }
    at += 46 + name + extra + comment;
  }
  return found;
}

/** 背包畫面（176×166）的外框：四個角各 4 點，邊重複第 20 點，中間是 (5, 5) 的底色。 */
function cutPanel(inventory: PNG): PNG {
  const panel = new PNG({ width: 16, height: 16 });
  const from = (at: number, size: number) => (at < 4 ? at : at < 12 ? 20 : size - (16 - at));
  for (let y = 0; y < 16; y++) for (let x = 0; x < 16; x++) {
    const middle = x >= 4 && x < 12 && y >= 4 && y < 12;
    PNG.bitblt(inventory, panel, middle ? 5 : from(x, 176), middle ? 5 : from(y, 166), 1, 1, x, y);
  }
  return panel;
}

/** 一種風格的原始資料。 */
export class Source {
  readonly style: "vanilla" | "builtin";
  #sprites = new Map<string, PNG>();
  #scaling = new Map<string, Scaling>();
  #builtin: Record<string, Scaling>;
  #glyphs = new Map<number, Glyph>();
  #hex: Map<number, string>[] = [];
  #wide: { from: number; to: number; left: number; right: number }[] = [];

  constructor(private folder: string) {
    const source = join(folder, "source");
    this.style = JSON.parse(readFileSync(join(folder, "theme.json"), "utf8")).style;
    this.#builtin = JSON.parse(readFileSync(join(source, "builtin.json"), "utf8"));
    // 內建字型的寬度規則和遊戲相同，但寫死在這裡，不讀被測的程式。
    this.#wide = [[0x3001, 0x30ff], [0x3200, 0x9fff], [0xf900, 0xfaff], [0xff01, 0xff5e]].map(([from, to]) => ({ from, to, left: 0, right: 15 }));
    if (existsSync(join(source, "unifont.zip"))) {
      this.#hex.push(readHex(join(source, "unifont.zip")));
      this.#readBitmaps(source);
    }
    this.#hex.push(readHex(join(source, "builtin.zip")));
    // 遊戲的空白有自己的來源，粗體時加寬 1 個 GUI 像素；內建字型的空白和其他字一樣是 Unifont，加寬半個。
    this.#glyphs.set(32, { dots: [], advance: 8, shadow: this.style === "vanilla" ? 2 : 1 });
  }

  sprite(name: string): PNG {
    if (!this.#sprites.has(name)) this.#read(name);
    return this.#sprites.get(name)!;
  }

  scaling(name: string): Scaling {
    if (!this.#scaling.has(name)) this.#read(name);
    return this.#scaling.get(name)!;
  }

  #read(name: string): void {
    const keep = (image: PNG, scaling: Scaling) => { this.#sprites.set(name, image); this.#scaling.set(name, scaling); };
    const read = (file: string) => PNG.sync.read(readFileSync(file));
    if (this.style === "builtin" || !(name in PATHS)) return keep(read(join(this.folder, "source/builtin", `${name}.png`)), this.#builtin[name]);

    const file = join(this.folder, "source/textures", `${PATHS[name]}.png`);
    const image = read(file);
    if (name === "panel") return keep(cutPanel(image), { type: "nine", border: [4, 4, 4, 4], stretch: false });
    const scaling = existsSync(`${file}.mcmeta`) ? JSON.parse(readFileSync(`${file}.mcmeta`, "utf8")).gui?.scaling : undefined;
    if (scaling?.type !== "nine_slice") return keep(image, { type: "stretch" });
    const { border } = scaling;
    keep(image, { type: "nine", stretch: scaling.stretch_inner ?? false,
      border: typeof border === "number" ? [border, border, border, border] : [border.top, border.right, border.bottom, border.left] });
  }

  #readBitmaps(source: string): void {
    const { providers } = JSON.parse(readFileSync(join(source, "default.json"), "utf8"));
    for (const { type, file, chars, ascent, height = 8 } of providers) {
      if (type !== "bitmap") continue;
      const image = PNG.sync.read(readFileSync(join(source, file.split("/").pop())));
      const width = image.width / [...chars[0]].length;
      (chars as string[]).forEach((line, row) => [...line].forEach((letter, column) => {
        const code = letter.codePointAt(0)!;
        if (code === 0 || this.#glyphs.has(code)) return;
        const dots: [number, number][] = [];
        let widest = 0;
        for (let y = 0; y < height; y++) for (let x = 0; x < width; x++) {
          if (image.data[((row * height + y) * image.width + column * width + x) * 4 + 3] === 0) continue;
          widest = Math.max(widest, x + 1);
          for (const [i, j] of [[0, 0], [1, 0], [0, 1], [1, 1]]) dots.push([2 * x + i, 2 * (y + 7 - ascent) + j]);
        }
        this.#glyphs.set(code, { dots, advance: 2 * (widest + 1), shadow: 2 });
      }));
    }
  }

  glyph(letter: string): Glyph {
    const code = letter.codePointAt(0)!;
    const known = this.#glyphs.get(code);
    if (known) return known;
    const hex = this.#hex.map((map) => map.get(code)).find(Boolean);
    if (!hex) throw new Error(`標準圖沒有這個字：${letter}`);
    const digits = hex.length / 16;
    const dots: [number, number][] = [];
    for (let y = 0; y < 16; y++) {
      const bits = parseInt(hex.slice(y * digits, (y + 1) * digits), 16);
      for (let x = 0; x < digits * 4; x++) if ((bits >> (digits * 4 - 1 - x)) & 1) dots.push([x, y]);
    }
    const range = this.#wide.find(({ from, to }) => code >= from && code <= to);
    // 沒有點的字（全形空白）用整個寬度。
    const left = range?.left ?? (dots.length ? Math.min(...dots.map(([x]) => x)) : 0);
    const right = range?.right ?? (dots.length ? Math.max(...dots.map(([x]) => x)) : digits * 4 - 1);
    // 遊戲：寬度除以 2（捨去小數）再加 1 個 GUI 像素。
    const glyph: Glyph = { dots: dots.map(([x, y]) => [x - left, y]), advance: 2 * (Math.floor((right - left + 1) / 2) + 1), shadow: 1 };
    this.#glyphs.set(code, glyph);
    return glyph;
  }

  /** 文字寬度，GUI 像素。 */
  width(text: string): number {
    return [...text].reduce((sum, letter) => sum + this.glyph(letter).advance, 0) / 2;
  }
}

/** 一張標準圖。座標都是 GUI 像素；`scale` 是一個 GUI 像素有幾個實體像素，2 或 4。 */
export class Canvas {
  readonly image: PNG;

  constructor(private source: Source, private scale: 2 | 4, width: number, height: number, background: string) {
    this.image = new PNG({ width, height });
    for (let i = 0; i < width * height; i++) this.image.data.set(rgb(background), i * 4);
  }

  /** 疊上一點；座標是實體像素。 */
  #dot(x: number, y: number, [r, g, b, a]: Color): void {
    if (x < 0 || y < 0 || x >= this.image.width || y >= this.image.height || a === 0) return;
    const at = (y * this.image.width + x) * 4;
    [r, g, b].forEach((value, i) => { this.image.data[at + i] = Math.round((value * a + this.image.data[at + i] * (255 - a)) / 255); });
  }

  fill(x: number, y: number, width: number, height: number, color: Color): void {
    for (let j = 0; j < Math.round(height * this.scale); j++) for (let i = 0; i < Math.round(width * this.scale); i++) this.#dot(Math.round(x * this.scale) + i, Math.round(y * this.scale) + j, color);
  }

  #paint(name: string, x: number, y: number, width: number, height: number, across: (at: number) => number, down: (at: number) => number): void {
    const { data, width: stride } = this.source.sprite(name);
    for (let j = 0; j < Math.round(height * this.scale); j++) for (let i = 0; i < Math.round(width * this.scale); i++) {
      const at = (down(j) * stride + across(i)) * 4;
      this.#dot(Math.round(x * this.scale) + i, Math.round(y * this.scale) + j, [data[at], data[at + 1], data[at + 2], data[at + 3]]);
    }
  }

  /** 照材質自帶的縮放設定放大。中間重複的部分從正中央開始排，和 CSS 相同。 */
  skin(name: string, x: number, y: number, width: number, height: number, clip = width): void {
    const image = this.source.sprite(name);
    const scaling = this.source.scaling(name);
    const axis = (size: number, before: number, after: number, target: number) => {
      const full = Math.round(target * this.scale);
      const stretch = scaling.type === "stretch" || scaling.stretch;
      const [near, far, middle] = [before * this.scale, full - after * this.scale, size - before - after];
      return (at: number) => {
        if (at < near) return Math.floor(at / this.scale);
        if (at >= far) return size - after + Math.floor((at - far) / this.scale);
        const length = far - near;
        // 取樣點剛好落在兩個來源像素的交界時兩邊都對，瀏覽器取前一個。
        if (stretch) return before + Math.ceil(((at - near + 0.5) * middle) / length) - 1;
        const tile = middle * this.scale;
        const offset = (at - near - (length - tile) / 2) % tile;
        return before + Math.floor((offset < 0 ? offset + tile : offset) / this.scale);
      };
    };
    const [top, right, bottom, left] = scaling.type === "nine" ? scaling.border : [0, 0, 0, 0];
    this.#paint(name, x, y, clip, height, axis(image.width, left, right, width), axis(image.height, top, bottom, height));
  }

  tile(name: string, x: number, y: number, width: number, height: number): void {
    const image = this.source.sprite(name);
    this.#paint(name, x, y, width, height, (at) => Math.floor(at / this.scale) % image.width, (at) => Math.floor(at / this.scale) % image.height);
  }

  /** 字的一點，座標是半個 GUI 像素。 */
  #half(x: number, y: number, color: Color): void {
    const size = this.scale / 2;
    for (let j = 0; j < size; j++) for (let i = 0; i < size; i++) this.#dot(x * size + i, y * size + j, color);
  }

  /** 一行字，(x, y) 是字的左上角。先畫全部的陰影，再畫字，最後畫線。 */
  text(line: Line, x: number, y: number): void {
    const color = rgb(line.color);
    const shade = color.map((value, i) => (i < 3 ? Math.floor(value / 4) : 255)) as Color;
    const dots: [number, number, number][] = [];
    let pen = Math.round(x * 2);
    const top = Math.round(y * 2);
    for (const letter of line.text) {
      const glyph = this.source.glyph(letter);
      for (const [dx, dy] of glyph.dots) {
        // 斜體：四個角往左右移 1 個 GUI 像素，每一點取它中心所在的位置。
        let slant = 0;
        if (line.italic) {
          const shift = 2 * (1 - 0.25 * ((dy + 0.5) / 2));
          while (Math.floor(slant + 0.5 - shift) < 0) slant++;
          while (Math.floor(slant + 0.5 - shift) > 0) slant--;
        }
        dots.push([pen + dx + slant, top + dy, glyph.shadow]);
        // 粗體：同一個字往右再畫一次，間距也加寬。
        if (line.bold) dots.push([pen + dx + slant + glyph.shadow, top + dy, glyph.shadow]);
      }
      pen += glyph.advance + (line.bold ? glyph.shadow : 0);
    }
    const lines = [...(line.underlined ? [8] : []), ...(line.strikethrough ? [3.5] : [])];
    const width = pen / 2 - x + 1;
    if (!line.flat) {
      for (const [dx, dy, by] of dots) this.#half(dx + by, dy + by, shade);
      for (const down of lines) this.fill(x, y + down + 1, width, 1, shade);
    }
    for (const [dx, dy] of dots) this.#half(dx, dy, color);
    for (const down of lines) this.fill(x - 1, y + down, width, 1, color);
  }

  part(part: Part, x: number, y: number): void {
    const [left, top] = [x + part.x, y + part.y];
    if ("skin" in part) {
      const width = typeof part.width === "string" ? this.source.width(part.width) + 24 : part.width;
      this.skin(part.skin, left, top, width, part.height, part.clip);
    } else if ("tile" in part) this.tile(part.tile, left, top, part.width, part.height);
    else if ("image" in part) {
      const image = this.source.sprite(part.image);
      this.#paint(part.image, left, top, part.width, part.height, (at) => Math.floor((at * image.width) / (part.width * this.scale)), (at) => Math.floor((at * image.height) / (part.height * this.scale)));
    } else if ("fill" in part) this.fill(left, top, part.width, part.height, rgb(part.fill));
    else if ("frame" in part) {
      const { width, height } = part;
      for (const [fx, fy, fw, fh] of [[0, 0, width, 1], [0, height - 1, width, 1], [0, 0, 1, height], [width - 1, 0, 1, height]]) this.fill(left + fx, top + fy, fw, fh, rgb(part.frame));
    } else {
      const width = this.source.width(part.text);
      const from = left - (part.align === "center" ? width / 2 : part.align === "right" ? width : 0);
      if (part.back) this.fill(from - 1, top, width + 1, 9, rgb(part.back));
      // 行高 10、字高 8，所以字的頂端低 1 個 GUI 像素。
      this.text(part, from, top + 1);
      if (part.arrow) for (let row = 0; row < 4; row++) this.fill(from + width + 4 + row, y + 8 + row, 7 - 2 * row, 1, rgb("#FFFFFF"));
    }
  }
}

/** 兩張圖比較：不同的像素數、每個色版最多差多少，以及第一個差超過 `limit` 的位置。 */
export function difference(actual: PNG, expected: PNG, limit = 2): { most: number; over: number; where: string } {
  let [most, over, where] = [0, 0, ""];
  for (let y = 0; y < expected.height; y++) for (let x = 0; x < expected.width; x++) {
    const [a, b] = [(y * actual.width + x) * 4, (y * expected.width + x) * 4];
    const gap = Math.max(...[0, 1, 2].map((i) => Math.abs(actual.data[a + i] - expected.data[b + i])));
    most = Math.max(most, gap);
    if (gap <= limit) continue;
    if (over++ === 0) where = `(${x}, ${y}) 是 ${[...actual.data.subarray(a, a + 3)]}，應該是 ${[...expected.data.subarray(b, b + 3)]}`;
  }
  return { most, over, where };
}
