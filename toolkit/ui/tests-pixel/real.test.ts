// 打包好的主程式＋打包好的地圖翻譯元件，從安裝做到還原，再翻一次模組。要先有 repo 的 dist/（tools/package.py --release）和 `npm run pack`。
//
// 地圖是 repo 的 tests/fixtures 裡自編的那一張。Agent 用官方的 MCP 用戶端連到 `anvilkit.exe mcp map`，
// 譯文是固定規則換成的中文字，不呼叫任何模型。
//
// 「大地圖」是同一張再加上兩萬行自編的對話；設定 `ANVILKIT_BIG_MAP`（資料夾或 zip）就改用那一張，只印數字。
import { type ChildProcess, execFileSync, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { cpSync, createReadStream, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { type Server, createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join, relative, resolve } from "node:path";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { afterAll, beforeAll, describe, expect, test } from "vitest";
import { checkLock } from "../../scripts/check-lock.mjs";
import { type Browser, openApp } from "./browser";
import { Screen, alive, invoke, sleep } from "./screen";

const root = resolve(import.meta.dirname, "../..");
const repo = resolve(root, "..");
const TAR = join(process.env.SystemRoot!, "System32/tar.exe");
const cargo = (...args: string[]) => execFileSync("cargo", args, { cwd: root, encoding: "utf8", maxBuffer: 1 << 26, stdio: ["ignore", "pipe", "inherit"] });

/** 測試用的檔案都在這裡；路徑含中文與空白。 */
let base = "";
let exe = "";
/** 要發佈的元件，和 component.lock.json 核對過。 */
let component: ReturnType<typeof checkLock>;
let world = "";
let large = "";
/** 自編的整合包資料夾。 */
let modpack = "";
/** 沒有遊戲的資料夾：用內建風格，不靠這台電腦裝了什麼。 */
let minecraft = "";

beforeAll(() => {
  component = checkLock();
  const packed = join(root, "dist/AnvilKit");
  if (!existsSync(packed)) throw new Error("還沒有發佈版。請先執行 npm run pack。");
  base = mkdtempSync(join(tmpdir(), "anvilkit 真的元件-"));
  cpSync(packed, join(base, "程式"), { recursive: true });
  exe = join(base, "程式/anvilkit.exe");
  minecraft = join(base, "遊戲");
  mkdirSync(minecraft);
  // 只有做地圖用到 Python；元件是打包好的執行檔。
  world = join(base, "Lost Lantern.zip");
  large = join(base, "Large Lantern.zip");
  modpack = join(base, "燈塔 整合包");
  execFileSync(join(repo, ".venv/Scripts/python.exe"), ["-X", "utf8", "-c", `
import sys
from pathlib import Path
sys.path.insert(0, sys.argv[1])
from build_maps import build, zip_folder
world = build("snbt_1_21_8", Path(sys.argv[2]))
zip_folder(world, Path(sys.argv[3]))
for part in range(200):
    lines = [f'tellraw @a {{"text":"Traveler {part} reads page {line} of the old journal."}}' for line in range(100)]
    (world / f"datapacks/extras/data/extras/function/page_{part}.mcfunction").write_text("\\n".join(lines))
zip_folder(world, Path(sys.argv[4]))
from build_mods import pack
pack(Path(sys.argv[5]))
`, join(repo, "tests"), join(base, "地圖"), world, large, modpack]);
});
afterAll(async () => {
  for (let left = 40; left > 0; left--, await sleep(250)) {
    try { return rmSync(base, { recursive: true, force: true }); } catch { /* 程序還沒放開檔案 */ }
  }
});

interface Item { id: string; text: string; names: { source: string; target: string }[] }
interface Batch { stage: string; batch: string; items: Item[] }

/** 使用者的 Agent：官方的 MCP 用戶端。 */
class Agent {
  readonly #client = new Client({ name: "test-agent", version: "1.0.0" });

  static async connect(home: string, kind: "map" | "mods" = "map"): Promise<Agent> {
    const agent = new Agent();
    const env = { ...process.env, ANVILKIT_HOME: home, ANVILKIT_MINECRAFT: minecraft } as Record<string, string>;
    await agent.#client.connect(new StdioClientTransport({ command: exe, args: ["mcp", kind], env, stderr: "ignore" }));
    return agent;
  }

  tools = async () => (await this.#client.listTools()).tools.map(({ name }) => name).sort();
  /** 成功時是結果，工具拒絕時是 `{ error }`。 */
  async call(name: string, args: Record<string, unknown> = {}): Promise<any> {
    const { isError, structuredContent, content } = await this.#client.callTool({ name, arguments: args }) as any;
    return isError ? { error: content[0].text } : structuredContent;
  }
  next = (max_items = 40): Promise<Batch> => this.call("next_batch", { max_items });
  submit = ({ batch }: Batch, translations: { id: string; text: string }[]) => this.call("submit_translations", { batch, translations });
  stop = () => this.#client.close();
}

const LETTERS = "天地玄黃宇宙洪荒日月盈昃辰宿列張寒來暑往秋收冬藏閏餘成歲律呂調陽雲騰致雨露結為霜金生麗水玉出崑岡";
const KEEP = /(\\?<\/?\d+\/?>|%(?:\d+\$)?(?:\.\d+)?[A-Za-z%]|§.|\$\(\w+\)|@[praesn]\b)/;
/** 照規則翻譯：每個英文單字換成固定的兩個中文字，代碼與標記不動，譯名照用。 */
function translate({ text, names }: Pick<Item, "text" | "names">): string {
  const byLength = [...names].sort((a, b) => b.source.length - a.source.length);
  const named = byLength.reduce((so, { source, target }) => so.replaceAll(new RegExp(`(?<![A-Za-z])${source.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}(?![A-Za-z])`, "g"), target), text);
  return named.split(KEEP).map((part, i) => (i % 2 ? part : part.replace(/[A-Za-z\u00c0-\u024f'’]+/g, (word) => {
    const [a, b] = createHash("sha256").update(word.toLowerCase()).digest();
    return LETTERS[a % LETTERS.length] + LETTERS[b % LETTERS.length];
  }))).join("");
}
const answers = ({ items }: Batch) => items.map((item) => ({ id: item.id, text: translate(item) }));

/** 資料夾裡每個檔案的 SHA-256。 */
function tree(folder: string): Record<string, string> {
  const files = readdirSync(folder, { recursive: true, withFileTypes: true }).filter((entry) => entry.isFile());
  return Object.fromEntries(files.map(({ parentPath, name }) => join(parentPath, name)).sort()
    .map((path) => [relative(folder, path), createHash("sha256").update(readFileSync(path)).digest("hex")]));
}
function unzip(zip: string): string {
  const folder = `${zip}.d`;
  mkdirSync(folder);
  execFileSync(TAR, ["-xf", zip, "-C", folder]);
  return folder;
}

interface Watched { longest: number; steps: string[]; seconds: number }
/** 每 50 毫秒看一次：畫面最久停住多久，彈窗顯示過哪些步驟、最後說做了幾秒。 */
const watch = (app: Browser) => app.page.eval(`(() => {
  const seen = window.watched = { longest: 0, steps: [], seconds: 0 };
  let last = performance.now();
  clearInterval(window.watching);
  window.watching = setInterval(() => {
    const now = performance.now();
    seen.longest = Math.max(seen.longest, Math.round(now - last));
    last = now;
    const bar = document.querySelector("dialog progress");
    const line = bar && (bar.closest("dialog").querySelectorAll(".t")[1]?.textContent ?? "");
    const step = line && line.replace(/（已經.*/, "") + " " + Math.floor(bar.value) + "%";
    seen.seconds = Number(/已經 (\\d+) 秒/.exec(line)?.[1] ?? seen.seconds);
    if (step && step !== seen.steps.at(-1)) seen.steps.push(step);
  }, 50);
})()`);
const watched = (app: Browser) => app.page.eval<Watched>("window.watched");
/** 超過就感覺得到停住。 */
const FROZEN_MS = 500;

/** 主程式啟動的那一個元件；`mcp map` 啟動的不算。 */
function child(app: Browser): number {
  const script = `(Get-CimInstance Win32_Process -Filter "ParentProcessId=${app.pid} AND Name='anvill10n-component.exe'").ProcessId`;
  const pids = execFileSync("powershell.exe", ["-NoProfile", "-Command", script], { encoding: "utf8" }).split(/\s+/).filter(Boolean).map(Number);
  expect(pids).toHaveLength(1);
  return pids[0];
}

/** 閒置 30 秒後，主程式、WebView2、元件各用多少記憶體（MB）。「私人」是私人工作集，也就是工作管理員顯示的數字，和 accept 的 T0 相同。 */
async function idleMemory(app: Browser, what: string): Promise<void> {
  await sleep(30_000);
  const script = `$all = Get-CimInstance Win32_Process; $ids = @(${app.pid}); for ($i = 0; $i -lt $ids.Count; $i++) { $all | Where-Object ParentProcessId -eq $ids[$i] | ForEach-Object { $ids += $_.ProcessId } }; Get-CimInstance Win32_PerfRawData_PerfProc_Process | Where-Object { $ids -contains $_.IDProcess } | ForEach-Object { "$($_.Name -replace '#.*')|$($_.WorkingSetPrivate)|$($_.WorkingSet)" }`;
  const lines = execFileSync("powershell.exe", ["-NoProfile", "-Command", script], { encoding: "utf8" }).trim().split(/\r?\n/).map((line) => line.split("|"));
  const sum = (name: string) => {
    const mine = lines.filter(([process]) => process === name);
    const total = (column: number) => Math.round(mine.reduce((all, line) => all + Number(line[column]), 0) / 1e5) / 10;
    return { count: mine.length, own: total(1), set: total(2) };
  };
  const [main, webview, component] = ["anvilkit", "msedgewebview2", "anvill10n-component"].map(sum);
  const say = (name: string, { count, own, set }: typeof main) => `${name} ${count} 個程序 私人 ${own} MB／工作集 ${set} MB`;
  console.log(`${what}閒置記憶體：${say("主程式", main)}；${say("WebView2", webview)}；${say("元件", component)}`);
  expect([main.count, component.count]).toEqual([1, 1]);
  expect(main.set).toBeLessThan(60);
  expect(webview.own).toBeLessThan(150);
}

/** 關閉視窗，回傳元件多久之後結束。 */
async function closing(app: Browser, component: number): Promise<number> {
  expect(alive(component)).toBe(true);
  const from = performance.now();
  await app.close();
  while (alive(component)) {
    expect(performance.now() - from).toBeLessThan(10_000);
    await sleep(20);
  }
  return Math.round(performance.now() - from);
}

const NAME = "Rusty Sword";
const MINE = "生鏽的劍";

describe("發佈版與真的元件", () => {
  let app: Browser;
  let screen: Screen;
  let agent: Agent;
  let home = "";
  const open = async () => {
    app = await openApp(exe, { ANVILKIT_HOME: home, ANVILKIT_MINECRAFT: minecraft }, home);
    screen = await Screen.open(app);
  };
  const tool = (name: string, args: object = {}) => invoke(app.page, "component_call", { kind: "map", tool: name, args });
  /** 用搜尋欄只留下這一筆，再開始編輯。 */
  const edit = async (source: string, text: string) => {
    await search(source);
    await screen.edit(source);
    await app.page.type(text);
    await app.page.key("Enter");
  };
  const search = async (query: string) => {
    await app.page.eval(`(() => { const box = document.querySelector("#panel-map input"); box.value = ${JSON.stringify(query)}; box.dispatchEvent(new Event("input", { bubbles: true })); })()`);
    await sleep(100);
  };
  const find = async (query: string) => (await tool("list_texts", { query })).items as any[];
  const exportTo = async (name: string): Promise<string> => {
    const out = join(base, name);
    screen.picks = [out];
    await screen.click("匯出地圖");
    await screen.shows("已匯出", 60_000);
    await screen.click("關閉");
    expect(screen.asked.at(-1)).toMatchObject({ kind: "save", name: expect.stringMatching(/-中文\.zip$/) });
    return unzip(out);
  };
  const build = async () => {
    await screen.click("建立中文地圖");
    await screen.click("建立");
    await screen.shows("建立中文地圖：完成", 60_000);
  };

  beforeAll(async () => {
    Screen.shots = "real";
    home = join(base, "home");
    // 發佈版不理會測試用的覆寫。
    const other = join(base, "別的.json");
    writeFileSync(other, JSON.stringify({ name: "anvill10n", version: "9.9.9", protocol: 1, url: "http://127.0.0.1:9/a.zip", sha256: "", size: 1 }));
    process.env.ANVILKIT_LOCK = other;
    await open();
    delete process.env.ANVILKIT_LOCK;
  });
  afterAll(async () => {
    await agent?.stop();
    await app?.stop();
  });

  test("還沒安裝：說明要下載什麼、不能下載時怎麼辦；測試用的覆寫沒有作用", async () => {
    await screen.shows("安裝地圖翻譯");
    await screen.shows("要下載 25 MB");
    await screen.shows(component.url.slice(0, component.url.lastIndexOf("/")).replace("/download/", "/tag/"));
    await screen.shows(component.url.slice(component.url.lastIndexOf("/") + 1));
    expect(await invoke(app.page, "component_status", {})).toMatchObject({ state: "missing", version: component.version, size: component.size, sources: ["download", "zip"] });
    await screen.shot("install");
    agent = await Agent.connect(home);
    expect((await agent.call("next_batch")).error).toContain("請先在工具包裡安裝地圖翻譯");
  });

  test("從本機壓縮檔安裝：不是發佈的那一個就拒絕，正確的才裝；元件啟動時有說明", async () => {
    const half = join(base, "下載一半.zip");
    writeFileSync(half, readFileSync(component.zip).subarray(0, 1_000_000));
    screen.picks = [half];
    await screen.click("從本機壓縮檔安裝");
    await screen.shows("「下載一半.zip」和這一版需要的檔案不同");
    await screen.shot("other-file");
    expect(existsSync(join(home, "components/anvill10n"))).toBe(false);

    screen.picks = [component.zip];
    await watch(app);
    const from = performance.now();
    await screen.click("從本機壓縮檔安裝");
    await screen.shows("正在啟動地圖翻譯", 60_000);
    const installed = performance.now() - from;
    await screen.shows("匯入地圖");
    const { longest } = await watched(app);
    console.log(`從本機安裝 ${Math.round(installed)} 毫秒，接著第一次啟動元件 ${Math.round(performance.now() - from - installed)} 毫秒；畫面最久停住 ${longest} 毫秒`);
    expect(longest).toBeLessThan(FROZEN_MS);

    // Agent 不必重新連線。
    expect(await agent.call("component_info")).toEqual({ name: "anvill10n", version: component.version, protocol: 1, mode: "agent" });
    expect(await agent.tools()).toEqual(["component_info", "lookup_names", "next_batch", "progress", "submit_translations"]);
    expect((await agent.call("next_batch")).error).toContain("請先在工具包裡選一張地圖");
  });

  test("匯入", async () => {
    screen.picks = [world];
    await screen.click("選擇壓縮檔（zip）");
    await watch(app);
    await screen.click("匯入");
    const took = await screen.shows("先翻名稱", 60_000);
    const { longest, steps } = await watched(app);
    console.log(`匯入 ${Math.round(took)} 毫秒；步驟：${steps.join("、")}；畫面最久停住 ${longest} 毫秒`);
    expect(longest).toBeLessThan(FROZEN_MS);
    expect((await tool("list_workspaces")).workspaces).toMatchObject([{ name: "lost-lantern", form: "zip", selected: true }]);
    await screen.shot("table");
  });

  test("Agent 翻名稱，使用者改一個、全部確認", async () => {
    for (let batch = await agent.next(); batch.stage === "names"; batch = await agent.next()) {
      expect((await agent.submit(batch, answers(batch))).rejected).toEqual([]);
    }
    expect((await agent.next()).stage).toBe("waiting_for_person");
    await screen.shows("名稱都翻好了", 3000);
    await screen.click("看名稱");
    await edit(NAME, MINE);
    await screen.shows("已確認");
    await screen.shot("names");
    await search("");
    await screen.click("全部確認");
    await screen.shows("名稱已確認");
    await screen.click("全部");
    expect((await agent.call("lookup_names", { query: NAME })).names).toEqual([{ source: NAME, target: MINE, confirmed: true }]);
  });

  test("Agent 翻其餘文字，3 秒內出現；同時改到同一筆時兩份都顯示", async () => {
    const first = await agent.next(10);
    expect([first.stage, first.items.length]).toEqual(["text", 10]);
    const [held] = first.items.filter(({ text, names }) => !/[%\n<]/.test(text) && names.length === 0);
    await search(held.text);
    await screen.edit(held.text);
    await app.page.type("我自己翻的句子");
    const wrong = first.items.find(({ id }) => id !== held.id)!;
    const answer = await agent.submit(first, answers(first).map((one) => (one.id === wrong.id ? { ...one, text: "abc" } : one)));
    expect(answer.rejected).toMatchObject([{ id: wrong.id, left: 2 }]);
    const from = performance.now();
    // 通知可能是上一次留下的，所以看上方的筆數。
    const { counts } = await agent.call("progress");
    await screen.shows(`${counts.translated}／${counts.total}`, 3000);
    console.log(`Agent 交回後 ${Math.round(performance.now() - from)} 毫秒，畫面更新`);
    expect(await app.page.eval("document.activeElement.value")).toBe("我自己翻的句子");
    await app.page.key("Enter");
    await screen.shows("這一筆剛才也被改過");
    await screen.shows(translate(held));
    await screen.shot("conflict");
    expect((await find(held.text))[0].translation).toBe(translate(held));
    await screen.click("用我的");
    await expect.poll(async () => (await find(held.text))[0]).toMatchObject({ translation: "我自己翻的句子", by: "person", confirmed: true });

    for (let batch = await agent.next(20); batch.items.length > 0; batch = await agent.next(20)) {
      expect((await agent.submit(batch, answers(batch))).rejected).toEqual([]);
    }
    await search("");
    await screen.shows("都翻好了，可以建立中文地圖", 3000);
    await idleMemory(app, "");
  });

  test("使用者改幾筆；不合格的不存檔，指定別張地圖的寫入會被拒絕", async () => {
    await edit("You received %s coins from %s.", "你拿到金幣。");
    await screen.shows("譯文還沒有存檔");
    await screen.shot("rejected");
    await app.page.eval(`document.querySelector("dialog textarea").select()`);
    await app.page.type("你從 %2$s 拿到 %1$s 枚金幣。");
    await screen.click("存檔");
    await expect.poll(async () => (await find("You received"))[0].translation).toBe("你從 %2$s 拿到 %1$s 枚金幣。");
    await edit("Follow the smoke to the north.", "跟著煙往北走。");
    await expect.poll(async () => (await find("Follow the smoke to"))[0].translation).toBe("跟著煙往北走。");

    const [item] = await find("Follow the smoke to");
    const refused = await app.page.eval<any>(`window.__TAURI_INTERNALS__.invoke("component_call", { kind: "map", tool: "edit_text", args: ${JSON.stringify({ id: item.id, translation: "寫錯張", base_version: item.version, workspace: "other" })} }).catch((error) => error)`);
    expect(refused).toMatchObject({ kind: "tool", code: "workspace_changed", workspace: "lost-lantern" });
    expect((await find("Follow the smoke to"))[0].translation).toBe("跟著煙往北走。");
    await search("");
  });

  /** 第一次匯出的內容。 */
  let first = "";
  test("建立、檢查、匯出", async () => {
    await watch(app);
    const from = performance.now();
    await build();
    const { longest, steps } = await watched(app);
    console.log(`建立 ${Math.round(performance.now() - from)} 毫秒；步驟：${steps.join("、")}；畫面最久停住 ${longest} 毫秒`);
    expect(longest).toBeLessThan(FROZEN_MS);
    await screen.shot("built");
    await screen.click("關閉");
    await screen.click("檢查");
    await screen.shows("沒有發現錯誤", 60_000);
    // 自編地圖裡故意寫壞的那一行，程式讀不懂，所以會留下英文。
    await screen.shows("殘留英文");
    await screen.shot("checked");
    await screen.click("關閉");
    first = await exportTo("第一次.zip");
    // 材質包裡的語言檔真的換成了使用者改的那一句。
    const pack = readdirSync(first, { recursive: true, encoding: "utf8" }).find((name) => name.endsWith("resources.zip"))!;
    const names = execFileSync(TAR, ["-tf", join(first, pack)], { encoding: "utf8" });
    const lang = names.split(/\r?\n/).filter((name) => /assets\/quest\/lang\/.*\.json$/.test(name)).map((name) => execFileSync(TAR, ["-xOf", join(first, pack), name], { encoding: "utf8" }));
    expect(lang.join()).toContain("跟著煙往北走。");
  });

  test("再改、再建立，然後還原：再匯出的每個檔案都和第一次相同", async () => {
    await edit("Follow the smoke to the north.", "改壞的譯文。");
    await expect.poll(async () => (await find("Follow the smoke to"))[0].translation).toBe("改壞的譯文。");
    await search("");
    await build();
    await screen.click("關閉");
    const second = tree(await exportTo("第二次.zip"));
    expect(second).not.toEqual(tree(first));

    // 成品被別的程式占用（像遊戲開著）：譯文換好了，成品換不上去。
    const built = join(home, "workspaces/lost-lantern/built");
    const holder = await occupy(built);
    await screen.click("還原");
    await screen.shows("還原到之前的狀態");
    await app.page.eval(`[...document.querySelectorAll("dialog .kit-entry")].at(-1).click()`);
    await screen.click("還原");
    await screen.shows("還原：沒有完成", 60_000);
    await screen.shot("restore-blocked");
    await screen.click("關閉");
    await screen.shows("上次的還原還沒做完", 3000);
    expect((await find("Follow the smoke to"))[0].translation).toBe("跟著煙往北走。");

    // 重新開啟主程式後仍然提醒，按下去就做完。
    console.log(`關閉後 ${await closing(app, child(app))} 毫秒，元件結束`);
    holder.kill();
    await open();
    await screen.shows("上次的還原還沒做完");
    await screen.shot("unfinished");
    await screen.click("做完還原");
    await screen.shows("還原：完成", 60_000);
    await screen.click("關閉");
    await screen.gone("上次的還原還沒做完");

    const restored = tree(await exportTo("還原後.zip"));
    expect(Object.keys(restored).length).toBeGreaterThan(10);
    expect(restored).toEqual(tree(first));
    console.log(`還原後匯出 ${Object.keys(restored).length} 個檔案，和第一次逐檔相同`);
  });

  test("同一個檔名再匯入一次，自動換一個工作區名稱", async () => {
    await screen.click("換地圖");
    screen.picks = [world];
    await screen.click("選擇壓縮檔（zip）");
    await screen.click("匯入");
    await screen.shows("先翻名稱", 60_000);
    expect((await tool("list_workspaces")).workspaces.map(({ name }: any) => name)).toEqual(["lost-lantern", "lost-lantern-2"]);
    // Agent 跟著換，手上的舊批次不會寫進來。
    expect((await agent.call("progress")).workspace).toBe("lost-lantern-2");
  });

  test("「測試連線」：照 Agent 的方式連得上真的元件", async () => {
    expect(await invoke(app.page, "test_connection", { server: "map" })).toEqual({ ok: true, message: "連線正常，工具有正確回答。" });
  });

  test("模組翻譯：選整合包、勾選、Agent 翻完、建立資源包；地圖的專案不受影響", async () => {
    const mods = new Screen(app.page, "mods");
    const before = await tool("progress");
    const sources = tree(modpack);
    await app.page.eval(`document.querySelector("#tab-mods").click()`);
    screen.picks = [modpack];
    await mods.click("選擇 mods 或整合包資料夾");
    await mods.shows("看不出是哪個遊戲版本", 30_000);
    await app.page.eval(`document.querySelector("dialog [role=combobox]").click()`);
    await app.page.eval(`[...document.querySelectorAll(".kit-popup [role=option]")].find((o) => o.textContent === "1.21.1").click()`);
    await mods.click("讀取");
    await mods.shows("選擇要翻譯的模組", 30_000);
    await mods.click("全部");
    await mods.shows("選了 3 個模組");
    await mods.shot("mods-real-list");
    await mods.click("確定");
    await mods.shows("正在翻其他文字");
    const helper = await Agent.connect(home, "mods");
    for (let batch = await helper.next(100); batch.items.length > 0; batch = await helper.next(100)) {
      const { rejected } = await helper.submit(batch, batch.items.map(({ id, text }) => ({ id, text: translate({ text, names: [] }) })));
      expect(rejected).toEqual([]);
    }
    await helper.stop();
    await mods.shows("都翻好了，可以建立資源包", 10_000);
    const target = join(base, "模組.zip");
    screen.picks = [target];
    await mods.click("建立資源包");
    await mods.shows("資源包做好了", 30_000);
    await mods.shot("mods-real-packed");
    await mods.click("關閉");
    const made = unzip(target);
    const lang = (space: string) => JSON.parse(readFileSync(join(made, `assets/${space}/lang/zh_tw.json`), "utf8"));
    expect(readdirSync(join(made, "assets")).sort()).toEqual(["bolts", "gearbox", "lampworks"]);
    // 模組自己附的繁中不放進來。
    expect(Object.keys(lang("lampworks"))).not.toContain("item.lampworks.brass_lamp");
    expect(lang("gearbox")["gui.gearbox.speed"]).toMatch(/^[^A-Za-z]+: %d%%$/);
    expect(tree(modpack)).toEqual(sources);
    await app.page.eval(`document.querySelector("#tab-map").click()`);
    expect(await tool("progress")).toEqual(before);
  });

  test("畫面和元件的記錄檔裡都沒有沒預期的錯誤", () => {
    expect(app.page.errors).toEqual([]);
    for (const name of ["map-ui.log", "map-agent.log", "mods-ui.log", "mods-agent.log"]) expect(readFileSync(join(home, "logs", name), "utf8")).not.toMatch(/Traceback|沒有預期/);
  });
});

/** 開一個程式，把工作資料夾設在 `folder` 裡，Windows 就不讓人把它改名。 */
async function occupy(folder: string): Promise<ChildProcess> {
  const child = spawn(process.execPath, ["-e", "console.log('ok'); setInterval(() => {}, 1000)"], { cwd: folder, stdio: ["ignore", "pipe", "ignore"] });
  await new Promise((done) => child.stdout!.once("data", done));
  return child;
}

describe("下載安裝", () => {
  let server: Server;
  let address = "";
  /** `missing`：發佈頁上還沒有檔案。 */
  let mode: "missing" | "cut" | "ok" = "missing";
  const asked: string[] = [];
  let program = "";

  beforeAll(async () => {
    // 只有開發版可以把內建的網址換成本機的伺服器；其他程式碼都和發佈版相同。
    execFileSync("npm run build:ui", { cwd: root, shell: true, stdio: "ignore" });
    cargo("build", "-q", "-p", "anvilkit", "--features", "custom-protocol");
    const built = join(JSON.parse(cargo("metadata", "--format-version=1", "--no-deps")).target_directory, "debug");
    program = join(base, "開發版");
    mkdirSync(program);
    for (const name of ["anvilkit.exe", "WebView2Loader.dll"]) cpSync(join(built, name), join(program, name));

    // 和 GitHub 一樣先轉到另一個網址。每 100 毫秒送一段，看得到進度。
    server = createServer((request, response) => {
      asked.push(request.url!);
      if (mode === "missing") return response.writeHead(404).end();
      if (request.url === new URL(component.url).pathname) return response.writeHead(302, { Location: `${address}/assets/1` }).end();
      response.writeHead(200, { "Content-Length": component.size });
      const file = createReadStream(component.zip, { highWaterMark: 1 << 20 });
      let sent = 0;
      file.on("data", (part) => {
        sent += part.length;
        response.write(part);
        file.pause();
        if (mode === "cut" && sent > component.size / 3) return response.destroy();
        setTimeout(() => file.resume(), 100);
      }).on("end", () => response.end());
    });
    await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
    address = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
    process.env.ANVILKIT_LOCK = join(base, "下載.json");
    const { name, version, protocol, sha256, size, url } = component;
    writeFileSync(process.env.ANVILKIT_LOCK, JSON.stringify({ name, version, protocol, sha256, size, url: address + new URL(url).pathname }));
  });
  afterAll(() => {
    delete process.env.ANVILKIT_LOCK;
    server?.close();
  });

  test("還沒公開、中途斷線都說明原因和下一步；公開後同一顆按鈕就裝好，進度會動", async () => {
    Screen.shots = "download";
    const home = join(base, "home 下載");
    const app = await openApp(join(program, "anvilkit.exe"), { ANVILKIT_HOME: home, ANVILKIT_MINECRAFT: minecraft }, home);
    try {
      const screen = await Screen.open(app);
      await screen.click("安裝");
      await screen.shows(`發佈頁上找不到「anvill10n-component-${component.version}.zip」（伺服器回應 404）`);
      await screen.shows("可以從本機壓縮檔安裝");
      await screen.shot("not-published");
      mode = "cut";
      await screen.click("安裝");
      await screen.shows("正在下載");
      await screen.shows("下載沒有完成");
      await screen.shows("請確認網路連線後再按一次安裝");
      expect(readdirSync(join(home, "components")).filter((name) => name !== ".lock")).toEqual([]);

      mode = "ok";
      await app.page.eval(`(() => {
        const seen = window.titles = [];
        window.reading = setInterval(() => { const now = document.querySelector("#tab-map").textContent; if (now !== seen.at(-1)) seen.push(now); }, 50);
      })()`);
      await watch(app);
      const from = performance.now();
      await screen.click("安裝");
      await screen.shows("正在下載");
      await screen.shot("downloading");
      await screen.shows("匯入地圖", 60_000);
      const titles = await app.page.eval<string[]>("window.titles");
      const { longest } = await watched(app);
      console.log(`從本機伺服器下載並安裝到元件啟動 ${Math.round(performance.now() - from)} 毫秒；頁籤顯示過 ${titles.length} 種進度；畫面最久停住 ${longest} 毫秒`);
      expect(titles.filter((title) => title.startsWith("正在下載")).length).toBeGreaterThan(5);
      expect(titles.at(-1)).toBe("地圖翻譯");
      expect(longest).toBeLessThan(FROZEN_MS);
      expect(asked.at(-1)).toBe("/assets/1");

      // 裝好的內容和 zip 逐檔相同，也真的能用。
      const files = tree(join(home, "components/anvill10n", component.version));
      expect(files).toEqual(tree(unzip(cpZip("下載的元件.zip"))));
      expect(await invoke(app.page, "component_call", { kind: "map", tool: "component_info", args: {} })).toMatchObject({ version: component.version, mode: "ui" });
      expect(app.page.errors).toEqual([]);
      console.log(`關閉後 ${await closing(app, child(app))} 毫秒，元件結束`);
    } finally {
      await app.stop();
    }
  });
});

/** 解開時會放在 zip 旁邊，所以先複製一份到測試的資料夾。 */
function cpZip(name: string): string {
  const copy = join(base, name);
  cpSync(component.zip, copy);
  return copy;
}

test("大地圖：匯入、建立時一直有進度、畫面不停住；做到一半關閉，元件 10 秒內結束，也不留下半張地圖", async () => {
  const home = join(base, "home 大地圖");
  const installed = join(home, "components/anvill10n", component.version);
  mkdirSync(installed, { recursive: true });
  execFileSync(TAR, ["-xf", component.zip, "-C", installed]);
  const map = process.env.ANVILKIT_BIG_MAP ?? large;
  const open = () => openApp(exe, { ANVILKIT_HOME: home, ANVILKIT_MINECRAFT: minecraft }, home);
  let app = await open();
  let screen = await Screen.open(app);
  const tool = (name: string, args: object = {}) => invoke(app.page, "component_call", { kind: "map", tool: name, args });
  const measure = async (what: string, act: () => Promise<unknown>) => {
    await watch(app);
    const from = performance.now();
    await act();
    const took = (performance.now() - from) / 1000;
    const { longest, steps, seconds } = await watched(app);
    console.log(`大地圖${what} ${took.toFixed(1)} 秒；步驟：${steps.join("、")}；畫面說做了 ${seconds} 秒；畫面最久停住 ${longest} 毫秒`);
    expect(steps.length).toBeGreaterThan(1);
    if (took > 6) expect(Math.abs(seconds - took)).toBeLessThan(3);
    expect(longest).toBeLessThan(FROZEN_MS);
  };
  try {
    await screen.shows("匯入地圖");
    // 匯入到一半關閉。
    let running = child(app);
    const { job } = await tool("import_map", { path: map, name: "half" });
    await sleep(300);
    expect((await tool("job_status", { job })).state).toBe("running");
    console.log(`大地圖匯入到一半關閉，${await closing(app, running)} 毫秒後元件結束`);
    app = await open();
    screen = await Screen.open(app);
    await screen.shows("匯入地圖");
    expect((await tool("list_workspaces")).workspaces).toEqual([]);

    screen.picks = [map];
    await screen.click(statSync(map).isDirectory() ? "選擇世界資料夾" : "選擇壓縮檔（zip）");
    await screen.click("匯入");
    let from = 0;
    await measure("匯入", async () => { await screen.shows("先翻名稱", 170_000); from = performance.now(); });
    const total = (await tool("list_texts")).total;
    await expect.poll(() => app.page.eval(`Number(document.querySelector("#panel-map [aria-rowcount]").getAttribute("aria-rowcount")) - 1`), { timeout: 60_000 }).toBe(total);
    console.log(`大地圖的 ${total} 筆文字在匯入後 ${Math.round(performance.now() - from)} 毫秒全部讀完`);
    // 有些匯入會附提醒，先關掉。
    await app.page.eval(`document.querySelectorAll("dialog[open]").forEach((box) => box.close())`);
    const build = async () => {
      await screen.click("建立中文地圖");
      await screen.click("建立");
    };
    await build();
    await measure("建立", () => screen.shows("建立中文地圖：完成", 170_000));
    await screen.click("關閉");

    await idleMemory(app, "大地圖");

    // 建立到一半關閉：成品還是上一次的，再開就能繼續用。
    const built = join(home, "workspaces", (await tool("list_workspaces")).workspaces[0].name, "built");
    const before = tree(built);
    running = child(app);
    await build();
    await sleep(700);
    expect(await app.page.eval(`document.querySelector("dialog progress") !== null`)).toBe(true);
    console.log(`大地圖建立到一半關閉，${await closing(app, running)} 毫秒後元件結束`);
    expect(tree(built)).toEqual(before);
    app = await open();
    screen = await Screen.open(app);
    from = performance.now();
    await screen.shows("先翻名稱", 60_000);
    console.log(`重新開啟大地圖 ${Math.round(performance.now() - from)} 毫秒`);
    expect(app.page.errors).toEqual([]);
  } finally {
    await app.stop();
  }
}, 600_000);
