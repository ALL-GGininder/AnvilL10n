// 伺服器分頁：清單、建立、EULA、總覽、主控台，以及關閉視窗前的說明。
//
// 背景程序由假的後端扮演；真的程序在 crates/server 的測試裡。
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { BackupPlan, ServerAddon, ServerBackup, ServerBackups, ServerCard, ServerEvent, ServerField, ServerHeard, ServerPacks, ServerPlayers, ServerProblem, ServerStatus } from "../src/api";
import { tabs } from "../src/kit";
import { servers } from "../src/tools/servers";
import { askBeforeClosing } from "../src/tools/servers/closing";
import { enableHosting, hostMap } from "../src/tools/servers/host";
import { sendDialog } from "../src/tools/servers/send";
import { problemText } from "../src/tools/servers/words";

interface Fake { card: ServerCard; problems: ServerProblem[]; events: ServerEvent[]; last: string }
let world: {
  servers: Map<string, Fake>; lan: string | null; calls: { name: string; args: any }[];
  values: Record<string, string>; running: Record<string, string>; plan: BackupPlan; saved: ServerBackup[]; players: ServerPlayers; packs: ServerPacks; map: string | null;
  addons: ServerAddon[]; build: number | null; previous: ServerBackups["previous"]; cloud: Partial<ServerBackups>;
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
  server_choices: () => ({ versions: ["26.4.1", "1.21.11", "1.21.8"], memory_mb: 4096, total_mb: 16384, command_blocks: ["1.21.8"] }),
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
  server_settings: () => ({
    groups: [{ title: "玩法", fields: FIELDS }], values: { ...world.values }, secrets: ["rcon.password"], others: ["my-key"], stamp: "s1",
    running: world.running, memory_mb: 4096, total_mb: 16384, java: null, awake: "off", restart: false, has_icon: false,
  }),
  server_save_settings: ({ changes }) => { Object.assign(world.values, changes); },
  server_icon: () => new ArrayBuffer(0),
  server_backups: () => ({ plan: world.plan, folder: "D:\\備份", synced: false, world: "world", saved: world.saved, core: [...world.servers.values()][0].card.core, build: world.build, previous: world.previous, google: null, waiting: 0, uploading: null, trouble: null, ...world.cloud }),
  server_paper_versions: () => ["26.4.1", "1.21.11"],
  server_paper_builds: ({ version }) => (version === "26.4.1" ? { stable: null, test: { number: 90, stable: false } } : { stable: { number: 133, stable: true }, test: null }),
  server_paper_newer: () => null,
  server_paper_files: () => ["config/paper-global.yml", "spigot.yml"],
  server_addons: () => structuredClone(world.addons),
  server_backup_plan: ({ plan }) => { world.plan = plan; },
  server_newer: () => ["26.4.1", "26.4"],
  server_players: () => structuredClone(world.players),
  server_player_act: ({ act }) => !["allow", "op", "ban", "ban_ip"].includes(act.act),
  server_history: () => [{ time: 1, act: "op", who: "Alex", here: false }, { time: 2, act: "ban_ip", who: "", here: true, problem: "已經封鎖了。" }],
  server_repair: () => "D:\\原檔",
  server_worlds: () => [
    { name: "world", active: true, fresh: false, problem: null, level: { data_version: 1, version: "1.21.11", name: "a", mode: 0, difficulty: 2, hardcore: false, seed: "-9007199254740993", played: 5 } },
    { name: "新的", active: false, fresh: true, problem: null, level: null },
    { name: "壞的", active: false, fresh: false, problem: "內容不完整", level: null },
  ],
  server_world_size: () => 5e9,
  server_deaths: () => [
    { time: 2, player: "Alex", key: "k", args: [], text: "Alex fell", say: "Alex 摔死了", place: { dimension: "minecraft:the_nether", x: 1, y: -2, z: 3 } },
    { time: 1, player: "Steve", key: "k", args: [], text: "Steve burned", say: "Steve 燒死了" },
  ],
  server_packs: () => structuredClone(world.packs),
  server_pack_add: ({ path }) => ({ name: path.split("\\").at(-1), about: "", fits: true, terrain: false, problem: null }),
  server_check_resource: ({ url }) => ({ sha1: "a".repeat(40), id: "u-u-i-d", size: 5e6, about: url, fits: true }),
  server_peek: () => ({ level: { data_version: 1, version: world.map, name: null, mode: null, difficulty: null, hardcore: null, seed: null, played: null }, resources: world.map === "1.21.11" }),
  server_usage: () => ({ cpu_ms: (usage += 4000), memory: 3 * 2 ** 30, cores: 4 }),
};
let usage = 0;
const FIELDS: ServerField[] = [
  { key: "online-mode", name: "檢查是不是正版帳號", kind: "bool", danger: true },
  { key: "max-players", name: "最多幾位玩家", kind: "number", min: 0 },
  { key: "difficulty", name: "難度", kind: "choice", choices: [{ value: "easy", label: "簡單" }, { value: "hard", label: "困難" }] },
  { key: "rcon.password", name: "RCON 的密碼", kind: "secret" },
];

