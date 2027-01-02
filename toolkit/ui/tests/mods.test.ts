// 模組翻譯的分頁：選模組、勾選、常用詞、重新讀取、建立資源包，以及和地圖翻譯同時開著時互不影響。
//
// 表格、存檔、衝突等共用的部分在 map.test.ts；整條流程在 tests-pixel/mods.test.ts。
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeAll, beforeEach, expect, test, vi } from "vitest";
import type { ComponentStatus, Kind } from "../src/api";
import { type TabsControl, tabs } from "../src/kit";
import { setupFor } from "../src/tools/shared/agent";
import { map } from "../src/tools/map";
import { mods } from "../src/tools/mods";
import { enableMods, translateMods } from "../src/tools/mods/arrive";
import type { ModItem, Progress, TextItem, Workspace } from "../src/tools/shared/translate/component";

beforeAll(() => {
  Element.prototype.scrollIntoView ??= () => {};
  // 沒有真的版面，讓清單以為自己夠高，全部的列都畫出來。
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 5000 });
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 800 });
});

const VERSIONS = ["26.4.1", "1.21.1", "1.20.1", "1.17"];
const mod = (id: string, name: string, missing: number, more: Partial<ModItem> = {}): ModItem =>
  ({ id, name, version: "1.0", jar: `${id}.jar`, inside: [], keys: missing + 2, own: 2, community: 0, same: 0, missing, translated: 0, chosen: false, ...more });

interface Side { workspaces: Workspace[]; selected: string; stage: Progress["stage"]; items: TextItem[]; revision: number; person: number; names: { total: number; confirmed: number } }
let world: { sides: Record<Kind, Side>; mods: ModItem[]; same: boolean; outdated: boolean; settings: object; calls: { kind?: Kind; name: string; args: any }[]; answers: Record<string, (args: any) => unknown> };
const called = (name: string) => world.calls.filter((call) => call.name === name);
const workspace = (name: string, map_name: string, form: Workspace["form"], more: Partial<Workspace> = {}): Workspace =>
  ({ name, map_name, version: "1.21.1", stage: "text", translated: 0, total: 3, selected: true, form, problem: null, ...more });
const item = (id: string, more: Partial<TextItem> = {}): TextItem => ({
  id, kind: "text", type: "mod_text", where: `gui.lamp.${id}`, text: `Text ${id}`, translation: null, status: "pending", reason: null, by: null, confirmed: false, separate: false, version: "v1", ...more,
} as TextItem);

/** 和元件一樣：勾選的才算進來；`all` 不含沒有缺的，`top` 是缺最多的幾個。 */
const chosen = ({ ids, top, all, include_same = world.same }: { ids?: string[]; top?: number; all?: boolean; include_same?: boolean }) => {
  const wanting = (m: ModItem) => m.missing + (include_same ? m.same : 0);
  const ranked = world.mods.filter(wanting).sort((a, b) => wanting(b) - wanting(a)).map(({ id }) => id);
  const picked = all ? ranked : top === undefined ? ids! : ranked.slice(0, top);
  const missing = world.mods.filter(({ id }) => picked.includes(id)).reduce((sum, m) => sum + wanting(m), 0);
  return { chosen: picked, missing, new_terms: 0, batches: Math.ceil(missing / 100) };
};
const tools: Record<string, (args: any, side: Side) => unknown> = {
  list_workspaces: (_, side) => ({ workspaces: side.workspaces }),
  select_workspace: ({ name }, side) => {
    side.workspaces = side.workspaces.map((w) => ({ ...w, selected: w.name === name }));
    side.selected = name;
    return { workspace: name };
  },
  progress: (_, side) => {
    const count = (status: string) => side.items.filter((i) => i.status === status).length;
    return {
      workspace: side.selected, stage: side.stage, revision: side.revision, person: side.person, names: side.names, unfinished_restore: null, styles: "ready", estimate: 4,
      counts: { total: side.items.length, translated: count("translated"), pending: count("pending"), failed: count("failed"), skipped: 0, unsupported: 0 },
    };
  },
  list_texts: ({ offset, limit, mod }, side) => {
    const found = side.items.filter((i) => mod === undefined || i.where.startsWith(`gui.${mod}.`));
    return { total: found.length, revision: side.revision, items: found.slice(offset, offset + limit) };
  },
  list_names: () => ({ total: 0, items: [] }),
  mods_source: () => ({ paths: ["D:\\包\\mods"], version: "1.21.1", versions: VERSIONS, outdated: world.outdated }),
  list_mods: ({ offset, limit }) => ({ total: world.mods.length, items: world.mods.slice(offset, offset + limit), include_same: world.same }),
  choose_mods: ({ preview, ...choice }, side) => {
    const result = chosen(choice);
    if (!preview) {
      world.same = choice.include_same ?? world.same;
      world.mods = world.mods.map((m) => ({ ...m, chosen: result.chosen.includes(m.id) }));
      side.items = result.chosen.map((id) => item(id, { where: `gui.${id}.title` }));
      side.revision++;
    }
    return result;
  },
};
const job = (result: unknown) => () => {
  world.answers.job_status = () => ({ state: "done", message: "完成", percent: 100, result });
  return { job: "job-1" };
};

