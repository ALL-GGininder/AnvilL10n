// 地圖翻譯整條流程：真正的主程式視窗＋符合規格的假元件（子程序）＋`anvilkit.exe mcp map` 的 Agent。
//
// 只有 Windows 的選擇視窗和剪貼簿由測試代答，其他都經過主程式。`ANVILKIT_SHOTS` 是要留下截圖的資料夾。
import { type ChildProcess, execFileSync, spawn } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { afterAll, beforeAll, describe, expect, test } from "vitest";
import { type Browser, type Page, openApp } from "./browser";
import { writeFakeGame } from "./fake-game";
import { Screen, alive, invoke, sleep } from "./screen";

const root = resolve(import.meta.dirname, "../..");
const cargo = (...args: string[]) => execFileSync("cargo", args, { cwd: root, encoding: "utf8", maxBuffer: 1 << 26, stdio: ["ignore", "pipe", "inherit"] });

let exe = "";
/** 測試用的檔案都在這裡；路徑含中文與空白。 */
let base = "";
/** 目前這種風格的檔案，和主程式要讀的遊戲資料夾。 */
let files = "";
let minecraft = "";

/** 同一套測試在兩種風格各跑一次，不靠這台電腦有沒有裝遊戲。 */
const STYLES = [["builtin", "找不到遊戲"], ["vanilla", "假遊戲"]];
const useStyle = (theme: string, group: string) => beforeAll(() => {
  files = join(base, `${theme} ${group}`);
  minecraft = join(files, "遊戲");
  Screen.shots = theme;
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
  // 開發版可以換掉內建的 component.lock.json，才裝得了假元件；`mcp map` 也要讀到同一份。
  process.env.ANVILKIT_LOCK = join(base, "lock.json");
  writeFileSync(process.env.ANVILKIT_LOCK, JSON.stringify({ name: "anvill10n", version: "1.0.0", protocol: 1, url: "", sha256: "", size: 0 }));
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
    // 第一次開啟時，上方的進度比表格早一點出現。
    await expect.poll(async () => Object.keys(await screen.rows())).toHaveLength(8);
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

    // 選到已有的檔案時，Windows 的視窗問過了，所以直接取代。
    writeFileSync(out, "舊的檔案");
    screen.picks = [out];
    await screen.click("匯出地圖");
    await screen.shows("已匯出");
    await screen.click("關閉");
    expect(JSON.parse(execFileSync(join(process.env.SystemRoot!, "System32/tar.exe"), ["-xOf", out, "lang.json"], { encoding: "utf8" }))).toEqual(before);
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
    for (const [label, name] of [["連接其他 Agent", "small-privacy"], ["建立中文地圖", "small-build"], ["設定", "small-settings"]]) {
      await screen.click(label);
      await sleep(300);
      await screen.shot(name);
      expect(await outside(), label).toEqual([]);
      await app.page.eval(`document.querySelector("dialog").close()`);
    }
    // 齒輪裡的設定，和從那裡打開的「關於」。
    await app.page.eval(`document.querySelector(".kit-top > button").click()`);
    await screen.shows("介面大小");
    await screen.shot("small-shell");
    expect(await outside(), "齒輪").toEqual([]);
    await screen.click("關於");
    await screen.shows("關於 AnvilKit");
    await screen.shot("small-about");
    expect(await outside(), "關於").toEqual([]);
    await screen.click("關閉");
    await screen.click("連接其他 Agent");
    await screen.click("知道了，繼續");
    await screen.shows("複製設定");
    await screen.shot("small-agent");
    expect(await outside(), "設定的寫法").toEqual([]);
    await screen.click("關閉");
    await app.page.send("Emulation.clearDeviceMetricsOverride");
    await app.page.settle();
  });

  test("關於與設定：聲明看得到，改了的字型寫進設定檔", async () => {
    await app.page.eval(`document.querySelector(".kit-top > button").click()`);
    await screen.shows("介面大小");
    await screen.shot("shell");
    await screen.click("關於");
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
    await screen.click("連接其他 Agent");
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

/** 另開一個視窗，用照 `options` 出錯的假元件。 */
const open = (name: string, ...options: string[]) => openWith(name, {}, ...options);
const openWith = async (name: string, env: Record<string, string>, ...options: string[]) => {
  const home = join(files, `home ${name}`);
  cpSync(pack(`元件 ${name}`, "1.0.0", ...options), join(home, "components/anvill10n/1.0.0"), { recursive: true });
  const app = await openApp(exe, { ANVILKIT_HOME: home, ANVILKIT_MINECRAFT: minecraft, ...env }, home);
  return { home, app, screen: await Screen.open(app) };
};

/** 假的 Claude Code，行為見 `crates/agent/examples/fake_claude.rs`。放在有中文和空白的資料夾。 */
const fakeClaude = (name: string, settings: object = {}) => {
  cargo("build", "-q", "-p", "anvilkit-agent", "--example", "fake_claude");
  const folder = join(files, `我的 claude ${name}`);
  mkdirSync(folder, { recursive: true });
  const built = join(JSON.parse(cargo("metadata", "--format-version=1", "--no-deps")).target_directory, "debug/examples/fake_claude.exe");
  cpSync(built, join(folder, "claude.exe"));
  writeFileSync(join(folder, "fake-claude.json"), JSON.stringify(settings));
  const path = join(folder, "fake-claude.log");
  const log = () => (existsSync(path) ? readFileSync(path, "utf8") : "");
  return {
    exe: join(folder, "claude.exe"), log,
    forget: () => rmSync(path, { force: true }),
    /** 最後一次翻譯的 `claude` 和它開的 `mcp map`。 */
    pids: () => [...log().slice(log().lastIndexOf("啟動 -p")).matchAll(/^(?:程序|工具) (\d+)$/gm)].map(([, id]) => Number(id)),
  };
};

/** 匯入一張自編的地圖，等表格出現。 */
const bring = async (screen: Screen, path: string, title: string) => {
  mkdirSync(join(path, ".."), { recursive: true });
  writeFileSync(path, "自編的假地圖");
  screen.picks = [path];
  await screen.click("選擇壓縮檔（zip）");
  await screen.click("匯入");
  await screen.wait(title, `document.querySelector("#panel-map .kit-list")?.textContent.includes(${JSON.stringify(`Welcome to ${title}!`)})`);
};

describe.each(STYLES)("有顏色的名稱，%s 風格（%s）", (theme) => {
  useStyle(theme, "顏色");

  test("看得到顏色；打純文字也存得進去，存不了時同一個彈窗說明原因", async () => {
    const { app, screen } = await open("顏色", 'styles="missing"');
    /** 這一列原文和譯文有樣式的每一段：文字與實際畫出來的顏色。 */
    const colors = () => app.page.eval<[string, string][][]>(`(() => {
      const row = [...document.querySelectorAll("#panel-map .kit-list .kit-tr")].find((r) => r.children[1]?.textContent === "Harbor Bell");
      return [1, 2].map((at) => [...row.children[at].querySelectorAll(".kit-styled .t")].map((t) => [t.textContent, getComputedStyle(t).color]));
    })()`);
    const [GOLD, WHITE] = ["rgb(255, 170, 0)", "rgb(255, 255, 255)"];
    try {
      await bring(screen, join(files, "Bell Town.zip"), "Bell Town");
      await screen.click("名稱");
      await screen.shows("這張地圖還沒有顏色資料");
      await screen.shot("colors-missing");
      expect(await colors()).toEqual([[], []]);
      await screen.click("補上顏色");
      await screen.shows("顏色已補上");
      await screen.gone("這張地圖還沒有顏色資料");
      await screen.wait("原文的顏色", `document.querySelector("#panel-map .kit-styled") !== null`);
      const [[before, bell]] = await colors();
      expect([before[0], bell]).toEqual(["Harbor ", ["Bell", GOLD]]);
      expect(before[1]).not.toBe(GOLD);

      // 編輯時原文改顯示標記，知道哪一段有顏色。
      await screen.edit("Harbor Bell");
      await screen.shows("Harbor <1>Bell</1>");
      await screen.shot("colors-editing");
      await app.page.type("港灣之鐘");
      await app.page.key("Enter");
      await screen.shows("樣式已自動分配");
      await screen.wait("譯文的顏色", `document.querySelectorAll("#panel-map .kit-styled").length === 2`);
      expect((await colors())[1]).toEqual([["港灣", WHITE], ["之鐘", GOLD]]);
      await screen.shot("colors");

      // 字太少，不知道怎麼分：說明原因，改好之後在同一個彈窗存檔。
      await screen.edit("Harbor Bell");
      expect(await app.page.eval("document.activeElement.value")).toBe("港灣<1>之鐘</1>");
      await app.page.type("鐘");
      await app.page.key("Enter");
      await screen.shows("缺少標記 <1>");
      await screen.shot("colors-refused");
      await app.page.eval(`document.querySelector("dialog").dataset.same = "yes"`);
      await screen.click("帶入原文");
      expect(await app.page.eval(`document.querySelector("dialog textarea").value`)).toBe("Harbor <1>Bell</1>");
      await app.page.eval(`document.querySelector("dialog textarea").select()`);
      await app.page.type("们");
      await screen.click("存檔");
      await screen.wait("存檔的結果", `document.querySelector("dialog textarea")?.readOnly === false`);
      expect(await app.page.eval(`document.querySelector("dialog").dataset.same`)).toBe("yes");
      await app.page.eval(`document.querySelector("dialog textarea").select()`);
      await app.page.type("<1>老</1>鐘");
      await screen.click("存檔");
      await screen.wait("彈窗關閉", `document.querySelector("dialog") === null`);
      await expect.poll(async () => (await colors())[1]).toEqual([["老", GOLD], ["鐘", WHITE]]);
      expect(app.page.errors).toEqual([]);
    } finally {
      await app.stop();
    }
  });
});

describe.each(STYLES)("元件有問題，%s 風格（%s）", (theme) => {
  useStyle(theme, "問題");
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

  test("打字到一半就關閉視窗：先存好才關，重新開啟還在", async () => {
    const { home, app, screen } = await open("關閉");
    try {
      await bring(screen, join(files, "打到一半.zip"), "打到一半");
      await screen.edit("Welcome to 打到一半!");
      await app.page.type("歡迎來到還沒按 Enter 的小鎮！");
      await app.close();
    } finally {
      await app.close();
    }
    const again = await openApp(exe, { ANVILKIT_HOME: home, ANVILKIT_MINECRAFT: minecraft }, home);
    try {
      await (await Screen.open(again)).shows("歡迎來到還沒按 Enter 的小鎮！");
    } finally {
      await again.stop();
    }
  });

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
    /** 和另一個視窗換地圖一樣，整份替換共用的 selected.json。 */
    const elsewhere = (name: string) => {
      const next = join(home, "workspaces/selected.next");
      writeFileSync(next, JSON.stringify({ workspace: name }));
      renameSync(next, join(home, "workspaces/selected.json"));
    };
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
      await screen.shows("sea-town-2");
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

  test("在這裡叫 Claude 翻譯：第一次先說明，翻名稱、全部確認、翻完、建立中文地圖，都不用離開", async () => {
    const claude = fakeClaude("翻譯");
    const { app, screen } = await openWith("Claude", { ANVILKIT_CLAUDE: claude.exe });
    try {
      await bring(screen, join(files, "Sea Town.zip"), "Sea Town");
      await screen.click("翻譯名稱");
      await screen.shows("地圖的文字會離開這台電腦");
      await screen.shot("claude-first");
      await screen.click("知道了，繼續");
      await screen.shows("名稱都翻好了", 30_000);
      await screen.click("全部確認");
      await screen.click("翻譯其他文字");
      await screen.shows("Claude 翻完了", 30_000);
      await screen.shows("都翻好了，可以建立中文地圖");
      await screen.shot("claude-done");
      await screen.click("建立中文地圖");
      await screen.click("建立");
      await screen.shows("建立中文地圖：完成");
      expect(claude.log().match(/啟動 -p/g)).toHaveLength(2);
      expect(app.page.errors).toEqual([]);
    } finally {
      await app.stop();
    }
  });

  test("登入與對話用真的終端機：登入完就能翻，中文往返不變，Ctrl+C 能複製，結束後不能輸入", async () => {
    const claude = fakeClaude("終端機", { auth: "none" });
    const { app, screen } = await openWith("終端機", { ANVILKIT_CLAUDE: claude.exe });
    /** 終端機裡看得到的字。中文一個字佔兩格，xterm 畫的時候中間沒有空白。 */
    const shown = (text: string) => screen.wait(`終端機的「${text}」`, `document.querySelector(".claude-terminal .xterm-rows")?.textContent.replaceAll("\u00a0", " ").includes(${JSON.stringify(text)})`);
    try {
      await bring(screen, join(files, "Lake Town.zip"), "Lake Town");
      await screen.click("登入 Claude");
      await shown("claude.example/login");
      await shown("按 Enter 完成");
      await screen.shot("claude-login");
      await app.page.key("Enter");
      await screen.wait("登入完，視窗自己關閉", `document.querySelector("dialog") === null`);
      await screen.click("和 Claude 對話");
      await screen.click("知道了，繼續");
      await shown("你好，海風小鎮");
      await app.page.type("中文往返");
      await app.page.key("Enter");
      await shown("收到：中文往返");
      expect(claude.log()).toContain("輸入 中文往返");
      await screen.click("送出翻譯指示");
      await expect.poll(() => claude.log()).toContain("輸入 請用 anvilkit-map 的工具翻譯");
      await screen.shot("claude-talk");
      // 寬度：中文剛好佔兩格，後面的字才不會疊在一起。
      const [wide, narrow] = await app.page.eval<number[]>(`(() => {
        const row = [...document.querySelectorAll(".xterm-rows > div")].find((r) => r.textContent.includes("收到：中文往返"));
        const box = (from, to) => { const range = document.createRange(); const node = row.querySelector("span").firstChild; range.setStart(node, from); range.setEnd(node, to); return range.getBoundingClientRect().width; };
        const cell = document.querySelector(".xterm-screen").clientWidth / Math.round(document.querySelector(".xterm-screen").clientWidth / 8.4);
        return [box(0, 1), cell];
      })()`);
      expect(Math.abs(wide - narrow * 2)).toBeLessThan(2.5);
      // Esc 是給 Claude 的，不會關掉視窗。
      await app.page.key("Escape");
      expect(await app.page.eval(`document.querySelector("dialog") !== null`)).toBe(true);
      await app.page.key("Backspace");
      await app.page.type("exit");
      await app.page.key("Enter");
      await screen.shows("不能再輸入");
      await screen.click("關閉");
      await screen.wait("可以再按", `[...document.querySelectorAll("#panel-map button")].some((b) => b.textContent === "翻譯名稱" && !b.disabled)`);
      expect(app.page.errors).toEqual([]);
    } finally {
      await app.stop();
    }
  });

  test("翻到一半：停止、關閉視窗、強制結束主程式，Claude 和它開的程序 5 秒內都不在，已交回的還在", async () => {
    const claude = fakeClaude("停止", { mode: "stuck" });
    const { home, app, screen } = await openWith("停止", { ANVILKIT_CLAUDE: claude.exe });
    const translated = () => JSON.parse(readFileSync(join(home, "workspaces/hill-town/state.json"), "utf8")).entries.filter((entry: any) => entry.translation !== null).length;
    const start = async (screen: Screen, first = false) => {
      claude.forget();
      await screen.click("翻譯名稱");
      if (first) await screen.click("知道了，繼續");
      await screen.shows("已交回 1 筆");
      const pids = claude.pids();
      expect(pids.length).toBeGreaterThan(1);
      expect(pids.every(alive)).toBe(true);
      return pids;
    };
    const gone = async (pids: number[]) => {
      const from = performance.now();
      while (pids.some(alive)) {
        expect(performance.now() - from).toBeLessThan(5000);
        await sleep(50);
      }
    };
    let last: Browser | undefined;
    try {
      await bring(screen, join(files, "Hill Town.zip"), "Hill Town");
      let pids = await start(screen, true);
      await screen.shot("claude-running");
      await screen.click("停止");
      await screen.shows("已停止翻譯");
      await gone(pids);
      expect(translated()).toBe(1);
      // 名稱只剩一個，翻完這一個就換階段，所以先把第一個退回。
      await app.page.eval(`document.querySelector("#panel-map .kit-list .kit-tr").click()`);
      await screen.click("退回重翻");
      await expect.poll(translated).toBe(0);
      pids = await start(screen);
      await app.close();
      await gone(pids);
      expect(translated()).toBe(1);

      last = await openApp(exe, { ANVILKIT_HOME: home, ANVILKIT_MINECRAFT: minecraft, ANVILKIT_CLAUDE: claude.exe }, home);
      const again = await Screen.open(last);
      await again.shows("Welcome to Hill Town!");
      await last.page.eval(`document.querySelector("#panel-map .kit-list .kit-tr").click()`);
      await again.click("退回重翻");
      await expect.poll(translated).toBe(0);
      pids = await start(again);
      process.kill(last.pid);
      await gone(pids);
      expect(translated()).toBe(1);
    } finally {
      await app.close().catch(() => {});
      await last?.stop().catch(() => {});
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
    let { home, app, screen } = await open("占用", "block_restore=true");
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
      await screen.shows("上次的還原還沒做完", 3000);
      await app.close();

      // 關掉主程式再開也會提醒，按下去就用當時選的項目做完。
      app = await openApp(exe, { ANVILKIT_HOME: home, ANVILKIT_MINECRAFT: minecraft }, home);
      screen = await Screen.open(app);
      await screen.shows("上次的還原還沒做完");
      await screen.shot("unfinished");
      await screen.click("做完還原");
      await screen.shows("還原：完成");
      expect(state()).toMatchObject({ batches: [1, 2], restored: null });
      await screen.click("關閉");
      await screen.gone("上次的還原還沒做完");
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