beforeEach(() => {
  localStorage.clear();
  document.body.replaceChildren();
  world = {
    servers: new Map(), lan: "192.168.0.7", calls: [], answers: {}, out: [], running: {}, saved: [],
    values: { "online-mode": "true", "max-players": "20", difficulty: "easy", "my-key": "1" },
    map: "1.21.11", build: null, previous: null, cloud: {},
    addons: [
      { file: "api.jar", enabled: true, id: "a", name: "自編 模組", version: "1.0", game: ">=1.21", client_only: false, missing: ["fabric-api"], problem: null },
      { file: "b.jar.disabled", enabled: false, id: "b", name: "只給玩家的", version: "", game: "", client_only: true, missing: [], problem: null },
      { file: "壞的.jar", enabled: true, id: "", name: "壞的.jar", version: "", game: "", client_only: false, missing: [], problem: "檔案壞了，不是 jar" },
    ],
    packs: { world: "world", enabled: ["vanilla", "file/a.zip", "file/b.zip"], pending: [], packs: [
      { name: "a.zip", about: "第一個", fits: true, terrain: false, problem: null }, { name: "b.zip", about: "", fits: false, terrain: true, problem: null },
      { name: "壞的.zip", about: "", fits: null, terrain: false, problem: "裡面沒有 pack.mcmeta" },
    ] },
    players: { allowed: [{ name: "Alex" }], ops: [{ name: "Alex", level: 4, bypass: false }], banned: [{ name: "Rude", reason: "吵", until: 1_800_000_000 }], banned_ips: [{ name: "10.0.0.1" }], broken: [], pending: [], whitelist: true },
    plan: { every: "day", number: 1, at: "04:00", keep: 10, folder: null, to: "local", cloud_folder: null },
  };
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
  expect(called("server_create")[0].args.wish).toEqual({ core: "vanilla", test_build: false, statistics: false, name: "週末生存", version: "26.4.1", memory_mb: 4096, folder: null });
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
  await press("停止再關閉");
  expect(called("server_ask").at(-1)!.args.ask.do).toBe("stop");
  expect(leave).not.toHaveBeenCalled();
  card.condition = "stopped";
  await vi.waitFor(() => expect(leave).toHaveBeenCalledTimes(1), 3000);

  document.querySelectorAll("dialog").forEach((node) => node.remove());
  card.condition = "kept";
  expect(await askBeforeClosing(leave, stay)).toBe(true);
  await press("讓它繼續");
  expect(leave).toHaveBeenCalledTimes(2);
  // 說明過就不再問。
  expect(await askBeforeClosing(leave, stay)).toBe(false);
});

const box = (label: string) => [...document.querySelectorAll("label")].find((node) => node.textContent === label)!.querySelector("input")!;
const fill = async (label: string, value: string) => {
  const input = [...document.querySelectorAll(".kit-field")].find((node) => node.textContent?.startsWith(label))!.querySelector("input")!;
  input.value = value;
  input.dispatchEvent(new Event("input"));
  input.dispatchEvent(new Event("change"));
  await settle();
  return input;
};

test("設定：只送出改過的，密碼不顯示，危險的先問", async () => {
  add("a");
  await open();
  await enter("a");
  await press("設定");
  expect(shown()).toContain("其他欄位");
  expect(button("存檔")!.disabled).toBe(true);
  const secret = [...document.querySelectorAll<HTMLInputElement>("input")].find((input) => input.type === "password")!;
  expect([secret.value, secret.placeholder]).toEqual(["", "已經設定，不顯示。輸入新的才會改"]);

  box("檢查是不是正版帳號").click();
  await settle();
  expect(shown()).toContain("冒用別人的名稱");
  await press("取消");
  expect(box("檢查是不是正版帳號").checked).toBe(true);
  expect(button("存檔")!.disabled).toBe(true);
  box("檢查是不是正版帳號").click();
  await settle();
  await press("關閉驗證");
  await fill("最多幾位玩家", "30");
  await press("存檔");
  expect(called("server_save_settings").at(-1)!.args).toEqual({ id: "a", changes: { "online-mode": "false", "max-players": "30" }, stamp: "s1" });
  expect(button("存檔")!.disabled).toBe(true);
  // 改回原來的值就不算改過。
  await fill("最多幾位玩家", "31");
  await fill("最多幾位玩家", "30");
  expect(button("存檔")!.disabled).toBe(true);
});

test("設定：說得出是哪一欄；檔案在外面被改過時先問", async () => {
  add("a");
  world.answers.server_save_settings = () => Promise.reject({ kind: "fields", fields: { "max-players": "最小是 0" } });
  await open();
  await enter("a");
  await press("設定");
  const input = await fill("最多幾位玩家", "-1");
  await press("存檔");
  expect(shown()).toContain("最多幾位玩家：最小是 0");
  expect(input.getAttribute("aria-invalid")).toBe("true");
  world.answers.server_save_settings = ({ stamp }) => (stamp === null ? undefined : Promise.reject({ kind: "changed" }));
  await press("存檔");
  expect(shown()).toContain("在外面被改過");
  await press("寫入我改的");
  expect(called("server_save_settings").at(-1)!.args.stamp).toBeNull();
});

test("設定：沒有存就離開時先問", async () => {
  add("a");
  await open();
  await enter("a");
  await press("設定");
  await fill("最多幾位玩家", "5");
  await press("總覽");
  expect(shown()).toContain("設定還沒存檔");
  await press("取消");
  expect(button("存檔")!.disabled).toBe(false);
  await press("返回");
  await press("放棄修改");
  expect(shown()).toContain("你的伺服器");
  expect(called("server_save_settings")).toHaveLength(0);
});

