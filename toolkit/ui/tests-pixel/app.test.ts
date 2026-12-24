// 主程式的視窗（WebView2）：材質與字型真的由 mcasset 交出來，捲動 824 筆表格夠快。
import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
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
        width: tab.querySelector(".t").getBoundingClientRect().width / parseFloat(style.getPropertyValue("--g")),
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

  test("最窄的視窗放大到 200%，最上面一排的按鈕都在畫面內，箭頭選單打開也不超出視窗", async () => {
    const { page } = app;
    await page.send("Emulation.setDeviceMetricsOverride", { width: 480, height: 270, deviceScaleFactor: 2, mobile: false });
    try {
      // 模擬的縮放不會像真的 Windows 那樣通知網頁；大小先變、縮放後變時，介面會停在舊的比例。
      await page.settle();
      await page.eval(`dispatchEvent(new Event("resize"))`);
      // 箭頭選單要等版本清單讀好才有。
      await expect.poll(() => page.eval(`document.querySelector(".kit-side") !== null`)).toBe(true);
      await page.settle();
      const edges = await page.eval<number[]>(`[...document.querySelectorAll(".kit-top button")].filter((b) => b.offsetParent).flatMap((b) => { const { left, right } = b.getBoundingClientRect(); return [left, right]; })`);
      expect(edges).toEqual([...edges].sort((x, y) => x - y));
      expect(edges[0]).toBeGreaterThanOrEqual(0);
      expect(edges.at(-1)).toBeLessThanOrEqual(480);
      await page.eval(`document.querySelector(".kit-flyout-arrow").click()`);
      await page.eval(`document.querySelector(".kit-side > button").click()`);
      const box = await page.eval<number[]>(`(({ left, top, right, bottom }) => [left, top, right, bottom])(document.querySelector(".kit-side-box").getBoundingClientRect())`);
      const command = await page.eval<number>(`document.querySelector(".kit-at-footer").getBoundingClientRect().top`);
      expect(box[2]).toBeLessThanOrEqual(480);
      expect(box[3]).toBeLessThanOrEqual(command);
      await page.eval(`document.querySelector(".kit-flyout-arrow").click()`);
    } finally {
      await page.send("Emulation.clearDeviceMetricsOverride");
    }
  });

  test("WebView2 的背景連線都關掉", () => {
    const find = `(Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe' AND ParentProcessId=${app.pid}").CommandLine`;
    const line = execFileSync("powershell", ["-NoProfile", "-Command", find], { encoding: "utf8" });
    for (const switched of ["--disable-background-networking", "--disable-component-update", "msSmartScreenProtection"]) expect(line).toContain(switched);
  });

  test.each([["自己的資料夾不能寫", "不能寫入自己的資料夾"], ["沒有 WebView2", "找不到 Microsoft Edge WebView2 Runtime"]])("%s時，說明原因，不會默默消失", async (_, reason) => {
    const folder = mkdtempSync(join(tmpdir(), "anvilkit-home-"));
    const home = join(folder, "佔住位置的檔案");
    const blocked = reason.includes("資料夾");
    if (blocked) writeFileSync(home, "x");
    const env = blocked ? {} : { WEBVIEW2_BROWSER_EXECUTABLE_FOLDER: join(folder, "沒有") };
    const child = spawn(exe, [], { stdio: ["ignore", "ignore", "pipe"], env: { ...process.env, ANVILKIT_HOME: home, ...env } });
    const exited = new Promise((done) => child.once("exit", done));
    try {
      let said = "";
      child.stderr!.setEncoding("utf8").on("data", (part) => { said += part; });
      await expect.poll(() => said, { timeout: 10_000 }).toContain(reason);
      if (blocked) expect(said).toContain(home);
      // 訊息視窗還開著，等使用者按確定。
      const title = () => execFileSync("tasklist", ["/V", "/FO", "CSV", "/NH", "/FI", `PID eq ${child.pid}`], { encoding: "latin1" });
      await expect.poll(title, { timeout: 10_000 }).toContain("AnvilKit");
      expect(child.exitCode).toBeNull();
    } finally {
      child.kill();
      await exited;
      rmSync(folder, { recursive: true, force: true });
    }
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
