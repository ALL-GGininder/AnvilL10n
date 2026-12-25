// 伺服器分頁：清單、建立、EULA、總覽、主控台，以及關閉視窗前的說明。
//
// 背景程序由假的後端扮演；真的程序在 crates/server 的測試裡。
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { ServerCard, ServerEvent, ServerHeard, ServerProblem, ServerStatus } from "../src/api";
import { tabs } from "../src/kit";
import { servers } from "../src/tools/servers";
import { askBeforeClosing } from "../src/tools/servers/closing";
import { problemText } from "../src/tools/servers/words";

interface Fake { card: ServerCard; problems: ServerProblem[]; events: ServerEvent[]; last: string }
let world: {
  servers: Map<string, Fake>; lan: string | null; calls: { name: string; args: any }[];
  answers: Record<string, (args: any) => unknown>; out: { send(heard: ServerHeard): void; run: string; after: number }[];
};
const called = (name: string) => world.calls.filter((call) => call.name === name);
const RUNNING: ServerStatus = { state: "running", since: 0, stuck: false, players: [] };
const add = (id: string, more: Partial<ServerCard> = {}, problems: ServerProblem[] = []): Fake => {
  const fake: Fake = { card: { id, name: `伺服器 ${id}`, version: "1.21.11", core: "vanilla", condition: "stopped", status: null, problem: null, ...more }, problems, events: [], last: "" };
  world.servers.set(id, fake);
  return fake;
};

const COMMANDS: Record<string, (args: any) => unknown> = {
  server_list: () => [...world.servers.values()].map(({ card }) => structuredClone(card)),
  server_choices: () => ({ versions: ["26.4.1", "1.21.11"], memory_mb: 4096, total_mb: 16384 }),
  server_create: ({ wish }) => { add("new", { name: wish.name, version: wish.version }, [{ what: "eula" }]); return "new"; },
  server_accept_eula: ({ id }) => { const fake = world.servers.get(id)!; fake.problems = fake.problems.filter((p) => p.what !== "eula"); },
  server_check: ({ id }) => world.servers.get(id)!.problems,
  server_start: ({ id }) => {
    const { card } = world.servers.get(id)!;
    card.condition = "kept";
    card.status = { ...RUNNING, state: "starting" };
  },
  server_open: ({ out, run, after }) => { world.out.push({ send: (heard) => out.onmessage(heard), run, after }); return world.out.length; },
  server_ask: () => {},
  server_leave: () => {},
  server_events: ({ id }) => { const { events, last } = world.servers.get(id)!; return { events, last }; },
  server_place: () => ({ lan: world.lan, port: 25570, files: "D:\\伺服器" }),
  server_remove: ({ id }) => { world.servers.delete(id); },
};

beforeEach(() => {
  localStorage.clear();
  document.body.replaceChildren();
  world = { servers: new Map(), lan: "192.168.0.7", calls: [], answers: {}, out: [] };
  mockIPC((name, args) => {
    world.calls.push({ name, args });
    return (world.answers[name] ?? COMMANDS[name] ?? (() => null))(args);
  });
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: vi.fn(async () => {}) } });
});
afterEach(() => {
  vi.useRealTimers();
  clearMocks();
});

const settle = async () => { for (let i = 0; i < 12; i++) await new Promise((done) => setTimeout(done, 0)); };
const frame = () => new Promise((done) => requestAnimationFrame(done)).then(settle);
const shown = () => document.body.textContent ?? "";
const press = async (label: string) => {
  const all = [...document.querySelectorAll<HTMLButtonElement>("button")].filter((node) => node.textContent === label && !node.hidden);
  expect(all.length, `找不到「${label}」：${shown()}`).toBeGreaterThan(0);
  // 彈窗開著時按彈窗裡的。
  (all.find((node) => node.closest("dialog")) ?? all[0]).click();
  await settle();
};
const button = (label: string) => [...document.querySelectorAll<HTMLButtonElement>("button")].find((node) => node.textContent === label);
const open = async () => {
  document.body.append(tabs([servers]));
  await settle();
};
const enter = async (id: string) => {
  [...document.querySelectorAll<HTMLButtonElement>("button")].find((node) => node.textContent?.includes(`伺服器 ${id}`))!.click();
  await settle();
};
const told = async (heard: ServerHeard) => { world.out.at(-1)!.send(heard); await settle(); };
const status = (more: Partial<ServerStatus>) => told({ told: { is: "state", ...RUNNING, ...more } });

test("沒有伺服器時不連線，也不建立東西", async () => {
  await open();
  expect(new Set(world.calls.map(({ name }) => name))).toEqual(new Set(["server_list"]));
  expect(shown()).toContain("建立伺服器");
});

