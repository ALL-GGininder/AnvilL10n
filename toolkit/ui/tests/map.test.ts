// 地圖翻譯畫面的行為。整條流程在 tests-pixel/map.test.ts，這裡測那邊不容易做出來的情況。
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { afterEach, beforeAll, beforeEach, expect, onTestFinished, test, vi } from "vitest";
import type { AgentState, ComponentStatus } from "../src/api";
import { tabs } from "../src/kit";
import { setupFor } from "../src/tools/shared/agent";
import { watchWindow } from "../src/tools/shared/away";
import { guardWindow } from "../src/tools/shared/unsaved";
import { map } from "../src/tools/map";
import type { Progress, TextItem, Workspace } from "../src/tools/shared/translate/component";
import shared from "./agent.json";

beforeAll(() => { Element.prototype.scrollIntoView ??= () => {}; });
guardWindow();

const item = (n: number, more: Partial<TextItem> = {}): TextItem => ({
  id: `t${n}`, where: "告示牌", text: `Sign ${n}`, translation: null, status: "pending", reason: null, version: `v${n}`, ...more,
} as TextItem);

/** 假的元件。測試改它的欄位，畫面下一秒就會看到。 */
let world: {
  status: ComponentStatus; workspaces: Workspace[]; revision: number; items: TextItem[]; stage: Progress["stage"]; person: number;
  selected: string; restoring: Progress["unfinished_restore"]; down: string | null; calls: { command: string; args: any }[]; written: [string, string][]; refused: string[]; answers: Record<string, (args: any) => unknown>;
};
const called = (name: string) => world.calls.filter(({ command }) => command === name);
const workspace = (more: Partial<Workspace> = {}): Workspace =>
  ({ name: "map-1", map_name: "海風小鎮", version: "1.21.4", stage: "text", translated: 0, total: 3, selected: true, form: "zip", problem: null, ...more });

const WRITES = ["edit_text", "add_styles", "set_status", "confirm_names", "build", "export", "restore", "export_table", "import_table"];

const tools: Record<string, (args: any) => unknown> = {
  list_workspaces: () => ({ workspaces: world.workspaces }),
  progress: () => {
    const count = (status: string) => world.items.filter((i) => i.status === status).length;
    return {
      workspace: world.selected, stage: world.stage, revision: world.revision, person: world.person, names: { total: 0, confirmed: 0 }, unfinished_restore: world.restoring, styles: "ready",
      counts: { total: world.items.length - count("hidden"), translated: count("translated"), pending: count("pending"), failed: count("failed"), skipped: 0, hidden: count("hidden") },
    };
  },
  list_texts: ({ offset, limit, filter }) => {
    const items = filter === "hidden" ? world.items.filter((i) => i.status === filter) : world.items;
    return { total: items.length, revision: world.revision, items: items.slice(offset, offset + limit) };
  },
};

beforeEach(() => {
  vi.useFakeTimers();
  localStorage.clear();
  document.body.replaceChildren();
  world = {
    status: { state: "ready", sources: ["zip", "folder"], size: 0 } as unknown as ComponentStatus, workspaces: [workspace()],
    selected: "map-1", restoring: null, revision: 1, items: [item(1), item(2), item(3)], stage: "text", person: 0, down: null, calls: [], written: [], refused: [], answers: {},
  };
  mockIPC((command, payload) => {
    const args = (payload ?? {}) as any;
    const name = command === "component_call" ? args.tool : command;
    world.calls.push({ command: name, args: command === "component_call" ? args.args : args });
    if (command === "component_status") return world.status;
    if (command === "component_call" && world.down) throw { kind: "component", message: world.down };
    const answer = world.answers[name] ?? tools[name];
    // 和元件一樣：指定的不是目前選的那張就拒絕，不寫入。
    if (args.args?.workspace !== undefined && args.args.workspace !== world.selected) {
      world.refused.push(name);
      throw { kind: "tool", message: "句子可能會改", code: "workspace_changed", workspace: world.selected };
    }
    if (WRITES.includes(name)) world.written.push([name, args.args.workspace]);
    if (!answer) throw new Error(`沒有預期的呼叫：${name}`);
    return answer(command === "component_call" ? args.args : args);
  }, { shouldMockEvents: true });
  mockWindows("main");
});
afterEach(() => {
  // 彈窗會記在模組裡，留著會影響下一個測試。
  for (const box of document.querySelectorAll("dialog")) box.close();
  clearMocks();
  // 每一次寫入都要說是哪一張地圖。
  expect(world.written.filter(([, workspace]) => !workspace)).toEqual([]);
  vi.useRealTimers();
});

const wait = (ms = 0) => vi.advanceTimersByTimeAsync(ms);
const text = () => document.body.textContent!;
const open = async () => {
  document.body.append(tabs([map, { id: "other", title: "別的", mount() {} }]));
  await wait(10);
};
const button = (label: string) =>
  [...(document.querySelector("dialog") ?? document).querySelectorAll("button")].find((b) => b.querySelector(".t")?.textContent === label)!;
const edit = (index: number, value: string, enter = true) => {
  document.querySelectorAll<HTMLElement>(".kit-list .kit-tr")[index].querySelector<HTMLElement>(".kit-cell:nth-child(3)")!
    .dispatchEvent(new PointerEvent("pointerdown", { button: 0, bubbles: true }));
  document.querySelectorAll<HTMLElement>(".kit-list .kit-tr")[index].querySelector<HTMLElement>(".kit-cell:nth-child(3)")!.click();
  const input = document.querySelector<HTMLTextAreaElement>(".kit-tr textarea")!;
  input.value = value;
  input.dispatchEvent(new Event("input", { bubbles: true }));
  if (enter) input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
};

test("沒有改變時每秒只問進度，不重讀文字；切到別的頁籤就不問", async () => {
  await open();
  await wait(3000);
  expect(called("list_texts")).toHaveLength(1);
  document.querySelector<HTMLElement>("#tab-other")!.click();
  const asked = called("progress").length;
  await wait(5000);
  expect(called("progress")).toHaveLength(asked);
  world.revision = 2;
  world.items[0] = item(1, { translation: "一號", status: "translated" });
  document.querySelector<HTMLElement>("#tab-map")!.click();
  await wait(1000);
  expect(text()).toContain("一號");
});

/** Claude 正在翻這張地圖，已經交回 `accepted` 筆。 */
const translating = (accepted: number) => {
  const running = shared.running as AgentState;
  world.answers.agent_state = () => ({ ...running, active: { ...running.active!, kind: "map", workspace: "map-1", accepted } });
};

test("Claude 在翻時切到別的頁籤：不重讀清單，切回來只讀一次", async () => {
  translating(0);
  await open();
  await wait(3000);
  const other = document.querySelector<HTMLElement>("#tab-other")!;
  other.click();
  const [asked, read] = [called("progress").length, called("list_texts").length];
  for (let n = 1; n <= 8; n++) {
    world.revision++;
    world.items[0] = item(1, { translation: `第 ${n} 版`, status: "translated", version: `n${n}` });
    translating(n);
    await wait(1500);
  }
  expect([called("progress").length, called("list_texts").length]).toEqual([asked, read]);
  document.querySelector<HTMLElement>("#tab-map")!.click();
  await wait(1100);
  expect(text()).toContain("第 8 版");
  expect(called("list_texts").length).toBe(read + 1);
  // 看得到的時候，一交回就更新。
  world.revision++;
  world.items[0] = item(1, { translation: "看得到", status: "translated", version: "n9" });
  translating(9);
  await wait(2000);
  expect(text()).toContain("看得到");
});

test("視窗縮小時不問元件，還原之後一秒內更新", async () => {
  await watchWindow();
  await open();
  await wait(2000);
  await emit("tauri://resize", { width: 0, height: 0 });
  await wait(100);
  const before = world.calls.length;
  world.revision++;
  world.items[0] = item(1, { translation: "縮小時翻的", status: "translated", version: "n1" });
  await wait(10_000);
  const during = world.calls.slice(before).map(({ command }) => command);
  expect(during).toEqual([]);
  await emit("tauri://resize", { width: 1280, height: 800 });
  await wait(1100);
  expect(text()).toContain("縮小時翻的");
});

test("一次讀 500 筆；讀到一半有人改了就重讀，不會新舊混在一起", async () => {
  world.items = Array.from({ length: 1200 }, (_, n) => item(n));
  let changed = false;
  world.answers.list_texts = (args) => {
    if (args.offset === 500 && !changed) {
      changed = true;
      world.revision = 2;
      world.items = world.items.map((i) => ({ ...i, translation: `新 ${i.id}` }));
    }
    return tools.list_texts(args);
  };
  await open();
  expect(called("list_texts").map(({ args }) => args.offset)).toEqual([0, 500, 0, 500, 1000]);
  expect(text()).toContain("新 t0");
});

test("Agent 交得比讀取還快時，也會讀完並顯示", async () => {
  world.items = Array.from({ length: 1200 }, (_, n) => item(n));
  world.answers.list_texts = (args) => { world.revision++; return tools.list_texts(args); };
  await open();
  expect(called("list_texts").map(({ args }) => args.offset)).toEqual([0, 500, 0, 500, 1000]);
  expect(document.querySelector("[aria-rowcount]")!.getAttribute("aria-rowcount")).toBe("1201");
  // 停下來之後，下一秒讀到一致的內容。
  delete world.answers.list_texts;
  await wait(1000);
  expect(called("list_texts").slice(5).map(({ args }) => args.offset)).toEqual([0, 500, 1000]);
});

test("建立之後找殘留英文要等時，進度留在畫面上；找不到清單也照樣顯示結果", async () => {
  let fail!: (error: unknown) => void;
  world.answers = { ...job(() => ({ state: "done", message: "", percent: 100, result: RESULT })), build: () => ({ job: "job-1" }), check: () => new Promise((_, no) => { fail = no; }) };
  await open();
  button("建立中文地圖").click();
  await wait(10);
  button("建立").click();
  await wait(4000);
  expect(boxText()).toContain("整理殘留英文清單（已經");
  expect(boxText()).not.toContain("建立中文地圖：完成");
  fail({ kind: "component", message: "停了" });
  await wait(10);
  expect(boxText()).toContain("建立中文地圖：完成");
});

const HIDDEN = item(9, { text: "Corvelle guards the gate", status: "hidden", reason: "含有玩家名稱，不送給 AI，保留原文" });
const translated = (n: number) => item(n, { translation: `譯文 ${n}`, status: "translated" });
/** 建立一次，停在結果的彈窗。 */
const buildOnce = async (result: object, leftovers: object[] = []) => {
  world.answers = { ...world.answers, ...job(() => ({ state: "done", message: "", percent: 100, result: { ...RESULT, ...result } })),
    build: () => ({ job: "job-1" }), check: () => ({ errors: [], warnings: [], leftovers }) };
  button("建立中文地圖").click();
  await wait(10);
  const before = boxText();
  button("建立").click();
  await wait(10);
  return before;
};
/** 彈窗裡每一則訊息的種類。 */
const kinds = () => [...document.querySelectorAll("dialog .kit-message")].map((node) => node.className.replace("kit-message kit-", ""));