beforeEach(() => {
  vi.useFakeTimers();
  localStorage.clear();
  document.body.replaceChildren();
  const side = (w: Workspace | null, items: TextItem[]): Side =>
    ({ workspaces: w ? [w] : [], selected: w?.name ?? "", stage: "text", items, revision: 1, person: 0, names: { total: 0, confirmed: 0 } });
  world = {
    sides: { map: side(workspace("map-1", "海風小鎮", "zip"), [item("m1", { where: "告示牌" })]), mods: side(workspace("pack", "燈塔包", "mods"), [item("lamp"), item("gear")]) },
    mods: [mod("lamp", "Lampworks", 40, { chosen: true }), mod("gear", "Gearbox", 250), mod("tiny", "Tiny Bits", 3, { same: 9 }), mod("done", "All Done", 0)],
    same: false, outdated: false, settings: { privacy_read: true, agent_read: true, table_font: "system" }, calls: [], answers: {},
  };
  mockIPC((command, payload) => {
    const args = (payload ?? {}) as any;
    const isTool = command === "component_call";
    const name = isTool ? args.tool : command;
    world.calls.push({ name, args: isTool ? args.args : args, ...(args.kind ? { kind: args.kind } : {}) });
    if (command === "component_status" && !world.answers.component_status) return { state: "ready", sources: ["zip", "folder"], size: 0 } as unknown as ComponentStatus;
    if (command === "get_settings") return world.settings;
    if (command === "agent_state") return { active: null, last: null, terminal: null };
    if (command === "agent_check") return { state: "missing" };
    const side = isTool ? world.sides[args.kind as Kind] : undefined;
    if (isTool && args.args?.workspace !== undefined && args.args.workspace !== side!.selected) throw { kind: "tool", message: "不是這個專案", code: "workspace_changed" };
    const answer: ((args: any, side: Side) => unknown) | undefined = world.answers[name] ?? tools[name];
    if (!answer) return null;
    return answer(isTool ? args.args : args, side!);
  });
});
afterEach(() => {
  for (const box of document.querySelectorAll("dialog")) box.close();
  clearMocks();
  vi.useRealTimers();
});

const wait = (ms = 0) => vi.advanceTimersByTimeAsync(ms);
const text = (node: ParentNode = document.body) => (node as HTMLElement).textContent!;
const panel = (kind: Kind) => document.getElementById(`panel-${kind}`)!;
let bar: TabsControl;
const open = async (kind: Kind = "mods") => {
  bar = tabs([map, mods]);
  document.body.append(bar);
  if (kind === "mods") bar.select("mods");
  await wait(20);
};
const boxes = () => [...document.querySelectorAll("dialog")];
const box = () => boxes().at(-1)!;
const button = (label: string, root: ParentNode = boxes().at(-1) ?? document) =>
  [...root.querySelectorAll("button")].find((b) => b.querySelector(".t")?.textContent === label && !b.closest("[hidden]"))!;
