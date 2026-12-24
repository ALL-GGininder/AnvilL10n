// 在主程式真正的視窗裡操作物品產生器，每個 command 都由 Rust 回答。`items.test.ts` 和 `entities.test.ts` 共用。
import { execFileSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { PNG } from "pngjs";
import type { Page } from "./browser";
import { writeFakeGame } from "./fake-game";

const root = resolve(import.meta.dirname, "../..");
const cargo = (...args: string[]) => execFileSync("cargo", args, { cwd: root, encoding: "utf8", maxBuffer: 1 << 26, stdio: ["ignore", "pipe", "inherit"] });
export const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms));
export const q = (value: unknown) => JSON.stringify(value);

export interface Prepared { exe: string; game: string; empty: string; clean(): Promise<void> }

/** 建置主程式，連同假遊戲放進暫存資料夾。 */
export function prepare(): Prepared {
  execFileSync("npm run build:ui", { cwd: root, shell: true, stdio: "ignore" });
  // 介面包進執行檔，和發佈版一樣不靠開發伺服器。
  cargo("build", "-q", "-p", "anvilkit", "--features", "custom-protocol");
  const built = join(JSON.parse(cargo("metadata", "--format-version=1", "--no-deps")).target_directory, "debug");
  const files = mkdtempSync(join(tmpdir(), "anvilkit 物品-"));
  for (const name of ["anvilkit.exe", "WebView2Loader.dll"]) cpSync(join(built, name), join(files, name));
  const empty = join(files, "空的");
  mkdirSync(empty);
  return {
    exe: join(files, "anvilkit.exe"), game: writeFakeGame(join(files, "假遊戲")), empty,
    async clean() {
      for (let left = 20; left > 0; left--, await sleep(250)) {
        try { return rmSync(files, { recursive: true, force: true }); } catch { /* 程序還沒放開檔案 */ }
      }
    },
  };
}

/** 用看得到的字操作畫面，和使用者一樣用滑鼠與鍵盤。 */
export class Screen {
  constructor(readonly page: Page) {}