test("還沒有譯文就建立：事前先說，做完也不用綠色的完成", async () => {
  await open();
  expect(await buildOnce({ written: 0, changed_files: 0 })).toContain("還沒有任何譯文");
  expect(boxText()).toContain("沒有寫入任何譯文，地圖裡的文字和原圖一樣");
  expect(boxText()).toContain("還有 3 筆沒翻好，在遊戲裡會是英文");
  expect(boxText()).not.toContain("寫入 0 筆");
  expect(kinds()).toEqual(["warning", "warning"]);
  expect(button("匯出地圖"), "不擋住").toBeTruthy();
});

test("完成畫面說還有幾筆英文；建立期間翻好的不算進去", async () => {
  world.items = [translated(1), item(2), item(3)];
  await open();
  world.answers.job_status = () => ({ state: "running", message: "", percent: 1 });
  await buildOnce({});
  expect(boxText()).toContain("寫入 1 筆");
  expect(kinds()).toEqual(["done", "warning"]);
  expect(boxText()).toContain("還有 2 筆沒翻好");
  button("關閉").click();
  world.items = [translated(1), translated(2), translated(3)];
  world.revision++;
  await wait(1100);
  expect(await buildOnce({ written: 3 })).not.toContain("沒翻好");
  expect(boxText()).not.toContain("沒翻好");
});

test("含有玩家名稱的：不說都翻好了，可以只看這幾筆、自己填", async () => {
  world.stage = "done";
  world.items = [translated(1)];
  await open();
  const filter = () => button("有玩家名稱");
  expect([filter().hidden, text().includes("都翻好了，可以建立中文地圖")]).toEqual([true, true]);
  world.items = [translated(1), HIDDEN];
  world.revision++;
  await wait(1100);
  expect([filter().hidden, filter().textContent]).toEqual([false, "有玩家名稱1"]);
  expect(text()).not.toContain("都翻好了，可以建立中文地圖");
  expect(text()).toContain("1 筆含有玩家名稱，沒有送給 AI，不自己填就會保留英文");
  button("看這幾筆").click();
  await wait(10);
  expect(called("list_texts").at(-1)!.args.filter).toBe("hidden");
  expect(document.querySelectorAll(".kit-list .kit-tr")).toHaveLength(1);
  expect(text()).toContain("Corvelle guards the gate");

  const filled = { ...HIDDEN, translation: "柯維守著大門", status: "translated" as const, reason: null, version: "v10" };
  world.answers.edit_text = () => { world.items = [translated(1), filled]; world.revision++; return { item: filled }; };
  edit(0, "柯維守著大門");
  await wait(10);
  expect(called("edit_text").at(-1)!.args).toMatchObject({ id: "t9", translation: "柯維守著大門", base_version: "v9" });
  await wait(1100);
  expect([filter().hidden, text().includes("這裡沒有文字")], "正在看的分類先留著").toEqual([false, true]);
  button("全部").click();
  await wait(10);
  expect(filter().hidden).toBe(true);
});

/** 和元件一樣：還遮著的要先同意，填過的只會遮回去。 */
const release = ({ ids, allow_names }: Record<string, unknown>) => {
  const answer = { changed: 0, hidden: 0, names: 0 };
  world.items = world.items.map((i) => {
    if (!(ids as string[]).includes(i.id)) return i;
    if (i.status === "hidden" && !allow_names) return answer.names++, i;
    answer.changed++;
    if (i.id !== "t9") return { ...i, status: "pending", translation: null };
    if (i.status === "hidden") return { ...i, status: "pending" };
    return answer.hidden++, HIDDEN;
  });
  if (answer.changed) world.revision++;
  return answer;
};
const choose = (row: number) => document.querySelectorAll<HTMLElement>(".kit-list .kit-tr")[row].querySelector<HTMLElement>(".kit-cell")!
  .dispatchEvent(new PointerEvent("pointerdown", { button: 0, bubbles: true }));

test("含有玩家名稱的交給 Agent 之前要先問；自己填過的只會遮回去", async () => {
  world.items = [{ ...HIDDEN, status: "translated", translation: "柯維守著大門" }, item(2)];
  world.answers.set_status = release;
  await open();
  button("退回重翻").click();
  await wait(10);
  expect([boxText(), document.body.textContent!.includes("已經遮回去了")]).toEqual(["", true]);
  await wait(1100);
  button("退回重翻").click();
  await wait(10);
  expect(boxText()).toContain("連同裡面的名稱");
  button("取消").click();
  expect(world.items[0].status).toBe("hidden");
  button("退回重翻").click();
  await wait(10);
  button("交給 Agent").click();
  await wait(10);
  expect(called("set_status").at(-1)!.args).toMatchObject({ ids: ["t9"], action: "release", allow_names: true });
  choose(1);
  button("退回重翻").click();
  await wait(10);
  expect(boxText(), "一般的不問").toBe("");
});

test("清單還沒重讀時再按一次退回，仍然會先問", async () => {
  world.items = [{ ...HIDDEN, status: "translated", translation: "柯維守著大門" }];
  world.answers.set_status = release;
  await open();
  world.answers.list_texts = () => new Promise(() => {});
  button("退回重翻").click();
  await wait(10);
  button("退回重翻").click();
  await wait(10);
  expect(called("set_status").map(({ args }) => args.allow_names)).toEqual([undefined, undefined]);
  expect([boxText().includes("連同裡面的名稱"), world.items[0].status]).toEqual([true, "hidden"]);
});

test("問要不要交給 Agent 時清單變了，送出的仍然是問的那一筆", async () => {
  world.items = [HIDDEN, item(8, { text: "Corvelle left", status: "hidden" })];
  world.answers.set_status = release;
  await open();
  button("退回重翻").click();
  await wait(10);
  world.items = world.items.slice(1);
  world.revision++;
  await wait(1100);
  button("交給 Agent").click();
  await wait(10);
  expect(called("set_status").at(-1)!.args).toMatchObject({ ids: ["t9"], allow_names: true });
});

test("打好字直接按建立：先存好，再說還有幾筆英文", async () => {
  world.items = [translated(1), HIDDEN];
  const filled = { ...HIDDEN, translation: "柯維守著大門", status: "translated" as const, version: "v10" };
  world.answers.edit_text = async () => { await wait(50); world.items = [translated(1), filled]; world.revision++; return { item: filled }; };
  await open();
  edit(1, "柯維守著大門");
  button("建立中文地圖").click();
  await wait(100);
  expect(boxText()).toContain("每次都從原圖重新建立");
  expect(boxText()).not.toContain("玩家名稱");
});

test("只選一部分的項目：說明沒有選的仍是英文", async () => {
  world.items = [translated(1), translated(2)];
  await open();
  world.answers = { ...world.answers, ...job(() => ({ state: "done", message: "", percent: 100, result: { ...RESULT, written: 0 } })), build: () => ({ job: "job-1" }), check: () => ({ errors: [], warnings: [], leftovers: [] }) };
  button("建立中文地圖").click();
  await wait(10);
  for (const name of ["語言檔與說明", "資料包文字"]) [...document.querySelectorAll<HTMLElement>("dialog label")].find((label) => label.textContent!.includes(name))!.click();
  button("建立").click();
  await wait(10);
  expect(called("build").at(-1)!.args.batches).toEqual([3, 4]);
  expect(boxText()).toContain("選的項目裡沒有譯文");
  expect(boxText()).toContain("沒有選的仍是英文");
});

test("還原沒做完時改成自己選、而且全選：不說只選了一部分", async () => {
  world.items = [translated(1)];
  world.restoring = { batches: [1] };
  await open();
  world.answers = { ...world.answers, ...job(() => ({ state: "done", message: "", percent: 100, result: RESULT })), build: () => ({ job: "job-1" }), check: () => ({ errors: [], warnings: [], leftovers: [] }) };
  button("建立中文地圖").click();
  await wait(10);
  [...document.querySelectorAll<HTMLElement>("dialog label")].find((label) => label.textContent!.includes("用當時選的項目"))!.click();
  button("建立").click();
  await wait(10);
  expect(called("build").at(-1)!.args.batches).toEqual([1, 2, 3, 4]);
  expect(boxText()).toContain("建立中文地圖：完成");
  expect(boxText()).not.toContain("一部分");
});

test.each([0, 100])("按下建立之後 %i 毫秒換了地圖，舊地圖的視窗不會跳出來", async (ms) => {
  await open();
  const { progress } = tools;
  world.answers.progress = (args) => new Promise((done) => setTimeout(done, 400)).then(() => progress(args));
  button("建立中文地圖").click();
  await wait(ms);
  button("換地圖").click();
  await wait(1000);
  expect(text()).toContain("已匯入的地圖");
  expect(document.querySelector("dialog")).toBeNull();
});

test("退回還沒有結果時換了地圖，不問要不要交給 Agent", async () => {
  world.items = [HIDDEN];
  world.answers.set_status = () => new Promise((done) => setTimeout(() => done({ changed: 0, hidden: 0, names: 1 }), 400));
  await open();
  button("退回重翻").click();
  await wait(100);
  expect(called("set_status")).toHaveLength(1);
  button("換地圖").click();
  await wait(1000);
  expect(text()).toContain("已匯入的地圖");
  expect(document.querySelector("dialog")).toBeNull();
});

test("問到進度之前，不顯示「有玩家名稱」", async () => {
  world.items = [HIDDEN];
  const { progress } = tools;
  world.answers.progress = (args) => new Promise((done) => setTimeout(done, 3000)).then(() => progress(args));
  await open();
  expect(button("有玩家名稱").hidden).toBe(true);
  await wait(3000);
  expect(button("有玩家名稱").hidden).toBe(false);
});

test("建立前後都說有幾筆含有玩家名稱；殘留英文不重複同一句", async () => {
  world.items = [translated(1), HIDDEN];
  await open();
  const reason = "含有玩家名稱，不送給 AI，保留原文";
  expect(await buildOnce({}, [{ file: "a.mcfunction", where: "第 2 行", text: "（含有玩家名稱，不送給 AI）", reason }])).toContain("1 筆含有玩家名稱");
  expect(boxText()).toContain("按左邊的「有玩家名稱」自己填");
  expect(boxText()).toContain(`殘留英文：a.mcfunction 第 2 行（${reason}）`);
});