test("設定：執行中標示要重新啟動才生效", async () => {
  add("a", { condition: "kept", status: RUNNING });
  world.running = { ...world.values, "max-players": "10" };
  await open();
  await enter("a");
  await press("設定");
  expect(shown()).toContain("目前用的是「10」，重新啟動後才會換成新的");
});

const copy = (more: Partial<ServerBackup> = {}): ServerBackup =>
  ({ file: "world-1.zip", world: "world", version: "1.21.11", time: 1_798_000_000, manual: false, size: 5e6, local: "D:\\備份\\a.zip", cloud: null, here: true, there: false, ...more });

test("備份：預設在本機；改成雲端時問舊的要不要一起放上去", async () => {
  add("a");
  world.saved = [copy()];
  world.answers.pick_path = () => "G:\\我的雲端硬碟";
  await open();
  await enter("a");
  await press("備份");
  expect(shown()).toContain("放在 D:\\備份");
  const place = [...document.querySelectorAll<HTMLButtonElement>("button")].find((node) => node.textContent === "本機")!;
  const cloud = async () => {
    place.click();
    await settle();
    [...document.querySelectorAll<HTMLElement>("[role=option]")].find((node) => node.textContent?.includes("雲端硬碟"))!.click();
    await settle();
  };
  await cloud();
  expect(shown()).toContain("舊的備份要一起放上去嗎");
  expect(called("server_backup_plan")).toHaveLength(0);
  await press("不要，留在本機");
  expect(called("server_backup_plan").at(-1)!.args).toMatchObject({ bring: false, plan: { to: "cloud_folder", cloud_folder: "G:\\我的雲端硬碟" } });
  // 不知道有沒有上傳完，所以不能說「已上傳」。
  expect(shown()).toContain("不知道那個軟體上傳完了沒有");
  expect(shown()).not.toContain("已上傳");
});

const choosePlace = async (from: string, to: string) => {
  [...document.querySelectorAll<HTMLButtonElement>("button")].find((node) => node.textContent === from)!.click();
  await settle();
  const option = [...document.querySelectorAll<HTMLElement>("[role=option]")].find((node) => node.textContent?.includes(to));
  option?.click();
  await settle();
  return option !== undefined;
};
const ACCOUNT = { email: "someone@example.com", name: "測試", revoked: false };

test("備份：沒有用戶端代碼的版本，沒有登入 Google 的選項", async () => {
  add("a");
  await open();
  await enter("a");
  await press("備份");
  expect(await choosePlace("本機", "登入 Google")).toBe(false);
  expect(shown()).toContain("同步資料夾");
  expect(world.calls.filter(({ name }) => name.startsWith("google") || name === "server_upload")).toEqual([]);
});

test("備份：先說明看得到什麼，連結好了才換成 Google；取消時不變", async () => {
  add("a");
  world.cloud = { google: { account: null } };
  world.answers.google_link = () => Promise.reject({ kind: "cancelled" });
  await open();
  await enter("a");
  await press("備份");
  await choosePlace("本機", "登入 Google");
  expect(shown()).toContain("只看得到自己放上去的備份");
  expect(called("google_link")).toHaveLength(0);
  await press("開啟瀏覽器登入");
  expect(called("google_link")).toHaveLength(1);
  expect(called("server_backup_plan")).toHaveLength(0);
  expect(button("本機")).toBeDefined();
  expect(document.querySelector("dialog")).toBeNull();
  world.answers.google_link = () => Promise.reject({ kind: "failed", message: "沒有得到你的同意。" });
  await choosePlace("本機", "登入 Google");
  await press("開啟瀏覽器登入");
  expect(shown()).toContain("沒有得到你的同意");
  await press("知道了");
  world.answers.google_link = () => { world.cloud = { google: { account: ACCOUNT } }; return null; };
  await choosePlace("本機", "登入 Google");
  await press("開啟瀏覽器登入");
  expect(called("server_backup_plan").at(-1)!.args).toMatchObject({ bring: true, plan: { to: "google" } });
  expect(shown()).toContain("someone@example.com 的 Google 雲端硬碟");
});

test("備份：上傳的進度、沒有放好的原因，以及停下來和再試", async () => {
  add("a");
  world.plan.to = "google";
  world.cloud = { google: { account: ACCOUNT }, waiting: 2, uploading: { file: "w.zip", done: 2e6, total: 5e6 } };
  await open();
  await enter("a");
  await press("備份");
  expect(shown()).toContain("正在上傳到 Google，40%");
  expect(shown()).toContain("移到 Google 雲端硬碟的垃圾桶");
  await press("停止上傳");
  expect(called("server_upload").at(-1)!.args).toEqual({ id: "a", on: false });
  world.cloud = { ...world.cloud, uploading: null, trouble: "Google 雲端硬碟的空間不夠" };
  await press("總覽");
  await press("備份");
  expect(shown()).toContain("有 2 份還沒放到 Google（Google 雲端硬碟的空間不夠）");
  await press("現在上傳");
  expect(called("server_upload").at(-1)!.args).toEqual({ id: "a", on: true });
  // 上傳是別的程序在做：隔一下自己更新。
  world.cloud = { google: { account: ACCOUNT }, waiting: 0 };
  await vi.waitFor(() => expect(shown()).not.toContain("還沒放到 Google"), 4000);
});

