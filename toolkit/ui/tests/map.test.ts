// 地圖翻譯畫面的行為。整條流程在 tests-pixel/map.test.ts，這裡測那邊不容易做出來的情況。
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeAll, beforeEach, expect, test, vi } from "vitest";
import type { ComponentStatus } from "../src/api";
import { tabs } from "../src/kit";
import { setupFor } from "../src/tools/agent";
import { map } from "../src/tools/map";
import type { Progress, TextItem, Workspace } from "../src/tools/map/component";

beforeAll(() => { Element.prototype.scrollIntoView ??= () => {}; });

const item = (n: number, more: Partial<TextItem> = {}): TextItem => ({
  id: `t${n}`, where: "告示牌", text: `Sign ${n}`, translation: null, status: "pending", reason: null, version: `v${n}`, ...more,
} as TextItem);

/** 假的元件。測試改它的欄位，畫面下一秒就會看到。 */
let world: {
  status: ComponentStatus; workspaces: Workspace[]; revision: number; items: TextItem[]; stage: Progress["stage"]; person: number;
  selected: string; down: string | null; calls: { command: string; args: any }[]; answers: Record<string, (args: any) => unknown>;
};
const called = (name: string) => world.calls.filter(({ command }) => command === name);
const workspace = (more: Partial<Workspace> = {}): Workspace =>
  ({ name: "map-1", map_name: "海風小鎮", version: "1.21.4", stage: "text", translated: 0, total: 3, selected: true, ...more });

const tools: Record<string, (args: any) => unknown> = {
  list_workspaces: () => ({ workspaces: world.workspaces }),
  progress: () => {
    const count = (status: string) => world.items.filter((i) => i.status === status).length;
    return {
      workspace: world.selected, stage: world.stage, revision: world.revision, person: world.person, names: { total: 0, confirmed: 0 },
      counts: { total: world.items.length, translated: count("translated"), pending: count("pending"), failed: count("failed"), skipped: 0, unsupported: 0 },
    };
  },
  list_texts: ({ offset, limit }) => ({ total: world.items.length, revision: world.revision, items: world.items.slice(offset, offset + limit) }),
};