test("還原之後的筆數，做完才問", async () => {
  world.items = [translated(1), translated(2)];
  world.answers = {
    ...job(() => { world.items = [translated(1), item(2)]; return { state: "done", message: "", percent: 100, result: RESULT }; }),
    list_snapshots: () => ({ snapshots: [{ id: "0003", time: "2026-12-23T10:00:00+08:00", note: "產生地圖", translated: 1 }] }), restore: () => ({ job: "job-1" }),
  };
  await open();
  button("還原").click();
  await wait(10);
  [...document.querySelectorAll<HTMLElement>("dialog button")].find((b) => b.textContent!.includes("產生地圖"))!.click();
  button("還原").click();
  await wait(10);
  expect(boxText()).toContain("還原：完成");
  expect(boxText()).toContain("還有 1 筆沒翻好");
});

test("Agent 翻不好的名稱要自己填，不叫使用者等 Agent", async () => {
  world.stage = "waiting_for_person";
  world.person = 1;
  world.answers.confirm_names = () => ({ confirmed: 2, stage: "waiting_for_person" });
  await open();
  expect(text()).toContain("有些名稱 Agent 翻不好，請自己填譯名");
  button("全部確認").click();
  await wait(10);
  expect(document.querySelector("dialog")!.textContent).toContain("請在「名稱」裡自己填譯名");
  expect(document.querySelector("dialog")!.textContent).not.toContain("等 Agent");
});

test("確認名稱後已經沒有要翻的：不叫人按不存在的「翻譯其他文字」", async () => {
  world.stage = "waiting_for_person";
  world.answers.confirm_names = () => { world.stage = "done"; world.revision++; return { confirmed: 2, stage: "done" }; };
  await open();
  button("全部確認").click();
  await wait(10);
  expect(text()).toContain("沒有其他要翻的文字了");
  expect(text()).not.toContain("翻譯其他文字");
});

test("Agent 交回時通知，自己存檔不通知", async () => {
  await open();
  world.answers.edit_text = ({ id, translation, base_version }) => {
    expect([id, base_version]).toEqual(["t1", "v1"]);
    world.items[0] = item(1, { translation, status: "translated", version: "v1b" });
    world.revision++;
    return { item: world.items[0] };
  };
  edit(0, "一號");
  await wait(1500);
  expect(text()).toContain("已翻好 1／3");
  expect(text()).not.toContain("Agent 交回譯文");

  world.items[1] = item(2, { translation: "二號", status: "translated" });
  world.items[2] = item(3, { translation: "三", status: "failed", reason: "太短" });
  world.revision++;
  await wait(1000);
  expect(document.querySelector(".kit-toasts")!.textContent).toContain("1 筆合格，1 筆不合格");
});

test("衝突後選「用我的」，又被改過時再問一次，不會直接蓋掉", async () => {
  await open();
  const bases: string[] = [];
  world.answers.edit_text = ({ translation, base_version }) => {
    bases.push(base_version);
    if (bases.length === 3) return { item: item(1, { translation, version: "v9" }) };
    return { conflict: true, mine: translation, theirs: `對方 ${bases.length}`, item: item(1, { translation: `對方 ${bases.length}`, version: `x${bases.length}` }) };
  };
  edit(0, "我的");
  await wait(10);
  expect(text()).toContain("對方 1");
  button("用我的").click();
  await wait(10);
  expect(text()).toContain("對方 2");
  button("用我的").click();
  await wait(10);
  expect(bases).toEqual(["v1", "x1", "x2"]);
  expect(document.querySelector("dialog")).toBeNull();
});

test("衝突時按 Esc 等於保留對方的，不再送出", async () => {
  await open();
  world.answers.edit_text = ({ translation }) => ({ conflict: true, mine: translation, theirs: "對方", item: item(1, { translation: "對方" }) });
  edit(0, "我的");
  await wait(10);
  document.querySelector("dialog")!.close();
  await wait(2000);
  expect(called("edit_text")).toHaveLength(1);
});

test("元件停止時留著表格並說明，按「再試一次」恢復；停止期間不一直重試", async () => {
  await open();
  world.down = "地圖翻譯中途停止了。請再試一次。";
  await wait(1000);
  expect(text()).toContain("中途停止了");
  expect(text()).toContain("Sign 1");
  const asked = called("progress").length;
  await wait(5000);
  expect(called("progress")).toHaveLength(asked);
  world.down = null;
  world.revision = 2;
  button("再試一次").click();
  await wait(1000);
  expect(text()).not.toContain("中途停止了");
});

test("存檔時元件停止，打的字還在，可以再存一次", async () => {
  await open();
  world.down = "地圖翻譯中途停止了。";
  edit(0, "辛苦打的字");
  await wait(10);
  expect(document.querySelector<HTMLTextAreaElement>("dialog textarea")!.value).toBe("辛苦打的字");
  world.down = null;
  world.answers.edit_text = ({ translation }) => ({ item: item(1, { translation }) });
  button("存檔").click();
  await wait(10);
  expect(called("edit_text").at(-1)!.args).toEqual({ id: "t1", translation: "辛苦打的字", base_version: "v1", workspace: "map-1" });
});

const editor = () => document.querySelector<HTMLTextAreaElement>(".kit-tr textarea");
const press = (target: Element, key: string) => target.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
const translations = () => [...document.querySelectorAll(".kit-list .kit-tr")].map((row) => row.lastElementChild!.textContent);
/** 讓下一次的回答等到呼叫回傳的函式。 */
const hold = (name: string) => {
  const waiting: (() => void)[] = [];
  world.answers[name] = (args) => new Promise((done, fail) => waiting.push(() => { try { done(tools[name](args)); } catch (error) { fail(error); } }));
  return () => { delete world.answers[name]; waiting.splice(0).forEach((go) => go()); };
};

test("衝突和不合格的彈窗等使用者改完手上這一筆才出現，焦點也不在按鈕或欄位上", async () => {
  await open();
  world.answers.edit_text = ({ id, translation, base_version }) => {
    if (base_version === "x1") return { item: item(1, { translation, version: "x2" }) };
    if (id === "t1") return { conflict: true, mine: translation, theirs: "對方", item: item(1, { translation: "對方", version: "x1" }) };
    throw { kind: "tool", message: "譯文沒有儲存：少了「%s」" };
  };
  edit(0, "我的");
  edit(1, "打到一半", false);
  await wait(3000);
  expect(document.querySelector("dialog")).toBeNull();
  expect(editor()!.value).toBe("打到一半");
  expect(document.querySelector(".kit-toasts")!.textContent).toContain("改完這一筆後會顯示");
  press(editor()!, "Enter");
  await wait(300);
  expect(boxText()).toContain("這一筆剛才也被改過");
  expect(document.activeElement).toBe(document.querySelector("dialog"));
  // 一次只出現一個。
  expect(document.querySelectorAll("dialog")).toHaveLength(1);
  button("用我的").click();
  await wait(300);
  expect(boxText()).toContain("少了「%s」");
  expect(document.activeElement).toBe(document.querySelector("dialog"));
  expect(document.querySelector<HTMLTextAreaElement>("dialog textarea")!.value).toBe("打到一半");
  button("放棄修改").click();
  expect(document.querySelector("dialog")).toBeNull();
});

test("還沒輪到顯示的彈窗，換地圖時裡面的譯文也留給使用者", async () => {
  await open();
  world.answers.edit_text = ({ translation }) => ({ conflict: true, mine: translation, theirs: "對方", item: item(1, { translation: "對方" }) });
  edit(0, "辛苦打的字");
  edit(1, "另一筆", false);
  await wait(500);
  switched();
  await wait(1100);
  expect([...document.querySelectorAll<HTMLTextAreaElement>("dialog textarea")].map((box) => box.value).sort()).toEqual(["另一筆", "辛苦打的字"]);
});

test("換了篩選還在讀的時候開始打字，讀完不會關掉編輯框或跳到別筆", async () => {
  await open();
  const go = hold("list_texts");
  button("待翻").click();
  await wait(10);
  edit(2, "打到一半", false);
  go();
  await wait(100);
  expect(editor()!.value).toBe("打到一半");
  expect(document.querySelector('.kit-tr[aria-selected="true"]')!.textContent).toContain("Sign 3");
  expect(called("edit_text")).toHaveLength(0);
});

test("換篩選時元件停止：再試一次會重讀，讀好之前不能整份退回", async () => {
  await open();
  world.down = "地圖翻譯中途停止了。";
  button("待你確認").click();
  await wait(10);
  const all = () => [...document.querySelectorAll("button")].find((b) => b.textContent === "全部退回重翻")!;
  expect(text()).toContain("Sign 1");
  expect(all().hidden).toBe(true);
  world.down = null;
  world.answers.list_texts = (args) => ({ total: 0, revision: 1, items: args.filter === "person" ? [] : world.items });
  button("再試一次").click();
  await wait(100);
  expect(called("list_texts").at(-1)!.args.filter).toBe("person");
  expect(text()).not.toContain("Sign 1");
});

test("換了篩選，上一個篩選就不再往下讀；還沒讀到東西時說讀取中，不說沒有文字", async () => {
  world.answers.list_texts = (args) => (args.query === "沒有這個" ? { total: 0, revision: 1, items: [] } : tools.list_texts(args));
  await open();
  const search = [...document.querySelectorAll("input")].find((input) => input.ariaLabel === "搜尋")!;
  const find = (words: string) => { search.value = words; search.dispatchEvent(new Event("input", { bubbles: true })); };
  const empty = () => document.querySelector<HTMLElement>(".kit-empty")!;
  find("沒有這個");
  await wait(10);
  expect([empty().hidden, empty().textContent]).toEqual([false, "這裡沒有文字。"]);
  world.items = Array.from({ length: 1200 }, (_, n) => item(n));
  const asked = called("list_texts").length;
  const go = hold("list_texts");
  find("甲");
  find("");
  await wait(10);
  expect([empty().hidden, empty().textContent]).toEqual([false, "讀取中…"]);
  go();
  await wait(100);
  expect(called("list_texts").slice(asked).map(({ args }) => [args.query, args.offset])).toEqual([["甲", 0], ["", 0], ["", 500], ["", 1000]]);
  expect(empty().hidden).toBe(true);
});

test("全部退回重翻：等清單更新時換了篩選，就不會退回別的篩選", async () => {
  world.answers.list_texts = (args) => tools.list_texts(args);
  await open();
  button("待你確認").click();
  await wait(10);
  world.revision++;
  const go = hold("list_texts");
  button("全部退回重翻").click();
  await wait(10);
  button("全部").click();
  go();
  await wait(100);
  expect(document.querySelector("dialog")).toBeNull();
  // 沒有換篩選時照常詢問。
  button("待你確認").click();
  await wait(10);
  button("全部退回重翻").click();
  await wait(10);
  expect(boxText()).toContain("這 3 筆會回到待翻");
});