test("建立之後要自己按同意，才能啟動", async () => {
  await open();
  await press("建立伺服器");
  const name = document.querySelector<HTMLInputElement>("input[type=text]")!;
  expect(document.activeElement).toBe(name);
  name.value = "週末生存";
  name.dispatchEvent(new Event("input"));
  await press("建立");
  expect(called("server_create")[0].args.wish).toEqual({ name: "週末生存", version: "26.4.1", memory_mb: 4096, folder: null });
  expect(shown()).toContain("週末生存");
  expect(shown()).toContain("EULA");
  // 同意的按鈕不是預設的動作：沒有焦點，也不是主要按鈕。
  const agree = button("我已閱讀並同意")!;
  expect(document.activeElement).not.toBe(agree);
  expect(agree.className).not.toContain("primary");
  expect(called("server_accept_eula")).toHaveLength(0);

  await press("啟動");
  expect(called("server_start")).toHaveLength(0);
  await press("看官方的 EULA");
  expect(called("server_show_eula")).toHaveLength(1);
  expect(called("server_accept_eula")).toHaveLength(0);
  await press("我已閱讀並同意");
  expect(called("server_accept_eula").map(({ args }) => args)).toEqual([{ id: "new" }]);
  expect(shown()).toContain("準備好了");
  await press("啟動");
  expect(called("server_start")).toHaveLength(1);
});

test("沒有建立成功時說明原因，填過的內容還在", async () => {
  world.answers.server_create = () => Promise.reject({ kind: "failed", message: "沒有下載到 server.jar：連線中途斷掉。" });
  await open();
  await press("建立伺服器");
  const name = document.querySelector<HTMLInputElement>("input[type=text]")!;
  name.value = "甲";
  name.dispatchEvent(new Event("input"));
  await press("建立");
  expect(shown()).toContain("連線中途斷掉");
  expect(document.querySelector<HTMLInputElement>("input[type=text]")!.value).toBe("甲");
  world.answers.server_create = () => Promise.reject({ kind: "cancelled" });
  await press("建立");
  expect(shown()).not.toContain("連線中途斷掉");
  expect(button("建立")).toBeTruthy();
});

test("記憶體超出範圍時不能建立", async () => {
  await open();
  await press("建立伺服器");
  const memory = document.querySelector<HTMLInputElement>("[role=spinbutton]")!;
  for (const [value, ok] of [["99999", false], ["100", false], ["", false], ["2048.5", false], ["2048", true]] as const) {
    memory.value = value;
    memory.dispatchEvent(new Event("input"));
    expect(button("建立")!.disabled, value).toBe(!ok);
  }
});

test("查不到版本時可以再試", async () => {
  world.answers.server_choices = () => Promise.reject("沒有下載到 version_manifest_v2.json：找不到伺服器。");
  await open();
  await press("建立伺服器");
  expect(shown()).toContain("找不到伺服器");
  delete world.answers.server_choices;
  await press("再試一次");
  expect(button("建立")).toBeTruthy();
});

test("啟動前的問題一次列完，每一種都有說明", async () => {
  const problems: ServerProblem[] = [
    { what: "jar", reason: "x" }, { what: "no_java", needs: 21 }, { what: "old_java", found: 17, needs: 21 }, { what: "missing_java" },
    { what: "port", port: 25565 }, { what: "world_used" }, { what: "world_newer", world: "26.4.1", server: "1.21.11" }, { what: "world_broken", reason: "x" },
    { what: "player_file", file: "ops.json", reason: "x" }, { what: "disk", free: 2 ** 30 }, { what: "memory", asked_mb: 99999, total_mb: 16384 },
  ];
  add("a", {}, problems);
  await open();
  await enter("a");
  for (const problem of problems) expect(shown()).toContain(problemText(problem));
  await press("啟動");
  expect(called("server_start")).toHaveLength(0);
});

test("執行中：位址、線上玩家、主控台與指令", async () => {
  add("a", { condition: "kept", status: RUNNING });
  await open();
  await enter("a");
  expect(world.out).toHaveLength(1);
  await told({ run: "9007199254740993123" });
  await status({ players: ["Alex", "Steve"] });
  expect(shown()).toContain("192.168.0.7:25570");
  expect(shown()).toContain("Alex、Steve");

  await press("主控台");
  await told({ told: { is: "lines", lines: [{ number: 1, level: "info", text: "甲" }, { number: 2, level: "error", text: "乙壞了" }, { number: 3, level: null, text: "\tat x" }] } });
  await frame();
  const lines = () => [...document.querySelectorAll(".kit-log > div")].map((node) => node.textContent);
  expect(lines()).toEqual(["甲", "乙壞了", "\tat x"]);
  document.querySelector<HTMLInputElement>("input[type=checkbox]")!.click();
  expect(lines()).toEqual(["乙壞了"]);
  document.querySelector<HTMLInputElement>("input[type=checkbox]")!.click();

  const input = document.querySelector<HTMLInputElement>("input[aria-label=指令], input[placeholder^=輸入指令]")!;
  const type = async (text: string) => {
    input.value = text;
    input.dispatchEvent(new Event("input"));
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await settle();
  };
  await type("say 大家好");
  expect(called("server_ask").at(-1)!.args).toEqual({ link: 1, ask: { do: "command", id: 1, text: "say 大家好" } });
  await told({ told: { is: "answer", id: 1, error: "指令裡不能有換行或控制字元。" } });
  expect(shown()).toContain("不能有換行");
  await press("知道了");
  input.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowUp" }));
  expect(input.value).toBe("say 大家好");

  // 斷線之後從上次收到的那一行接下去，不重複。
  await told("gone");
  expect(world.out).toHaveLength(2);
  expect([world.out[1].run, world.out[1].after]).toEqual(["9007199254740993123", 3]);
  await told({ run: "9007199254740993123" });
  await told({ told: { is: "lines", lines: [{ number: 3, level: null, text: "\tat x" }, { number: 4, level: "info", text: "丁" }] } });
  await frame();
  expect(lines()).toEqual(["甲", "乙壞了", "\tat x", "丁"]);
  // 重新啟動過：舊的內容不留。
  await told({ run: "5" });
  await told({ told: { is: "lines", lines: [{ number: 1, level: "info", text: "新的" }] } });
  await frame();
  expect(lines()).toEqual(["新的"]);
});