test("備份：中斷連結要先確認；授權失效時備份留在本機", async () => {
  add("a");
  world.plan.to = "google";
  world.cloud = { google: { account: ACCOUNT } };
  world.saved = [copy({ here: false, there: true, local: null, google: "id" })];
  world.answers.google_unlink = () => { world.cloud = { google: { account: null }, waiting: 1 }; return false; };
  await open();
  await enter("a");
  await press("備份");
  await press("還原");
  expect(shown()).toContain("這一份只在 Google（5.0 MB），要先下載");
  await press("取消");
  await press("中斷連結");
  expect(shown()).toContain("雲端硬碟裡的備份不會刪除");
  expect(called("google_unlink")).toHaveLength(0);
  await press("中斷連結");
  expect(shown()).toContain("自己移除 AnvilKit");
  await press("知道了");
  expect(shown()).toContain("還沒有連結 Google 帳號。備份先留在這台電腦");
  world.cloud = { google: { account: { ...ACCOUNT, revoked: true } } };
  await press("總覽");
  await press("備份");
  expect(shown()).toContain("Google 的授權已經失效");
  await press("連結 Google 帳號");
  await press("開啟瀏覽器登入");
  expect(called("google_link")).toHaveLength(1);
});

test("備份：清單標示位置；還原要先停止、先確認", async () => {
  const { card } = add("a", { condition: "kept", status: RUNNING });
  world.saved = [copy({ file: "1", there: true, cloud: "G:\\1" }), copy({ file: "2", here: false, there: true, cloud: "G:\\2" }), copy({ file: "3", here: false })];
  await open();
  await enter("a");
  await status({});
  await press("備份");
  for (const where of ["在兩邊", "在雲端", "在檔案不見了"]) expect(shown()).toContain(where);
  expect([...document.querySelectorAll<HTMLButtonElement>("button")].filter((node) => node.textContent === "還原").every((node) => node.disabled)).toBe(true);
  await press("馬上備份");
  expect(called("server_ask").at(-1)!.args.ask.do).toBe("backup");
  await status({ saving: 40 });
  expect(shown()).toContain("正在備份，40%");
  await status({ autosave_off: true, not_in_cloud: 2 });
  expect(shown()).toContain("沒有收到自動存檔已經恢復的確認");
  expect(shown()).toContain("有 2 份還沒放到雲端");

  card.condition = "stopped";
  card.status = null;
  await told("gone");
  const restores = [...document.querySelectorAll<HTMLButtonElement>("button")].filter((node) => node.textContent === "還原");
  expect(restores.map((node) => node.disabled)).toEqual([false, false, true]);
  await press("還原");
  expect(shown()).toContain("現在的世界不會刪掉");
  expect(called("server_restore")).toHaveLength(0);
  await press("還原");
  expect(called("server_restore")[0].args).toMatchObject({ id: "a", file: "1" });
});

test("換遊戲版本：說明回不去，確認之後才做", async () => {
  add("a");
  await open();
  await enter("a");
  await press("備份");
  await press("換成新的版本");
  expect(shown()).toContain("世界升級之後不能再用舊版開啟");
  expect(called("server_upgrade")).toHaveLength(0);
  world.answers.server_upgrade = () => Promise.reject({ kind: "failed", message: "備份沒有成功，所以沒有換版本（x）。" });
  await press("備份並更換");
  expect(called("server_upgrade")[0].args).toMatchObject({ id: "a", version: "26.4.1" });
  expect(shown()).toContain("備份沒有成功，所以沒有換版本");
});

const typeName = async (value: string) => {
  const input = [...document.querySelectorAll<HTMLInputElement>("input")].find((node) => /玩家名稱|IPv4/.test(node.placeholder))!;
  input.value = value;
  input.dispatchEvent(new Event("input"));
  input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
  await settle();
  return input;
};

test("玩家：執行中送給伺服器，沒做到時說明；名稱不對不送出", async () => {
  add("a", { condition: "kept", status: RUNNING });
  await open();
  await enter("a");
  await status({ players: ["Steve"] });
  await press("玩家");
  expect(shown()).toContain("Steve");
  await press("白名單");
  for (const bad of ["ab", "@a", "a b c", "-abc", "中文名字"]) expect((await typeName(bad)).getAttribute("aria-invalid"), bad).toBe("true");
  expect(called("server_ask")).toHaveLength(0);
  await typeName("Nobody");
  expect(called("server_ask").at(-1)!.args.ask).toMatchObject({ do: "player", act: { act: "allow", name: "Nobody" } });
  await told({ told: { is: "answer", id: called("server_ask").at(-1)!.args.ask.id, error: "沒有這位玩家。請確認名稱有沒有打錯。" } });
  expect(shown()).toContain("沒有這位玩家");
  // 在遊戲裡改過：清單跟著更新。
  await press("知道了");
  world.players.allowed.push({ name: "FromGame" });
  await status({ players: [], lists: 1 });
  expect(shown()).toContain("FromGame");
});

