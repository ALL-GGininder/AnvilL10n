// 物品產生器：在主程式真正的視窗裡操作，每個 command 都由 Rust 回答。
//
// 同一組測試跑兩種介面風格：找不到遊戲（內建風格）、自製的假遊戲（原版風格）。
// 選擇資料夾的視窗由測試代答；剪貼簿換成測試用的，才不會蓋掉使用者複製的東西。
// 只跑這個檔案：`npm run test:app -- items`。`ANVILKIT_SHOTS` 是要留下截圖的資料夾。
import { execFileSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { PNG } from "pngjs";
import { afterAll, beforeAll, beforeEach, describe, expect, test } from "vitest";
import type { Built, Item } from "../src/api";
import { type Browser, type Page, openApp } from "./browser";
import { FAKE_VERSION, writeFakeGame } from "./fake-game";

const root = resolve(import.meta.dirname, "../..");
const cargo = (...args: string[]) => execFileSync("cargo", args, { cwd: root, encoding: "utf8", maxBuffer: 1 << 26, stdio: ["ignore", "pipe", "inherit"] });
const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms));
const q = (value: unknown) => JSON.stringify(value);

let files = "";
let exe = "";
let game = "";
let empty = "";

beforeAll(() => {
  execFileSync("npm run build:ui", { cwd: root, shell: true, stdio: "ignore" });
  // 介面包進執行檔，和發佈版一樣不靠開發伺服器。
  cargo("build", "-q", "-p", "anvilkit", "--features", "custom-protocol");
  const built = join(JSON.parse(cargo("metadata", "--format-version=1", "--no-deps")).target_directory, "debug");
  files = mkdtempSync(join(tmpdir(), "anvilkit 物品-"));
  for (const name of ["anvilkit.exe", "WebView2Loader.dll"]) cpSync(join(built, name), join(files, name));
  exe = join(files, "anvilkit.exe");
  game = writeFakeGame(join(files, "假遊戲"));
  empty = join(files, "空的");
  mkdirSync(empty);
}, 600_000);
afterAll(async () => {
  for (let left = 20; left > 0; left--, await sleep(250)) {
    try { return rmSync(files, { recursive: true, force: true }); } catch { /* 程序還沒放開檔案 */ }
  }
});