test("清單還沒重讀完就再改同一筆：看到的是剛存的字，也不會被當成別人改過", async () => {
  await open();
  world.answers.edit_text = ({ id, translation, base_version }) => {
    const at = world.items.findIndex((i) => i.id === id);
    if (world.items[at].version !== base_version) return { conflict: true, mine: translation, theirs: world.items[at].translation, item: world.items[at] };
    world.items = world.items.map((i, n) => (n === at ? { ...i, translation, version: `v:${translation}`, status: "translated" } : i));
    world.revision++;
    return { item: world.items[at] };
  };
  const go = hold("list_texts");
  edit(0, "第一次");
  await wait(10);
  expect(translations()[0]).toBe("第一次");
  edit(0, "第二次");
  await wait(10);
  // 存檔的回答還沒回來，又改了一次。
  edit(0, "第三次");
  edit(0, "第四次");
  await wait(10);
  expect(translations()[0]).toBe("第四次");
  expect(document.querySelector("dialog")).toBeNull();
  expect(called("edit_text").map(({ args }) => args.base_version)).toEqual(["v1", "v:第一次", "v:第二次", "v:第三次"]);
  go();
  await wait(1100);
  expect(translations()[0]).toBe("第四次");
});

test("清單還在重讀時，接著按別筆的「不翻譯」也有作用", async () => {
  await open();
  world.answers.set_status = () => { world.revision++; return { changed: 1 }; };
  const go = hold("list_texts");
  for (const index of [0, 1, 2]) {
    document.querySelectorAll<HTMLElement>(".kit-list .kit-tr")[index].dispatchEvent(new PointerEvent("pointerdown", { button: 0, bubbles: true }));
    // 篩選也有一顆「不翻譯」。
    [...document.querySelectorAll("button")].filter((b) => b.textContent === "不翻譯").at(-1)!.click();
    await wait(400);
  }
  expect(called("set_status").map(({ args }) => args.ids)).toEqual([["t1"], ["t2"], ["t3"]]);
  expect(translations()[0]).toContain("正在更新清單");
  go();
  await wait(1100);
  expect(translations()[0]).not.toContain("正在更新清單");
});

test("大地圖要讀好幾次時，先顯示進度和已經讀到的；之後的更新全部讀完才換", async () => {
  world.items = Array.from({ length: 1200 }, (_, n) => item(n));
  const waiting: (() => void)[] = [];
  world.answers.list_texts = (args) => new Promise((done) => waiting.push(() => done(tools.list_texts(args))));
  // 標題也算一列。
  const count = () => Number(document.querySelector("[aria-rowcount]")!.getAttribute("aria-rowcount")) - 1;
  await open();
  expect(text()).toContain("0／1200");
  for (const shown of [500, 1000, 1200]) {
    waiting.shift()!();
    await wait(10);
    expect(count()).toBe(shown);
  }
  world.items = world.items.map((one) => ({ ...one, translation: "新的譯文" }));
  world.revision++;
  await wait(1000);
  waiting.shift()!();
  await wait(10);
  expect(text()).not.toContain("新的譯文");
  for (let left = 2; left > 0; left--) { waiting.shift()!(); await wait(10); }
  expect(text()).toContain("新的譯文");
});

test("還原換好譯文、成品卻沒換上時會提醒，重新開啟也看得到；按下去或再建立一次就做完", async () => {
  let state: "failed" | "done" = "failed";
  world.answers = {
    list_snapshots: () => ({ snapshots: [{ id: "0003", time: "2026-12-23T10:00:00+08:00", note: "產生地圖", translated: 1 }] }),
    // 還原一開始就有這個值，做完才消失。
    restore: () => { world.restoring = { batches: [1, 2] }; world.revision++; return { job: "job-1" }; },
    build: () => ({ job: "job-2" }),
    job_status: () => {
      if (state === "done") world.restoring = null;
      return { state, message: "", percent: 0, error: "舊的成品正被遊戲使用", result: RESULT };
    },
    check: () => ({ errors: [], warnings: [], leftovers: [] }),
  };
  const build = async (...boxes: string[]) => {
    button("建立中文地圖").click();
    await wait(10);
    for (const label of boxes) [...document.querySelectorAll("dialog label")].find((l) => l.textContent === label)!.querySelector("input")!.click();
    button("建立").click();
    await wait(10);
    button("關閉").click();
    return called("build").at(-1)!.args;
  };
  await open();
  expect(text()).not.toContain("還原還沒做完");
  button("還原").click();
  await wait(10);
  [...document.querySelectorAll<HTMLElement>("dialog button")].find((b) => b.textContent!.includes("產生地圖"))!.click();
  button("還原").click();
  await wait(10);
  expect(text()).toContain("舊的成品正被遊戲使用");
  button("關閉").click();
  expect(text()).toContain("上次的還原還沒做完");
  // 還沒做完：預設不指定；使用者改成自己選時，全選也要照實送出。
  expect(await build()).toEqual({ workspace: "map-1" });
  expect(await build("用當時選的項目做完還原")).toEqual({ batches: [1, 2, 3, 4], workspace: "map-1" });

  // 主程式重新開啟：提醒來自元件，不是這個畫面自己記的。
  document.body.replaceChildren();
  await open();
  expect(text()).toContain("上次的還原還沒做完");
  state = "done";
  button("做完還原").click();
  await wait(10);
  expect(called("build").at(-1)!.args).toEqual({ workspace: "map-1" });
  expect(boxText()).toContain("還原：完成");
  button("關閉").click();
  expect(text()).not.toContain("還原還沒做完");
  // 做完之後就是一般的建立。
  button("建立中文地圖").click();
  await wait(10);
  expect(text()).not.toContain("還原還沒做完");
  button("取消").click();
  expect(await build("世界存檔")).toEqual({ batches: [1, 2, 4], workspace: "map-1" });
});

test("還原正在執行時不說「沒做完」；版本沒有變也會更新提醒", async () => {
  let state: "running" | "failed" = "running";
  world.answers = {
    list_snapshots: () => ({ snapshots: [{ id: "0003", time: "2026-12-23T10:00:00+08:00", note: "產生地圖", translated: 1 }] }),
    restore: () => { world.restoring = { batches: [1] }; world.revision++; return { job: "job-1" }; },
    job_status: () => ({ state, message: "寫入譯文", percent: 15, error: "成品被占用" }),
  };
  await open();
  button("還原").click();
  await wait(10);
  [...document.querySelectorAll<HTMLElement>("dialog button")].find((b) => b.textContent!.includes("產生地圖"))!.click();
  button("還原").click();
  await wait(3000);
  expect(boxText()).toContain("寫入譯文");
  expect(text()).not.toContain("還原還沒做完");
  state = "failed";
  await wait(600);
  button("關閉").click();
  expect(text()).toContain("上次的還原還沒做完");
  // 另一個視窗把它做完：版本沒有變，提醒也要消失。
  world.restoring = null;
  await wait(1000);
  expect(text()).not.toContain("還原還沒做完");
});

test("還原用的紀錄損壞時，請使用者另選一份", async () => {
  world.restoring = { batches: null };
  world.answers.list_snapshots = () => ({ snapshots: [{ id: "0002", time: "2026-12-23T10:00:00+08:00", note: "另一份", translated: 1 }] });
  await open();
  expect(text()).toContain("那份紀錄也損壞了");
  expect(button("做完還原")).toBeUndefined();
  button("選一份還原").click();
  await wait(10);
  expect(boxText()).toContain("另一份");
});

test("工作做很久時，畫面顯示做了幾秒，頁籤也看得到進度；做完就恢復", async () => {
  let state = "running";
  world.answers = { ...job(() => ({ state, message: "抽取文字", percent: 50, result: RESULT })), build: () => ({ job: "job-1" }) };
  await open();
  button("建立中文地圖").click();
  await wait(10);
  button("建立").click();
  await wait(1500);
  expect(boxText()).toContain("抽取文字");
  expect(boxText()).not.toContain("秒");
  await wait(11_000);
  expect(boxText()).toContain("抽取文字（已經 12 秒）");
  button("在背景繼續").click();
  expect(document.querySelector("#tab-map")!.textContent).toBe("建立中文地圖 50%");
  state = "done";
  await wait(600);
  expect(document.querySelector("#tab-map")!.textContent).toBe("地圖翻譯");
});

test("存放地圖的資料夾不見了：說明原因，可以當場換一個，不叫人重新安裝", async () => {
  const gone = () => { throw { kind: "folder", message: "找不到存放地圖的資料夾：E:\\地圖。" }; };
  world.answers = { list_workspaces: gone, get_settings: () => ({ workspaces: "E:\\地圖", game_folder: null, table_font: "system" }) };
  await open();
  expect(text()).toContain("找不到存放地圖的資料夾");
  expect(text()).not.toContain("重新安裝");
  button("設定").click();
  await wait(10);
  expect(document.querySelector("dialog")!.textContent).toContain("換地圖資料夾");
  delete world.answers.list_workspaces;
  world.answers.pick_path = () => "D:\\地圖";
  world.answers.change_settings = () => ({ workspaces: "D:\\地圖" });
  button("換地圖資料夾").click();
  await wait(400);
  expect(text()).toContain("海風小鎮");
});

test("元件啟動要幾秒時說明正在啟動；很快就好時不閃", async () => {
  let ready!: () => void;
  world.answers.list_workspaces = () => new Promise((done) => { ready = () => done({ workspaces: world.workspaces }); });
  await open();
  expect(text()).not.toContain("正在啟動地圖翻譯");
  await wait(400);
  expect(text()).toContain("正在啟動地圖翻譯");
  ready();
  await wait(10);
  expect(text()).not.toContain("正在啟動地圖翻譯");
  expect(text()).toContain("海風小鎮");
});

test("第一次連接 Agent 前先說明文字會送到哪裡，看過就不再問", async () => {
  let read = false;
  world.answers = {
    get_settings: () => ({ privacy_read: read }), agent_setup: () => ({ exe: "C:\\anvilkit.exe", moved: false, prompts: { map: "翻譯地圖的提示詞", mods: "翻譯模組的提示詞" } }),
    change_settings: ({ changes }) => { read = changes.privacy_read; return {}; },
  };
  await open();
  button("連接其他 Agent").click();
  await wait(10);
  expect(text()).toContain("地圖的文字會離開這台電腦");
  expect(called("agent_setup")).toHaveLength(0);
  button("取消").click();
  button("連接其他 Agent").click();
  await wait(10);
  button("知道了，繼續").click();
  await wait(10);
  expect(button("複製設定")).toBeDefined();
  button("關閉").click();
  button("連接其他 Agent").click();
  await wait(10);
  expect(button("複製設定")).toBeDefined();
});