test("玩家：停止時記下來；封鎖 OP、移除最後一位 OP 之前先說明；不支援 IPv6", async () => {
  add("a");
  await open();
  await enter("a");
  await press("玩家");
  await press("OP");
  await press("取消 OP");
  expect(shown()).toContain("最後一位 OP");
  expect(called("server_player_act")).toHaveLength(0);
  await press("取消");
  await press("封鎖");
  await typeName("Alex");
  expect(shown()).toContain("可能就是你自己");
  await press("封鎖");
  expect(called("server_player_act").at(-1)!.args.act).toEqual({ act: "ban", name: "Alex", reason: "", until: null });
  expect(shown()).toContain("下次啟動後套用");
  await press("封鎖 IP");
  await typeName("2001:db8::1");
  expect(shown()).toContain("不支援");
  expect(called("server_player_act")).toHaveLength(1);
  await press("紀錄");
  expect(shown()).toContain("設成 OP Alex　遊戲或主控台");
  expect(shown()).toContain("沒有做到：已經封鎖了。");
});

test("玩家：清單檔壞掉時說得出是哪一筆，確認之後才修", async () => {
  add("a");
  world.players.broken = [{ file: "whitelist.json", index: 1, who: "Bad", reason: "沒有 UUID，或格式不對" }, { file: "banned-players.json", index: null, who: "", reason: "檔案是空的" }];
  world.players.pending = [{ act: "op", name: "Steve" }];
  await open();
  await enter("a");
  await press("玩家");
  expect(shown()).toContain("第 2 筆（Bad）沒有 UUID");
  expect(shown()).toContain("設成 OP：Steve");
  await press("把封鎖的玩家換成空的");
  expect(shown()).toContain("以前封鎖的人都進得來了");
  expect(called("server_repair")).toHaveLength(0);
  await press("換成空的");
  expect(called("server_repair")[0].args).toEqual({ id: "a", file: "banned-players.json", remove: null });
  await press("移除壞掉的");
  await press("移除");
  expect(called("server_repair")[1].args).toEqual({ id: "a", file: "whitelist.json", remove: [1] });
});

test("世界：每一列的說明；執行中不能切換；刪除要先確認", async () => {
  const { card } = add("a", { condition: "kept", status: RUNNING });
  await open();
  await enter("a");
  await press("世界");
  for (const text of ["種子 -9007199254740993", "生存．普通", "還沒產生", "內容不完整", "5.0 GB", "使用中"]) expect(shown()).toContain(text);
  expect(button("切換過去")!.disabled && button("刪除")!.disabled).toBe(true);
  card.condition = "stopped";
  card.status = null;
  await told("gone");
  await press("切換過去");
  expect(called("server_world_switch")[0].args).toEqual({ id: "a", world: "新的" });
  await press("刪除");
  expect(shown()).toContain("資源回收筒");
  expect(called("server_world_delete")).toHaveLength(0);
  await press("刪除");
  expect(called("server_world_delete")[0].args).toEqual({ id: "a", world: "新的" });
});

test("世界：建立時送出世界專屬的設定，名稱不能用時說明", async () => {
  add("a");
  await open();
  await enter("a");
  await press("世界");
  await press("建立新的世界");
  expect(button("建立")!.disabled).toBe(true);
  await fill("名稱", "CON");
  world.answers.server_world_create = () => Promise.reject("這個名稱不能當資料夾。");
  await press("建立");
  expect(shown()).toContain("這個名稱不能當資料夾");
  delete world.answers.server_world_create;
  await fill("名稱", "冒險");
  await fill("種子", "-5");
  await press("建立");
  expect(called("server_world_create").at(-1)!.args).toMatchObject({ name: "冒險", settings: { "level-seed": "-5", gamemode: "survival", hardcore: "false" } });
});

test("死亡紀錄：中文、座標可以複製、查不到就說明", async () => {
  add("a");
  await open();
  await enter("a");
  await press("死亡紀錄");
  expect(shown()).toContain("Alex 摔死了");
  expect(shown()).toContain("地獄");
  expect(shown()).toContain("查不到座標");
  await press("1 -2 3");
  expect(navigator.clipboard.writeText).toHaveBeenCalledWith("1 -2 3");
});

test("用量只有看得到的時候才查", async () => {
  vi.useFakeTimers({ toFake: ["setInterval", "performance"] });
  add("a", { condition: "kept", status: RUNNING });
  await open();
  await enter("a");
  await status({});
  const count = () => called("server_usage").length;
  await vi.advanceTimersByTimeAsync(4000);
  await settle();
  const before = count();
  expect(before).toBeGreaterThan(0);
  // 4 秒的 CPU 時間分給 2 秒、4 個核心：50%。
  expect(shown()).toContain("CPU 50%");
  expect(shown()).toContain("3072 MB");
  await press("主控台");
  await vi.advanceTimersByTimeAsync(10_000);
  expect(count()).toBe(before);
  await press("總覽");
  document.querySelector<HTMLElement>("#panel-servers")!.hidden = true;
  await vi.advanceTimersByTimeAsync(10_000);
  expect(count()).toBe(before);
});

