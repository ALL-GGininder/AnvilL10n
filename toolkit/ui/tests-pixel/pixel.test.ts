// 計畫 S1：四種 Windows 縮放下，元件與文字對標準圖逐像素比對，每個色版最多差 2。
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { PNG } from "pngjs";
import { afterAll, beforeAll, describe, expect, inject, test } from "vitest";
import { CASES, SKINS, places } from "../gallery/cases";
import { TEXTS } from "../gallery/texts";
import { type Browser, openEdge } from "./browser";
import { Canvas, Source, difference } from "./reference";

const { url, folder, kinds } = inject("gallery");
const GRAY = "#6F6F6F";
/** 每一頁在 2 倍介面用到的範圍，實體像素。 */
const SIZE = { skins: [1280, 760], text: [720, 380], cases: [1280, 460] };

const results: string[] = [];
afterAll(() => console.log(results.sort().join("\n")));

/** 不同時把兩張圖留下來，方便查看。放在 cargo 的 target 資料夾，不在 repo 裡。 */
function check(name: string, actual: PNG, expected: PNG): void {
  // 視窗大小除以縮放後取整數，所以畫面可能多出一排像素。
  expect(actual.width - expected.width).toBeOneOf([0, 1]);
  expect(actual.height - expected.height).toBeOneOf([0, 1]);
  const { most, over, where } = difference(actual, expected);
  if (over > 0) {
    const out = join(folder, "failed");
    mkdirSync(out, { recursive: true });
    writeFileSync(join(out, `${name}-actual.png`), PNG.sync.write(actual));
    writeFileSync(join(out, `${name}-expected.png`), PNG.sync.write(expected));
  }
  expect(over, `${name} 有 ${over} 個像素差超過 2，最多差 ${most}。第一個在 ${where}。圖在 ${folder}/failed`).toBe(0);
  results.push(`${name}：每個色版最多差 ${most}`);
}

for (const zoom of [1, 1.25, 1.5, 2]) {
  describe(`縮放 ${zoom * 100}%`, () => {
    let edge: Browser;
    beforeAll(async () => { edge = await openEdge(zoom); });
    afterAll(() => edge.stop());

    for (const kind of kinds) for (const scale of [2, 4] as const) {
      const source = new Source(join(folder, kind));
      /** 同一頁：畫出標準圖、拍下畫面、比對。 */
      const compare = async (page: keyof typeof SIZE, draw: (canvas: Canvas) => void) => {
        const [width, height] = SIZE[page];
        const by = scale / 2;
        const canvas = new Canvas(source, scale, width * by, height * by, GRAY);
        draw(canvas);
        await edge.page.open(`${url}?theme=${kind}&page=${page}&scale=${scale}`, width * by, height * by);
        expect(edge.page.errors).toEqual([]);
        check(`${page}-${kind}-${scale}x-${zoom * 100}`, await edge.page.screenshot(), canvas.image);
      };

      test(`${kind} ${scale} 倍：材質的縮放`, () => compare("skins", (canvas) =>
        [...places(SKINS)].forEach(([x, y], i) => canvas.skin(SKINS[i].skin, x, y, SKINS[i].width, SKINS[i].height))));

      test(`${kind} ${scale} 倍：文字`, () => compare("text", (canvas) =>
        TEXTS.forEach((line, i) => canvas.text(line, 10, 10 + 16 * i))));

      test(`${kind} ${scale} 倍：每個基本元件`, () => compare("cases", (canvas) =>
        [...places(CASES)].forEach(([x, y], i) => CASES[i].expect(source.style).forEach((part) => canvas.part(part, x, y)))));
    }
  });
}