test("連接其他 Agent 分兩步，設定和提示詞各複製各的；提示詞跟著工具換", async () => {
  const copied: string[] = [];
  let works = true;
  vi.stubGlobal("navigator", { clipboard: { writeText: async (value: string) => { if (!works) throw new Error("不能複製（測試）"); copied.push(value); } } });
  world.answers = {
    get_settings: () => ({ privacy_read: true }), agent_copied: () => null, test_connection: () => ({ ok: true, message: "工具有正確回答。" }),
    agent_setup: () => ({ exe: "C:\\anvilkit.exe", moved: false, prompts: { map: "翻譯地圖的提示詞", mods: "翻譯模組的提示詞" } }),
  };
  await open();
  button("連接其他 Agent").click();
  await wait(10);
  expect(boxText()).toContain("1. 複製設定，在終端機執行一次");
  expect(boxText()).toContain("2. 複製提示詞，貼進 Agent 的對話");
  expect(boxText()).toContain("先關掉再開，才看得到新的工具");
  button("複製設定").click();
  await wait(10);
  button("複製提示詞").click();
  await wait(10);
  expect(copied).toEqual([setupFor("claude", "map", "C:\\anvilkit.exe").config, "翻譯地圖的提示詞"]);
  expect(boxText()).toContain("提示詞已複製");
  expect(called("agent_copied"), "只有設定裡有程式的位置").toHaveLength(1);

  const choose = async (from: string, to: string) => {
    button(from).click();
    [...document.querySelectorAll<HTMLElement>("[role=option]")].find((o) => o.textContent === to)!.click();
    await wait(10);
  };
  await choose("Agent：Claude Code", "Antigravity CLI");
  expect(boxText()).toContain("1. 複製設定，貼進設定檔");
  expect(boxText()).toContain("請選允許");
  await choose("工具：地圖翻譯", "物品產生器");
  works = false;
  button("複製提示詞").click();
  await wait(10);
  expect(boxText()).toContain("沒有複製成功。提示詞已經選取");
  expect((document.activeElement as HTMLTextAreaElement).value).toContain("anvilkit-items");
  button("測試連線").click();
  await wait(10);
  expect(boxText()).toContain("物品產生器：AnvilKit 這邊正常");
  vi.unstubAllGlobals();
});

test("下一步是翻譯時，建立中文地圖不是主要的按鈕；連接其他 Agent 一直找得到一個", async () => {
  const primary = () => button("建立中文地圖").classList.contains("kit-primary");
  const connects = () => [...document.querySelectorAll<HTMLElement>("button")].filter((b) => b.textContent === "連接其他 Agent" && !b.closest("[hidden]")).length;
  world.stage = "names";
  await open();
  expect([primary(), connects()]).toEqual([false, 1]);
  expect(text()).toContain("先翻名稱");
  world.items = [translated(1), item(2), item(3)];
  world.stage = "waiting_for_person";
  world.revision++;
  await wait(1100);
  expect([primary(), connects()]).toEqual([true, 1]);
});

test("名稱清單的同名要到全部文字裡選一處，才單獨翻譯；例外可以併回", async () => {
  const name = (n: number, more: Partial<TextItem> = {}) => item(n, { kind: "name", text: "Old Key", separate: false, ...more });
  world.items = [name(1), name(2), item(3)];
  world.answers = {
    list_names: () => ({ total: 1, items: [{ id: "t1", source: "Old Key", target: null, confirmed: false, places: 2, separate: false, version: "v1" }] }),
    list_texts: ({ query }) => { const items = world.items.filter((i) => i.text.includes(query)); return { total: items.length, revision: world.revision, items }; },
    set_status: ({ ids, action }) => { world.items = world.items.map((i) => (ids.includes(i.id) ? { ...i, separate: action === "separate" } : i)); world.revision++; return { changed: 1 }; },
  };
  await open();
  button("名稱").click();
  await wait(10);
  button("單獨翻譯").click();
  await wait(10);
  expect(called("set_status")).toHaveLength(0);
  expect(called("list_texts").at(-1)!.args).toMatchObject({ query: "Old Key", filter: "all" });
  button("單獨翻譯").click();
  await wait(10);
  expect(called("set_status").at(-1)!.args).toMatchObject({ action: "separate" });
  expect(text()).toContain("同名但單獨翻譯");
  button("併回同名").click();
  await wait(10);
  expect(called("set_status").at(-1)!.args).toMatchObject({ action: "join" });
  // 一般文字沒有這顆按鈕。
  world.answers.list_texts = () => ({ total: 1, revision: world.revision, items: [world.items[2]] });
  world.revision++;
  await wait(1000);
  expect(button("單獨翻譯").hidden).toBe(true);
});

test("換篩選或搜尋後，選取的那一筆還在就留著，不在就回到第一筆", async () => {
  const chosen = () => document.querySelector("[role=row][aria-selected=true]")?.children[1].textContent;
  world.items = Array.from({ length: 40 }, (_, i) => item(i + 1, i >= 6 ? { status: "failed" } : {}));
  world.answers.list_texts = ({ query, filter }) => {
    const items = world.items.filter((i) => i.text.includes(query) && (filter === "all" || i.status === filter));
    return { total: items.length, revision: world.revision, items };
  };
  await open();
  document.querySelectorAll(".kit-list .kit-tr")[8].dispatchEvent(new PointerEvent("pointerdown", { button: 0, bubbles: true }));
  expect(chosen()).toBe("Sign 9");
  button("不合格").click();
  await wait(10);
  expect(chosen()).toBe("Sign 9");
  // 選取的不在這裡：不能停在同一個位置的別一筆上。
  button("待翻").click();
  await wait(10);
  expect(chosen()).toBe("Sign 1");
  const search = [...document.querySelectorAll("input")].find((i) => i.ariaLabel === "搜尋")!;
  search.value = "Sign 1";
  search.dispatchEvent(new Event("input", { bubbles: true }));
  await wait(10);
  expect(chosen()).toBe("Sign 1");
});

test("檢查要做好幾秒：按鈕看得出正在做，連按只做一次", async () => {
  let answer!: (value: unknown) => void;
  world.answers.check = () => new Promise((done) => { answer = done; });
  await open();
  const check = button("檢查");
  for (let i = 0; i < 3; i++) check.click();
  await wait(4000);
  expect([check.textContent, called("check").length]).toEqual(["檢查中…", 1]);
  answer({ errors: [], warnings: [], leftovers: [] });
  await wait(10);
  expect([check.textContent, document.querySelectorAll("dialog").length]).toEqual(["檢查", 1]);
});

test("可以下載時顯示大小；安裝中頁籤顯示進度，裝好就進入", async () => {
  world.status = { state: "missing", sources: ["download", "zip"], size: 38_000_000, file: "anvill10n-component-1.0.0.zip", page: "https://example.invalid/tag/v1.0.0" } as unknown as ComponentStatus;
  let done!: () => void;
  world.answers.component_install = () => new Promise<void>((resolve) => { done = resolve; });
  await open();
  expect(text()).toContain("要下載 37 MB");
  expect(text()).toContain("從 https://example.invalid/tag/v1.0.0 下載「anvill10n-component-1.0.0.zip」");
  expect(button("從本機壓縮檔安裝")).toBeDefined();
  button("安裝").click();
  world.status = { ...world.status, state: "installing", message: "正在下載", percent: 40 } as unknown as ComponentStatus;
  await wait(700);
  expect(document.querySelector("#tab-map")!.textContent).toBe("正在下載 40%");
  expect(called("component_install")[0].args).toEqual({ path: null });
  world.status = { ...world.status, state: "ready" } as unknown as ComponentStatus;
  done();
  await wait(10);
  expect(document.querySelector("#tab-map")!.textContent).toBe("地圖翻譯");
  expect(text()).toContain("海風小鎮");
});

test("裝過前一版時說是更新，並說明地圖和譯文都會留著", async () => {
  world.status = { state: "missing", version: "1.0.2", previous: "1.0.1", size: 26_055_846, file: "", page: "", sources: ["download", "zip"] };
  await open();
  expect(text()).toContain("更新地圖翻譯");
  expect(text()).toContain("目前裝的是 1.0.1");
  expect(text()).toContain("譯文都會留著");
  expect([button("更新"), button("從本機壓縮檔更新"), button("安裝")].map(Boolean)).toEqual([true, true, false]);
});

test("匯入的是資料夾就匯出資料夾，是 zip 就匯出 zip", async () => {
  for (const [form, name] of [["folder", "海風小鎮-中文"], ["zip", "海風小鎮-中文.zip"]] as const) {
    document.body.replaceChildren();
    world.workspaces = [workspace({ form })];
    world.answers.pick_path = () => null;
    await open();
    button("匯出地圖").click();
    await wait(10);
    expect(called("pick_path").at(-1)!.args.options.name).toBe(name);
  }
  expect(called("export")).toHaveLength(0);
});

test("在另存新檔的視窗選了已有的 zip，就取代它；資料夾不取代", async () => {
  world.answers.export = () => ({ job: "job-1" });
  world.answers.job_status = () => ({ state: "done", message: "完成", percent: 100, result: { path: "D:\\成品", files: 1, not_built: 0 } });
  for (const [form, args] of [["zip", { path: "D:\\成品", replace: true }], ["folder", { path: "D:\\成品" }]] as const) {
    document.body.replaceChildren();
    world.workspaces = [workspace({ form })];
    world.answers.pick_path = () => "D:\\成品";
    await open();
    button("匯出地圖").click();
    await wait(1000);
    expect(called("export").at(-1)!.args).toEqual({ ...args, workspace: "map-1" });
    expect(text()).toContain("已匯出");
  }
});

test("紀錄損壞的地圖不會自動打開；列在清單裡，說明原因，可以還原", async () => {
  const problem = "「翻譯進度」損壞了。請還原之前的紀錄。";
  world.workspaces = [workspace({ problem, translated: 0, total: 0 })];
  world.answers = {
    select_workspace: ({ name }) => ({ workspace: name }),
    list_snapshots: () => ({ snapshots: [{ id: "s1", time: "2026-01-02T03:04:05", note: "建立中文地圖", translated: 2 }] }),
    restore: () => { world.workspaces = [workspace()]; return { job: "job-1" }; },
    job_status: () => ({ state: "done", message: "完成", percent: 100, result: RESULT }),
  };
  await open();
  expect(called("progress")).toHaveLength(0);
  expect(text()).toContain(problem);
  expect(button("返回")).toBeUndefined();
  button("海風小鎮").click();
  await wait(10);
  expect(boxText()).toContain(problem);
  button("建立中文地圖").click();
  await wait(10);
  button("還原").click();
  await wait(1000);
  expect(called("restore").map(({ args }) => args)).toEqual([{ id: "s1", workspace: "map-1" }]);
  expect(called("progress").length).toBeGreaterThan(0);
  expect(document.querySelectorAll(".kit-list .kit-tr").length).toBeGreaterThan(0);
});