const rows = () => [...box().querySelectorAll<HTMLElement>(".mods-row")];
const checked = () => rows().filter((row) => row.querySelector("input")!.checked).map((row) => row.querySelector(".kit-checkbox")!.textContent);
const choose = async () => {
  button("選擇模組", document).click();
  await wait(20);
};

test("「缺最多的 20 個」「全部」「都不選」由元件決定；筆數和批數跟著改變，按確定才存", async () => {
  world.mods = Array.from({ length: 30 }, (_, i) => mod(`m${i}`, `Mod ${i}`, i));
  await open();
  await choose();
  expect(rows()).toHaveLength(30);
  expect(text(box())).toContain("還沒有選模組");
  button("缺最多的 20 個").click();
  await wait(20);
  expect(checked()).toHaveLength(20);
  expect(checked()).not.toContain("Mod 9");
  expect(text(box())).toContain("選了 20 個模組，還要翻 390 筆，AI 大約要 4 批");
  button("全部").click();
  await wait(20);
  // 沒有缺的不會選到。
  expect(checked()).toHaveLength(29);
  expect(text(box())).toContain("選了 29 個模組，還要翻 435 筆，AI 大約要 5 批");
  button("都不選").click();
  await wait(20);
  expect(checked()).toEqual([]);
  rows()[7].querySelector("input")!.click();
  await wait(400);
  expect(text(box())).toContain("選了 1 個模組，還要翻 7 筆，AI 大約要 1 批");
  expect(called("choose_mods").every(({ args }) => args.preview === true)).toBe(true);
  button("確定").click();
  await wait(20);
  expect(called("choose_mods").at(-1)!.args).toEqual({ ids: ["m7"], include_same: false, workspace: "pack" });
  expect(boxes()).toHaveLength(0);
});

test("取消不會改變；沒有缺的不能勾；附了繁中卻還是英文的，選了才算", async () => {
  await open();
  await choose();
  expect(checked()).toEqual(["Lampworks"]);
  const row = (name: string) => rows().find((r) => r.textContent!.startsWith(name))!;
  expect(row("All Done").querySelector("input")!.disabled).toBe(true);
  expect(text(row("All Done"))).toContain("不缺繁體中文");
  expect(text(row("Tiny Bits"))).toContain("缺 3／5．9 筆附了繁中但還是英文");
  row("Tiny Bits").querySelector("input")!.click();
  await wait(400);
  expect(text(box())).toContain("還要翻 43 筆");
  [...box().querySelectorAll("label")].find((l) => l.textContent!.includes("（共 9 筆）"))!.querySelector("input")!.click();
  await wait(400);
  expect(text(box())).toContain("還要翻 52 筆");
  expect(text(row("Tiny Bits"))).toContain("缺 12／5");
  button("取消").click();
  await wait(20);
  expect(called("choose_mods").filter(({ args }) => !args.preview)).toEqual([]);
});

test("搜尋名稱、代號或檔名；搜尋不會改變已經勾選的", async () => {
  await open();
  await choose();
  const search = box().querySelector<HTMLInputElement>("input[type=text]")!;
  const type = (value: string) => { search.value = value; search.dispatchEvent(new Event("input", { bubbles: true })); };
  type("GEARBOX");
  expect(rows().map((r) => r.querySelector(".kit-checkbox")!.textContent)).toEqual(["Gearbox"]);
  rows()[0].querySelector("input")!.click();
  type("沒有這個");
  expect(text(box())).toContain("找不到這個模組");
  type("");
  expect(checked()).toEqual(["Lampworks", "Gearbox"]);
});

test("慢的計算結果回來時已經改選別的，不會蓋掉", async () => {
  await open();
  await choose();
  const answers: ((value: unknown) => void)[] = [];
  world.answers.choose_mods = () => new Promise((done) => answers.push(done));
  button("全部").click();
  button("都不選").click();
  await wait(20);
  answers[1]({ chosen: [], missing: 0, new_terms: 0, batches: 0 });
  await wait(20);
  answers[0]({ chosen: ["lamp", "gear"], missing: 290, new_terms: 0, batches: 3 });
  await wait(20);
  expect(checked()).toEqual([]);
  expect(text(box())).toContain("還沒有選模組");
});

