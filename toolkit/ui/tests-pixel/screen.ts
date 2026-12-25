// 在主程式的視窗裡操作地圖翻譯，`map.test.ts`（假元件）和 `real.test.ts`（真的元件）共用。
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { PNG } from "pngjs";
import type { Browser, Page } from "./browser";

export const sleep = (ms: number): Promise<void> => new Promise((done) => setTimeout(done, ms));

type Tab = "map" | "mods" | "servers";

/** 在視窗裡操作，都用畫面上看得到的字找。 */
export class Screen {
  /** 選擇視窗接下來要回答的路徑，和它被問過什麼。 */
  picks: string[] = [];
  asked: any[] = [];
  /** 截圖放在 `ANVILKIT_SHOTS` 底下的哪個資料夾。 */
  static shots = "";
  #shots = 0;

  constructor(readonly page: Page, readonly tab: Tab = "map") {}

  static async open(app: Browser, tab: Tab = "map"): Promise<Screen> {
    const screen = new Screen(app.page, tab);
    await screen.wait("視窗開啟", `document.querySelector("[role=tab]") !== null`);
    await app.page.answerIpc("pick_path", ({ options }) => {
      screen.asked.push(options);
      return screen.picks.shift() ?? null;
    });
    // 不動使用者的剪貼簿。
    await app.page.eval(`navigator.clipboard.writeText = async (text) => { window.copied = text; }`);
    await app.page.eval(`document.querySelector("#tab-${tab}").click()`);
    return screen;
  }

  /** 等條件成立，回傳花了幾毫秒。 */
  async wait(what: string, script: string, limit = 20_000): Promise<number> {
    const from = performance.now();
    while (!(await this.page.eval(script).catch(() => false))) {
      if (performance.now() - from > limit) {
        await this.shot("failed");
        throw new Error(`等不到：${what}\n畫面上是：${await this.text()}`);
      }
      await sleep(25);
    }
    return performance.now() - from;
  }

  text = () => this.page.eval<string>(`(document.querySelector("dialog") ?? document.querySelector("#panel-${this.tab}")).innerText`);
  shows = (text: string, limit?: number) => this.wait(`「${text}」`, `document.body.textContent.includes(${JSON.stringify(text)})`, limit);
  gone = (text: string) => this.wait(`「${text}」消失`, `!document.body.textContent.includes(${JSON.stringify(text)})`);

  /** 按下畫面上的按鈕；有彈窗時只找彈窗裡的。 */
  async click(label: string): Promise<void> {
    await this.press(label);
    await this.page.settle();
  }

  /** 和 `click` 相同，但按下之後視窗會關閉，不能再等它更新。 */
  async press(label: string): Promise<void> {
    const find = `[...(document.querySelector("dialog") ?? document).querySelectorAll("button")]
      .find((b) => b.querySelector(".t")?.textContent === ${JSON.stringify(label)} && !b.disabled && b.offsetParent !== null)`;
    await this.wait(`按鈕「${label}」`, `${find} !== undefined`);
    await this.page.eval(`${find}.click()`);
  }

  rows = () => this.page.eval<Record<string, string>>(`Object.fromEntries([...document.querySelectorAll("#panel-${this.tab} .kit-list .kit-tr")]
    .map((row) => [row.children[1]?.textContent, row.children[2]?.querySelector("textarea")?.value ?? row.children[2]?.querySelector(".t")?.textContent]))`);

  /** 用滑鼠點這一筆的譯文，開始編輯。 */
  async edit(source: string): Promise<void> {
    // 表格重新載入時，列已經在了，內容還沒到。
    const find = `[...document.querySelectorAll("#panel-${this.tab} .kit-list .kit-tr")].find((row) => row.children[1]?.textContent === ${JSON.stringify(source)})`;
    await this.wait(`「${source}」這一列`, `${find} !== undefined`);
    const at = await this.page.eval<{ x: number; y: number }>(`(() => {
      const row = ${find};
      row.scrollIntoView({ block: "center" });
      const box = row.children[2].getBoundingClientRect();
      return { x: box.left + 20, y: box.top + 8 };
    })()`);
    await this.page.mouse("mousePressed", at.x, at.y);
    await this.page.mouse("mouseReleased", at.x, at.y);
    await this.wait("編輯框", `document.activeElement?.matches(".kit-tr textarea")`);
    await this.page.eval(`document.activeElement.select()`);
  }

  async shot(name: string): Promise<void> {
    if (!process.env.ANVILKIT_SHOTS) return;
    const folder = join(process.env.ANVILKIT_SHOTS, Screen.shots);
    mkdirSync(folder, { recursive: true });
    writeFileSync(join(folder, `${String(++this.#shots).padStart(2, "0")}-${name}.png`), PNG.sync.write(await this.page.screenshot()));
  }
}

/** 主程式的 command，和物品產生器用的是同一個。 */
export const invoke = (page: Page, command: string, args: object) =>
  page.eval<any>(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(args)})`);

/** 這個程序還在執行。 */
export const alive = (pid: number): boolean => {
  try { process.kill(pid, 0); return true; } catch { return false; }
};