test("紀錄損壞又沒有可以還原的紀錄時，直接說明", async () => {
  world.workspaces = [workspace({ problem: "原文清單損壞了。" })];
  world.answers = { select_workspace: () => ({}), list_snapshots: () => ({ snapshots: [] }) };
  await open();
  button("海風小鎮").click();
  await wait(10);
  expect(boxText()).toContain("原文清單損壞了。");
  expect(boxText()).toContain("沒有可以還原的紀錄");
});

test("各家 Agent 的設定指向主程式，路徑裡的反斜線與中文不會寫錯", () => {
  const exe = "D:\\工具 箱\\new\\anvilkit.exe";
  expect(setupFor("claude", "map", exe).config).toBe(`claude mcp add --scope user anvilkit-map -- "${exe}" mcp map`);
  expect(JSON.parse(setupFor("desktop", "items", exe).config)).toEqual({ mcpServers: { "anvilkit-items": { command: exe, args: ["mcp", "items"] } } });
  const antigravity = JSON.parse(setupFor("antigravity", "map", exe).config).mcpServers["anvilkit-map"];
  // 只列出這些工具的寫法，漏了的 Agent 就不能用。
  expect(setupFor("codex", "items", exe).config).toContain('"build_villager","build_spawner"');
  expect(antigravity).toMatchObject({ command: exe, enabledTools: expect.arrayContaining(["next_batch", "submit_translations"]) });
  // TOML 的雙引號字串會處理反斜線，所以要跳脫，\n、\t 這種開頭的資料夾名稱才不會變掉；單引號不必處理。
  expect(setupFor("codex", "map", exe).config).toContain('command = "D:\\\\工具 箱\\\\new\\\\anvilkit.exe"');
  expect(setupFor("codex", "map", "D:\\Bob's\\anvilkit.exe").config).toContain(`command = "D:\\\\Bob's\\\\anvilkit.exe"`);
});

// ---------- 換地圖與背景工作 ----------

const job = (answer: () => object) => ({ job_status: answer, check: () => ({ errors: [], warnings: [], leftovers: [] }) });
const RESULT = { written: 1, kept_english: [], changed_files: 1, seconds: 1, report: { errors: [], warnings: [] } };
const other = () => workspace({ name: "map-2", map_name: "沉船要塞" });
const switched = () => {
  world.selected = "map-2";
  world.workspaces = [workspace({ selected: false }), other()];
};
const boxText = () => document.querySelector("dialog")?.textContent ?? "";

test("另一個視窗換地圖後，開著的彈窗關掉，不寫進別張地圖，打的字留給使用者複製", async () => {
  await open();
  world.answers.edit_text = () => { throw { kind: "tool", message: "譯文沒有儲存：少了「%s」" }; };
  edit(0, "辛苦打的字");
  await wait(10);
  expect(boxText()).toContain("少了「%s」");
  switched();
  await wait(1100);
  expect(called("edit_text")).toHaveLength(1);
  expect(boxText()).toContain("回到「海風小鎮」後再貼上");
  expect(document.querySelector<HTMLTextAreaElement>("dialog textarea")).toMatchObject({ value: "辛苦打的字", readOnly: true });
  button("關閉").click();
  expect(document.querySelector("dialog")).toBeNull();
  expect(text()).toContain("沉船要塞");
});

test("元件一時說沒有選地圖而重新載入時，沒存檔的字也留給使用者", async () => {
  await open();
  world.answers.edit_text = () => { throw { kind: "tool", message: "譯文沒有儲存：少了「%s」" }; };
  const refuse = async () => {
    world.answers.progress = () => { delete world.answers.progress; throw { kind: "tool", message: "請先在工具包裡選一張地圖" }; };
    await wait(1100);
    expect(boxText()).toContain("這一筆還沒有存檔");
    expect(text()).toContain("海風小鎮");
  };
  // 開著的彈窗。
  edit(0, "辛苦打的字");
  await wait(10);
  expect(boxText()).toContain("少了「%s」");
  await refuse();
  expect(document.querySelector<HTMLTextAreaElement>("dialog textarea")!.value).toBe("辛苦打的字");
  button("關閉").click();
  // 表格裡正在打的字。
  edit(0, "還在打的字", false);
  await refuse();
  expect(document.querySelector<HTMLTextAreaElement>("dialog textarea")!.value).toBe("還在打的字");
});

test("剛換地圖、畫面還沒跟上時按下去，也不會改到別張地圖", async () => {
  await open();
  world.answers.edit_text = ({ translation }) => ({ conflict: true, mine: translation, theirs: "對方", item: item(1, { translation: "對方", version: "x" }) });
  edit(0, "我的");
  await wait(10);
  switched();
  button("用我的").click();
  await wait(10);
  expect(world.refused).toEqual(["edit_text"]);
  expect(boxText()).toContain("還沒有存檔");
  button("關閉").click();

  // 會改變資料的按鈕都一樣。
  await wait(1100);
  world.selected = "map-1";
  world.workspaces = [workspace(), { ...other(), selected: false }];
  button("退回重翻").click();
  await wait(10);
  expect(boxText()).toContain("沒有對「沉船要塞」做任何改變");
  expect(world.refused).toEqual(["edit_text", "set_status"]);
  expect(world.written.map(([name]) => name)).toEqual(["edit_text"]);
});

test("在背景建立時換了地圖：做完只通知是哪一張，不提供匯出", async () => {
  let done = false;
  world.answers = {
    ...job(() => (done ? { state: "done", message: "", percent: 100, result: RESULT } : { state: "running", message: "寫入譯文", percent: 60 })),
    build: () => ({ job: "job-1" }), select_workspace: () => { switched(); return { workspace: "map-2" }; },
  };
  await open();
  button("建立中文地圖").click();
  await wait(10);
  button("建立").click();
  await wait(10);
  button("在背景繼續").click();
  world.workspaces = [workspace(), { ...other(), selected: false }];
  button("換地圖").click();
  await wait(10);
  [...document.querySelectorAll<HTMLElement>(".kit-entry")].find((b) => b.textContent!.includes("沉船要塞"))!.click();
  await wait(10);
  done = true;
  await wait(600);
  expect(document.querySelector("dialog")).toBeNull();
  expect(document.querySelector(".kit-toasts")!.textContent).toContain("「海風小鎮」已經做好");
  expect(called("check")).toHaveLength(0);
});

test("工作做到一半元件停止：說明沒有完成、舊的沒變、再做一次；工作中不能換地圖資料夾", async () => {
  let lost = false;
  world.answers = {
    ...job(() => {
      if (lost) throw { kind: "tool", message: "沒有這個工作：job-1；元件重新啟動後，先前的工作不會保留" };
      return { state: "running", message: "寫入譯文", percent: 60 };
    }),
    build: () => ({ job: "job-1" }), pick_path: () => "D:\\別處", change_settings: () => ({ workspaces: "D:\\別處" }),
    get_settings: () => ({ workspaces: "D:\\地圖", game_folder: null, table_font: "system", scale: 2 }),
  };
  await open();
  button("建立中文地圖").click();
  await wait(10);
  button("建立").click();
  await wait(10);
  button("在背景繼續").click();
  button("設定").click();
  await wait(10);
  button("換地圖資料夾").click();
  await wait(10);
  expect(boxText()).toContain("「建立中文地圖」還在進行");
  expect(called("change_settings")).toHaveLength(0);
  button("關閉").click();

  lost = true;
  await wait(600);
  expect(boxText()).toContain("這次沒有完成。原來的中文地圖沒有改變。請再做一次「建立中文地圖」");
  expect(boxText()).not.toContain("job-1");
  button("關閉").click();
  button("設定").click();
  await wait(10);
  button("換地圖資料夾").click();
  await wait(10);
  expect(called("change_settings").map(({ args }) => args.changes)).toEqual([{ workspaces: "D:\\別處" }]);
});

test("檔名相同的第二張地圖自動換一個工作區名稱", async () => {
  world.workspaces = [];
  const taken = ["sea-town", "sea-town-2"];
  let name = "";
  world.answers = {
    pick_path: () => "D:\\下載\\Sea Town.zip",
    import_map: (args) => { name = args.name ?? "sea-town"; return { job: "job-1" }; },
    job_status: () => (taken.includes(name) ? { state: "failed", message: "", percent: 0, error: "句子可能會改", code: "workspace_exists", workspace: name }
      : { state: "done", message: "", percent: 100, result: { workspace: name, map_name: "海風小鎮", version: "1.21.4", total: 3, warnings: [] } }),
    select_workspace: (args) => { world.selected = args.name; world.workspaces = [workspace({ name: args.name })]; return { workspace: args.name }; },
  };
  await open();
  button("選擇壓縮檔（zip）").click();
  await wait(10);
  button("匯入").click();
  await wait(50);
  expect(called("import_map").map(({ args }) => args.name)).toEqual([undefined, "sea-town-2", "sea-town-3"]);
  expect(called("select_workspace").at(-1)!.args).toEqual({ name: "sea-town-3" });
  expect(document.querySelector("dialog")).toBeNull();
});

test.each([["ready", "海風小鎮"], ["missing", "下載沒有完成"]])("安裝中重新整理畫面，裝完後（%s）會接下去", async (state, expected) => {
  world.status = { state: "installing", message: "正在下載", percent: 40, sources: ["download"], size: 1 } as unknown as ComponentStatus;
  await open();
  expect(text()).toContain("正在下載");
  expect(button("安裝").disabled).toBe(true);
  world.status = { ...world.status, state, message: state === "ready" ? null : "下載沒有完成" } as unknown as ComponentStatus;
  await wait(400);
  expect(text()).toContain(expected);
  expect(document.querySelector("#tab-map")!.textContent).toBe("地圖翻譯");
  if (state === "missing") expect(button("安裝").disabled).toBe(false);
});

// ---------- 簡體字、表格、檔名 ----------

test("因為簡體字被退回時，確認用字正確就能保留", async () => {
  await open();
  world.answers.edit_text = ({ keep_simplified, translation }) => {
    if (!keep_simplified) throw { kind: "tool", message: "譯文沒有儲存：含有簡體字：后（確定沒有寫錯時，可以選擇保留）" };
    return { item: item(1, { translation }) };
  };
  edit(0, "皇后");
  await wait(10);
  button("用字沒錯，照樣存檔").click();
  await wait(10);
  expect(called("edit_text").at(-1)!.args).toEqual({ id: "t1", translation: "皇后", base_version: "v1", keep_simplified: true, workspace: "map-1" });
  expect(document.querySelector("dialog")).toBeNull();

  // 其他原因不能略過。
  world.answers.edit_text = () => { throw { kind: "tool", message: "譯文沒有儲存：譯文沒有中文；不需要翻譯時請回傳 SKIP" }; };
  edit(1, "abc");
  await wait(10);
  expect(button("用字沒錯，照樣存檔")).toBeUndefined();
  expect(boxText()).toContain("不需要翻譯時請按「不翻譯」");
  expect(boxText()).not.toContain("SKIP");
});