test("「全部」還沒算好時不能按確定；等的時候點的照樣算數，不會只剩那一個", async () => {
  await open();
  await choose();
  let answer = () => {};
  const args: any[] = [];
  world.answers.choose_mods = (choice) => {
    args.push(choice);
    return choice.all ? new Promise((done) => { answer = () => done(chosen(choice)); }) : chosen(choice);
  };
  button("全部").click();
  await wait(20);
  expect(button("確定").disabled).toBe(true);
  rows().find((r) => r.textContent!.startsWith("Tiny Bits"))!.querySelector("input")!.click();
  rows().find((r) => r.textContent!.startsWith("Tiny Bits"))!.querySelector("input")!.click();
  await wait(600);
  expect(button("確定").disabled).toBe(true);
  answer();
  await wait(600);
  expect(button("確定").disabled).toBe(false);
  expect(checked()).toEqual(["Lampworks", "Gearbox"]);
  button("確定").click();
  await wait(20);
  expect(args.at(-1)).toEqual({ ids: ["gear", "lamp"], include_same: false, workspace: "pack" });
});

test("清單讀好時已經切到別的分頁：不蓋在那上面，切回來才顯示", async () => {
  await open();
  let ready = () => {};
  world.answers.list_mods = () => new Promise((done) => { ready = () => done({ total: world.mods.length, items: world.mods, include_same: false }); });
  button("選擇模組", document).click();
  await wait(20);
  bar.select("map");
  await wait(20);
  ready();
  await wait(500);
  expect(boxes()).toHaveLength(0);
  bar.select("mods");
  await wait(500);
  expect(text(box())).toContain("選擇要翻譯的模組");
});

test("只看的那個模組不見了：重新讀取之後換回全部；沒翻過的少了也會說", async () => {
  await open();
  await choose();
  button("看文字", rows()[0]).click();
  await wait(20);
  expect(text(panel("mods"))).toContain("只看「Lampworks」的文字");
  world.answers.reload_mods = () => {
    world.mods = world.mods.filter(({ id }) => id !== "lamp");
    return job({ added: 0, changed: 0, removed: 0, restored: 0, provided: 0, dropped: 40, new_terms: 0, warnings: [] })();
  };
  button("重新讀取", document).click();
  await wait(20);
  button("重新讀取").click();
  await wait(600);
  expect(text(box())).toContain("40 筆還沒翻的不必翻了");
  expect(text(box())).not.toContain("模組沒有改變");
  expect(text(panel("mods"))).not.toContain("只看「Lampworks」");
  expect(called("list_texts").at(-1)!.args.mod).toBeUndefined();
});

test("只看一個模組的文字，也可以換回全部", async () => {
  world.sides.mods.items = [item("a", { where: "gui.lamp.a" }), item("b", { where: "gui.gear.b" })];
  await open();
  expect(text(panel("mods"))).toContain("Text b");
  await choose();
  // 還沒勾選的模組沒有文字可看。
  expect(rows().filter((r) => !r.querySelector<HTMLElement>(".kit-button")!.hidden).map((r) => r.querySelector(".kit-checkbox")!.textContent)).toEqual(["Lampworks"]);
  button("看文字", rows()[0]).click();
  await wait(20);
  expect(text(panel("mods"))).toContain("只看「Lampworks」的文字");
  expect(called("list_texts").at(-1)!.args).toMatchObject({ filter: "all", mod: "lamp" });
  expect(text(panel("mods"))).not.toContain("Text b");
  // 換篩選時仍然只看這個模組。
  [...panel("mods").querySelectorAll<HTMLElement>("[role=radio], .kit-filter, button")].find((b) => b.textContent!.startsWith("待翻"))!.click();
  await wait(20);
  expect(called("list_texts").at(-1)!.args).toMatchObject({ filter: "pending", mod: "lamp" });
  button("看全部", panel("mods")).click();
  await wait(20);
  expect(called("list_texts").at(-1)!.args.mod).toBeUndefined();
  expect(text(panel("mods"))).toContain("Text b");
});

