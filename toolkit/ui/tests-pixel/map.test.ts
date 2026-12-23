// 地圖翻譯整條流程：真正的主程式視窗＋符合規格的假元件（子程序）＋`anvilkit.exe mcp map` 的 Agent。
//
// 只有 Windows 的選擇視窗和剪貼簿由測試代答，其他都經過主程式。`ANVILKIT_SHOTS` 是要留下截圖的資料夾。
import { type ChildProcess, execFileSync, spawn } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { PNG } from "pngjs";
import { afterAll, beforeAll, describe, expect, test } from "vitest";
import { type Browser, type Page, openApp } from "./browser";
import { writeFakeGame } from "./fake-game";

const root = resolve(import.meta.dirname, "../..");
const cargo = (...args: string[]) => execFileSync("cargo", args, { cwd: root, encoding: "utf8", maxBuffer: 1 << 26, stdio: ["ignore", "pipe", "inherit"] });
const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms));

let exe = "";
/** 測試用的檔案都在這裡；路徑含中文與空白。 */
let base = "";
/** 目前這種風格的檔案，和主程式要讀的遊戲資料夾。 */
let files = "";
let minecraft = "";
let shots = "";

/** 同一套測試在兩種風格各跑一次，不靠這台電腦有沒有裝遊戲。 */
const STYLES = [["builtin", "找不到遊戲"], ["vanilla", "假遊戲"]];
const useStyle = (theme: string, group: string) => beforeAll(() => {
  files = join(base, `${theme} ${group}`);
  minecraft = join(files, "遊戲");
  shots = theme;
  mkdirSync(minecraft, { recursive: true });
  if (theme === "vanilla") writeFakeGame(minecraft);
});
const themeOf = (page: Page) => page.eval("document.documentElement.dataset.theme");

const pack = (name: string, version: string, ...options: string[]) => {
  const folder = join(files, name);
  cargo("run", "-q", "-p", "fake-component", "--example", "pack", "--", folder, version, ...options);
  return folder;
};

beforeAll(() => {
  execFileSync("npm run build:ui", { cwd: root, shell: true, stdio: "ignore" });
  // 介面包進執行檔，和發佈版一樣不靠開發伺服器。
  cargo("build", "-q", "-p", "anvilkit", "--features", "custom-protocol");
  const built = join(JSON.parse(cargo("metadata", "--format-version=1", "--no-deps")).target_directory, "debug");
  base = mkdtempSync(join(tmpdir(), "anvilkit 地圖-"));
  const program = join(base, "程式");
  mkdirSync(program);
  for (const name of ["anvilkit.exe", "WebView2Loader.dll"]) cpSync(join(built, name), join(program, name));
  exe = join(program, "anvilkit.exe");
}, 600_000);
afterAll(async () => {
  for (let left = 20; left > 0; left--, await sleep(250)) {
    try { return rmSync(base, { recursive: true, force: true }); } catch { /* 程序還沒放開檔案 */ }
  }
});

/** 像使用者的 Agent 一樣連到 `anvilkit.exe mcp map`。 */
class Agent {
  #id = 0;
  #waiting = new Map<number, (message: any) => void>();
  readonly #child: ChildProcess;

  constructor(home: string, program = exe) {
    this.#child = spawn(program, ["mcp", "map"], { stdio: ["pipe", "pipe", "ignore"], env: { ...process.env, ANVILKIT_HOME: home } });
    createInterface({ input: this.#child.stdout! }).on("line", (line) => {
      const message = JSON.parse(line);
      this.#waiting.get(message.id)?.(message);
    });
  }

  request(method: string, params: object): Promise<any> {
    const id = ++this.#id;
    return new Promise((done, fail) => {
      const late = setTimeout(() => fail(new Error(`Agent 等不到回答：${method}`)), 20_000);
      this.#waiting.set(id, ({ result, error }) => { clearTimeout(late); if (error) fail(new Error(error.message)); else done(result); });
      this.#child.stdin!.write(`${JSON.stringify({ jsonrpc: "2.0", id, method, params })}\n`);
    });
  }