// ---------- 有好幾種樣式的名稱 ----------

const MARKED = "<1>Harbor</1> Bell";
const box = () => document.querySelector("dialog");
const field = () => document.querySelector<HTMLTextAreaElement>("dialog textarea")!;
const type = (value: string) => {
  field().value = value;
  field().dispatchEvent(new Event("input", { bubbles: true }));
};
const reject = (message: string) => () => { throw { kind: "tool", message: `譯文沒有儲存：${message}` }; };
/** 存檔會停住，直到呼叫 `answer` 或 `refuse`。 */
const slowly = () => {
  const saving = { answer: (_: unknown) => {}, refuse: (_: unknown) => {} };
  world.answers.edit_text = () => new Promise((resolve, reject) => { saving.answer = resolve; saving.refuse = reject; });
  return saving;
};

test("存檔被退回時彈窗留著，只換掉原因；每次都依新的原因決定能不能略過", async () => {
  world.items[0] = item(1, { text: MARKED });
  await open();
  world.answers.edit_text = reject("缺少標記 <1>");
  edit(0, "鐘");
  await wait(10);
  const first = box();
  expect(boxText()).toContain("缺少標記 <1>");
  expect(button("用字沒錯，照樣存檔")).toBeUndefined();

  type("<1>后</1>鐘");
  world.answers.edit_text = reject("含有簡體字：后（確定沒有寫錯時，可以選擇保留）");
  button("存檔").click();
  await wait(10);
  expect([box() === first, document.querySelectorAll("dialog").length, field().value]).toEqual([true, 1, "<1>后</1>鐘"]);
  expect(boxText()).toContain("含有簡體字");
  expect(boxText()).not.toContain("缺少標記");
  expect(button("用字沒錯，照樣存檔")).toBeDefined();

  world.answers.edit_text = reject("缺少標記 <1>");
  button("存檔").click();
  await wait(10);
  expect(button("用字沒錯，照樣存檔")).toBeUndefined();

  world.answers.edit_text = ({ translation }) => ({ item: item(1, { text: MARKED, translation }) });
  button("存檔").click();
  await wait(10);
  expect(box()).toBeNull();
});

test("存檔中按鈕停用、不能改字；失敗後恢復", async () => {
  await open();
  world.answers.edit_text = reject("少了「%s」");
  edit(0, "一號");
  await wait(10);
  const states = () => [button("存檔").disabled, button("放棄修改").disabled, field().readOnly];
  const saving = slowly();
  expect(states()).toEqual([false, false, false]);
  button("存檔").click();
  await wait(10);
  expect(states()).toEqual([true, true, true]);
  saving.refuse({ kind: "tool", message: "譯文沒有儲存：還是少了" });
  await wait(10);
  expect([boxText().includes("還是少了"), states()]).toEqual([true, [false, false, false]]);
});

test("存檔中按 Esc：存好了就算了，失敗時重新開啟，打的字還在", async () => {
  await open();
  world.answers.edit_text = reject("少了「%s」");
  edit(0, "一號");
  await wait(10);
  type("辛苦打的字");
  const saving = slowly();
  button("存檔").click();
  await wait(10);
  box()!.close();
  expect(box()).toBeNull();
  saving.refuse({ kind: "tool", message: "譯文沒有儲存：還是少了" });
  await wait(10);
  expect([boxText().includes("還是少了"), field().value]).toEqual([true, "辛苦打的字"]);

  const again = slowly();
  button("存檔").click();
  await wait(10);
  box()!.close();
  again.answer({ item: item(1, { translation: "辛苦打的字" }) });
  await wait(10);
  expect(box()).toBeNull();
});

test("存檔中換了地圖：只說一次還沒有存檔", async () => {
  await open();
  world.answers.edit_text = reject("少了「%s」");
  edit(0, "辛苦打的字");
  await wait(10);
  const saving = slowly();
  button("存檔").click();
  await wait(10);
  switched();
  await wait(1100);
  expect(box()).toBeNull();
  saving.refuse({ kind: "tool", message: "句子可能會改", code: "workspace_changed", workspace: "map-2" });
  await wait(10);
  expect(document.querySelectorAll("dialog")).toHaveLength(1);
  expect([boxText().includes("回到「海風小鎮」後再貼上"), field().value]).toEqual([true, "辛苦打的字"]);
});

test("帶入原文之後離開這張地圖或按 Esc，兩份字都還在", async () => {
  world.items[0] = item(1, { text: MARKED });
  await open();
  world.answers.edit_text = reject("缺少標記 <1>");
  edit(0, "辛苦打的字");
  await wait(10);
  button("帶入原文").click();
  const saving = slowly();
  button("存檔").click();
  await wait(10);
  box()!.close();
  saving.refuse({ kind: "tool", message: "譯文沒有儲存：還是少了" });
  await wait(10);
  expect([boxText().includes("還是少了"), field().value]).toEqual([true, MARKED]);
  button("換回我打的字").click();
  expect(field().value).toBe("辛苦打的字");

  const fields = () => [...document.querySelectorAll<HTMLTextAreaElement>("dialog textarea")].map(({ value }) => value);
  button("帶入原文").click();
  type("改到一半的原文");
  // 存檔送出之後才換地圖，和直接換地圖，結果相同。
  const again = slowly();
  button("存檔").click();
  await wait(10);
  switched();
  again.refuse({ kind: "tool", message: "句子可能會改", code: "workspace_changed", workspace: "map-2" });
  await wait(10);
  expect(fields()).toEqual(["辛苦打的字", "改到一半的原文"]);
});

test("帶入原文之後另一個視窗換了地圖：留給使用者複製的是自己打的字", async () => {
  world.items[0] = item(1, { text: MARKED });
  await open();
  world.answers.edit_text = reject("缺少標記 <1>");
  edit(0, "辛苦打的字");
  await wait(10);
  button("帶入原文").click();
  switched();
  await wait(1100);
  expect([...document.querySelectorAll<HTMLTextAreaElement>("dialog textarea")].map(({ value }) => value)).toEqual(["辛苦打的字"]);
});

test("帶入原文之後直接存檔，送出的是原文；沒有標記的不必帶入", async () => {
  world.items[0] = item(1, { text: MARKED });
  await open();
  world.answers.edit_text = reject("缺少標記 <1>");
  edit(0, "鐘");
  await wait(10);
  button("帶入原文").click();
  expect(field().value).toBe(MARKED);
  button("換回我打的字").click();
  expect(field().value).toBe("鐘");
  button("帶入原文").click();
  expect(field().value).toBe(MARKED);
  button("存檔").click();
  await wait(10);
  expect(called("edit_text").at(-1)!.args.translation).toBe(MARKED);
  button("放棄修改").click();
  edit(1, "二號");
  await wait(10);
  expect(button("帶入原文")).toBeUndefined();
});

const bell = (more: object = {}) => ({
  id: "t1", source: "Harbor Bell", target: "港灣之鐘", markup: MARKED, marked: "<1>港灣</1>之鐘", confirmed: false, places: 2, separate: false, version: "v1",
  text_spans: [{ text: "Harbor", color: "gold" }, { text: " Bell" }], translation_spans: [{ text: "港灣", color: "gold" }, { text: "之鐘" }], ...more,
});
const cells = () => [...document.querySelectorAll(".kit-list .kit-tr")][0].querySelectorAll<HTMLElement>(".kit-cell");
const colorsOf = (cell: HTMLElement) => [...cell.querySelectorAll<HTMLElement>(".kit-styled > .t")].map((part) => [part.textContent, part.style.getPropertyValue("--c")]);

test("名稱清單直接顯示顏色；編輯時看得到標記，放棄後恢復顏色", async () => {
  world.answers.list_names = () => ({ total: 1, items: [bell()] });
  await open();
  button("名稱").click();
  await wait(10);
  const colored = () => [colorsOf(cells()[1]), colorsOf(cells()[2])];
  const expected = [[["Harbor", "#FFAA00"], [" Bell", ""]], [["港灣", "#FFAA00"], ["之鐘", ""]]];
  expect(colored()).toEqual(expected);

  cells()[2].dispatchEvent(new PointerEvent("pointerdown", { button: 0, bubbles: true }));
  cells()[2].click();
  const input = document.querySelector<HTMLTextAreaElement>(".kit-tr textarea")!;
  expect([cells()[1].textContent, input.value]).toEqual([MARKED, "<1>港灣</1>之鐘"]);
  input.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
  expect(colored()).toEqual(expected);

  // 沒有標記的名稱照舊。
  world.answers.list_names = () => ({ total: 1, items: [bell({ markup: null, marked: null, text_spans: null, translation_spans: null })] });
  world.revision++;
  await wait(1100);
  expect([cells()[1].textContent, cells()[2].textContent]).toEqual(["Harbor Bell", "港灣之鐘等你確認"]);
});

test("沒有存進去，或存檔後和原來相同時，表格換回實際的譯文", async () => {
  await open();
  const shown = () => cells()[2].textContent;
  const before = shown();
  world.answers.edit_text = reject("缺少標記 <1>");
  edit(0, "被退回的字");
  await wait(10);
  button("放棄修改").click();
  expect(shown()).toBe(before);
  world.answers.edit_text = () => ({ item: item(1) }); // 頭尾的空白去掉後相同，版本不變
  edit(0, "多打了空白 ");
  await wait(10);
  expect(shown()).toBe(before);
});

test("存檔中先顯示剛打的字，不是上一份譯文的顏色；存好就換成新的顏色，不等清單重讀", async () => {
  world.answers.list_names = () => ({ total: 1, items: [bell()] });
  await open();
  button("名稱").click();
  await wait(10);
  const saving = slowly();
  edit(0, "<1>海</1>鐘");
  await wait(10);
  expect(cells()[2].textContent).toContain("<1>海</1>鐘");
  hold("list_names");
  saving.answer({ item: item(1, { id: bell().id, translation: "<1>海</1>鐘", translation_spans: [{ text: "海", color: "gold" }, { text: "鐘" }] }) });
  await wait(10);
  expect(colorsOf(cells()[2])).toEqual([["海", "#FFAA00"], ["鐘", ""]]);
});

test("彈窗正在存檔時關閉視窗：等到結果；又被退回就先不關", async () => {
  const closes: boolean[] = [];
  world.answers.answer_close = ({ close }) => { closes.push(close); };
  await open();
  world.answers.edit_text = reject("少了「%s」");
  edit(0, "辛苦打的字");
  await wait(10);
  const saving = slowly();
  button("存檔").click();
  await wait(10);
  dispatchEvent(new Event("appclosing"));
  await wait(100);
  expect(closes).toEqual([false]);
  saving.refuse({ kind: "tool", message: "譯文沒有儲存：還是少了" });
  await wait(10);
  expect(closes).toEqual([false]);
  expect(text()).toContain("還有譯文沒有存檔");
  expect([...document.querySelectorAll("textarea")].map(({ value }) => value)).toContain("辛苦打的字");
});