test("還沒選模組時，說明先選；常用詞可以略過", async () => {
  world.sides.mods.items = [];
  world.sides.mods.stage = "done";
  await open();
  expect(text(panel("mods"))).toContain("先選要翻譯的模組。沒選的不會翻，也不會送給 AI。");
  expect(text(panel("mods"))).not.toContain("都翻好了");
  Object.assign(world.sides.mods, { items: [item("lamp")], stage: "names", names: { total: 12, confirmed: 2 }, revision: 2 });
  await wait(1100);
  expect(text(panel("mods"))).toContain("先翻常用詞（還差 10 個確認）");
  world.answers.skip_terms = () => ({ skipped: 10, stage: "text" });
  button("略過常用詞").click();
  await wait(20);
  expect(called("skip_terms")).toHaveLength(0);
  button("略過").click();
  await wait(20);
  expect(called("skip_terms")[0].args).toEqual({ workspace: "pack" });
});

test("選資料夾、確認版本後讀取，讀完直接選模組；讀不到版本時要自己選", async () => {
  world.sides.mods.workspaces = [];
  world.answers.pick_path = () => "D:\\包";
  world.answers.inspect_mods = job({ version: null, name: "燈塔包", jars: 5, mods: 4, missing: 293, versions: VERSIONS });
  await open();
  button("選擇 mods 或整合包資料夾").click();
  await wait(300);
  expect(text(box())).toContain("4 個模組，缺 293 筆");
  expect(text(box())).toContain("看不出是哪個遊戲版本");
  expect(button("讀取").disabled).toBe(true);
  box().querySelector<HTMLElement>("[role=combobox]")!.click();
  [...document.querySelectorAll<HTMLElement>("[role=option]")].find((o) => o.textContent === "1.20.1")!.click();
  expect(button("讀取").disabled).toBe(false);
  world.answers.import_mods = (args) => {
    world.sides.mods.workspaces = [workspace("pack", "燈塔包", "mods", { version: args.version, total: 0 })];
    return job({ workspace: "pack", map_name: "燈塔包", version: args.version, mods: 4, missing: 293, warnings: [] })();
  };
  button("讀取").click();
  await wait(600);
  expect(called("import_mods")[0].args).toEqual({ paths: ["D:\\包"], version: "1.20.1" });
  expect(text(box())).toContain("選擇要翻譯的模組");
});

test("一次選好幾個 jar，附上社群的資源包；名稱用過時換一個", async () => {
  world.sides.mods.workspaces = [];
  world.answers.pick_files = () => ["D:\\a.jar", "D:\\b.jar"];
  world.answers.inspect_mods = job({ version: "1.21.1", name: "mods", jars: 2, mods: 2, missing: 9, versions: VERSIONS });
  await open();
  button("選擇模組檔案（jar）").click();
  await wait(300);
  expect(text(box())).toContain("2 個模組檔案");
  world.answers.pick_path = () => "D:\\社群.zip";
  button("附上社群的繁中資源包").click();
  await wait(20);
  let tries = 0;
  world.answers.import_mods = () => {
    if (tries++ > 0) return job({ workspace: "mods-2", map_name: "mods", version: "1.21.1", mods: 2, missing: 9, warnings: ["b.jar 讀不到"] })();
    world.answers.job_status = () => ({ state: "failed", message: "", percent: 0, error: "名稱用過了", code: "workspace_exists", workspace: "mods-1" });
    return { job: "job-1" };
  };
  button("讀取").click();
  await wait(900);
  expect(called("import_mods").map(({ args }) => args)).toEqual([
    { paths: ["D:\\a.jar", "D:\\b.jar"], version: "1.21.1", community_pack: "D:\\社群.zip" },
    { paths: ["D:\\a.jar", "D:\\b.jar"], version: "1.21.1", community_pack: "D:\\社群.zip", name: "mods-1-2" },
  ]);
  // 有要留意的地方時先說，不會同時跳出模組清單。
  expect(boxes()).toHaveLength(1);
  expect(text(box())).toContain("b.jar 讀不到");
});