test("不讓電腦睡眠和自動重開預設關閉，改了才送出", async () => {
  add("a");
  await open();
  await enter("a");
  await press("設定");
  expect(box("當掉後自動重開").checked).toBe(false);
  expect(shown()).toContain("闔上筆電");
  box("當掉後自動重開").click();
  await press("存檔");
  expect(called("server_configure").at(-1)!.args).toEqual({ id: "a", machine: { memory_mb: 4096, java: null, awake: "off", restart: true } });
  expect(called("server_save_settings")).toHaveLength(0);
});

test("等待重開時可以現在重開或不要重開；放棄之後說明原因", async () => {
  const fake = add("a", { condition: "kept", status: RUNNING });
  await open();
  await enter("a");
  await status({ state: "waiting", again: Math.floor(Date.now() / 1000) + 60 });
  expect(shown()).toContain("等待重開");
  await press("現在重開");
  expect(called("server_ask").at(-1)!.args.ask.do).toBe("restart");
  await press("不要重開");
  expect(called("server_ask").at(-1)!.args.ask.do).toBe("stop");
  fake.card.condition = "stopped";
  fake.card.status = null;
  fake.events = [{ time: 3, what: "gave_up", detail: "一小時內已經重開 3 次" }, { time: 2, what: "crashed", detail: "結束代碼 1" }];
  fake.last = "最後一行";
  await told("gone");
  expect(shown()).toContain("不再自動重開：一小時內已經重開 3 次");
  expect(shown()).toContain("上次自己當掉了");
});

test("資料包：說明狀態；停止時記下來，執行中送給伺服器並照它說的顯示", async () => {
  const { card } = add("a");
  await open();
  await enter("a");
  await press("資料包與資源包");
  for (const text of ["第一個", "不支援這個遊戲版本", "已經產生的地形不會改變", "裡面沒有 pack.mcmeta"]) expect(shown()).toContain(text);
  await press("停用");
  expect(called("server_pack_later")[0].args.act).toEqual({ pack: "disable", name: "a.zip" });
  await press("往後");
  expect(called("server_pack_later")[1].args.act).toEqual({ pack: "move", name: "a.zip", after: "file/b.zip" });
  await press("往前");
  expect(called("server_pack_later")[2].args.act).toEqual({ pack: "move", name: "b.zip", after: "vanilla" });

  await press("移除");
  expect(shown()).toContain("資源回收筒");
  expect(called("server_pack_remove")).toHaveLength(0);
  await press("取消");
  card.condition = "kept";
  card.status = RUNNING;
  await press("返回");
  await enter("a");
  await status({});
  await press("資料包與資源包");
  await told({ told: { is: "packs", enabled: ["vanilla", "file/b.zip"] } });
  await press("啟用");
  expect(called("server_ask").at(-1)!.args.ask).toMatchObject({ do: "pack", act: { pack: "enable", name: "a.zip" } });
});

test("資源包：按了檢查才連線；換網址之後要重新檢查；清空時一起清掉", async () => {
  add("a");
  world.values["resource-pack"] = "https://old/a.zip";
  await open();
  await enter("a");
  await press("資料包與資源包");
  expect(shown()).toContain("先看地圖或模組的授權");
  const field = [...document.querySelectorAll<HTMLInputElement>("input")].find((input) => input.placeholder.includes("直接下載"))!;
  const type = (value: string) => { field.value = value; field.dispatchEvent(new Event("input")); };
  type("https://new/b.zip");
  expect(called("server_check_resource")).toHaveLength(0);
  expect(button("使用這個資源包")!.disabled).toBe(true);
  await press("檢查");
  expect(button("使用這個資源包")!.disabled).toBe(false);
  type("https://new/c.zip");
  expect(button("使用這個資源包")!.disabled).toBe(true);
  world.answers.server_check_resource = () => Promise.reject({ kind: "failed", message: "這是一個網頁，不是檔案。" });
  await press("檢查");
  expect(shown()).toContain("這是一個網頁");
  delete world.answers.server_check_resource;
  await press("檢查");
  await press("使用這個資源包");
  expect(called("server_set_resource").at(-1)!.args).toEqual({ id: "a", url: "https://new/c.zip", sha1: "a".repeat(40), uuid: "u-u-i-d" });
  await press("不用資源包");
  expect(called("server_set_resource").at(-1)!.args).toEqual({ id: "a", url: null, sha1: null, uuid: null });
});

const hosting = async (map: string | null) => {
  world.map = map;
  await open();
  enableHosting(() => {});
  hostMap("D:\\匯出 的\\冒險地圖-中文.zip");
  await settle();
};

test("用翻譯好的地圖開伺服器：先填好，常用設定預設都不勾，勾了哪些只改哪些", async () => {
  await hosting("1.21.8");
  expect(document.querySelector<HTMLInputElement>("input[type=text]")!.value).toBe("冒險地圖-中文");
  expect(shown()).toContain("1.21.8");
  const checks = [...document.querySelectorAll<HTMLInputElement>("input[type=checkbox]")];
  expect(checks.map((check) => check.checked)).toEqual([false, false, false]);
  box("指令方塊有作用").click();
  await press("建立");
  expect(called("server_create")[0].args.wish).toMatchObject({ name: "冒險地圖-中文", version: "1.21.8" });
  expect(called("server_world_import")[0].args).toMatchObject({ id: "new", path: "D:\\匯出 的\\冒險地圖-中文.zip", name: "冒險地圖-中文" });
  expect(called("server_world_switch")[0].args).toEqual({ id: "new", world: "冒險地圖-中文" });
  expect(called("server_save_settings").map(({ args }) => args.changes)).toEqual([{ "enable-command-block": "true" }]);
});

