// 模組翻譯整條流程：真正的主程式視窗＋假元件的 `--kind mods`＋`anvilkit.exe mcp mods` 的 Agent，並和地圖翻譯同時使用。
//
// 只有 Windows 的選擇視窗和剪貼簿由測試代答。真的元件在 `real.test.ts`。
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { afterAll, beforeAll, describe, expect, test } from "vitest";
import { type Browser, openApp } from "./browser";
import { Agent, STYLES, exe, files, minecraft, pack, themeOf, useHost, useStyle } from "./host";
import { Screen, alive, invoke, sleep } from "./screen";

useHost();

const TERMS: Record<string, string> = { Lamp: "燈", Gear: "齒輪" };
const TEXTS: Record<string, string> = {
  "Copper Lamp": "銅燈", "Silver Lamp": "銀燈", "Uses %s oil per minute": "每分鐘使用 %s 油", "Copper Gear": "銅齒輪",
  "Turn the crank to start": "轉動曲柄啟動", "Mossy Path": "苔蘚小徑", "Tide Pool": "潮池", "Mind the waves": "小心海浪",
};
const answers = ({ items }: any) => items.map(({ id, text }: { id: string; text: string }) => ({ id, text: TERMS[text] ?? TEXTS[text] }));

describe.each(STYLES)("從選模組到資源包，%s 風格（%s）", (theme) => {
  useStyle(theme, "模組");
  let app: Browser;
  let agent: Agent;
  let screen: Screen;
  let home = "";
  let folder = "";

  beforeAll(async () => {
    home = join(files, "home");
    folder = join(files, "燈塔包");
    mkdirSync(folder);
    app = await openApp(exe, { ANVILKIT_HOME: home, ANVILKIT_MINECRAFT: minecraft }, home);
    screen = await Screen.open(app, "mods");
  });
  afterAll(async () => {
    await agent?.stop();
    await app?.stop();
  });
  const say = (label: string) => `[...document.querySelectorAll("dialog .mods-row")].find((row) => row.textContent.startsWith(${JSON.stringify(label)}))`;
  /** 換分頁。剛顯示時清單會回到原來的位置，等它停下來才能用滑鼠點。 */
  const show = async (tab: "map" | "mods") => {
    await app.page.eval(`document.querySelector("#tab-${tab}").click()`);
    await app.page.settle();
    await sleep(200);
  };
  /** 用滑鼠點勾選框，和使用者一樣。 */
  const tick = async (label: string) => {
    const at = await app.page.eval<{ x: number; y: number }>(`(() => {
      const row = ${say(label)};
      row.scrollIntoView({ block: "center" });
      const { left, top, height } = row.querySelector(".kit-check").getBoundingClientRect();
      return { x: left + 4, y: top + height / 2 };
    })()`);
    await app.page.mouse("mousePressed", at.x, at.y);
    await app.page.mouse("mouseReleased", at.x, at.y);
  };

  test("和地圖翻譯共用一個元件：在這裡裝好，兩邊都能用", async () => {
    await screen.shows("安裝模組翻譯");
    expect(await themeOf(app.page)).toBe(theme);
    await screen.shot("mods-install");
    screen.picks = [pack("元件.zip", "1.0.0", "job_ms=300", "outdated=true", 'styles="ready"')];
    await screen.click("從本機壓縮檔安裝");
    await screen.shows("選擇 mods 或整合包資料夾");
    await screen.shot("mods-choose");
    agent = await new Agent(home, exe, "mods").start();
    expect(await agent.call("component_info")).toMatchObject({ mode: "agent", protocol: 1 });
  });

  test("選資料夾、自己選版本、讀取之後勾選模組", async () => {
    screen.picks = [folder];
    await screen.click("選擇 mods 或整合包資料夾");
    await screen.shows("看不出是哪個遊戲版本");
    await screen.shot("mods-import");
    await app.page.eval(`document.querySelector("dialog [role=combobox]").click()`);
    await app.page.eval(`[...document.querySelectorAll(".kit-popup [role=option]")].find((o) => o.textContent === "1.21.1").click()`);
    await screen.click("讀取");
    await screen.shows("選擇要翻譯的模組");
    await screen.shows("還沒有選模組");
    await tick("Gearbox");
    await screen.shows("選了 1 個模組，還要翻 2 筆");
    await screen.click("全部");
    await screen.shows("選了 3 個模組，還要翻 6 筆，AI 大約要 3 批");
    await screen.shot("mods-list");
    await tick("Mossy Paths");
    await screen.shows("選了 2 個模組，還要翻 5 筆");
    await screen.click("確定");
    await screen.shows("先翻常用詞（還差 2 個確認）");
    await screen.shot("mods-terms");
  });

  test("常用詞：Agent 翻好、人確認之後才發其他文字；沒勾選的不會送出", async () => {
    const terms = await agent.call("next_batch");
    expect(terms.items.map(({ text }: any) => text).sort()).toEqual(["Gear", "Lamp"]);
    await agent.call("submit_translations", { batch: terms.batch, translations: answers(terms) });
    await screen.shows("常用詞都翻好了", 3000);
    expect((await agent.call("next_batch")).items).toEqual([]);
    await screen.click("全部確認");
    await screen.shows("正在翻其他文字，還有 5 筆");
    const batch = await agent.call("next_batch");
    expect(batch.items).toHaveLength(5);
    expect(JSON.stringify(batch.items)).not.toContain("Mossy");
    await screen.edit("Turn the crank to start");
    await app.page.type("轉動把手就會啟動");
    // 正在打字時 Agent 交回，打好的字還在。
    await agent.call("submit_translations", { batch: batch.batch, translations: answers(batch) });
    await screen.shows("每分鐘使用 %s 油", 3000);
    expect(await app.page.eval(`document.activeElement.value`)).toBe("轉動把手就會啟動");
    await app.page.key("Escape");
    await screen.shows("都翻好了，可以建立資源包");
  });

  test("只看一個模組的文字", async () => {
    await screen.click("選擇模組");
    await screen.shows("已翻好 2");
    await app.page.eval(`${say("Gearbox")}.querySelector("button").click()`);
    await screen.shows("只看「Gearbox」的文字");
    await expect.poll(async () => Object.keys(await screen.rows()).sort()).toEqual(["Copper Gear", "Turn the crank to start"]);
    await screen.shot("mods-only");
    await screen.click("看全部");
    await expect.poll(async () => Object.keys(await screen.rows()).length).toBe(7);
  });

  test("建立資源包：只有翻好的，說明怎麼放進遊戲", async () => {
    const target = join(files, "繁中.zip");
    screen.picks = [target];
    await screen.click("建立資源包");
    await screen.shows("2 個模組，5 筆譯文");
    expect(screen.asked.at(-1).name).toBe("燈塔包-繁中.zip");
    await screen.shot("mods-packed");
    await screen.click("關閉");
    expect(readFileSync(target).includes("assets/gear/lang/zh_tw.json")).toBe(true);
    expect(readFileSync(target).includes("assets/moss/")).toBe(false);
  });

  test("模組有變動：提醒，重新讀取之後新模組不會自動勾選，也沒有東西送給 Agent", async () => {
    await screen.shows("模組有變動");
    await screen.shot("mods-outdated");
    await screen.click("重新讀取");
    await screen.shows("模組增加、更新或移除之後再讀一次");
    await screen.shot("mods-reload");
    await app.page.eval(`[...document.querySelectorAll("dialog .kit-actions button")].at(-1).click()`);
    await screen.shows("2 筆是新的");
    await screen.shot("mods-reloaded");
    await screen.click("關閉");
    await screen.gone("模組有變動");
    expect((await agent.call("next_batch")).items).toEqual([]);
    await screen.click("選擇模組");
    await screen.click("缺最多的 20 個");
    await screen.shows("還要翻 3 筆");
    await screen.click("確定");
    await screen.shows("還有 3 筆");
    expect((await agent.call("next_batch")).items.map(({ text }: any) => text).sort()).toEqual(["Mind the waves", "Mossy Path", "Tide Pool"]);
  });

  test("只用鍵盤也能勾選模組", async () => {
    await app.page.eval(`[...document.querySelectorAll("button")].find((b) => b.textContent === "選擇模組" && b.offsetParent !== null).focus()`);
    await app.page.key("Enter");
    await screen.shows("選了 4 個模組");
    const focused = () => app.page.eval<string>(`document.activeElement.closest(".mods-row")?.textContent ?? document.activeElement.textContent`);
    // 從搜尋框一路按 Tab，走得到清單裡的勾選框，也走得到「確定」。
    const seen: string[] = [];
    for (let i = 0; i < 25 && seen.at(-1) !== "確定"; i++) {
      await app.page.key("Tab");
      seen.push(await focused());
      if (seen.at(-1)!.startsWith("Tide Pools") && await app.page.eval(`document.activeElement.type === "checkbox" && document.activeElement.checked`)) await app.page.key(" ");
    }
    expect(seen.at(-1)).toBe("確定");
    await screen.shows("選了 3 個模組");
    await app.page.key("Enter");
    await screen.shows("還有 1 筆");
  });

  test("最小的視窗（960×540）2 倍、4 倍都按得到每顆按鈕，彈窗不會超出畫面", async () => {
    const zoom = await app.page.eval<number>("devicePixelRatio");
    await app.page.send("Emulation.setDeviceMetricsOverride", { width: Math.ceil(960 / zoom), height: Math.ceil(540 / zoom), deviceScaleFactor: 0, mobile: false });
    const outside = () => app.page.eval<string[]>(`[...(document.querySelector("dialog") ?? document.querySelector("#app")).querySelectorAll("button, input")]
      .filter((b) => b.offsetParent !== null && !b.disabled).map((b) => b.type === "checkbox" ? b.nextElementSibling : b).filter((b) => {
        b.scrollIntoView({ block: "nearest" });
        const { left, top, right, bottom } = b.getBoundingClientRect();
        return left < 0 || top < 0 || right > innerWidth || bottom > innerHeight || !b.contains(document.elementFromPoint((left + right) / 2, (top + bottom) / 2));
      }).map((b) => b.textContent || b.className)`);
    for (const scale of [2, 4]) {
      await invoke(app.page, "change_settings", { changes: { scale } });
      await app.page.eval(`document.querySelector(".kit-top > button").click()`);
      await screen.shows("介面大小");
      await app.page.eval(`document.querySelector("dialog").close()`);
      await app.page.settle();
      await screen.wait("通知消失", `document.querySelectorAll(".kit-toast").length === 0`);
      expect(await outside(), `${scale} 倍`).toEqual([]);
      await screen.shot(`mods-small-${scale}`);
      await screen.click("選擇模組");
      await screen.shows("選了 3 個模組");
      expect(await outside(), `${scale} 倍的清單`).toEqual([]);
      await screen.shot(`mods-small-list-${scale}`);
      await screen.click("取消");
      await screen.click("重新讀取");
      await screen.shows("改選 jar");
      expect(await outside(), `${scale} 倍的重新讀取`).toEqual([]);
      await screen.shot(`mods-small-reload-${scale}`);
      await screen.click("取消");
    }
    await app.page.send("Emulation.clearDeviceMetricsOverride");
    await app.page.settle();
  });

  test("地圖在匯入時，模組這邊照常編輯；兩個 Agent 各自只看得到自己的", async () => {
    const other = await new Agent(home).start();
    const zip = join(files, "海風小鎮.zip");
    writeFileSync(zip, "自編的假地圖");
    const map = new Screen(app.page, "map");
    screen.picks = [zip];
    await show("map");
    await map.click("選擇壓縮檔（zip）");
    await map.click("匯入");
    await map.click("在背景繼續");
    await show("mods");
    await screen.edit("Mossy Path");
    await app.page.type("長滿苔蘚的小徑");
    await app.page.key("Enter");
    await expect.poll(async () => (await screen.rows())["Mossy Path"]).toBe("長滿苔蘚的小徑");
    await show("map");
    await map.shows("已翻好 0／9");
    const [mine, theirs] = [await agent.call("progress"), await other.call("progress")];
    expect([mine.workspace, theirs.workspace, mine.counts.total === theirs.counts.total]).toEqual(["mods-1", expect.stringMatching(/^map-/), false]);
    expect(await invoke(app.page, "test_connection", { server: "mods" })).toMatchObject({ ok: true });
    await other.stop();
  });

  test("兩個分頁都有打到一半的字時關閉視窗：都存好；兩個元件的程序 10 秒內結束", async () => {
    const map = new Screen(app.page, "map");
    await map.edit("Mind the third step");
    await app.page.type("小心第三階");
    await show("mods");
    await screen.edit("Mossy Path");
    await app.page.type("苔蘚小路");
    const pids = await Promise.all((["map", "mods"] as const).map(async (kind) => (await invoke(app.page, "component_call", { kind, tool: "component_info", args: {} })).pid as number));
    expect(pids.map(alive)).toEqual([true, true]);
    // 和按下視窗右上角的 X 相同。
    await app.close();
    const saved = (name: string) => {
      const root = join(home, name);
      const { workspace } = JSON.parse(readFileSync(join(root, "selected.json"), "utf8"));
      return readFileSync(join(root, workspace, "state.json"), "utf8");
    };
    expect([saved("workspaces").includes("小心第三階"), saved("mods").includes("苔蘚小路")]).toEqual([true, true]);
    await expect.poll(() => pids.map(alive), { timeout: 10_000 }).toEqual([false, false]);
  });
});