test("分頁藏著時回到視窗：不呼叫元件，切回來才看模組有沒有變動", async () => {
  await open();
  await wait(1500);
  bar.select("map");
  await wait(20);
  const asked = () => world.calls.filter(({ kind }) => kind === "mods").length;
  const before = asked();
  world.outdated = true;
  for (let n = 0; n < 10; n++) {
    dispatchEvent(new Event("focus"));
    await wait(300);
  }
  expect(asked()).toBe(before);
  const looked = called("mods_source").length;
  bar.select("mods");
  await wait(1100);
  expect(text(panel("mods"))).toContain("模組有變動");
  await wait(3000);
  expect(called("mods_source").length).toBe(looked + 1);
});

test("模組有變動時提醒；重新讀取只送出改變的部分，結果逐項說明", async () => {
  await open();
  expect(text(panel("mods"))).not.toContain("模組有變動");
  world.outdated = true;
  dispatchEvent(new Event("focus"));
  await wait(20);
  expect(text(panel("mods"))).toContain("模組有變動");
  button("重新讀取", panel("mods")).click();
  await wait(20);
  expect(text(box())).toContain("D:\\包\\mods");
  world.answers.reload_mods = (args) => {
    world.outdated = false;
    return job({ added: 5, changed: 2, removed: 0, restored: 0, provided: 1, dropped: 0, new_terms: 0, warnings: [], args })();
  };
  button("重新讀取").click();
  await wait(600);
  expect(called("reload_mods")[0].args).toEqual({ workspace: "pack" });
  expect(text(box())).toContain("5 筆是新的");
  expect(text(box())).toContain("2 筆的英文改過了");
  expect(text(box())).toContain("1 筆改用模組或社群新附的繁中");
  expect(text(box())).not.toContain("裝回來就會恢復");
  button("關閉").click();
  world.sides.mods.revision++;
  await wait(1200);
  expect(text(panel("mods"))).not.toContain("模組有變動");
});

test("建立資源包：說明怎麼放進遊戲；取消選擇位置時什麼都不做", async () => {
  await open();
  world.answers.pick_path = () => null;
  button("建立資源包").click();
  await wait(20);
  expect(called("build_pack")).toHaveLength(0);
  world.answers.pick_path = () => "D:\\遊戲\\resourcepacks\\燈塔包-繁中.zip";
  world.answers.build_pack = job({ path: "D:\\遊戲\\resourcepacks\\燈塔包-繁中.zip", mods: 2, entries: 31, untranslated: 9 });
  button("建立資源包").click();
  await wait(600);
  expect(called("pick_path").at(-1)!.args.options.name).toBe("燈塔包-繁中.zip");
  expect(called("build_pack")[0].args).toEqual({ path: "D:\\遊戲\\resourcepacks\\燈塔包-繁中.zip", replace: true, workspace: "pack" });
  expect(text(box())).toContain("2 個模組，31 筆譯文");
  expect(text(box())).toContain("還有 9 筆沒翻好");
  expect(text(box())).toContain("繁體中文（台灣）");
});

test("一邊正在工作，另一邊照常；換專案不會關掉另一邊的彈窗，藏起來的說明等切回去才顯示", async () => {
  await open("map");
  world.answers.build = () => ({ job: "job-map" });
  world.answers.job_status = () => ({ state: "running", message: "寫入譯文", percent: 40 });
  button("建立中文地圖", panel("map")).click();
  await wait(10);
  button("建立").click();
  await wait(300);
  button("在背景繼續").click();
  bar.select("mods");
  await wait(20);
  // 這一邊沒有工作在做，可以照常編輯。
  await choose();
  expect(rows()).toHaveLength(4);
  expect(text(document.getElementById("tab-mods")!)).toBe("模組翻譯");
  expect(text(document.getElementById("tab-map")!)).toContain("建立中文地圖 40%");

  // 另一個視窗換了地圖：只關掉地圖那邊的彈窗。
  world.sides.map.workspaces.push(workspace("map-2", "北方礦坑", "zip", { selected: false }));
  tools.select_workspace({ name: "map-2" }, world.sides.map);
  bar.select("map");
  await wait(1200);
  expect(text(panel("map"))).toContain("北方礦坑");
  expect(boxes().map((b) => b.textContent!.includes("選擇要翻譯的模組"))).toEqual([true]);
  bar.select("mods");
  button("取消").click();
  await wait(20);
  // 工作在藏起來的分頁結束：先通知，切回去再說。
  world.answers.job_status = () => { throw { kind: "component", message: "停止了" }; };
  await wait(1200);
  expect(boxes()).toHaveLength(0);
  bar.select("map");
  await wait(1200);
  expect(text(box())).toContain("沒有完成");
});