test("地圖的版本：沒有指令方塊的欄位就不顯示；太舊、太新、看不出來都說明", async () => {
  await hosting("1.21.11");
  expect(shown()).not.toContain("指令方塊有作用");
  expect(shown()).toContain("附有資源包");
  // 選比世界舊的版本：不能繼續。
  [...document.querySelectorAll<HTMLButtonElement>("button")].find((node) => node.textContent === "1.21.11")!.click();
  await settle();
  [...document.querySelectorAll<HTMLElement>("[role=option]")].find((node) => node.textContent === "1.21.8")!.click();
  await settle();
  expect(shown()).toContain("不能用比較舊的 1.21.8 開啟");
  expect(button("建立")!.disabled).toBe(true);
  world.map = "1.19.3";
  hostMap("D:\\old");
  await settle();
  expect(shown()).toContain("沒有相同的版本可以選");
  expect(button("建立")!.disabled).toBe(false);
  world.map = null;
  hostMap("D:\\unknown");
  await settle();
  expect(shown()).toContain("看不出這個世界是哪個版本");
});

test("送到伺服器：版本不同、沒有伺服器、沒有人在線上都不送，並說明原因", async () => {
  await sendDialog("/give @p a", "1.21.11");
  expect(shown()).toContain("沒有執行中的伺服器");
  document.querySelectorAll("dialog").forEach((node) => node.remove());
  const { card } = add("a", { condition: "kept", status: { ...RUNNING, players: [] }, version: "26.4.1" });
  await sendDialog("/give @p a", "1.21.11");
  expect(shown()).toContain("執行中的是 26.4.1，指令是 1.21.11");
  document.querySelectorAll("dialog").forEach((node) => node.remove());
  card.version = "1.21.11";
  await sendDialog("/give @p a", "1.21.11");
  expect(shown()).toContain("現在沒有人在線上");
  expect(button("送出")!.disabled).toBe(true);
  expect(called("server_ask")).toHaveLength(0);
  document.querySelectorAll("dialog").forEach((node) => node.remove());

  card.status = { ...RUNNING, players: ["Alex", "Steve"] };
  await sendDialog("/setblock ~ ~ ~2 b", "1.21.11");
  expect(shown()).toContain("會蓋掉玩家旁邊的方塊");
  await press("送出");
  expect(called("server_ask").at(-1)!.args.ask).toEqual({ do: "deliver", id: 1, command: "/setblock ~ ~ ~2 b", version: "1.21.11", to: "Alex" });
  await told({ told: { is: "answer", id: 1, error: "這位玩家現在不在線上。" } });
  expect(shown()).toContain("這位玩家現在不在線上");
  await press("送出");
  await told({ told: { is: "answer", id: 1, error: null } });
  expect(document.querySelector("dialog")).toBeNull();
});

/** 打開下拉選單，選一個。 */
const choose = async (now: string, next: string) => {
  [...document.querySelectorAll<HTMLButtonElement>("button")].filter((node) => node.textContent === now).at(-1)!.click();
  await settle();
  const option = [...document.querySelectorAll<HTMLElement>("[role=option]")].find((node) => node.textContent === next);
  expect(option, `找不到選項「${next}」`).toBeDefined();
  option!.dispatchEvent(new PointerEvent("pointerup", { bubbles: true }));
  option!.click();
  await settle();
};
const tick = async (label: string) => {
  const box = [...document.querySelectorAll<HTMLElement>("[role=checkbox], label, button")].find((node) => node.textContent?.startsWith(label));
  expect(box, `找不到「${label}」`).toBeDefined();
  (box!.querySelector<HTMLElement>("input") ?? box!).click();
  await settle();
};

test("種類：預設是原版；Paper 沒有的版本不列，測試版和匿名統計都要自己勾", async () => {
  await open();
  await press("建立伺服器");
  expect(called("server_paper_versions")).toHaveLength(0);
  await choose("原版", "Paper");
  expect(shown()).toContain("沒有 Paper 的版本：1.21.8");
  expect(shown()).toContain("這個遊戲版本的 Paper 還沒有穩定版");
  expect(button("建立")!.disabled).toBe(true);
  await tick("使用測試版（第 90 版）");
  expect(shown()).toContain("測試版可能弄壞世界");
  expect(button("建立")!.disabled).toBe(false);
  // 換了版本，剛才的勾選不算。
  await choose("26.4.1", "1.21.11");
  expect(shown()).toContain("穩定版：第 133 版");
  await press("建立");
  expect(called("server_create")[0].args.wish).toMatchObject({ core: "paper", version: "1.21.11", test_build: false, statistics: false });
});

test("種類：查不到 Paper 時說明，並留在原版；Fabric 不連到 PaperMC", async () => {
  world.answers.server_paper_versions = () => Promise.reject("沒有網路。");
  await open();
  await press("建立伺服器");
  await choose("原版", "Paper");
  expect(shown()).toContain("沒有網路。");
  await press("知道了");
  world.calls.length = 0;
  await choose("原版", "Fabric");
  expect(shown()).toContain("Fabric 的檔案從 FabricMC 下載");
  await press("建立");
  expect(called("server_create")[0].args.wish).toMatchObject({ core: "fabric", version: "26.4.1" });
  expect(called("server_paper_builds")).toHaveLength(0);
});