/** 用看得到的字操作畫面，和使用者一樣用滑鼠與鍵盤。 */
class Screen {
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

describe.each([["builtin", "找不到遊戲"], ["vanilla", "假遊戲"]])("%s 風格（%s）", (theme) => {
  const vanilla = theme === "vanilla";
  /** 有語言檔時用假遊戲的譯名，沒有時用 ID。 */
  const [sharpness, smite] = vanilla ? ["測試鋒利", "測試剋星"] : ["sharpness", "smite"];
  let app: Browser;
  let screen: Screen;
  beforeAll(async () => {
    app = await openApp(exe, { ANVILKIT_MINECRAFT: vanilla ? game : empty });
    screen = await Screen.open(app.page);
  });
  afterAll(async () => {
    const errors = app?.page.errors;
    await app?.stop();
    expect(errors).toEqual([]);
  });
  beforeEach(() => screen.reset());

  test("介面風格正確，版本選單標示已驗證或推定", async () => {
    expect(await screen.page.eval("document.documentElement.dataset.theme")).toBe(theme);
    const known = await screen.invoke<{ version: string; support: string }[]>("versions", {});
    await screen.versions();
    const listed = await screen.page.eval<string[]>(`[...document.querySelectorAll(".kit-side [role=option]")].map((o) => o.textContent)`);
    const some = known.some(({ support }) => support === "verified");
    expect(listed).toEqual(known.toReversed().map(({ version, support }) => version + (some && support !== "verified" ? "?" : "")));
    if (!some) expect(await screen.page.eval(`document.querySelector(".kit-side-note").textContent`)).toBe("以上都是推定");
    await screen.shot(`${theme}-版本`);
    // 按別的地方就關閉。
    await screen.click(`document.querySelector(".kit-tooltip, .kit-tip-line")`);
    expect(await screen.page.eval(`document.querySelector(".kit-flyout-content").hidden`)).toBe(true);
  });

  test("箭頭選單用滑鼠操作：放上去打開、移到版本往右打開、滾輪左右捲、離開就關閉，都沒有超出方框", async () => {
    const { page } = screen;
    const state = () => page.eval<boolean[]>(`[!document.querySelector(".kit-flyout-content").hidden, !document.querySelector(".kit-side-box").hidden]`);
    /** 沒有按鍵的移動；`page.mouse` 的是拖曳。 */
    const go = async (node: string) => {
      const at = await screen.place(node);
      await page.send("Input.dispatchMouseEvent", { type: "mouseMoved", ...at, button: "none", buttons: 0 });
      return at;
    };
    const away = () => go(`document.querySelector(".kit-tip-line")`);
    await away();
    expect(await state()).toEqual([false, false]);
    // 按著滑鼠拖東西經過時不打開。
    const arrow = await screen.place(`document.querySelector(".kit-flyout-arrow")`);
    await page.mouse("mouseMoved", arrow.x, arrow.y);
    await sleep(400);
    expect(await state()).toEqual([false, false]);
    await away();
    await go(`document.querySelector(".kit-flyout-arrow")`);
    await sleep(100);
    expect(await state()).toEqual([false, false]);
    await sleep(300);
    expect(await state()).toEqual([true, false]);
    await screen.shot(`${theme}-箭頭`);
    await go(`document.querySelector(".kit-side > button")`);
    await sleep(400);
    expect(await state()).toEqual([true, true]);
    /** 方框和按鈕一樣寬、緊貼在右邊；看得到的字都在方框裡，沒有被切掉。 */
    const layout = () => page.eval<{ left: number; width: number; cut: string[]; seen: string[]; titles: string[] }>(`(() => {
      const [button, box, view] = [".kit-side > button", ".kit-side-box", ".kit-side-view"].map((s) => document.querySelector(s).getBoundingClientRect());
      const inside = (t) => { const r = t.getBoundingClientRect(); return r.right > view.left + 1 && r.left < view.right - 1 ? r : null; };
      const texts = [...document.querySelectorAll(".kit-side-view .t")].filter(inside);
      const cut = texts.filter((t) => { const r = inside(t); return r.left < view.left - 1 || r.right > view.right + 1 || r.bottom > box.bottom; });
      const pick = (list) => list.map((t) => t.textContent);
      return { left: Math.round(box.left - button.right), width: Math.round(box.width - button.width), cut: pick(cut),
        seen: pick(texts.filter((t) => t.closest(".kit-option"))), titles: pick(texts.filter((t) => t.closest(".kit-group-title"))) };
    })()`);
    const versions = await page.eval<string[]>(`[...document.querySelectorAll(".kit-side [role=option] .t")].map((t) => t.textContent)`);
    expect(await layout()).toMatchObject({ left: 0, width: 0, cut: [], titles: ["26"], seen: versions.slice(0, 7) });
    const box = await go(`document.querySelector(".kit-side-box")`);
    const wheel = async (deltaY: number) => { await page.send("Input.dispatchMouseEvent", { type: "mouseWheel", ...box, deltaX: 0, deltaY }); await sleep(500); };
    // 往下是往右：每格一排，標題跟著換；到底就不再動。
    const steps: string[][] = [];
    for (let i = 0; i < 5; i++) {
      await wheel(100);
      const now = await layout();
      expect([i, now.cut]).toEqual([i, []]);
      steps.push([now.seen[0], ...now.titles]);
      if (i === 1) await screen.shot(`${theme}-箭頭-捲動`);
    }
    expect(steps).toEqual([["26.1.1", "26", "1.21"], ["1.21.11", "1.21"], ["1.21.6", "1.21"], ["1.21.1", "1.21", "1.20"], ["1.21.1", "1.21", "1.20"]]);
    await wheel(-100);
    expect((await layout()).seen[0]).toBe("1.21.6");
    // 滑鼠在內容上停再久都不會關閉，離開後才關。
    await sleep(600);
    expect(await state()).toEqual([true, true]);
    await away();
    await sleep(500);
    expect(await state()).toEqual([false, false]);
    // 選了版本就收起來。
    await go(`document.querySelector(".kit-flyout-arrow")`);
    await sleep(350);
    await go(`document.querySelector(".kit-side > button")`);
    await sleep(350);
    await screen.click(`[...document.querySelectorAll(".kit-side [role=option]")].find((o) => o.textContent.startsWith("26.3"))`);
    await screen.until(`document.querySelector(".kit-side > button").textContent === "指令版本：26.3"`);
    expect(await state()).toEqual([false, false]);
    await screen.version("26.4.1");
  });

  test("改任何參數，指令和說明框一起變，複製的內容和畫面相同", async () => {
    let item: Item = { id: "iron_sword" };
    const words = vanilla
      ? { damage: "測試傷害", speed: "測試速度", unbreakable: "測試無法破壞", sharp: "測試鋒利 V" }
      : { damage: "攻擊傷害", speed: "攻擊速度", unbreakable: "無法破壞", sharp: "sharpness V" };
    const steps: [name: string, act: () => Promise<void>, changes: Partial<Item>, shown: string | null][] = [
      ["名稱", () => screen.fill("名稱", "自編之劍"), { custom_name: { text: "自編之劍" } }, "自編之劍"],
      ["敘述", () => screen.fill("敘述", "自編的一行"), { lore: [{ text: "自編的一行" }] }, "自編的一行"],
      ["傷害", () => screen.slide("攻擊傷害", "9.5"), { base_stats: { attack_damage: 9.5 } }, ` 9.5 ${words.damage}`],
      ["攻速", () => screen.slide("攻擊速度", "2"), { base_stats: { attack_damage: 9.5, attack_speed: 2 } }, ` 2 ${words.speed}`],
      ["耐久上限", () => screen.slide("耐久上限", "777"), { max_damage: 777 }, null],
      ["損耗", () => screen.fill("損耗", "12"), { damage: 12 }, null],
      ["附魔", async () => { await screen.click(screen.enchantment(sharpness)); await screen.page.key("Enter"); }, { enchantments: { sharpness: 5 } }, words.sharp],
      ["無法破壞", () => screen.click(`[...document.querySelectorAll("label")].find((l) => l.textContent === "無法破壞")`), { unbreakable: true }, words.unbreakable],
      ["數量", () => screen.fill("數量", "3"), { count: 3 }, null],
    ];
    for (const [name, act, changes, shown] of steps) {
      await act();
      item = { ...item, ...changes };
      const expected = await screen.invoke<Built>("build_item", { item, version: "26.4.1" });
      await screen.until(`${screen.input("指令")}.value === ${q(expected.command)}`).catch(async () => expect(await screen.command(), name).toBe(expected.command));
      if (shown !== null) expect(await screen.tip(), name).toContain(shown);
      await screen.click(screen.button("複製指令"));
      await screen.until(`window.copied.at(-1) === ${q(expected.command)}`);
    }
    expect((await screen.tip())[0]).toBe("自編之劍");
    await screen.shot(`${theme}-參數`);
    // 測試換掉了寫入剪貼簿的函式，所以另外確認視窗真的有權限。
    expect(await screen.page.eval(`navigator.permissions.query({ name: "clipboard-write" }).then((p) => p.state)`)).toBe("granted");
  });

  test("換版本就換寫法，換回來不變", async () => {
    const choose = async (version: string) => {
      await screen.version(version);
    };
    await screen.fill("名稱", "自編");
    for (const version of ["1.21.1", "26.4.1"]) {
      await choose(version);
      const { command } = await screen.invoke<Built>("build_item", { item: { id: "iron_sword", custom_name: { text: "自編" } }, version });
      await screen.until(`${screen.input("指令")}.value === ${q(command)}`);
    }
  });

  test("拖拉附魔書就加上附魔；互斥與超過原生上限只提醒，仍可套用", async () => {
    await screen.drag(await screen.place(screen.enchantment(sharpness)), await screen.place(`document.querySelector(".kit-at-main .kit-item")`));
    await screen.until(`${screen.input("指令")}.value === "/give @p iron_sword[enchantments={sharpness:5}]"`);
    expect(await screen.said()).toBe("");

    await screen.click(screen.enchantment(smite));
    await screen.fill("等級", "7");
    expect(await screen.said()).toContain(`原版不能和「${sharpness}」並存`);
    expect(await screen.said()).toContain("原版最高 V");
    await screen.shot(`${theme}-附魔`);
    await screen.click(screen.button("套用"));
    await screen.until(`${screen.input("指令")}.value === "/give @p iron_sword[enchantments={sharpness:5,smite:7}]"`);
    expect(await screen.page.eval(`${screen.button("複製指令")}.disabled`)).toBe(false);
    await screen.click(`[...document.querySelectorAll("button")].find((b) => b.textContent.startsWith("全部 "))`);
    expect(await screen.said()).toContain("超過");
  });

  test("附魔超過格式上限時標錯，不能套用", async () => {
    await screen.click(screen.enchantment(sharpness));
    await screen.fill("等級", "256");
    expect(await screen.said()).toContain("超過 255");
    expect(await screen.page.eval(`${screen.button("套用")}.disabled`)).toBe(true);
    await screen.page.key("Enter");
    expect(await screen.page.eval(`document.querySelector("dialog") !== null`)).toBe(true);
    await screen.page.key("Escape");
    expect(await screen.command()).toBe("/give @p iron_sword");
  });

  test("超過 256 個字提醒用指令方塊，超過 32,500 個字不輸出", async () => {
    const bare = "/give @p iron_sword[custom_name=\"\"]".length;
    const message = () => screen.page.eval<string>(`document.querySelector(".kit-at-footer .kit-message")?.className + document.querySelector(".kit-at-footer .kit-message")?.textContent`);
    await screen.fill("名稱", "字".repeat(256 - bare));
    await screen.until(`${screen.input("指令")}.value.length === 256`);
    expect(await screen.said()).toBe("");
    await screen.fill("名稱", "字".repeat(257 - bare));
    await screen.until(`${screen.input("指令")}.value.length === 257`);
    expect(await message()).toMatch(/kit-warning.*257.*指令方塊/);

    await screen.fill("名稱", "字".repeat(32_500 - bare));
    await screen.until(`${screen.input("指令")}.value.length === 32500`);
    await screen.fill("名稱", "字".repeat(32_501 - bare));
    await screen.until(`${screen.input("指令")}.value === ""`);
    expect(await message()).toMatch(/kit-error.*32501/);
    expect(await screen.page.eval(`${screen.button("複製指令")}.disabled`)).toBe(true);
  });

  test("匯入指令：讀不懂時標出位置，讀懂後欄位、指令、說明框都換掉", async () => {
    const open = async (text: string) => {
      await screen.page.eval(`document.querySelector(".kit-flyout-arrow").click()`);
      await screen.click(screen.button("匯入指令"));
      await screen.fill("指令", text);
      await screen.click(screen.button("匯入"));
    };
    const bad = "/give @s iron_sword[nothing_here=1]";
    await open(bad);
    await screen.until(`document.querySelector("dialog .kit-error") !== null`);
    expect(await screen.said()).toContain(`第 ${bad.indexOf("nothing_here") + 1} 個字`);
    expect(await screen.page.eval(`document.activeElement.selectionStart`)).toBe(bad.indexOf("nothing_here"));
    await screen.page.key("Escape");

    const good = `/give @s diamond_sword[custom_name={text:"匯入的劍",color:"red"},lore=["第一行","第二行"],enchantments={sharpness:3}] 2`;
    await open(good);
    await screen.until(`${screen.input("指令")}.value === ${q(good)}`);
    expect((await screen.tip()).slice(0, 4)).toEqual(["匯入的劍", `${sharpness} III`, "第一行", "第二行"]);
    expect(await screen.page.eval(`${screen.input("名稱")}.value`)).toBe("匯入的劍");
  });

  test("敘述很多行時勾選隱藏選項，畫面不會被捲走", async () => {
    const zoom = await screen.page.eval<number>("devicePixelRatio");
    /** 等版面換好才繼續，否則會照舊的位置點。 */
    const resize = async (width: number, height: number) => {
      const [w, h] = [Math.ceil(width / zoom), Math.ceil(height / zoom)];
      await screen.page.send("Emulation.setDeviceMetricsOverride", { width: w, height: h, deviceScaleFactor: 0, mobile: false });
      await screen.until(`innerWidth === ${w} && innerHeight === ${h}`);
      await screen.page.settle();
    };
    const label = (text: string) => `[...document.querySelectorAll("label")].find((l) => l.textContent === ${q(text)})`;
    const checked = (text: string) => screen.page.eval<boolean>(`${label(text)}.querySelector("input").checked`);
    /** 頁籤還在最上面，外層沒有被捲動。 */
    const still = () => screen.page.eval(`[document.querySelector("#app").scrollTop, document.scrollingElement.scrollTop, Math.round(document.querySelector("[role=tab]").getBoundingClientRect().top) >= 0]`);
    try {
      for (const [width, height] of [[1280, 720], [960, 540]]) {
        await resize(width, height);
        await screen.reset();
        for (let line = 0; line < 5; line++) {
          await screen.page.eval(`[...document.querySelectorAll("input")].filter((i) => i.offsetParent && i.ariaLabel?.startsWith("敘述")).at(-1).focus()`);
          await screen.page.type(`自編的第 ${line + 1} 行`);
        }
        await screen.until(`document.querySelectorAll(".kit-tip-line").length >= 6`);
        for (const text of ["隱藏整個說明框", "隱藏附魔", "隱藏屬性", "隱藏「無法破壞」"]) {
          await screen.click(label(text));
          expect([text, await checked(text), await still()]).toEqual([text, true, [0, 0, true]]);
        }
        // 用 Tab 走過左側全部欄位。
        await screen.page.eval(`${screen.input("名稱")}.focus()`);
        for (let i = 0; i < 40; i++) {
          await screen.page.key("Tab");
          expect([i, await still()]).toEqual([i, [0, 0, true]]);
        }
        await screen.shot(`${theme}-隱藏-${width}`);
      }
    } finally {
      await resize(1280, 720);
    }
  });

  test("數字欄填錯：紅框、原因、不能複製，說明框照樣更新", async () => {
    for (const [label, typed, reason] of [["數量", "abc", "數量：這裡只能填數字"], ["損耗", "1.5", "損耗：要填整數"], ["堆疊上限", "-1", "堆疊上限：至少是 1"]]) {
      await screen.fill(label, typed);
      await screen.until(`document.querySelector(".kit-at-footer .kit-error")?.textContent.includes(${q(reason)})`);
      await screen.fill("名稱", `自編 ${label}`);
      await screen.until(`document.querySelector(".kit-tip-line").textContent === ${q(`自編 ${label}`)}`);
      const now = () => screen.page.eval(`[${screen.input("指令")}.value, ${screen.button("複製指令")}.disabled, ${screen.input(label)}.closest(".kit-text").classList.contains("kit-invalid")]`);
      expect([label, await now()]).toEqual([label, ["", true, true]]);
      if (label === "數量") await screen.shot(`${theme}-數字填錯`);
      await screen.fill(label, "");
      await screen.until(`${screen.input("指令")}.value.includes(${q(`自編 ${label}`)})`);
      expect(await now()).toMatchObject([expect.any(String), false, false]);
    }
  });

  test("舊版本沒有的附魔：指令、說明框、光澤都不算，並先說明已省略", async () => {
    const lunge = "lunge";
    await screen.click(screen.enchantment(lunge));
    await screen.page.key("Enter");
    await screen.until(`${screen.input("指令")}.value.includes("lunge")`);
    await screen.version("1.21.4");
    await screen.until(`${screen.input("指令")}.value === "/give @p iron_sword"`);
    expect((await screen.tip()).join()).not.toContain("lunge");
    expect(await screen.page.eval(`document.querySelector(".kit-at-footer .kit-message").textContent`)).toContain("已省略");
    await screen.version("26.4.1");
    await screen.until(`${screen.input("指令")}.value.includes("lunge")`);
  });

  if (vanilla) {
    test("顯示卡重設後，3D 會自己恢復", async () => {
      await screen.until(`document.querySelector(".kit-at-main canvas") !== null`);
      for (let i = 0; i < 2; i++) {
        await screen.page.eval(`document.querySelector(".kit-at-main canvas").getContext("webgl2").getExtension("WEBGL_lose_context").loseContext()`);
        await screen.until(`document.querySelector(".kit-at-main canvas") === null`);
        await screen.until(`Number(document.querySelector(".kit-at-main canvas")?.dataset.frames) > 0`);
      }
    });

    test("中文與英文 ID 都找得到物品", async () => {
      for (const [query, wanted] of [["鐵劍", "鐵劍 iron_sword"], ["iron_sword", "鐵劍 iron_sword"], ["測試鑽石", "測試鑽石劍 diamond_sword"]]) {
        await screen.fill("物品", query);
        await screen.until(`[...document.querySelectorAll(".kit-results [role=option]")][0]?.querySelectorAll(".t").length === 2`);
        const first = await screen.page.eval(`[...document.querySelector(".kit-results [role=option]").querySelectorAll(".t")].map((t) => t.textContent).join(" ")`);
        expect(first, query).toBe(wanted);
        await screen.page.key("Escape");
      }
    });

    test("平面物品是 3D，可以轉到背面；方塊顯示貼圖，其他顯示替代圖示", async () => {
      const kind = () => screen.page.eval<string>(`(() => {
        const node = document.querySelector(".kit-at-main .kit-item");
        if (document.querySelector(".kit-at-main canvas")) return "3D";
        return node.outerHTML;
      })()`);
      expect(await kind()).toBe("3D");
      const box = await screen.page.eval<{ x: number; y: number; width: number; zoom: number }>(`(() => {
        const { x, y, width } = document.querySelector(".kit-model").getBoundingClientRect();
        return { x, y, width, zoom: devicePixelRatio };
      })()`);
      const middle = { x: box.x + box.width / 2, y: box.y + box.width / 2 };
      /** 物品的綠色在左半邊與右半邊各有幾點。 */
      const sides = (png: PNG) => {
        const [size, left, top] = [box.width, box.x, box.y].map((n) => Math.round(n * box.zoom));
        const count = [0, 0];
        for (let y = top; y < top + size; y++) {
          for (let x = left; x < left + size; x++) {
            const [r, g, b] = png.data.subarray((y * png.width + x) * 4);
            if (g > 120 && g > r * 2 && g > b * 2) count[x < left + size / 2 ? 0 : 1]++;
          }
        }
        return count;
      };
      // 關掉動畫效果就不會自己轉，才能比對固定的角度。
      const calm = (value: string) => screen.page.send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value }] });
      await calm("reduce");
      await screen.page.eval(`document.querySelector(".kit-model").focus()`);
      await screen.page.key("Home");
      await screen.page.settle();
      const front = sides(await screen.shot("vanilla-正面"));
      expect(front[0]).toBeGreaterThan(1000);
      expect(front[1]).toBe(0);
      // 橫跨整個物品就是半圈。
      await screen.drag({ x: middle.x - box.width / 2 + 1, y: middle.y }, { x: middle.x + box.width / 2 + 1, y: middle.y });
      const back = sides(await screen.shot("vanilla-背面"));
      expect(back[0]).toBe(0);
      expect(back[1]).toBeGreaterThan(1000);
      await calm("");

      await screen.pick("stone");
      await screen.until(`!document.querySelector(".kit-at-main canvas")`);
      expect(await kind()).toContain("textures/block/stone.png");
      // 圖真的有畫出來：石頭的貼圖是紅色的。
      const drawn = await screen.shot("vanilla-方塊");
      const [r, g] = drawn.data.subarray((Math.round(middle.y * box.zoom) * drawn.width + Math.round(middle.x * box.zoom)) * 4);
      expect([r, g]).toEqual([200, 40]);
      await screen.pick("chest");
      await screen.until(`document.querySelector(".kit-tip-line").textContent === "測試箱子"`);
      expect(await kind()).toContain("--u-unknown");
    });

    test("物品會慢慢水平旋轉；拖曳後照滑鼠的速度繼續轉，再慢下來並回到直立", async () => {
      await screen.pick("iron_sword");
      await screen.until(`Number(document.querySelector(".kit-at-main canvas")?.dataset.frames) > 0`);
      // 使用者正在用別的視窗時，失去焦點會停止繪圖，所以每次量之前都當作有焦點。
      const awake = () => screen.invoke("plugin:event|emit_to", { target: { kind: "Window", label: "main" }, event: "tauri://focus", payload: null });
      await awake();
      /** 在 `ms` 毫秒內的平均轉速（弧度／秒）。每格都看，轉滿一圈才不會算錯。 */
      const rate = (ms: number) => screen.page.eval<number>(`new Promise((done) => {
        const canvas = document.querySelector(".kit-at-main canvas");
        const start = performance.now();
        let [turned, last] = [0, Number(canvas.dataset.yaw)];
        const look = () => {
          const now = Number(canvas.dataset.yaw);
          turned += Math.atan2(Math.sin(now - last), Math.cos(now - last));
          last = now;
          const passed = performance.now() - start;
          if (passed < ${ms}) requestAnimationFrame(look);
          else done((turned * 1000) / passed);
        };
        requestAnimationFrame(look);
      })`);
      const box = await screen.page.eval<{ x: number; y: number; width: number }>(`(() => {
        const { x, y, width } = document.querySelector(".kit-model").getBoundingClientRect();
        return { x, y, width };
      })()`);
      const middle = box.y + box.width / 2;
      await screen.click(`document.querySelector(".kit-model")`);
      for (let i = 0; i < 10; i++) await awake().then(() => sleep(500));
      expect(await rate(1000)).toBeCloseTo(1, 1);
      await screen.drag({ x: box.x + 2, y: middle }, { x: box.x + box.width - 2, y: middle + box.width / 4 });
      const tilt = () => screen.page.eval<number>(`Number(document.querySelector(".kit-at-main canvas").dataset.pitch)`);
      expect(await tilt()).toBeGreaterThan(0.5);
      const [fast, slower] = [await rate(200), await rate(200)];
      expect(fast).toBeGreaterThan(3);
      expect(slower).toBeGreaterThan(1);
      expect(slower).toBeLessThan(fast);
      for (let i = 0; i < 10; i++) await awake().then(() => sleep(500));
      expect(await rate(1000)).toBeCloseTo(1, 1);
      expect(Math.abs(await tilt())).toBeLessThan(0.02);
    });

    test("失去焦點 1 秒後停止繪圖，回來再繼續", async () => {
      // 測試時不能搶走使用者的焦點，所以由主程式送出視窗得到、失去焦點時的事件。
      const tell = (event: string) => screen.invoke("plugin:event|emit_to", { target: { kind: "Window", label: "main" }, event, payload: null });
      const drawn = async (ms: number) => {
        const before = await screen.frames();
        await sleep(ms);
        return await screen.frames() - before;
      };
      await screen.click(screen.enchantment(sharpness));
      await screen.page.key("Enter");
      for (let i = 0; i < 2; i++) {
        await tell("tauri://focus");
        expect(await drawn(500)).toBeGreaterThan(10);
        await tell("tauri://blur");
        expect(await drawn(500)).toBeGreaterThan(5);
        await sleep(700);
        expect(await drawn(1500)).toBe(0);
      }
      // 停止時改內容，畫面仍然要更新，但不會又一直畫下去。
      await screen.pick("diamond_sword");
      await sleep(1200);
      expect(await drawn(1000)).toBe(0);
    });
  } else {
    test("沒有遊戲：佔位圖、說明不能用中文的原因、英文 ID 可用、照常產生指令", async () => {
      expect(await screen.page.eval(`document.querySelector(".kit-at-main canvas")`)).toBeNull();
      expect(await screen.page.eval(`document.querySelector(".kit-at-main .kit-item").outerHTML`)).toContain("--u-unknown");
      expect(await screen.page.eval(`document.querySelector(".kit-at-left").textContent`)).toContain("找不到 Minecraft");
      expect(await screen.page.eval(`document.querySelector(".kit-at-left").textContent`)).toContain("用英文 ID 搜尋");

      await screen.fill("物品", "鐵劍");
      await screen.until(`document.querySelector(".kit-results-note")?.textContent.includes("不能用中文")`);
      expect(await screen.page.eval(`document.querySelectorAll(".kit-results [role=option]").length`)).toBe(0);
      await screen.shot("builtin-中文搜尋");
      await screen.page.key("Escape");

      await screen.pick("diamond_chestplate");
      await screen.until(`${screen.input("指令")}.value === "/give @p diamond_chestplate"`);
      expect((await screen.tip())[0]).toBe("diamond_chestplate");

      // 沒有譯名時附魔是英文 ID，再長也要看得到等級。
      const long = "projectile_protection";
      await screen.click(screen.enchantment(long));
      await screen.page.key("Enter");
      await screen.until(`${screen.input("指令")}.value.includes("projectile_protection")`);
      const inside = await screen.page.eval<boolean>(`(() => {
        const [list, level] = [document.querySelector(".kit-container .kit-scroll"), ${screen.enchantment(long)}.querySelector(".kit-level .t")];
        const [outer, inner] = [list.getBoundingClientRect(), level.getBoundingClientRect()];
        return level.textContent === "IV" && inner.width > 0 && inner.right <= outer.left + list.clientWidth;
      })()`);
      await screen.shot("builtin-長附魔");
      expect(inside).toBe(true);
    });
  }
});