test("在另一個分頁裝好元件：切回來就能用，不必再裝一次；正在裝時看得到進度", async () => {
  const status = { state: "missing", sources: ["download"], size: 1, version: "1.0.0" };
  world.answers.component_status = () => ({ ...status });
  await open("map");
  expect(text(panel("map"))).toContain("安裝地圖翻譯");
  bar.select("mods");
  await wait(20);
  expect(text(panel("mods"))).toContain("安裝模組翻譯");
  // 在地圖那邊按了安裝，還沒裝完。
  let installed = () => {};
  world.answers.component_install = () => { Object.assign(status, { state: "installing", message: "正在下載", percent: 40 }); return new Promise<void>((done) => { installed = done; }); };
  bar.select("map");
  button("安裝", panel("map")).click();
  await wait(400);
  bar.select("mods");
  await wait(400);
  expect(text(panel("mods"))).toContain("正在下載");
  expect(called("component_install")).toHaveLength(1);
  Object.assign(status, { state: "ready", message: undefined });
  installed();
  await wait(800);
  expect(text(panel("mods"))).toContain("燈塔包");
  bar.select("map");
  await wait(20);
  expect(text(panel("map"))).toContain("海風小鎮");
});

test("每次呼叫都說是哪一種專案；給其他 Agent 的設定和地圖分開", async () => {
  await open();
  // 地圖翻譯藏起來之後不會一直問。
  world.calls = [];
  await wait(2500);
  await choose();
  expect([...new Set(world.calls.filter(({ name }) => name in tools).map(({ kind }) => kind))]).toEqual(["mods"]);
  expect(setupFor("claude", "mods", "C:\\工具\\anvilkit.exe").config).toBe('claude mcp add --scope user anvilkit-mods -- "C:\\工具\\anvilkit.exe" mcp mods');
});

test("第一次把模組的文字交給 Agent 之前，會說明送到哪裡，即使以前看過地圖的說明", async () => {
  world.answers.agent_setup = () => ({ exe: "C:\\anvilkit.exe", moved: false, prompts: { map: "地圖", mods: "請用 anvilkit-mods" } });
  await open();
  button("連接其他 Agent", panel("mods")).click();
  await wait(20);
  expect(text(box())).toContain("模組的文字會離開這台電腦");
  button("知道了，繼續").click();
  await wait(20);
  expect(text(box())).toContain("anvilkit-mods");
  button("關閉").click();
  button("連接其他 Agent", panel("mods")).click();
  await wait(20);
  expect(text(box())).not.toContain("會離開這台電腦");
});

test("從伺服器帶模組過來：第一次開啟、已經打開別的專案，都會問要不要讀取", async () => {
  world.answers.inspect_mods = job({ version: "1.21.1", name: "mods", jars: 2, mods: 2, missing: 9, versions: VERSIONS });
  await open("map");
  enableMods(() => bar.select("mods"));
  translateMods("D:\\伺服器\\mods");
  await wait(400);
  expect(called("inspect_mods").map(({ args }) => args.paths)).toEqual([["D:\\伺服器\\mods"]]);
  expect(text(box())).toContain("D:\\伺服器\\mods");
  button("取消").click();
  await wait(20);
  // 只帶一次：重新開啟這一頁不會再問。
  bar.select("map");
  bar.select("mods");
  await wait(400);
  expect(called("inspect_mods")).toHaveLength(1);
  translateMods("D:\\另一個\\mods");
  await wait(400);
  expect(called("inspect_mods").at(-1)!.args.paths).toEqual(["D:\\另一個\\mods"]);
});