test("換種類：說明回不去和會消失的東西，確認之後才做；沒有備份成功就說明", async () => {
  add("a", { core: "fabric" });
  await open();
  await enter("a");
  await press("備份");
  await press("換成 原版");
  expect(shown()).toContain("現在有 2 個模組，換過去之後不會載入");
  await press("取消");
  await press("換成 Paper");
  expect(shown()).toContain("之後不能直接換回原版或 Fabric");
  expect(called("server_switch_core")).toHaveLength(0);
  world.answers.server_switch_core = () => Promise.reject({ kind: "failed", message: "備份沒有成功，所以沒有換（x）。" });
  await tick("傳送匿名統計");
  await press("備份並更換");
  expect(called("server_switch_core")[0].args).toMatchObject({ id: "a", core: "paper", testBuild: false, statistics: true });
  expect(shown()).toContain("備份沒有成功，所以沒有換");
});

test("Paper：不提供換成別的；有新的才更新，按了才查；設定檔用記事本開啟", async () => {
  add("a", { core: "paper" });
  world.build = 130;
  await open();
  await enter("a");
  await press("備份");
  expect(shown()).toContain("現在是 Paper 1.21.11（第 130 版）");
  expect(shown()).toContain("不能直接當單人世界用");
  expect(button("換成 原版")).toBeUndefined();
  expect(called("server_paper_newer")).toHaveLength(0);
  await press("檢查 Paper 更新");
  expect(shown()).toContain("已經是最新的 Paper");
  world.answers.server_paper_newer = () => ({ number: 133, stable: true });
  await press("檢查 Paper 更新");
  expect(shown()).toContain("第 130 版 → 第 133 版");
  await press("備份並更新");
  expect(called("server_update_paper")).toHaveLength(1);
  await press("spigot.yml");
  expect(called("server_open_paper_file")[0].args).toEqual({ id: "a", file: "spigot.yml" });
  await press("官方說明");
  expect(called("server_show_page")[0].args).toEqual({ page: "paper_migration" });
});

test("剛換過種類：說得出可以換回什麼", async () => {
  add("a", { core: "paper" });
  world.previous = { version: "1.21.11", core: "vanilla", build: null };
  await open();
  await enter("a");
  await press("備份");
  expect(button("檢查 Paper 更新")!.disabled).toBe(true);
  await press("換回 原版 1.21.11");
  await press("換回去");
  expect(called("server_go_back")).toHaveLength(1);
});

test("模組：每一種都有說明；第一次加入先說明風險；執行中不能改", async () => {
  add("v");
  const fake = add("a", { core: "fabric" });
  await open();
  await enter("v");
  expect(button("模組")!.hidden, "原版沒有這一頁").toBe(true);
  await press("返回");
  await enter("a");
  await press("模組");
  for (const text of ["自編 模組", "遊戲版本 >=1.21", "還缺：fabric-api", "還沒有裝", "只能裝在玩家自己的電腦", "檔案壞了，不是 jar。"]) expect(shown()).toContain(text);
  await press("Fabric API 的頁面");
  expect(called("server_show_page")[0].args).toEqual({ page: "fabric_api" });
  world.answers.pick_files = () => ["D:\\a.jar", "D:\\b.jar"];
  await press("加入模組");
  expect(shown()).toContain("會用你的權限在這台電腦上執行");
  expect(called("pick_files")).toHaveLength(0);
  await press("我知道了");
  expect(called("server_addon_add")[0].args).toEqual({ id: "a", paths: ["D:\\a.jar", "D:\\b.jar"] });
  // 說明過就直接選。
  await press("加入模組");
  expect(called("server_addon_add")).toHaveLength(2);
  await press("停用");
  expect(called("server_addon_toggle")[0].args).toEqual({ id: "a", file: "api.jar", on: false });
  await press("移除");
  expect(called("server_addon_remove")).toHaveLength(0);
  await press("移除");
  expect(called("server_addon_remove")[0].args).toEqual({ id: "a", file: "api.jar" });
  fake.card.condition = "kept";
  fake.card.status = RUNNING;
  await press("返回");
  await enter("a");
  await press("模組");
  expect(shown()).toContain("請先停止伺服器");
  for (const label of ["加入模組", "停用", "移除"]) expect(button(label)!.disabled, label).toBe(true);
});

test("Paper 的這一頁叫外掛，沒有翻譯按鈕", async () => {
  add("a", { core: "paper" });
  await open();
  await enter("a");
  await press("外掛");
  expect(shown()).toContain("plugins 資料夾");
  expect(button("加入外掛")).toBeDefined();
  expect(button("翻譯這些模組")).toBeUndefined();
});

test("模組不相容：說得出是哪一個", async () => {
  const fake = add("a", { core: "fabric" });
  fake.events = [{ time: 1, what: "failed", detail: "1", trouble: "mods", mods: ["Mod 'A' (a) 1.0 requires any version of b, which is missing!"] }];
  await open();
  await enter("a");
  expect(shown()).toContain("模組或外掛不相容");
  expect(shown()).toContain("requires any version of b");
});