test("手動選擇遊戲資料夾後，譯名、圖示和風格立刻換掉", async () => {
  // 沒有指定 ANVILKIT_MINECRAFT 時才會用設定裡的資料夾。
  const app = await openApp(exe, { ANVILKIT_MINECRAFT: "", APPDATA: empty });
  try {
    const screen = await Screen.open(app.page);
    expect(await screen.page.eval("document.documentElement.dataset.theme")).toBe("builtin");
    let answer: string | null = empty;
    await app.page.answerIpc("pick_path", () => answer);
    await screen.click(screen.button("選擇遊戲資料夾"));
    await screen.until(`document.body.textContent.includes("不能使用這個資料夾")`);

    answer = game;
    await screen.click(screen.button("選擇遊戲資料夾"));
    await screen.until(`document.querySelector(".kit-tip-line").textContent === "鐵劍"`);
    await screen.until(`document.querySelector(".kit-at-main canvas") !== null`);
    expect(await screen.page.eval("document.documentElement.dataset.theme")).toBe("vanilla");
    await screen.page.eval(`document.querySelector(".kit-top > button").click()`);
    expect(await screen.page.eval(`document.querySelector("dialog").textContent`)).toContain(FAKE_VERSION);
    await screen.page.eval(`document.querySelector("dialog").close()`);
    expect(await screen.page.eval(`${screen.button("選擇遊戲資料夾")}`)).toBeFalsy();
  } finally {
    await app.stop();
  }
});