test("彈窗正在存檔時關閉視窗：存好就直接關，不說還有沒存檔的", async () => {
  // 瀏覽器在下一個畫格才送出 `close` 事件。
  const close = vi.spyOn(HTMLDialogElement.prototype, "close").mockImplementation(function (this: HTMLDialogElement) {
    this.removeAttribute("open");
    setTimeout(() => this.dispatchEvent(new Event("close")), 16);
  });
  onTestFinished(() => close.mockRestore());
  const closes: boolean[] = [];
  world.answers.answer_close = ({ close }) => { closes.push(close); };
  await open();
  world.answers.edit_text = reject("少了「%s」");
  edit(0, "一號");
  await wait(10);
  const saving = slowly();
  button("存檔").click();
  await wait(10);
  dispatchEvent(new Event("appclosing"));
  await wait(100);
  saving.answer({ item: item(1, { translation: "一號" }) });
  await wait(100);
  expect(closes).toEqual([false, true]);
});

test("地圖裡的顏色名稱看不懂時，當成沒有顏色", async () => {
  world.answers.list_names = () => ({ total: 1, items: [bell({ text_spans: [{ text: "Harbor", color: "constructor" }, { text: " Bell", color: "#12zz34" }] })] });
  await open();
  button("名稱").click();
  await wait(10);
  expect(colorsOf(cells()[1])).toEqual([["Harbor", ""], [" Bell", ""]]);
});

test("樣式自動分配時說明；單獨翻譯用沒有標記的原文搜尋", async () => {
  world.answers.list_names = () => ({ total: 1, items: [bell()] });
  world.answers.edit_text = () => ({ item: item(1), restyled: true });
  await open();
  button("名稱").click();
  await wait(10);
  edit(0, "海港鐘");
  await wait(10);
  expect(text()).toContain("樣式已自動分配");
  button("單獨翻譯").click();
  await wait(10);
  expect(called("list_texts").at(-1)!.args.query).toBe("Harbor Bell");
});

test("舊的地圖可以補上顏色，完成後不用重開就看得到；失敗時說明原因，還能再按", async () => {
  let styles = "missing";
  world.items[0] = item(1, { text: MARKED });
  world.answers.progress = (args) => ({ ...(tools.progress(args) as object), styles });
  world.answers.list_texts = (args) => {
    const answer = tools.list_texts(args) as any;
    return styles === "missing" ? answer : { ...answer, items: answer.items.map((i: any) => (i.id === "t1" ? { ...i, text_spans: bell().text_spans } : i)) };
  };
  world.answers.add_styles = () => ({ job: "job-1" });
  world.answers.job_status = () => ({ state: "failed", message: "", percent: 0, error: "原始地圖少了檔案" });
  await open();
  expect(text()).toContain("還沒有顏色資料");
  expect(colorsOf(cells()[1])).toEqual([]);
  button("補上顏色").click();
  await wait(10);
  expect(boxText()).toContain("原始地圖少了檔案");
  button("關閉").click();
  await wait(1100);

  world.answers.job_status = () => { styles = "ready"; return { state: "done", message: "", percent: 100, result: { styles: 1 } }; };
  button("補上顏色").click();
  await wait(50);
  expect(text()).not.toContain("還沒有顏色資料");
  expect(colorsOf(cells()[1])).toEqual([["Harbor", "#FFAA00"], [" Bell", ""]]);
  expect(world.written.filter(([name]) => name === "add_styles")).toHaveLength(2);
});

test.each([
  ["done", "「海風小鎮」的譯文沒有改變"],
  ["failed", "「海風小鎮」沒有補上顏色"],
])("補上顏色時換了地圖：通知寫出是哪一張（%s）", async (state, expected) => {
  let now = "running";
  world.answers.progress = (args) => ({ ...(tools.progress(args) as object), styles: "missing" });
  world.answers.add_styles = () => ({ job: "job-1" });
  world.answers.job_status = () => ({ state: now, message: "", percent: 0, result: { styles: 1 }, error: "原始地圖少了檔案" });
  await open();
  button("補上顏色").click();
  await wait(10);
  switched();
  await wait(1100);
  now = state;
  await wait(1100);
  expect(document.body.textContent).toContain(expected);
});

test("匯入很大的表格：一秒還沒好就說正在讀取；很快好的不說", async () => {
  world.answers.pick_path = () => "D:\\表格.xlsx";
  let took = 3000;
  world.answers.import_table = () => new Promise((done) => setTimeout(() => done({ changes: [{ id: "t1", before: null, after: "一號" }], skipped: [], notices: [{ id: "t1", reason: "看一下" }] }), took));
  await open();
  await wait(500);
  button("匯入表格").click();
  await wait(1100);
  expect(text()).toContain("正在讀取表格");
  await wait(2500);
  expect(document.querySelector("dialog")!.textContent).toContain("「一號」：看一下");
  expect(text()).not.toContain("正在讀取表格");
  button("套用").click();
  await wait(1100);
  expect(text()).toContain("正在套用表格");
  await wait(2500);
  expect(text()).toContain("改了 1 筆");
  expect(text()).not.toContain("正在套用表格");
  took = 300;
  button("匯入表格").click();
  await wait(700);
  expect(document.querySelector("dialog")).not.toBeNull();
  expect(text()).not.toContain("正在讀取表格");
});

test("匯入表格的預覽列出要留意的地方；簡體字確認後才一起套用", async () => {
  await open();
  world.answers.pick_path = () => "D:\\表格.xlsx";
  world.answers.import_table = ({ apply, keep_simplified: keep = [] }) => ({
    changes: [{ id: "t1", before: "一", after: "壹" }, ...(keep.includes("t2") ? [{ id: "t2", before: null, after: "皇后" }] : [])],
    skipped: [...(keep.includes("t2") ? [] : [{ sheet: "其他", row: 3, id: "t2", reason: "含有簡體字：后（確定沒有寫錯時，可以選擇保留）" }]),
      { sheet: "其他", row: 9, id: null, reason: "沒有編號，不知道是哪一段文字" }],
    notices: [{ id: "t1", reason: "匯出之後，這一筆在別處改過（一），會換成表格裡的譯文" }], applied: apply,
  });
  button("匯入表格").click();
  await wait(10);
  expect(boxText()).toContain("Sign 1：一 → 壹");
  expect(boxText()).toContain("「壹」：匯出之後，這一筆在別處改過");
  expect(boxText()).toContain("「其他」第 3 列：含有簡體字");
  button("保留 1 筆簡體字").click();
  await wait(10);
  expect(boxText()).toContain("會改變 2 筆");
  // 還沒翻過的只有原文。
  expect(boxText()).toContain("Sign 2 → 皇后");
  expect(button("保留 1 筆簡體字")).toBeUndefined();
  button("套用").click();
  await wait(10);
  expect(called("import_table").map(({ args }) => [args.apply, args.keep_simplified])).toEqual([[false, undefined], [false, ["t2"]], [true, ["t2"]]]);
});

test("地圖名稱有檔名不能用的字元時，預設檔名仍然可以存", async () => {
  world.workspaces = [workspace({ map_name: '誰在"家"？: 第1/2章?' })];
  world.answers.pick_path = () => null;
  await open();
  button("匯出地圖").click();
  await wait(10);
  button("匯出表格").click();
  await wait(10);
  expect(called("pick_path").map(({ args }) => args.options.name)).toEqual(["誰在_家_？_ 第1_2章_-中文.zip", "誰在_家_？_ 第1_2章_.xlsx"]);
});

test("地圖名稱的顏色代碼不顯示，也不會寫進預設檔名", async () => {
  world.workspaces = [workspace({ map_name: "§6§l海風§r小鎮§" })];
  world.answers.pick_path = () => null;
  await open();
  expect(text()).toContain("海風小鎮");
  expect(text()).not.toContain("§");
  button("匯出地圖").click();
  await wait(10);
  expect(called("pick_path").at(-1)!.args.options.name).toBe("海風小鎮-中文.zip");
});

test("只有顏色不同的地圖，清單裡仍然分得出來；整個名稱都是代碼時照原樣顯示", async () => {
  world.workspaces = [["map-1", "§6沉船要塞"], ["map-2", "§c沉船要塞"], ["map-3", "§6§l"]].map(([name, map_name]) => workspace({ name, map_name, selected: false }));
  await open();
  const entries = [...document.querySelectorAll("#panel-map button")].map((b) => b.textContent!).filter((label) => label.includes("已翻好"));
  expect(entries).toHaveLength(3);
  expect(entries[0]).toMatch(/^沉船要塞.*．map-1$/);
  expect(entries[1]).toMatch(/^沉船要塞.*．map-2$/);
  expect(entries[2]).toContain("§6§l");
});

test("匯入完成的通知也不顯示顏色代碼", async () => {
  world.workspaces = [];
  world.answers = {
    pick_path: () => "D:\\下載\\Sea Town.zip",
    import_map: () => ({ job: "job-1" }),
    job_status: () => ({ state: "done", message: "", percent: 100, result: { workspace: "sea-town", map_name: "§6海風小鎮", version: "1.21.4", total: 3, warnings: [] } }),
    select_workspace: (args) => { world.selected = args.name; world.workspaces = [workspace({ name: args.name })]; return { workspace: args.name }; },
  };
  await open();
  button("選擇壓縮檔（zip）").click();
  await wait(10);
  button("匯入").click();
  await wait(50);
  expect(text()).toContain("海風小鎮，共 3 筆文字");
  expect(text()).not.toContain("§");
});

test("Claude 正在翻時換地圖要先問；取消就繼續，確定才停止並離開", async () => {
  world.answers = {
    agent_check: () => ({ claude: true, install_page: "", billing: "subscription", problem: null, prompt: "" }),
    agent_state: () => ({ active: { kind: "map", workspace: "map-1", task: "text", accepted: 2, retrying: false }, last: null, terminal: null }),
    agent_stop: () => null,
  };
  await open();
  expect(text()).toContain("Claude 正在翻其他文字，已交回 2 筆");
  button("換地圖").click();
  expect(document.querySelector("dialog")!.textContent).toContain("停止翻譯，換地圖？");
  button("取消").click();
  expect(called("agent_stop")).toHaveLength(0);
  button("換地圖").click();
  button("停止並換地圖").click();
  await wait(10);
  expect(called("agent_stop")).toHaveLength(1);
  expect(text()).toContain("已匯入的地圖");
});