test("沒有區域網路時說明，不列出別的位址", async () => {
  world.lan = null;
  add("a", { condition: "kept", status: RUNNING });
  await open();
  await enter("a");
  await status({});
  expect(shown()).toContain("沒有連上區域網路");
  expect(shown()).toContain("localhost:25570");
});

test("關閉太久才能強制結束，而且要先確認", async () => {
  add("a", { condition: "kept", status: RUNNING });
  await open();
  await enter("a");
  await status({});
  await press("停止");
  expect(called("server_ask").at(-1)!.args.ask.do).toBe("stop");
  await status({ state: "stopping" });
  expect(button("強制結束")).toBeUndefined();
  await status({ state: "stopping", stuck: true });
  await press("強制結束");
  expect(called("server_ask").filter(({ args }) => args.ask.do === "kill")).toHaveLength(0);
  expect(document.activeElement?.textContent).toBe("取消");
  await press("強制結束");
  expect(called("server_ask").at(-1)!.args.ask).toMatchObject({ do: "kill", sure: true });
});

test("失去控制和在外面開啟時，只說明，不能啟動", async () => {
  add("a", { condition: "lost" });
  await open();
  await enter("a");
  expect(shown()).toContain("/stop");
  expect(button("啟動")!.disabled).toBe(true);
  await press("強制結束");
  expect(called("server_end_lost")).toHaveLength(0);
  await press("強制結束");
  expect(called("server_end_lost")[0].args).toEqual({ id: "a", sure: true });
  world.servers.get("a")!.card.condition = "outside";
  await press("返回");
  await enter("a");
  expect(shown()).toContain("正被別的程式使用");
  expect(button("啟動")!.disabled).toBe(true);
});

test("看不懂的伺服器只列出來", async () => {
  add("a", { condition: "unusable", core: null, version: "", problem: "這個伺服器是新版的 AnvilKit 建立的，請更新 AnvilKit。" });
  await open();
  await enter("a");
  expect(shown()).toContain("請更新 AnvilKit");
  expect(button("啟動")!.disabled).toBe(true);
});

test("啟動失敗時說明原因；看不出來時附上最後幾行", async () => {
  const fake = add("a");
  fake.events = [{ time: 10, what: "failed", detail: "結束代碼 1", trouble: "port" }, { time: 9, what: "started" }];
  fake.last = "最後一行";
  await open();
  await enter("a");
  expect(shown()).toContain("連接埠已經有別的程式在用");
  expect(document.querySelector(".kit-log")).toBeNull();
  fake.events[0].trouble = "unknown";
  await press("返回");
  await enter("a");
  expect(document.querySelector(".kit-log")!.textContent).toContain("最後一行");
});

test("移除要先確認", async () => {
  add("a");
  await open();
  await enter("a");
  await press("移除");
  expect(shown()).toContain("資源回收筒");
  expect(called("server_remove")).toHaveLength(0);
  await press("移除");
  expect(called("server_remove")).toHaveLength(1);
  expect(shown()).toContain("建立伺服器");
});

test("關閉視窗前：第一次說明，可以留下、停止再關，或讓它繼續", async () => {
  const [leave, stay] = [vi.fn(), vi.fn()];
  expect(await askBeforeClosing(leave, stay)).toBe(false);
  const { card } = add("a", { condition: "kept", status: RUNNING });
  expect(await askBeforeClosing(leave, stay)).toBe(true);
  await press("取消");
  expect([leave.mock.calls.length, stay.mock.calls.length]).toEqual([0, 1]);

  // 停止再關閉：等真的停了才關。
  expect(await askBeforeClosing(leave, stay)).toBe(true);
  await press("停止伺服器再關閉");
  expect(called("server_ask").at(-1)!.args.ask.do).toBe("stop");
  expect(leave).not.toHaveBeenCalled();
  card.condition = "stopped";
  await vi.waitFor(() => expect(leave).toHaveBeenCalledTimes(1), 3000);

  document.querySelectorAll("dialog").forEach((node) => node.remove());
  card.condition = "kept";
  expect(await askBeforeClosing(leave, stay)).toBe(true);
  await press("關閉，讓它繼續");
  expect(leave).toHaveBeenCalledTimes(2);
  // 說明過就不再問。
  expect(await askBeforeClosing(leave, stay)).toBe(false);
});