  async start(): Promise<this> {
    await this.request("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "test-agent", version: "1" } });
    this.#child.stdin!.write(`${JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized" })}\n`);
    return this;
  }

  /** 成功時是結果，工具拒絕時是 `{ error }`。 */
  async call(name: string, args: object = {}): Promise<any> {
    const { isError, structuredContent, content } = await this.request("tools/call", { name, arguments: args });
    return isError ? { error: content[0].text } : structuredContent;
  }

  async stop(): Promise<void> {
    const ended = new Promise((done) => this.#child.once("exit", done));
    this.#child.stdin!.end();
    await ended;
  }
}

/** 在視窗裡操作，都用畫面上看得到的字找。 */
class Screen {
  /** 選擇視窗接下來要回答的路徑，和它被問過什麼。 */
  picks: string[] = [];
  asked: any[] = [];
  #shots = 0;

  constructor(readonly page: Page) {}

  static async open(app: Browser): Promise<Screen> {
    const screen = new Screen(app.page);
    await screen.wait("視窗開啟", `document.querySelector("[role=tab]") !== null`);
    await app.page.answerIpc("pick_path", ({ options }) => {
      screen.asked.push(options);
      return screen.picks.shift() ?? null;
    });
    // 不動使用者的剪貼簿。
    await app.page.eval(`navigator.clipboard.writeText = async (text) => { window.copied = text; }`);
    await app.page.eval(`document.querySelector("#tab-map").click()`);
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

  text = () => this.page.eval<string>(`(document.querySelector("dialog") ?? document.querySelector("#panel-map")).innerText`);
  shows = (text: string, limit?: number) => this.wait(`「${text}」`, `document.body.textContent.includes(${JSON.stringify(text)})`, limit);
  gone = (text: string) => this.wait(`「${text}」消失`, `!document.body.textContent.includes(${JSON.stringify(text)})`);

  /** 按下畫面上的按鈕；有彈窗時只找彈窗裡的。 */
  async click(label: string): Promise<void> {
    const find = `[...(document.querySelector("dialog") ?? document).querySelectorAll("button")]
      .find((b) => b.querySelector(".t")?.textContent === ${JSON.stringify(label)} && !b.disabled && b.offsetParent !== null)`;
    await this.wait(`按鈕「${label}」`, `${find} !== undefined`);
    await this.page.eval(`${find}.click()`);
    await this.page.settle();
  }

  rows = () => this.page.eval<Record<string, string>>(`Object.fromEntries([...document.querySelectorAll("#panel-map .kit-list .kit-tr")]
    .map((row) => [row.children[1]?.textContent, row.children[2]?.querySelector("textarea")?.value ?? row.children[2]?.querySelector(".t")?.textContent]))`);

  /** 用滑鼠點這一筆的譯文，開始編輯。 */
  async edit(source: string): Promise<void> {
    // 表格重新載入時，列已經在了，內容還沒到。
    const find = `[...document.querySelectorAll("#panel-map .kit-list .kit-tr")].find((row) => row.children[1]?.textContent === ${JSON.stringify(source)})`;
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
    const folder = join(process.env.ANVILKIT_SHOTS, shots);
    mkdirSync(folder, { recursive: true });
    writeFileSync(join(folder, `${String(++this.#shots).padStart(2, "0")}-${name}.png`), PNG.sync.write(await this.page.screenshot()));
  }
}

/** 主程式的 command，和物品產生器用的是同一個。 */
const invoke = (page: Page, command: string, args: object) =>
  page.eval<any>(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(args)})`);

/** 計畫 5.2 的範例與它在 26.4.1 的指令。 */
const SWORD = {
  id: "minecraft:iron_sword", custom_name: { text: "王者之劍", color: "gold", italic: false },
  enchantments: { "minecraft:sharpness": 5 }, base_stats: { attack_damage: 7 },
};
const COMMAND = '/give @p iron_sword[custom_name={text:"王者之劍",color:"gold",italic:false},enchantments={sharpness:5},attribute_modifiers=[{type:"attack_damage",id:"base_attack_damage",amount:6,operation:"add_value",slot:"mainhand"},{type:"attack_speed",id:"base_attack_speed",amount:-2.4,operation:"add_value",slot:"mainhand"}]]';
const generatorWorks = async (page: Page) =>
  expect((await invoke(page, "build_item", { item: SWORD, version: "26.4.1" })).command).toBe(COMMAND);

const NAMES = { "Old Harbor Key": "舊港口鑰匙", "Lantern Keeper": "提燈看守人" };
const zhText = (map: string): Record<string, string> => ({
  [`Welcome to ${map}!`]: `歡迎來到${map}！`, "Bring the Old Harbor Key to the pier.": "把舊港口鑰匙帶到碼頭。",
  "Meet %s at the north pier after sunset.": "日落後到北碼頭找 %s。", "Fresh bread, two emeralds a loaf": "現烤麵包，一條兩顆綠寶石",
  "Mind the third step": "小心第三階", "The Lantern Keeper sleeps at noon.": "提燈看守人中午在睡覺。",
});
const answers = (batch: any, map: string) =>
  batch.items.map(({ id, text }: { id: string; text: string }) => ({ id, text: ({ ...NAMES, ...zhText(map) } as Record<string, string>)[text] }));

describe.each(STYLES)("從安裝到匯出，%s 風格（%s）", (theme) => {
  useStyle(theme, "流程");
  let app: Browser;
  let agent: Agent;
  let screen: Screen;
  let home = "";
  /** 切換地圖之前取走的批次。 */
  let stale: any;

  beforeAll(async () => {
    home = join(files, "home");
    app = await openApp(exe, { ANVILKIT_HOME: home, ANVILKIT_MINECRAFT: minecraft }, home);
    screen = await Screen.open(app);
  });
  afterAll(async () => {
    await agent?.stop();
    await app?.stop();
  });

  test("還沒安裝：說明原因，Agent 也得到規定的回覆", async () => {
    await screen.shows("安裝地圖翻譯");
    expect(await themeOf(app.page)).toBe(theme);
    await screen.shot("install");
    agent = await new Agent(home).start();
    expect((await agent.call("next_batch")).error).toContain("請先在工具包裡安裝地圖翻譯");
    await generatorWorks(app.page);
  });

  test("安裝失敗時說明原因，再裝一次就好；Agent 不必重新連線", async () => {
    const broken = pack("壞的元件", "1.0.0");
    writeFileSync(join(broken, "fake.json"), "{ }");
    screen.picks = [broken, pack("元件.zip", "1.0.0", "job_ms=400")];
    await screen.click("從本機資料夾安裝");
    await screen.shows("「fake.json」的內容和發佈的不同");
    await screen.shot("install-failed");
    expect(existsSync(join(home, "components/anvill10n/1.0.0"))).toBe(false);
    await generatorWorks(app.page);

    await screen.click("從本機壓縮檔安裝");
    await screen.shows("匯入地圖");
    await screen.shot("choose");
    expect(await agent.call("component_info")).toMatchObject({ mode: "agent", protocol: 1 });
    expect((await agent.call("next_batch")).error).toContain("請先在工具包裡選一張地圖");
  });

  test("匯入", async () => {
    const [zip, folder] = [join(files, "海風小鎮.zip"), join(files, "Sunken Fort")];
    writeFileSync(zip, "自編的假地圖");
    mkdirSync(folder);
    screen.picks = [zip];
    await screen.click("選擇壓縮檔（zip）");
    await screen.click("匯入");
    await screen.shows("抽取文字");
    await screen.shot("importing");
    await screen.shows("已翻好 0／8");
    expect(Object.keys(await screen.rows())).toHaveLength(8);
    await screen.shot("table");
  });

  test("名稱：Agent 翻好、人改一個、全部確認後才發其他文字", async () => {
    const batch = await agent.call("next_batch");
    expect([batch.stage, batch.items.length]).toEqual(["names", 2]);
    await agent.call("submit_translations", { batch: batch.batch, translations: [{ id: "n0", text: "舊海港鑰匙" }, { id: "n1", text: NAMES["Lantern Keeper"] }] });
    await screen.shows("名稱都翻好了", 3000);
    expect(await agent.call("next_batch")).toMatchObject({ stage: "waiting_for_person", items: [] });

    await screen.click("看名稱");
    await screen.wait("名稱清單", `document.querySelectorAll("#panel-map .kit-list .kit-tr").length === 2`);
    await screen.shot("names");
    await screen.edit("Old Harbor Key");
    await app.page.type(NAMES["Old Harbor Key"]);
    await app.page.key("Enter");
    await screen.shows("已確認");
    await screen.click("全部確認");
    await screen.shows("名稱已確認");
    expect(await screen.rows()).toEqual(NAMES);
    await screen.click("全部");
  });

  test("Agent 交回後 3 秒內出現，正在打的字不受影響", async () => {
    const batch = await agent.call("next_batch");
    expect([batch.stage, batch.items.length]).toEqual(["text", 6]);
    expect(batch.items.find((item: any) => item.id === "t1").names).toEqual([{ source: "Old Harbor Key", target: "舊港口鑰匙" }]);
    // 使用者正在編輯告示牌，Agent 同時交回包含這一筆的整批。
    await screen.edit("Mind the third step");
    await app.page.type("注意第三級");
    const all = answers(batch, "海風小鎮");
    all.find((item: any) => item.id === "t2").text = "日落後到北碼頭會合。";
    const answer = await agent.call("submit_translations", { batch: batch.batch, translations: all });
    expect(answer.rejected).toEqual([{ id: "t2", reason: "少了「%s」。請把它放回句子裡。", left: 2 }]);
    const took = await screen.shows("現烤麵包", 3000);
    console.log(`Agent 交回後 ${Math.round(took)} 毫秒，畫面更新`);
    expect(await app.page.eval(`document.activeElement.value`)).toBe("注意第三級");
    await screen.shows("Agent 交回譯文");
    await screen.shot("agent-submitted");
  });

  test("改到同一筆：兩份都顯示，選了才寫入", async () => {
    await app.page.key("Enter");
    await screen.shows("這一筆剛才也被改過");
    const text = await screen.text();
    expect(text.replaceAll("\n", "")).toMatch(/注意第三級.*小心第三階/);
    await screen.shot("conflict");
    expect((await invoke(app.page, "component_call", { tool: "list_texts", args: { query: "third" } })).items[0]).toMatchObject({ translation: "小心第三階", by: "agent" });
    await screen.click("用我的");
    await screen.wait("存檔", `document.querySelector("dialog") === null`);
    await expect.poll(async () => (await invoke(app.page, "component_call", { tool: "list_texts", args: { query: "third" } })).items[0])
      .toMatchObject({ translation: "注意第三級", by: "person", confirmed: true });
    // Agent 不能蓋掉人決定的。
    const again = await agent.call("next_batch");
    expect((await agent.call("submit_translations", { batch: again.batch, translations: [{ id: "t4", text: "第三階" }] })).rejected[0].reason).toContain("使用者已經決定");
  });

  test("不合格的譯文不會存檔，打的字還在", async () => {
    await screen.edit("Meet %s at the north pier after sunset.");
    await app.page.type("日落後見。");
    await app.page.key("Enter");
    await screen.shows("譯文還沒有存檔");
    await screen.shows("少了「%s」");
    await screen.shot("rejected");
    expect(await app.page.eval(`document.querySelector("dialog textarea").value`)).toBe("日落後見。");
    await screen.click("放棄修改");
    stale = await agent.call("next_batch");
    expect(stale.items.map((item: any) => item.id)).toEqual(["t2"]);
  });

  test("切換地圖：舊批次被退回，兩張地圖沒有混到", async () => {
    screen.picks = [join(files, "Sunken Fort")];
    await screen.click("換地圖");
    await screen.click("選擇世界資料夾");
    await screen.click("匯入");
    await screen.shows("已匯入", 10_000);
    await screen.wait("新的地圖", `document.querySelector("#panel-map .kit-list")?.textContent.includes("Welcome to Sunken Fort!")`);

    const answer = await agent.call("submit_translations", { batch: stale.batch, translations: answers(stale, "海風小鎮") });
    expect(answer).toMatchObject({ stale: true });
    const untouched = await agent.call("progress");
    expect([untouched.workspace, untouched.counts.translated]).toEqual(["sunken-fort", 0]);

    // 新地圖的批次只寫進新地圖。
    const fresh = await agent.call("next_batch");
    await agent.call("submit_translations", { batch: fresh.batch, translations: [{ id: "n0", text: "沉船鑰匙" }] });
    await screen.shows("沉船鑰匙", 3000);

    await screen.click("換地圖");
    await screen.shot("choose-again");
    await screen.click("海風小鎮");
    await screen.wait("原來的地圖", `document.querySelector("#panel-map .kit-list")?.textContent.includes("Welcome to 海風小鎮!")`);
    const rows = await screen.rows();
    expect(rows).toMatchObject({ ...NAMES, "Mind the third step": "注意第三級", "Meet %s at the north pier after sunset.": "" });
    expect((await agent.call("submit_translations", { batch: fresh.batch, translations: [{ id: "n1", text: "混進來的" }] })).stale).toBe(true);
  });

  test("建立、還原、匯出", async () => {
    const last = await agent.call("next_batch");
    await agent.call("submit_translations", { batch: last.batch, translations: answers(last, "海風小鎮") });
    await screen.shows("都翻好了", 3000);
    const before = await screen.rows();

    await screen.click("建立中文地圖");
    await screen.shot("build");
    await screen.click("建立");
    await screen.shows("寫入譯文");
    await screen.shows("寫入 8 筆");
    await screen.shows("殘留英文「Lost and found」");
    await screen.shot("built");
    await screen.click("關閉");
    await screen.click("檢查");
    await screen.shows("沒有發現錯誤");
    await screen.shows("1 處殘留英文");
    await screen.click("關閉");

    // 建立之後改一筆，Agent 手上也還有一批。
    await screen.edit("Fresh bread, two emeralds a loaf");
    await app.page.type("改壞的譯文");
    await app.page.key("Enter");
    await screen.wait("改過", `document.querySelector("#panel-map .kit-list").textContent.includes("改壞的譯文")`);
    await screen.edit("Welcome to 海風小鎮!");
    await app.page.key("Escape");
    await screen.click("退回重翻");
    await screen.shows("已翻好 7／8");
    const held = await agent.call("next_batch");
    expect(held.items).toHaveLength(1);

    await screen.click("還原");
    await screen.shows("還原到之前的狀態");
    await screen.shot("snapshots");
    await screen.click("產生地圖");
    await screen.click("還原");
    await screen.shows("還原：完成");
    await screen.click("關閉");
    expect(await screen.rows()).toEqual(before);
    expect((await agent.call("submit_translations", { batch: held.batch, translations: [{ id: "t0", text: "舊批次" }] })).stale).toBe(true);
    expect(await screen.rows()).toEqual(before);

    const out = join(files, "匯出.zip");
    screen.picks = [out];
    await screen.click("匯出地圖");
    await screen.shows("已匯出");
    await screen.shot("exported");
    await screen.click("關閉");
    expect(screen.asked.at(-1)).toMatchObject({ kind: "save", name: "海風小鎮-中文.zip" });
    const listed = execFileSync(join(process.env.SystemRoot!, "System32/tar.exe"), ["-xOf", out, "lang.json"], { encoding: "utf8" });
    expect(JSON.parse(listed)).toEqual(before);

    // 同一個位置不會被蓋掉。
    screen.picks = [out];
    await screen.click("匯出地圖");
    await screen.shows("匯出位置已經有東西");
    await screen.click("關閉");
  });

  test("表格：匯出、改一筆、預覽後才套用", async () => {
    const table = join(files, "表格.xlsx");
    screen.picks = [table];
    await screen.click("匯出表格");
    await screen.shows("8 筆，存在");
    await screen.click("關閉");
    // 假元件的表格是用 Tab 分隔的文字：編號、位置、原文、譯文。
    writeFileSync(table, readFileSync(table, "utf8").replace("注意第三級", "留意第三級").replace("日落後到北碼頭找 %s。", "日落後見。"));
    screen.picks = [table];
    await screen.click("匯入表格");
    await screen.shows("會改變 1 筆");
    await screen.shows("注意第三級 → 留意第三級");
    await screen.shows("少了「%s」");
    await screen.shot("table-import");
    expect((await screen.rows())["Mind the third step"]).toBe("注意第三級");
    await screen.click("套用");
    await screen.wait("套用", `document.querySelector("#panel-map .kit-list").textContent.includes("留意第三級")`);
    expect((await screen.rows())["Meet %s at the north pier after sunset."]).toBe("日落後到北碼頭找 %s。");
  });

  test("最小的視窗（960×540）也按得到每顆按鈕，彈窗不會超出畫面", async () => {
    const zoom = await app.page.eval<number>("devicePixelRatio");
    await app.page.send("Emulation.setDeviceMetricsOverride", { width: Math.ceil(960 / zoom), height: Math.ceil(540 / zoom), deviceScaleFactor: 0, mobile: false });
    await app.page.settle();
    /** 超出視窗，或被擋住、捲不到的按鈕。 */
    const outside = () => app.page.eval<string[]>(`[...(document.querySelector("dialog") ?? document.querySelector("#app")).querySelectorAll("button, .kit-tools button")]
      .filter((b) => b.offsetParent !== null).filter((b) => {
        b.scrollIntoView({ block: "nearest" });
        const { left, top, right, bottom } = b.getBoundingClientRect();
        return left < 0 || top < 0 || right > innerWidth || bottom > innerHeight || !b.contains(document.elementFromPoint((left + right) / 2, (top + bottom) / 2));
      }).map((b) => b.textContent)`);
    // 通知會蓋住右上角，等它消失。
    await screen.wait("通知消失", `document.querySelectorAll(".kit-toast").length === 0`);
    expect(await outside()).toEqual([]);
    await screen.shot("small-table");
    for (const [label, name] of [["連接 Agent", "small-privacy"], ["建立中文地圖", "small-build"], ["設定", "small-settings"]]) {
      await screen.click(label);
      await sleep(300);
      await screen.shot(name);
      expect(await outside(), label).toEqual([]);
      await app.page.eval(`document.querySelector("dialog").close()`);
    }
    await app.page.eval(`document.querySelector(".shell-about").click()`);
    await screen.shows("關於 AnvilKit");
    await screen.shot("small-about");
    expect(await outside(), "關於").toEqual([]);
    await screen.click("關閉");
    await screen.click("連接 Agent");
    await screen.click("知道了，繼續");
    await screen.shows("複製設定");
    await screen.shot("small-agent");
    expect(await outside(), "設定的寫法").toEqual([]);
    await screen.click("關閉");
    await app.page.send("Emulation.clearDeviceMetricsOverride");
    await app.page.settle();
  });

  test("關於與設定：聲明看得到，改了的字型寫進設定檔", async () => {
    await app.page.eval(`document.querySelector(".shell-about").click()`);
    await screen.shows("沒有經過 Mojang 或 Microsoft 認可");
    await screen.shot("about");
    await screen.click("關閉");
    await screen.click("設定");
    await screen.shows("遊戲資料夾");
    await screen.shot("settings");
    const choose = async (from: string, to: string) => {
      await screen.click(`譯文表格：${from}`);
      await app.page.eval(`[...document.querySelectorAll("[role=option]")].find((o) => o.textContent === ${JSON.stringify(to)}).click()`);
      await expect.poll(() => JSON.parse(readFileSync(join(home, "settings.json"), "utf8")).table_font).toBe(to === "遊戲字型" ? "game" : "system");
    };
    await choose("系統字型", "遊戲字型");
    expect(await app.page.eval(`document.querySelector(".kit-list").matches(".kit-system")`)).toBe(false);
    await choose("遊戲字型", "系統字型");
    await screen.click("關閉");
  });

  test("連接 Agent：設定指向主程式，兩個工具都能測試連線", async () => {
    await screen.click("連接 Agent");
    await screen.click("複製設定");
    expect(await app.page.eval("window.copied")).toBe(`claude mcp add --scope user anvilkit-map -- "${exe}" mcp map`);
    expect(JSON.parse(readFileSync(join(home, "settings.json"), "utf8")).agent_exe).toBe(exe);
    await screen.click("測試連線");
    await screen.shows("地圖翻譯：連線正常");
    await screen.shot("agent");
    await screen.click("關閉");
    expect(await invoke(app.page, "test_connection", { server: "items" })).toEqual({ ok: true, message: "連線正常，工具有正確回答。" });
  });

  test("Agent 使用中不能重新安裝，元件保持不動", async () => {
    await expect(invoke(app.page, "component_install", { path: join(files, "元件.zip") })).rejects.toThrow("請先關閉 Agent");
    expect(await agent.call("progress")).toMatchObject({ workspace: "map-1" });
    expect(await invoke(app.page, "component_status", {})).toMatchObject({ state: "ready" });
  });

  test("關閉視窗後元件自己結束，主控台沒有錯誤", async () => {
    expect(app.page.errors).toEqual([]);
    const { pid } = await invoke(app.page, "component_call", { tool: "component_info", args: {} });
    const from = performance.now();
    await app.close();
    while (alive(pid)) {
      expect(performance.now() - from).toBeLessThan(10_000);
      await sleep(50);
    }
    console.log(`關閉後 ${Math.round(performance.now() - from)} 毫秒，元件結束`);
    // 程式放在唯讀的地方也要能用，所以不能在自己旁邊寫東西。
    expect(readdirSync(join(base, "程式")).sort()).toEqual(["WebView2Loader.dll", "anvilkit.exe"]);
    // Agent 的那一份不受影響。
    expect(await agent.call("progress")).toMatchObject({ workspace: "map-1" });
  });
});

const alive = (pid: number) => {
  try { process.kill(pid, 0); return true; } catch { return false; }
};

describe.each(STYLES)("元件有問題，%s 風格（%s）", (theme) => {
  useStyle(theme, "問題");
  const open = async (name: string, ...options: string[]) => {
    const home = join(files, `home ${name}`);
    cpSync(pack(`元件 ${name}`, "1.0.0", ...options), join(home, "components/anvill10n/1.0.0"), { recursive: true });
    const app = await openApp(exe, { ANVILKIT_HOME: home, ANVILKIT_MINECRAFT: minecraft }, home);
    return { home, app, screen: await Screen.open(app) };
  };

  test.each([
    ["協定不合", "protocol=2", "需要協定 1，元件用的是 2"],
    ["不能啟動", 'crash_on_start="缺少程式庫 demo.dll"', "缺少程式庫 demo.dll"],
  ])("%s：說明原因，可以重新安裝，產生器照常", async (name, option, expected) => {
    const { home, app, screen } = await open(name, option);
    try {
      await screen.shows(expected);
      await screen.shot(name);
      await generatorWorks(app.page);
      expect(await invoke(app.page, "test_connection", { server: "map" })).toMatchObject({ ok: false, message: expect.stringContaining(expected) });
      screen.picks = [pack(`好的 ${name}`, "1.0.0")];
      await screen.click("從本機資料夾重新安裝");
      await screen.shows("選擇壓縮檔（zip）");
      expect(readdirSync(join(home, "components")).filter((entry) => entry !== ".lock")).toEqual(["anvill10n"]);
    } finally {
      await app.stop();
    }
  });

  test("執行中當掉：說明原因，再試一次就恢復", async () => {
    const { home, app, screen } = await open("當掉", 'crash_on_tool="list_snapshots"');
    try {
      const map = join(files, "會當掉.zip");
      writeFileSync(map, "自編的假地圖");
      screen.picks = [map];
      await screen.click("選擇壓縮檔（zip）");
      await screen.click("匯入");
      await screen.shows("已翻好 0／8");
      await screen.click("還原");
      await screen.shows("地圖翻譯中途停止了");
      await screen.shot("crashed");
      await screen.click("關閉");
      expect(readFileSync(join(home, "logs/map-ui.log"), "utf8")).toContain("測試用的當機");
      await generatorWorks(app.page);
      // 元件重新啟動，表格照常。
      await screen.click("名稱");
      await screen.wait("名稱清單", `document.querySelectorAll("#panel-map .kit-list .kit-tr").length === 2`);
    } finally {
      await app.stop();
    }
  });

  /** 匯入一張自編的地圖，等表格出現。 */
  const bring = async (screen: Screen, path: string, title: string) => {
    mkdirSync(join(path, ".."), { recursive: true });
    writeFileSync(path, "自編的假地圖");
    screen.picks = [path];
    await screen.click("選擇壓縮檔（zip）");
    await screen.click("匯入");
    await screen.wait(title, `document.querySelector("#panel-map .kit-list")?.textContent.includes(${JSON.stringify(`Welcome to ${title}!`)})`);
  };

  test("元件一直沒有回應：10 秒內關得掉，測試連線說明真正的原因", async () => {
    const { app, screen } = await open("沒回應", "silent=true");
    try {
      // 介面正在等元件啟動，同時測試連線。
      await app.page.eval(`void window.__TAURI_INTERNALS__.invoke("test_connection", { server: "map" }).then((answer) => { window.tested = answer; })`);
      await screen.wait("測試連線的回答", "window.tested !== undefined", 50_000);
      expect(await app.page.eval("window.tested")).toMatchObject({ ok: false, message: expect.stringMatching(/地圖翻譯.*30 秒沒有回應.*重新安裝/) });
      await screen.shows("30 秒沒有回應");
      await screen.shot("silent");
      await screen.click("再試一次");
      await sleep(1000);
      const from = performance.now();
      await app.close();
      const took = performance.now() - from;
      console.log(`元件啟動中關閉視窗，${Math.round(took)} 毫秒結束`);
      expect(took).toBeLessThan(10_000);
    } finally {
      await app.stop();
    }
  });

  test("檔名相同的兩張地圖都能匯入；在背景建立時換地圖，不會匯出錯的；另一個視窗換地圖時不會寫錯", async () => {
    const { home, app, screen } = await open("兩張", "job_ms=700");
    const state = (name: string) => JSON.parse(readFileSync(join(home, "workspaces", name, "state.json"), "utf8"));
    /** 和另一個視窗換地圖一樣，改的是共用的 selected.json。 */
    const elsewhere = (name: string) => writeFileSync(join(home, "workspaces/selected.json"), JSON.stringify({ workspace: name }));
    try {
      await bring(screen, join(files, "甲/Sea Town.zip"), "Sea Town");
      await screen.click("換地圖");
      await bring(screen, join(files, "乙/Sea Town.zip"), "Sea Town");
      expect(readdirSync(join(home, "workspaces")).filter((name) => name.startsWith("sea")).sort()).toEqual(["sea-town", "sea-town-2"]);
      await screen.click("換地圖");
      await screen.shows("sea-town-2");
      await screen.shot("same-name");
      await bring(screen, join(files, "Quiet Cave.zip"), "Quiet Cave");

      await screen.click("建立中文地圖");
      await screen.click("建立");
      await screen.shows("從原圖重建");
      await screen.click("在背景繼續");
      await screen.click("換地圖");
      await app.page.eval(`[...document.querySelectorAll("#panel-map .kit-entry")].find((b) => b.textContent.includes("Sea Town")).click()`);
      await screen.shows("「Quiet Cave」已經做好");
      await screen.shot("built-elsewhere");
      expect(await app.page.eval(`document.querySelector("dialog")`)).toBeNull();
      expect([state("quiet-cave").built !== null, state("sea-town").built]).toEqual([true, null]);

      // 打好的字還沒存檔，另一個視窗就換了地圖。
      await screen.edit("Meet %s at the north pier after sunset.");
      await app.page.type("日落後見。");
      await app.page.key("Enter");
      await screen.shows("譯文還沒有存檔");
      elsewhere("quiet-cave");
      await screen.shows("後再貼上", 3000);
      await screen.shot("moved-away");
      expect(await app.page.eval(`document.querySelector("dialog textarea").value`)).toBe("日落後見。");
      await screen.click("關閉");
      await screen.wait("跟著換", `document.querySelector("#panel-map .kit-list")?.textContent.includes("Welcome to Quiet Cave!")`);
      // 正在打字時也一樣。
      await screen.edit("Mind the third step");
      await app.page.type("小心第三階");
      elsewhere("sea-town");
      await screen.shows("後再貼上", 3000);
      expect(await app.page.eval(`document.querySelector("dialog textarea").value`)).toBe("小心第三階");
      await screen.click("關閉");
      for (const name of ["sea-town", "sea-town-2", "quiet-cave"]) {
        expect([name, state(name).entries.filter((entry: any) => entry.translation !== null)]).toEqual([name, []]);
      }

      // 簡體字：確認用字正確就能保留。
      await screen.wait("換回來", `document.querySelector("#panel-map .kit-list")?.textContent.includes("Welcome to Sea Town!")`);
      await screen.edit("Mind the third step");
      await app.page.type("你们小心");
      await app.page.key("Enter");
      await screen.shows("含有簡體字");
      await screen.shot("simplified");
      await screen.click("用字沒錯，照樣存檔");
      await screen.wait("存檔", `document.querySelector("dialog") === null`);
      await expect.poll(() => state("sea-town").entries.find((entry: any) => entry.source === "Mind the third step").translation).toBe("你们小心");
      expect(app.page.errors).toEqual([]);
    } finally {
      await app.stop();
    }
  });

  test("建立到一半元件當掉：說明沒有完成，舊的沒有改變", async () => {
    const { home, app, screen } = await open("半途", 'crash_in_job="寫入譯文"');
    try {
      await bring(screen, join(files, "半途.zip"), "半途");
      await screen.click("建立中文地圖");
      await screen.click("建立");
      await screen.shows("這次沒有完成。原來的中文地圖沒有改變。請再做一次「建立中文地圖」");
      await screen.shot("interrupted");
      await screen.click("關閉");
      expect(readFileSync(join(home, "logs/map-ui.log"), "utf8")).toContain("測試用的當機");
      // 元件重新啟動，表格照常。
      await screen.click("名稱");
      await screen.wait("名稱清單", `document.querySelectorAll("#panel-map .kit-list .kit-tr").length === 2`);
    } finally {
      await app.stop();
    }
  });

  test("還原換好譯文、成品卻被占用：說明原因，再建立一次就把還原做完", async () => {
    const { home, app, screen } = await open("占用", "block_restore=true");
    const state = () => JSON.parse(readFileSync(join(home, "workspaces/map-1/state.json"), "utf8"));
    try {
      const map = join(files, "占用.zip");
      writeFileSync(map, "自編的假地圖");
      screen.picks = [map];
      await screen.click("選擇壓縮檔（zip）");
      await screen.click("匯入");
      await screen.shows("已翻好 0／8");
      // 先只建立第 1、2 批，再建立全部。
      await screen.click("建立中文地圖");
      for (const label of ["世界存檔", "指令方塊與機關名稱"]) await app.page.eval(`[...document.querySelectorAll("dialog label")].find((l) => l.textContent === ${JSON.stringify(label)}).click()`);
      await screen.click("建立");
      await screen.shows("建立中文地圖：完成");
      await screen.click("關閉");
      expect(state().batches).toEqual([1, 2]);
      await screen.click("建立中文地圖");
      await screen.click("建立");
      await screen.shows("建立中文地圖：完成");
      await screen.click("關閉");
      expect(state().batches).toEqual([1, 2, 3, 4]);

      await screen.click("還原");
      await screen.shows("還原到之前的狀態");
      await app.page.eval(`[...document.querySelectorAll("dialog .kit-entry")].at(-1).click()`);
      await screen.click("還原");
      await screen.shows("舊的成品正被遊戲使用");
      await screen.click("關閉");
      await screen.click("建立中文地圖");
      await screen.shows("上次的還原還沒做完");
      await screen.shot("unfinished");
      await screen.click("建立");
      await screen.shows("建立中文地圖：完成");
      expect(state()).toMatchObject({ batches: [1, 2], restored: null });
      await generatorWorks(app.page);
    } finally {
      await app.stop();
    }
  });

  test("缺檔、上次裝到一半、主程式換了位置", async () => {
    const home = join(files, "home 缺檔");
    const installed = join(home, "components/anvill10n/1.0.0");
    cpSync(pack("元件 缺檔", "1.0.0"), installed, { recursive: true });
    rmSync(join(installed, "_internal/big.bin"));
    mkdirSync(join(home, "components/.new-1-0/ready"), { recursive: true });
    writeFileSync(join(home, "settings.json"), JSON.stringify({ agent_exe: "C:\\別的地方\\anvilkit.exe" }));
    const app = await openApp(exe, { ANVILKIT_HOME: home, ANVILKIT_MINECRAFT: minecraft }, home);
    const screen = await Screen.open(app);
    try {
      await screen.shows("主程式換了位置");
      await screen.shot("moved");
      await screen.click("稍後");
      await screen.shows("缺少 _internal/big.bin");
      expect(existsSync(join(home, "components/.new-1-0"))).toBe(false);
      await generatorWorks(app.page);
    } finally {
      await app.stop();
    }
  });
});