beforeEach(() => {
  vi.useFakeTimers();
  localStorage.clear();
  document.body.replaceChildren();
  world = {
    status: { state: "ready", sources: ["zip", "folder"], size: 0 } as unknown as ComponentStatus, workspaces: [workspace()],
    selected: "map-1", revision: 1, items: [item(1), item(2), item(3)], stage: "text", person: 0, down: null, calls: [], answers: {},
  };
  mockIPC((command, payload) => {
    const args = (payload ?? {}) as any;
    const name = command === "component_call" ? args.tool : command;
    world.calls.push({ command: name, args: command === "component_call" ? args.args : args });
    if (command === "component_status") return world.status;
    if (command === "component_call" && world.down) throw { kind: "component", message: world.down };
    const answer = world.answers[name] ?? tools[name];
    if (!answer) throw new Error(`沒有預期的呼叫：${name}`);
    return answer(command === "component_call" ? args.args : args);
  });
});
afterEach(() => {
  clearMocks();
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
const edit = (index: number, value: string) => {
  document.querySelectorAll<HTMLElement>(".kit-list .kit-tr")[index].querySelector<HTMLElement>(".kit-cell:nth-child(3)")!
    .dispatchEvent(new PointerEvent("pointerdown", { button: 0, bubbles: true }));
  document.querySelectorAll<HTMLElement>(".kit-list .kit-tr")[index].querySelector<HTMLElement>(".kit-cell:nth-child(3)")!.click();
  const input = document.querySelector<HTMLTextAreaElement>(".kit-tr textarea")!;
  input.value = value;
  input.dispatchEvent(new Event("input", { bubbles: true }));
  input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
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
  expect(called("edit_text").at(-1)!.args).toEqual({ id: "t1", translation: "辛苦打的字", base_version: "v1" });
});

test("還原換好譯文、成品卻沒換上時，下次建立不指定批次，把還原做完", async () => {
  let state: "failed" | "done" = "failed";
  world.answers = {
    list_snapshots: () => ({ snapshots: [{ id: "0003", time: "2026-12-23T10:00:00+08:00", note: "產生地圖", translated: 1 }] }),
    restore: () => { world.revision++; return { job: "job-1" }; },
    build: () => ({ job: "job-2" }),
    job_status: () => ({ state, message: "", percent: 0, error: "舊的成品正被遊戲使用", result: { written: 1, kept_english: [], changed_files: 1, seconds: 1, report: { errors: [], warnings: [] } } }),
    check: () => ({ errors: [], warnings: [], leftovers: [] }),
  };
  const build = async (...boxes: string[]) => {
    button("建立中文地圖").click();
    for (const label of boxes) [...document.querySelectorAll("dialog label")].find((l) => l.textContent === label)!.querySelector("input")!.click();
    button("建立").click();
    await wait(10);
    button("關閉").click();
    return called("build").at(-1)!.args;
  };
  await open();
  button("還原").click();
  await wait(10);
  [...document.querySelectorAll<HTMLElement>("dialog button")].find((b) => b.textContent!.includes("產生地圖"))!.click();
  button("還原").click();
  await wait(10);
  expect(text()).toContain("舊的成品正被遊戲使用");
  button("關閉").click();
  // 還沒做完：預設不指定；使用者改成自己選時，全選也要照實送出。
  expect(await build()).toEqual({});
  expect(await build("用當時選的項目做完還原")).toEqual({ batches: [1, 2, 3, 4] });
  state = "done";
  expect(await build()).toEqual({});
  // 做完之後就是一般的建立。
  button("建立中文地圖").click();
  expect(text()).not.toContain("還原還沒做完");
  button("取消").click();
  expect(await build("世界存檔")).toEqual({ batches: [1, 2, 4] });
});

test("第一次連接 Agent 前先說明文字會送到哪裡，看過就不再問", async () => {
  let read = false;
  world.answers = {
    get_settings: () => ({ privacy_read: read }), agent_setup: () => ({ exe: "C:\\anvilkit.exe", moved: false }),
    change_settings: ({ changes }) => { read = changes.privacy_read; return {}; },
  };
  await open();
  button("連接 Agent").click();
  await wait(10);
  expect(text()).toContain("地圖的文字會離開這台電腦");
  expect(called("agent_setup")).toHaveLength(0);
  button("取消").click();
  button("連接 Agent").click();
  await wait(10);
  button("知道了，繼續").click();
  await wait(10);
  expect(button("複製設定")).toBeDefined();
  button("關閉").click();
  button("連接 Agent").click();
  await wait(10);
  expect(button("複製設定")).toBeDefined();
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

test("可以下載時顯示大小；安裝中頁籤顯示進度，裝好就進入", async () => {
  world.status = { state: "missing", sources: ["download"], size: 38_000_000 } as unknown as ComponentStatus;
  let done!: () => void;
  world.answers.component_install = () => new Promise<void>((resolve) => { done = resolve; });
  await open();
  expect(text()).toContain("要下載 37 MB");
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

test("匯入的是資料夾就匯出資料夾，是 zip 或不知道就匯出 zip", async () => {
  for (const [form, name] of [["folder", "海風小鎮-中文"], ["zip", "海風小鎮-中文.zip"], [undefined, "海風小鎮-中文.zip"]]) {
    document.body.replaceChildren();
    world.workspaces = [workspace({ form } as Partial<Workspace>)];
    world.answers.pick_path = () => null;
    await open();
    button("匯出地圖").click();
    await wait(10);
    expect(called("pick_path").at(-1)!.args.options.name).toBe(name);
  }
  expect(called("export")).toHaveLength(0);
});

test("各家 Agent 的設定指向主程式，路徑裡的反斜線與中文不會寫錯", () => {
  const exe = "D:\\工具 箱\\new\\anvilkit.exe";
  expect(setupFor("claude", "map", exe).config).toBe(`claude mcp add --scope user anvilkit-map -- "${exe}" mcp map`);
  expect(JSON.parse(setupFor("desktop", "items", exe).config)).toEqual({ mcpServers: { "anvilkit-items": { command: exe, args: ["mcp", "items"] } } });
  const antigravity = JSON.parse(setupFor("antigravity", "map", exe).config).mcpServers["anvilkit-map"];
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
  expect(boxText()).toContain("換回「海風小鎮」後再貼上");
  expect(document.querySelector<HTMLTextAreaElement>("dialog textarea")).toMatchObject({ value: "辛苦打的字", readOnly: true });
  button("關閉").click();
  expect(document.querySelector("dialog")).toBeNull();
  expect(text()).toContain("沉船要塞");
});

test("剛換地圖、畫面還沒跟上時按下去，也不會改到別張地圖", async () => {
  await open();
  world.answers.edit_text = ({ translation }) => ({ conflict: true, mine: translation, theirs: "對方", item: item(1, { translation: "對方", version: "x" }) });
  edit(0, "我的");
  await wait(10);
  switched();
  button("用我的").click();
  await wait(10);
  expect(called("edit_text")).toHaveLength(1);
  expect(boxText()).toContain("還沒有存檔");
  button("關閉").click();

  // 會改變資料的按鈕都一樣。
  await wait(1100);
  world.selected = "map-1";
  world.workspaces = [workspace(), { ...other(), selected: false }];
  button("退回重翻").click();
  await wait(10);
  expect(boxText()).toContain("沒有對「沉船要塞」做任何改變");
  expect(called("set_status")).toHaveLength(0);
});

test("在背景建立時換了地圖：做完只通知是哪一張，不提供匯出", async () => {
  let done = false;
  world.answers = {
    ...job(() => (done ? { state: "done", message: "", percent: 100, result: RESULT } : { state: "running", message: "寫入譯文", percent: 60 })),
    build: () => ({ job: "job-1" }), select_workspace: () => { switched(); return { workspace: "map-2" }; },
  };
  await open();
  button("建立中文地圖").click();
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
    job_status: () => (taken.includes(name) ? { state: "failed", message: "", percent: 0, error: `工作區已經存在：D:\\地圖\\${name}` }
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
  expect(called("edit_text").at(-1)!.args).toEqual({ id: "t1", translation: "皇后", base_version: "v1", keep_simplified: true });
  expect(document.querySelector("dialog")).toBeNull();

  // 其他原因不能略過。
  world.answers.edit_text = () => { throw { kind: "tool", message: "譯文沒有儲存：譯文沒有中文；不需要翻譯時請回傳 SKIP" }; };
  edit(1, "abc");
  await wait(10);
  expect(button("用字沒錯，照樣存檔")).toBeUndefined();
  expect(boxText()).toContain("不需要翻譯時請按「不翻譯」");
  expect(boxText()).not.toContain("SKIP");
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
  expect(boxText()).toContain("「壹」：匯出之後，這一筆在別處改過");
  expect(boxText()).toContain("「其他」第 3 列：含有簡體字");
  button("保留 1 筆簡體字").click();
  await wait(10);
  expect(boxText()).toContain("會改變 2 筆");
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
