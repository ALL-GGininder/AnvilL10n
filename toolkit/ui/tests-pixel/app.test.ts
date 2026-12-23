// 主程式的視窗（WebView2）：材質與字型真的由 mcasset 交出來，捲動 824 筆表格夠快。
import { execFileSync } from "node:child_process";
import { existsSync } from "node:fs";
import { join, resolve } from "node:path";
import { afterAll, beforeAll, describe, expect, test } from "vitest";
import type { ViteDevServer } from "vite";
import { serveGallery } from "../../scripts/gallery.mjs";
import { type Browser, openApp } from "./browser";

const root = resolve(import.meta.dirname, "../..");
const cargo = (...args: string[]) => execFileSync("cargo", args, { cwd: root, encoding: "utf8", maxBuffer: 1 << 26 });

describe("發佈版", () => {
  const exe = join(root, "dist/AnvilKit/anvilkit.exe");
  let app: Browser;
  beforeAll(async () => {
    if (!existsSync(exe)) throw new Error("還沒有發佈版。請先執行 npm run pack。");
    app = await openApp(exe);
  });
  afterAll(() => app?.stop());

  test("介面用到的材質與字型都有載入，主控台沒有錯誤", async () => {
    const { page } = app;
    // 剛連上時頁面可能還在載入，這時的查詢會中斷。
    await expect.poll(() => page.eval(`document.querySelector("[role=tab]") !== null`).catch(() => false), { timeout: 10_000 }).toBe(true);
    const seen = await page.eval<{ theme: string; button: string; fonts: string[]; drawn: string; width: number }>(`(async () => {
      await document.fonts.ready;
      const style = getComputedStyle(document.documentElement);
      const tab = document.querySelector("[role=tab]");
      return {
        theme: document.documentElement.dataset.theme,
        button: style.getPropertyValue("--u-button").trim().slice(0, 26),
        fonts: [...document.fonts].filter((f) => f.family === "Game").map((f) => f.style + " " + f.status),
        // CSP 擋下樣式表或圖片時，這裡會是 none。
        drawn: getComputedStyle(tab, "::before").borderImageSource.slice(0, 26),
        width: tab.querySelector(".t").getBoundingClientRect().width / (2 / devicePixelRatio),
      };
    })()`);
    console.log(`發佈版：${JSON.stringify(seen)}`);
    expect(["vanilla", "builtin"]).toContain(seen.theme);
    expect(seen.button).toBe('url(data:image/png;base64,');
    expect(seen.drawn).toBe('url("data:image/png;base64'.slice(0, 26));
    expect(seen.fonts).toContain("normal loaded");
    // 「物品產生器」五個字，每個前進 9 個 GUI 像素；用到其他字型時寬度不會剛好。
    expect(seen.width).toBeCloseTo(45, 0);
    expect(page.errors).toEqual([]);
  });
});

describe("捲動 824 筆表格", () => {
  let app: Browser;
  let server: ViteDevServer;
  beforeAll(async () => {
    // 開發版的主程式會連到開發伺服器，才開得了元件總表。
    cargo("build", "-q", "-p", "anvilkit");
    const target = JSON.parse(cargo("metadata", "--format-version=1", "--no-deps")).target_directory;
    ({ server } = await serveGallery("", 1420));
    app = await openApp(join(target, "debug/anvilkit.exe"));
    // 等視窗自己的第一次載入結束，否則會和接下來的換頁打架。
    for (let left = 100; left > 0 && !(await app.page.eval(`document.querySelector("[role=tab]") !== null`).catch(() => false)); left--) {
      await new Promise((done) => setTimeout(done, 100));
    }
  });
  afterAll(async () => {
    await app?.stop();
    await server?.close();
  });

  test.each([["system", 2], ["game", 2], ["system", 4], ["game", 4]])("%s 字型，%i 倍", async (font, scale) => {
    const { page } = app;
    await page.navigate(`http://localhost:1420/gallery/?theme=app&page=table&font=${font}&scale=${scale}`);
    for (const step of [20, 100, 400]) {
      const times = await page.eval<number[]>(`(async () => {
        const list = document.querySelector("[role=grid]");
        list.scrollTop = 0;
        const times = [];
        let last;
        for (let i = 0; i < 400 && list.scrollTop + list.clientHeight < list.scrollHeight - 1; i++) {
          list.scrollTop += ${step};
          const now = await new Promise(requestAnimationFrame);
          if (last !== undefined) times.push(now - last);
          last = now;
        }
        return times;
      })()`);
      times.sort((a, b) => a - b);
      const at = (part: number) => times[Math.min(times.length - 1, Math.floor(times.length * part))];
      console.log(`${font} ${scale} 倍，每格捲 ${step}px：${times.length} 格，中位數 ${at(0.5).toFixed(1)} ms，95% 在 ${at(0.95).toFixed(1)} ms 內，最長 ${at(1).toFixed(1)} ms`);
      expect(times.length).toBeGreaterThan(30);
      expect(at(0.95), "太慢就要改用畫布畫字（計畫 3.5）").toBeLessThan(33.4);
    }
    expect(page.errors).toEqual([]);
  });
});