  static async open(page: Page): Promise<Screen> {
    const screen = new Screen(page);
    await screen.until(`document.querySelector(".kit-tip-line") !== null`);
    const zoom = await page.eval<number>("devicePixelRatio");
    const [width, height] = [Math.ceil(1280 / zoom), Math.ceil(720 / zoom)];
    await page.send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 0, mobile: false });
    // 大螢幕上介面會從 4 倍換成 2 倍，要等版面換好，否則會照舊的位置點。
    await screen.until(`innerWidth === ${width} && innerHeight === ${height}`);
    await page.settle();
    await page.eval(`window.copied = []; navigator.clipboard.writeText = async (text) => { window.copied.push(text); }`);
    return screen;
  }

  async until(script: string, seconds = 10): Promise<void> {
    for (const end = Date.now() + seconds * 1000; Date.now() < end; await sleep(50)) {
      if (await this.page.eval(script).catch(() => false)) return;
    }
    throw new Error(`${seconds} 秒內沒有等到：${script}`);
  }

  button = (name: string) => `[...document.querySelectorAll("button")].findLast((b) => b.offsetParent && b.textContent === ${q(name)})`;
  input = (label: string) => `[...document.querySelectorAll("input,textarea")].findLast((b) => b.offsetParent && b.ariaLabel === ${q(label)})`;
  enchantment = (name: string) => `[...document.querySelectorAll(".kit-enchant")].find((b) => b.querySelector(".t").textContent === ${q(name)})`;

  async place(node: string): Promise<{ x: number; y: number }> {
    const at = await this.page.eval<{ x: number; y: number } | null>(`(() => {
      const node = ${node};
      if (!node) return null;
      node.scrollIntoView({ block: "nearest" });
      const { x, y, width, height } = node.getBoundingClientRect();
      return { x: x + width / 2, y: y + height / 2 };
    })()`);
    if (!at) throw new Error(`畫面上沒有：${node}`);
    return at;
  }

  async click(node: string): Promise<void> {
    const { x, y } = await this.place(node);
    await this.page.mouse("mouseMoved", x, y);
    await this.page.mouse("mousePressed", x, y);
    await this.page.mouse("mouseReleased", x, y);
    await this.page.settle();
  }

  async drag(from: { x: number; y: number }, to: { x: number; y: number }): Promise<void> {
    await this.page.mouse("mousePressed", from.x, from.y);
    for (let i = 1; i <= 8; i++) await this.page.mouse("mouseMoved", from.x + ((to.x - from.x) * i) / 8, from.y + ((to.y - from.y) * i) / 8);
    await this.page.mouse("mouseReleased", to.x, to.y);
    await this.page.settle();
  }

  async fill(label: string, value: string): Promise<void> {
    await this.page.eval(`(() => { const node = ${this.input(label)}; node.focus(); node.select(); })()`);
    if (value === "") await this.page.key("Backspace");
    else await this.page.type(value);
  }

  /** 滑桿按 Enter 可以直接輸入數字。 */
  async slide(label: string, value: string): Promise<void> {
    await this.page.eval(`${this.input(label)}.focus()`);
    await this.page.key("Enter");
    await this.page.eval(`document.activeElement.select()`);
    await this.page.type(value);
    await this.page.key("Enter");
  }

  invoke = <T>(command: string, args: object) => this.page.eval<T>(`window.__TAURI_INTERNALS__.invoke(${q(command)}, ${q(args)})`);
  command = () => this.page.eval<string>(`${this.input("指令")}.value`);
  tip = () => this.page.eval<string[]>(`[...document.querySelectorAll(".kit-tip-line")].map((line) => line.textContent)`);
  frames = () => this.page.eval<number>(`Number(document.querySelector("canvas").dataset.frames)`);
  said = () => this.page.eval<string>(`[...document.querySelectorAll(".kit-at-footer .kit-message, .kit-dialog .kit-message")].map((m) => m.textContent).join("\\n")`);

  async pick(id: string): Promise<void> {
    await this.fill("物品", id);
    await this.until(`document.querySelector(".kit-results [role=option]") !== null`);
    await this.page.key("Enter");
  }

  /** 按箭頭選單裡的按鈕，例如「存檔」。 */
  async menu(name: string): Promise<void> {
    await this.page.eval(`[...document.querySelectorAll(".kit-flyout-arrow")].find((b) => b.offsetParent).click()`);
    await this.click(this.button(name));
  }

  /** 存成 `name`。 */
  async save(name: string): Promise<void> {
    await this.menu("存檔");
    await this.fill("名稱", name);
    await this.page.key("Enter");
    await this.until(`document.querySelector("dialog") === null`);
  }

  /** 開啟存檔 `name`；`sure` 是目前的內容改過，要再確認一次。 */
  async openSave(name: string, sure = false): Promise<void> {
    await this.menu("開啟存檔");
    const row = `[...document.querySelectorAll("dialog .kit-scroll button")].find((b) => b.textContent.startsWith(${q(name)}))`;
    await this.until(`${row} !== undefined`);
    await this.click(row);
    await this.click(this.button("開啟"));
    if (sure) await this.click(this.button("開啟"));
    await this.until(`document.querySelector("dialog") === null`);
  }

  /** 打開箭頭選單裡的版本，不經過滑鼠；放上去才打開的動作另外測。 */
  async versions(): Promise<void> {
    await this.page.eval(`document.querySelector(".kit-flyout-arrow").click()`);
    await this.page.eval(`document.querySelector(".kit-side > button").click()`);
    await this.page.settle();
  }

  async version(name: string): Promise<void> {
    await this.versions();
    await this.page.eval(`[...document.querySelectorAll(".kit-side [role=option]")].find((o) => o.querySelector(".t").textContent === ${q(name)}).click()`);
    await this.page.settle();
  }

  /** 回到只有一把鐵劍。 */
  async reset(): Promise<void> {
    while (await this.page.eval(`document.querySelector("dialog") !== null`)) await this.page.key("Escape");
    await this.click(this.button("重置"));
    if (await this.page.eval(`document.querySelector("dialog") !== null`)) await this.click(this.button("清除"));
    await this.pick("iron_sword");
    await this.until(`${this.input("指令")}.value === "/give @p iron_sword"`);
  }

  async shot(name: string): Promise<PNG> {
    await sleep(200);
    const png = await this.page.screenshot();
    const folder = process.env.ANVILKIT_SHOTS;
    if (folder) writeFileSync(join(folder, `${name}.png`), PNG.sync.write(png));
    return png;
  }
}
