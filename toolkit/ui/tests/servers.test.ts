// 伺服器分頁：清單、建立、EULA、總覽、主控台，以及關閉視窗前的說明。
//
// 背景程序由假的後端扮演；真的程序在 crates/server 的測試裡。
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { BackupPlan, ServerAddon, ServerBackup, ServerBackups, ServerCard, ServerEvent, ServerField, ServerHeard, ServerPacks, ServerPlayers, ServerProblem, ServerStatus } from "../src/api";
import { tabs } from "../src/kit";
import { output } from "../src/tools/items/shared/shell";
import { servers } from "../src/tools/servers";
import { askBeforeClosing } from "../src/tools/servers/closing";
import { enableHosting, hostMap } from "../src/tools/servers/host";
import { sendDialog } from "../src/tools/servers/send";
import { problemText, timeText } from "../src/tools/servers/words";
import { beforeClosing, guardWindow, keep } from "../src/tools/shared/unsaved";

interface Fake { card: ServerCard; problems: ServerProblem[]; events: ServerEvent[]; last: string }
let world: {
  servers: Map<string, Fake>; lan: string | null; calls: { name: string; args: any }[];
  values: Record<string, string>; running: Record<string, string>; plan: BackupPlan; saved: ServerBackup[]; players: ServerPlayers; packs: ServerPacks; map: string | null;
  addons: ServerAddon[]; build: number | null; previous: ServerBackups["previous"];
  answers: Record<string, (args: any) => unknown>; out: { send(heard: ServerHeard): void; run: string; after: number }[];
};
const called = (name: string) => world.calls.filter((call) => call.name === name);
const RUNNING: ServerStatus = { state: "running", since: 0, stuck: false, players: [] };
const add = (id: string, more: Partial<ServerCard> = {}, problems: ServerProblem[] = []): Fake => {
  const fake: Fake = { card: { id, name: `伺服器 ${id}`, version: "1.21.11", core: "vanilla", condition: "stopped", status: null, problem: null, port: 25570, ...more }, problems, events: [], last: "" };
  world.servers.set(id, fake);
  return fake;
};

const COMMANDS: Record<string, (args: any) => unknown> = {
  server_list: () => [...world.servers.values()].map(({ card }) => structuredClone(card)),
  server_choices: () => ({ versions: ["26.4.1", "1.21.11", "1.21.8"], memory_mb: 4096, total_mb: 16384, command_blocks: ["1.21.8"], data_versions: { "26.4.1": 5141, "1.21.11": 4671, "1.21.8": 4440 } }),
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
  server_place: () => ({ lan: world.lan, port: 25570, allowed: null, files: "D:\\伺服器" }),
  server_remove: ({ id }) => { world.servers.delete(id); },
  server_settings: () => ({
    groups: [{ title: "玩法", fields: FIELDS }], values: { ...world.values }, secrets: ["rcon.password"], others: ["my-key"], stamp: "s1",
    running: world.running, memory_mb: 4096, total_mb: 16384, java: null, awake: "off", restart: false, has_icon: false,
  }),
  server_save_settings: ({ changes }) => { Object.assign(world.values, changes); },
  server_icon: () => new ArrayBuffer(0),
  server_backups: () => ({ plan: world.plan, folder: "D:\\備份", synced: false, world: "world", saved: world.saved, core: [...world.servers.values()][0].card.core, build: world.build, previous: world.previous }),
  server_paper_versions: () => ["26.4.1", "1.21.11"],
  server_paper_builds: ({ version }) => (version === "26.4.1" ? { stable: null, test: { number: 90, stable: false } } : { stable: { number: 133, stable: true }, test: null }),
  server_paper_newer: () => null,
  server_paper_files: () => ["config/paper-global.yml", "spigot.yml"],
  server_addons: () => structuredClone(world.addons),
  server_backup_plan: ({ plan }) => { world.plan = plan; },
  server_newer: () => ["26.4.1", "26.4"],
  server_players: () => structuredClone(world.players),
  server_player_act: ({ act }) => !["allow", "op", "ban", "ban_ip"].includes(act.act),
  server_history: () => [{ time: 1, act: "op", who: "Alex", here: false }, { time: 2, act: "ban_ip", who: "", here: true, problem: "已經封鎖了。" }, { time: 3, act: "deliver", who: "", here: true }, { time: 4, act: "deliver", who: "Steve", here: true }],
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
  server_peek: () => ({ level: { data_version: ({ "1.19.3": 3218, "1.21.8": 4440, 快照: 4600, "1.21.11": 4671, "99.1": 9999 } as Record<string, number>)[world.map ?? ""] ?? null, version: world.map, name: null, mode: null, difficulty: null, hardcore: null, seed: null, played: null }, resources: world.map === "1.21.11" }),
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
    map: "1.21.11", build: null, previous: null,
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
  // 還在準備時畫面要說明，也不能再按一次。
  let ready = () => {};
  const start = COMMANDS.server_start;
  world.answers.server_start = (args) => new Promise<void>((resolve) => (ready = resolve)).then(() => start(args));
  await press("啟動");
  expect(called("server_start")).toHaveLength(1);
  expect(shown()).toContain("準備啟動");
  expect(button("啟動")!.disabled).toBe(true);
  ready();
  await settle();
  expect(shown()).not.toContain("準備啟動");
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
    { what: "folder", path: "E:\\伺服器" }, { what: "jar", reason: "x" }, { what: "no_java", needs: 21 }, { what: "old_java", found: 17, needs: 21 }, { what: "missing_java" }, { what: "place", reason: "太長" },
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

test("世界不見了：先問過才讓遊戲產生全新的", async () => {
  const fake = add("a", {}, [{ what: "world_missing", world: "生存" }, { what: "port", port: 25565 }]);
  await open();
  await enter("a");
  expect(shown()).toContain("找不到世界「生存」");
  // 還有別的問題時，要先處理。
  await press("啟動");
  expect(button("產生新的世界")).toBeUndefined();
  fake.problems = [{ what: "world_missing", world: "生存" }];
  await press("啟動");
  await press("取消");
  expect(called("server_start")).toHaveLength(0);
  await press("啟動");
  await press("產生新的世界");
  expect(called("server_start")).toHaveLength(1);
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
  await status({ state: "stopping", starting: true });
  expect(shown()).toContain("還在啟動，啟動完就會關閉");
  await status({ state: "stopping" });
  expect(shown()).toContain("正在存檔並關閉");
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

test("記憶體、位址和資料包的問題，說明的做法都對", async () => {
  const fake = add("a");
  await open();
  const see = async (event: Partial<(typeof fake.events)[number]>) => {
    fake.events = [{ time: 10, what: "failed", detail: "結束代碼 1", ...event }];
    await enter("a");
    const text = shown();
    await press("返回");
    return text;
  };
  expect(await see({ trouble: "heap" })).toContain("把記憶體調高");
  expect(await see({ trouble: "memory" })).toContain("把記憶體調低");
  expect(await see({ trouble: "address" })).toContain("清空");
  const pack = await see({ trouble: "pack", mods: ["壞的 包.zip"] });
  expect(pack).toContain("移除它再啟動");
  expect(pack).toContain("壞的 包.zip");
  // 執行中當掉的也說得出是記憶體。
  expect(await see({ what: "crashed", trouble: "heap" })).toContain("把記憶體調高");
  expect(await see({ what: "crashed", trouble: "hung" })).toContain("卡住太久沒有反應");
});

test("停止時正在備份的伺服器，不說成啟動中", async () => {
  add("a", { condition: "kept", status: null });
  await open();
  expect(shown()).toContain("忙碌中");
  await enter("a");
  expect(shown()).toContain("正在備份、還原，或準備啟動");
  expect(shown()).not.toContain("啟動中");
});

test("自動存檔被 save-off 關著時，一直提醒", async () => {
  add("a", { condition: "kept", status: RUNNING });
  await open();
  await enter("a");
  await status({ held: true });
  expect(shown()).toContain("自動存檔現在是關著的");
  expect(shown()).toContain("save-on");
  await status({});
  expect(shown()).not.toContain("自動存檔現在是關著的");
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

test("設定：兩行的說明改幾個字，換行還在；照檔案的寫法打也可以", async () => {
  add("a");
  world.values.motd = "第一行\n第二行";
  FIELDS.push({ key: "motd", name: "伺服器清單上的說明", kind: "text" });
  try {
    await open();
    await enter("a");
    await press("設定");
    const type = async (text: string) => {
      const area = document.querySelector<HTMLTextAreaElement>("textarea")!;
      area.value = text;
      area.dispatchEvent(new Event("input"));
      await press("存檔");
    };
    expect(document.querySelector("textarea")!.value).toBe("第一行\n第二行");
    await type("第一行\n第二行！");
    expect(called("server_save_settings").at(-1)!.args.changes).toEqual({ motd: "第一行\n第二行！" });
    await type("\\u00A7a甲\\n乙");
    expect(called("server_save_settings").at(-1)!.args.changes).toEqual({ motd: "§a甲\n乙" });
  } finally { FIELDS.pop(); }
});

test("資料包：停止時剛加入的，說下次啟動時會啟用，也可以先停用", async () => {
  add("a");
  world.packs = { ...world.packs, enabled: ["vanilla"], disabled: ["file/b.zip"], packs: world.packs.packs.slice(0, 2) };
  await open();
  await enter("a");
  await press("資料包與資源包");
  const row = (name: string) => [...document.querySelectorAll(".kit-row")].find((node) => node.textContent?.startsWith(name))!.textContent;
  expect(row("a.zip")).toContain("下次啟動時會啟用停用");
  expect(row("b.zip")).toContain("停用啟用");
  await press("停用");
  expect(called("server_pack_later").at(-1)!.args.act).toEqual({ pack: "disable", name: "a.zip" });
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
  ({ file: "world-1.zip", world: "world", version: "1.21.11", core: "vanilla", time: 1_798_000_000, manual: false, size: 5e6, local: "D:\\備份\\a.zip", cloud: null, here: true, there: false, ...more });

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
  expect(shown(), "`/give @a` 沒有名稱").toContain("送東西給全部的人　AnvilKit");
  expect(shown()).toContain("送東西給 Steve　AnvilKit");
});

test("玩家：在外面開啟時不送出，說明要去哪裡改；停止時收手機版的名稱", async () => {
  const { card } = add("a", { condition: "outside" });
  await open();
  await enter("a");
  await press("玩家");
  await press("封鎖");
  expect(shown()).toContain("請在它的主控台做");
  await press("解除");
  expect(shown()).toContain("沒有做到：解除封鎖：Rude");
  expect(called("server_player_act")).toHaveLength(0);
  await press("知道了");
  card.condition = "stopped";
  await press("返回");
  await enter("a");
  await press("玩家");
  expect(shown()).not.toContain("請在它的主控台做");
  await press("白名單");
  for (const bad of [".", "..abc", "@a", ".a b", ".abcdefghijklmnop"]) await typeName(bad);
  expect(called("server_player_act")).toHaveLength(0);
  await typeName(".Steve");
  expect(called("server_player_act").at(-1)!.args.act).toEqual({ act: "allow", name: ".Steve" });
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
  // 每一列都有自己的名稱，按鈕和名稱在同一列。
  expect(button("刪除")!.closest("[role=group]")!.ariaLabel).toBe("新的");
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

const CUT_SHORT: ServerEvent[] = [{ time: 2, what: "cut_short", detail: "Windows 要登出或關機" }, { time: 1, what: "ready" }];

test("總覽：關機或停電時沒存完，要說出來", async () => {
  add("a").events = CUT_SHORT;
  await open();
  await enter("a");
  expect(shown()).toContain("上次沒有正常停止");
  expect(shown()).toContain("沒有正常停止，最後的改變可能沒有存到：Windows 要登出或關機");
});

test("總覽：關閉途中當掉，不說成關機或停電", async () => {
  add("a").events = [{ time: 2, what: "cut_short", detail: "結束代碼 5" }, { time: 1, what: "ready" }];
  await open();
  await enter("a");
  expect(shown()).toContain("上次沒有正常停止（結束代碼 5）");
  expect(shown()).not.toContain("Windows 關機或停電");
});

test("總覽：失去控制之後自己結束的，不說成關機或停電", async () => {
  add("a").events = [{ time: 2, what: "lost_ended" }, { time: 1, what: "ready" }];
  await open();
  await enter("a");
  expect(shown()).toContain("失去控制的伺服器結束了，不確定有沒有存完");
  expect(shown()).not.toContain("上次沒有正常停止");
});

test("總覽：沒存完之後又正常停止過，就不再提醒", async () => {
  add("a").events = [{ time: 4, what: "stopped" }, { time: 3, what: "ready" }, ...CUT_SHORT];
  await open();
  await enter("a");
  expect(shown()).toContain("沒有正常停止，最後的改變可能沒有存到");
  expect(shown()).not.toContain("上次沒有正常停止");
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

const kept = async (tab: string) => {
  const { card } = add("a");
  card.condition = "kept";
  card.status = { ...RUNNING };
  await open();
  await enter("a");
  await status({});
  if (tab) await press(tab);
  return card;
};
const wait = (ms: number) => new Promise((done) => setTimeout(done, ms)).then(settle);

test("資料包：這一次的備份失敗就不加入，並說明原因", async () => {
  await kept("資料包與資源包");
  world.answers.pick_path = () => "D:\\新的.zip";
  await press("加入 zip");
  await press("加入");
  const asked = called("server_ask").find(({ args }) => args.ask.do === "backup")!;
  await told({ told: { is: "answer", id: asked.args.ask.id, error: null } } as unknown as ServerHeard);
  await status({ saving: 10 });
  await wait(400);
  world.servers.get("a")!.events.unshift({ time: 9_999_999_999, what: "backup_failed", detail: "放備份的磁碟空間不夠" } as ServerEvent);
  await status({});
  await wait(400);
  expect(called("server_ask").some(({ args }) => args.ask.do === "backup")).toBe(true);
  expect(called("server_pack_add")).toHaveLength(0);
  expect(shown()).toContain("放備份的磁碟空間不夠");
  expect(shown()).not.toContain("加入好了");
});

/** 執行中按了「加入」，備份已經開始。上一次的結果不能算在這一次。 */
const packing = async () => {
  await kept("資料包與資源包");
  const { events } = world.servers.get("a")!;
  events.push({ time: 1, what: "backed_up", detail: "上一次.zip" });
  world.answers.pick_path = () => "D:\\新的.zip";
  world.answers.server_ask = ({ ask }) => { setTimeout(() => world.out.at(-1)!.send({ told: { is: "answer", id: ask.id, error: ask.do === "pack" ? packError : null } })); };
  await press("加入 zip");
  await press("加入");
  await status({ saving: 10 });
  await wait(300);
  return events;
};
let packError: string | null = null;

test("資料包：備份好了才加入；沒有啟用成功時不說加入好了", async () => {
  packError = null;
  const events = await packing();
  expect(called("server_pack_add")).toHaveLength(0);
  events.unshift({ time: 2, what: "backed_up", detail: "這一次.zip" });
  await status({});
  await wait(300);
  expect(called("server_pack_add")).toHaveLength(1);
  expect(shown()).toContain("加入好了");

  document.querySelector(".kit-toasts")!.replaceChildren();
  packError = "伺服器找不到這個資料包。";
  await press("加入 zip");
  await press("加入");
  events.unshift({ time: 3, what: "backed_up", detail: "再一次.zip" });
  await wait(600);
  expect(called("server_pack_add")).toHaveLength(2);
  expect(shown()).toContain("伺服器找不到這個資料包");
  expect(shown()).not.toContain("加入好了");
});

test("資料包：備份途中斷線或離開就不加入", async () => {
  packError = null;
  await packing();
  world.answers.server_open = () => Promise.reject("連不上。");
  await told("gone");
  await wait(300);
  expect(called("server_pack_add")).toHaveLength(0);
  expect(shown()).toContain("連線中斷");
  document.querySelector("dialog")!.close();
  delete world.answers.server_open;

  document.body.replaceChildren();
  world.servers.clear();
  await packing();
  await press("返回");
  await wait(300);
  expect(called("server_pack_add")).toHaveLength(0);
  expect(document.querySelector("dialog")).toBeNull();
  expect(shown()).toContain("沒有加入資料包");
});

test("備份：執行中的備份失敗會說明；自己取消的不用", async () => {
  await kept("備份");
  const { events } = world.servers.get("a")!;
  world.answers.server_ask = ({ ask }) => { setTimeout(() => world.out.at(-1)!.send({ told: { is: "answer", id: ask.id, error: null } })); };
  const fail = async (cancel: boolean, detail: string) => {
    await press("馬上備份");
    await status({ saving: 10 });
    if (cancel) await press("取消備份");
    events.unshift({ time: 1, what: "backup_failed", detail });
    await status({});
    await wait(300);
  };
  await fail(true, "取消了");
  expect(document.querySelector("dialog")).toBeNull();
  await fail(false, "磁碟滿了");
  expect(document.querySelector("dialog")!.textContent).toContain("磁碟滿了");
});

test("用地圖開伺服器之前，沒存的設定要先問", async () => {
  add("a");
  await open();
  enableHosting(() => {});
  await enter("a");
  await press("設定");
  const field = [...document.querySelectorAll<HTMLInputElement>("input")].find((input) => input.value === "20")!;
  field.value = "33";
  field.dispatchEvent(new Event("input"));
  await settle();
  hostMap("D:\\地圖.zip");
  await settle();
  expect(document.querySelector("dialog") !== null || [...document.querySelectorAll<HTMLInputElement>("input")].some((input) => input.value === "33"), "修改不見了，也沒有問").toBe(true);
  await press("放棄修改");
  expect(document.querySelector<HTMLInputElement>("input[type=text]")!.value).toBe("地圖");
});

test("資料包：停在這一頁啟動，完成後按鈕能按", async () => {
  add("a");
  await open();
  await enter("a");
  await press("資料包與資源包");
  await press("啟動");
  await status({ state: "starting" });
  await status({ state: "running" });
  await settle();
  expect(called("server_ask").some(({ args }) => args.ask.do === "packs"), "沒有問啟用了哪些").toBe(true);
});

test("總覽：自動存檔沒有恢復、備份還沒放到雲端時有警告", async () => {
  await kept("");
  await status({ autosave_off: true, not_in_cloud: 2 });
  const page = [...document.querySelectorAll<HTMLElement>("[role=tabpanel], .kit-page")].filter((node) => !node.closest("[hidden]")).map((node) => node.textContent).join();
  expect(page + shown()).toContain("自動存檔");
  expect(shown()).toContain("有 2 份還沒放到雲端");
});

test("備份：取消選同步資料夾之後，選單回到本機", async () => {
  add("a");
  await open();
  await enter("a");
  await press("備份");
  world.answers.pick_path = () => null;
  await press("本機");
  [...document.querySelectorAll<HTMLElement>("[role=option]")].find((node) => node.textContent?.startsWith("雲端硬碟"))!.click();
  await settle();
  expect(world.plan.to).toBe("local");
  expect(button("雲端硬碟（同步資料夾）"), "選單顯示雲端，實際是本機").toBeUndefined();
});

test("地圖比支援的版本都新時不能建立", async () => {
  await hosting("99.1");
  expect(shown()).not.toContain("會升級到");
  expect(shown()).toContain("這個世界是 99.1 存的");
  expect(button("建立")!.disabled).toBe(true);
});

test("地圖是快照存的：選最接近而且開得了的版本", async () => {
  await hosting("快照");
  expect(shown()).toContain("會升級到 1.21.11");
  expect(button("建立")!.disabled).toBe(false);
  await choose("1.21.11", "1.21.8");
  expect(button("建立")!.disabled).toBe(true);
});

/** 手動完成的回答。 */
const later = <T>() => {
  let [done, failed] = [(_: T) => {}, (_: unknown) => {}];
  const promise = new Promise<T>((yes, no) => { [done, failed] = [yes, no]; });
  return { promise, done, failed };
};
const type = async (field: HTMLInputElement, value: string) => {
  field.value = value;
  field.dispatchEvent(new Event("input"));
  await settle();
};
const field = (value: string) => [...document.querySelectorAll<HTMLInputElement>("input")].find((input) => input.value === value)!;
/** 停止中的伺服器，打開其中一頁。 */
test("連接埠：清單和總覽都看得到；不是 25565 時提醒要一起輸入", async () => {
  add("b", { port: null, condition: "unusable", problem: "讀不懂" });
  await kept("總覽");
  expect(shown()).toContain("連接埠是 25570，後面的「:25570」要一起輸入");
  world.answers.server_place = () => ({ lan: world.lan, port: 25565, allowed: null, files: "D:\\x" });
  await status({});
  expect(shown()).toContain("不用另外輸入");
  expect(shown()).not.toContain("要一起輸入");
  await press("返回");
  expect(shown()).toContain("1.21.11．連接埠 25570");
  expect(shown().match(/連接埠/g), "讀不懂設定檔的不寫").toHaveLength(1);
});

test("白名單開著時，總覽說得出進得來的是誰；玩家頁可以關閉，先說明後果", async () => {
  await kept("總覽");
  expect(shown()).not.toContain("白名單開著");
  world.answers.server_place = () => ({ lan: world.lan, port: 25565, allowed: 0, files: "D:\\x" });
  await status({});
  expect(shown()).toContain("白名單開著，但是裡面沒有人");
  world.answers.server_place = () => ({ lan: world.lan, port: 25565, allowed: 3, files: "D:\\x" });
  await status({});
  expect(shown()).toContain("只有裡面的 3 個人和 OP 進得來");
  await press("玩家");
  world.players.whitelist = true;
  await status({ lists: 1 });
  expect(shown()).not.toContain("關閉白名單");
  await press("白名單");
  await press("關閉白名單");
  expect(shown()).toContain("知道位址的人都進得來");
  expect(asks("player")).toHaveLength(0);
  await press("關閉白名單");
  expect(asks("player").at(-1)!.args.ask).toMatchObject({ act: { act: "gate", on: false } });
});

const page = async (tab: string, more: Partial<ServerCard> = {}) => {
  const fake = add("a", more);
  await open();
  await enter("a");
  if (tab) await press(tab);
  return fake;
};

test("找不到 Java 時可以下載，下載好再檢查一次", async () => {
  add("a", {}, [{ what: "no_java", needs: 21 }]);
  await open();
  await enter("a");
  expect(shown()).toContain("找不到 Java 21");
  expect([...document.querySelectorAll("button")].some((node) => node.textContent?.includes("Java"))).toBe(true);
  world.answers.server_install_java = () => Promise.reject({ kind: "failed", message: "沒有網路。" });
  await press("下載 Java 21");
  expect(shown()).toContain("沒有網路");
  document.querySelector("dialog")!.close();
  world.answers.server_install_java = ({ id }) => { world.servers.get(id)!.problems = []; };
  await press("下載 Java 21");
  expect(called("server_install_java").at(-1)!.args.id).toBe("a");
  expect(shown()).toContain("準備好了，可以啟動");
});

test("伺服器的資料夾不見了：說是哪一個，接上之後可以再檢查一次", async () => {
  const fake = add("a", {}, [{ what: "folder", path: "E:\\伺服器" }]);
  await open();
  await enter("a");
  expect(shown()).toContain("找不到伺服器的資料夾「E:\\伺服器」");
  expect(shown()).not.toContain("EULA");
  fake.problems = [];
  await press("再檢查一次");
  expect(shown()).toContain("準備好了，可以啟動");
});

test("伺服器自己的檔案不見了：可以重新下載，好了就能啟動", async () => {
  add("a", {}, [{ what: "jar", reason: "找不到「server.jar」" }]);
  await open();
  await enter("a");
  expect(shown()).toContain("找不到「server.jar」");
  world.answers.server_download_again = () => Promise.reject({ kind: "failed", message: "沒有網路。" });
  await press("重新下載");
  expect(shown()).toContain("沒有網路");
  document.querySelector("dialog")!.close();
  world.answers.server_download_again = ({ id }) => { world.servers.get(id)!.problems = []; };
  await press("重新下載");
  expect(called("server_download_again").at(-1)!.args.id).toBe("a");
  expect(shown()).toContain("準備好了，可以啟動");
});

test("建立途中從地圖頁再開一次：留在進度畫面，做完再用那張地圖", async () => {
  const slow = later<string>();
  world.answers.server_create = () => slow.promise;
  await open();
  enableHosting(() => {});
  await press("建立伺服器");
  await press("建立");
  hostMap("D:\\地圖.zip");
  await settle();
  expect(shown()).toContain("正在建立");
  expect(shown()).toContain("再用剛才的地圖");
  add("new", { name: "第一個" });
  slow.done("new");
  await settle();
  // 換成地圖的表單，不會跳到第一個伺服器。
  expect(field("地圖")).toBeDefined();
  expect(button("返回")!.parentElement!.textContent).not.toContain("第一個");
});

test("建立途中從地圖頁再開一次：沒有建立成功時先問，填過的內容還在", async () => {
  const slow = later<string>();
  world.answers.server_create = () => slow.promise;
  await open();
  enableHosting(() => {});
  await press("建立伺服器");
  await type(document.querySelector<HTMLInputElement>("input[type=text]")!, "第一個");
  await press("建立");
  hostMap("D:\\地圖.zip");
  await settle();
  slow.failed({ kind: "failed", message: "沒有網路。" });
  await settle();
  expect(field("第一個")).toBeDefined();
  expect(shown()).toContain("沒有網路");
  await press("使用地圖");
  expect(field("地圖")).toBeDefined();
});

test("查版本時換了畫面，晚到的結果不會蓋掉畫面", async () => {
  const slow = later<unknown>();
  let first = true;
  world.answers.server_choices = () => {
    if (first) { first = false; return slow.promise; }
    return COMMANDS.server_choices({});
  };
  await open();
  enableHosting(() => {});
  await press("建立伺服器");
  hostMap("D:\\地圖.zip");
  await settle();
  slow.done(COMMANDS.server_choices({}));
  await settle();
  expect(field("地圖")).toBeDefined();
});

test("備份途中重畫，焦點留在「取消備份」", async () => {
  await kept("備份");
  await status({ saving: 10 });
  button("取消備份")!.focus();
  await status({ saving: 20 });
  expect(document.activeElement?.textContent).toBe("取消備份");
  expect(shown()).toContain("正在備份，20%");
});

test("備份途中重畫，總覽的位址和玩家的「踢出」也留著焦點", async () => {
  await kept("");
  await status({ saving: 10, players: ["Alex"] });
  for (const [tab, label] of [["總覽", "192.168.0.7:25570"], ["玩家", "踢出"]]) {
    await press(tab);
    button(label)!.focus();
    await status({ saving: 20, players: ["Alex"] });
    expect(document.activeElement?.textContent).toBe(label);
  }
});

test("總覽：已經執行多久、幾秒後重開，都會自己更新", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  await kept("");
  const now = Math.floor(Date.now() / 1000);
  await status({ since: now });
  expect(shown()).toContain("已經執行 0 分");
  await vi.advanceTimersByTimeAsync(125_000);
  expect.soft(shown()).toContain("已經執行 2 分");
  await status({ state: "waiting", again: Math.floor(Date.now() / 1000) + 300 });
  expect(shown()).toMatch(/大約 (300|299) 秒後重開/);
  await vi.advanceTimersByTimeAsync(60_000);
  expect(shown()).toMatch(/大約 2[34]\d 秒後重開/);
});

test("備份：沒有存成功時，不說已經存檔", async () => {
  await kept("備份");
  world.answers.server_backup_plan = () => Promise.reject("請先選同步資料夾。");
  await choose("每天", "每週");
  expect(shown()).toContain("請先選同步資料夾");
  expect(shown()).not.toContain("已經存檔");
});

test("換版本後，上方顯示新的版本", async () => {
  const { card } = await page("備份");
  world.answers.server_upgrade = ({ version }) => { card.version = version; };
  await press("換成新的版本");
  await press("備份並更換");
  await settle();
  const header = button("返回")!.parentElement!.textContent;
  expect(header).toContain("26.4.1");
  expect(header).not.toContain("1.21.11");
});

test("設定：切換世界後，圖示也重讀", async () => {
  await page("設定");
  const before = called("server_icon").length;
  await press("世界");
  await press("切換過去");
  expect(called("server_world_switch")).toHaveLength(1);
  await press("設定");
  expect(called("server_icon").length).toBeGreaterThan(before);
});

test("建立時可以選備份存到哪裡，預設是本機", async () => {
  await open();
  await press("建立伺服器");
  expect(shown()).toContain("備份存到哪裡");
  await press("建立");
  expect(called("server_create")[0].args.wish.backup?.to ?? "local").toBe("local");
});

test("建立時選雲端硬碟：要選同步資料夾，取消就回到本機", async () => {
  await open();
  await press("建立伺服器");
  world.answers.pick_path = () => null;
  await choose("本機", "雲端硬碟（同步資料夾）");
  expect(button("本機")).toBeDefined();
  world.answers.pick_path = () => "D:\\同步";
  await choose("本機", "雲端硬碟（同步資料夾）");
  expect(shown()).toContain("再放進 D:\\同步");
  await press("建立");
  expect(called("server_create")[0].args.wish.backup).toEqual({ to: "cloud_folder", cloud_folder: "D:\\同步" });
});

guardWindow();
const notice = vi.fn(async (_leave: () => void, _stay: () => void) => false);
beforeClosing(notice);
const closed = () => called("answer_close").some(({ args }) => args.close);

test("放棄沒存的設定之後，仍然說明伺服器還在執行", async () => {
  notice.mockClear();
  const stop = keep({ unsaved: () => true, save: async () => {}, what: "伺服器設定" });
  try {
    dispatchEvent(new Event("appclosing"));
    await settle();
    expect(notice).not.toHaveBeenCalled();
    await press("放棄並關閉");
    expect(notice).toHaveBeenCalledTimes(1);
    // 說明還開著時再按一次關閉，也走同一條路。
    const now = vi.spyOn(performance, "now").mockReturnValue(performance.now() + 1500);
    dispatchEvent(new Event("appclosing"));
    await settle();
    now.mockRestore();
    expect(notice).toHaveBeenCalledTimes(2);
  } finally { stop(); document.querySelector("dialog")?.close(); }
});

test("正在還原或換版本時關閉視窗：先問，可以繼續等，或取消後關閉", async () => {
  const slow = later<void>();
  world.answers.server_upgrade = () => slow.promise;
  await page("備份");
  await press("換成新的版本");
  await press("備份並更換");
  expect(document.querySelector("dialog")).not.toBeNull();
  dispatchEvent(new Event("appclosing"));
  await settle();
  expect(closed(), "做到一半就關閉了").toBe(false);
  const asking = () => [...document.querySelectorAll("dialog")].find((node) => node.textContent?.includes("還有工作沒有做完"));
  const answer = async (label: string) => { [...asking()!.querySelectorAll("button")].find((node) => node.textContent === label)!.click(); await settle(); };
  expect(asking()!.textContent).toContain("換遊戲版本");
  await answer("繼續等");
  expect(called("server_cancel")).toHaveLength(0);
  dispatchEvent(new Event("appclosing"));
  await settle();
  await answer("取消後關閉");
  expect(called("server_cancel")).toHaveLength(1);
  // 後端還在恢復原狀，等它停下來。
  expect(closed()).toBe(false);
  slow.failed({ kind: "cancelled" });
  await settle();
  expect(closed()).toBe(true);
});

test("取消後關閉：恢復原狀時出錯就不關，讓使用者看原因", async () => {
  const slow = later<void>();
  world.answers.server_upgrade = () => slow.promise;
  await page("備份");
  await press("換成新的版本");
  await press("備份並更換");
  dispatchEvent(new Event("appclosing"));
  await settle();
  [...document.querySelectorAll("button")].find((node) => node.textContent === "取消後關閉")!.click();
  slow.failed({ kind: "failed", message: "沒有恢復原狀。" });
  await settle();
  expect(closed()).toBe(false);
  expect(shown()).toContain("沒有恢復原狀");
});

test("加入資料包途中關閉視窗：先問；取消後關閉會取消備份，而且不加入", async () => {
  packError = null;
  const events = await packing();
  dispatchEvent(new Event("appclosing"));
  await settle();
  expect(closed(), "還沒加入就關閉了").toBe(false);
  expect(shown()).toContain("加入資料包");
  await reply("取消後關閉");
  expect(asks("cancel_backup")).toHaveLength(1);
  expect(closed()).toBe(false);
  events.unshift({ time: 2, what: "backup_failed", detail: "已經取消" });
  await status({});
  await wait(300);
  expect(called("server_pack_add")).toHaveLength(0);
  expect(document.querySelector("dialog")).toBeNull();
  expect(closed()).toBe(true);
});

test("加入資料包時正在複製，關閉視窗也先問，取消的是複製", async () => {
  const slow = later<unknown>();
  await page("資料包與資源包");
  world.answers.pick_path = () => "D:\\新的.zip";
  world.answers.server_pack_add = () => slow.promise;
  await press("加入 zip");
  await press("加入");
  dispatchEvent(new Event("appclosing"));
  await settle();
  expect(closed()).toBe(false);
  await reply("取消後關閉");
  expect(called("server_cancel")).toHaveLength(1);
  slow.failed({ kind: "cancelled" });
  await settle();
  expect(document.querySelector("dialog"), shown()).toBeNull();
  expect(closed()).toBe(true);
});

test("設定：連按兩下「存檔」只存一次", async () => {
  await page("設定");
  const slow = later<void>();
  world.answers.server_save_settings = () => slow.promise;
  await type(field("20"), "30");
  button("存檔")!.click();
  await settle();
  button("存檔")!.click();
  await settle();
  expect(called("server_save_settings")).toHaveLength(1);
  slow.done();
  await settle();
});

test("主控台：分頁藏著時有新內容，回來後在最下面，而且繼續跟著", async () => {
  add("a", { condition: "kept", status: RUNNING });
  const all = tabs([servers, { id: "other", title: "別的分頁", mount: () => {} }]);
  document.body.append(all);
  await settle();
  await enter("a");
  await told({ run: "1" });
  await status({});
  await press("主控台");
  // 這裡沒有版面，照瀏覽器的規則模擬：每行 20，看得到 100；藏著時全部是 0，也不能捲動。
  const log = document.querySelector<HTMLElement>(".kit-log")!;
  let top = 0;
  const away = () => log.closest("[hidden]") !== null;
  const most = () => Math.max(0, log.childElementCount * 20 - 100);
  Object.defineProperties(log, {
    scrollHeight: { get: () => (away() ? 0 : log.childElementCount * 20) },
    clientHeight: { get: () => (away() ? 0 : 100) },
    scrollTop: { get: () => (away() ? 0 : Math.min(top, most())), set: (next: number) => { if (!away()) { top = Math.max(0, Math.min(next, most())); log.dispatchEvent(new Event("scroll")); } } },
  });
  const say = async (from: number) => {
    await told({ told: { is: "lines", lines: Array.from({ length: 50 }, (_, at) => ({ number: from + at, level: "info", text: `第 ${from + at} 行` })) } });
    await frame();
  };
  await say(1);
  expect(log.scrollTop).toBe(most());
  all.select("other");
  await say(51);
  all.select("servers");
  await frame();
  await say(101);
  expect(log.scrollTop, "不再跟著捲動").toBe(most());
});

test("剛連上就斷線，之後能重新連線", async () => {
  add("a", { condition: "kept", status: RUNNING });
  let first = true;
  world.answers.server_open = (args) => {
    if (first) { first = false; args.out.onmessage("gone"); return 77; }
    return COMMANDS.server_open(args);
  };
  await open();
  await enter("a");
  await settle();
  expect(called("server_open").length).toBeGreaterThan(1);
});

test("主控台：內容還沒畫出來時搜尋或打開，不會重複", async () => {
  await kept("");
  await told({ run: "1" });
  // 同一個畫面更新之前：先收到，再打開主控台。
  world.out.at(-1)!.send({ told: { is: "lines", lines: [{ number: 1, level: "info", text: "甲" }, { number: 2, level: "info", text: "乙" }] } });
  button("主控台")!.click();
  await frame();
  expect([...document.querySelectorAll(".kit-log > div")].map((node) => node.textContent)).toEqual(["甲", "乙"]);
});

test("種類：還在查 Paper 的版本時，不能按「建立」", async () => {
  const slow = later<string[]>();
  world.answers.server_paper_versions = () => slow.promise;
  await open();
  await press("建立伺服器");
  await choose("原版", "Paper");
  expect(button("建立")!.disabled).toBe(true);
  slow.done(["1.21.11"]);
  await settle();
});

test("種類：還在查 Paper 的版本時也能選世界", async () => {
  const slow = later<string[]>();
  world.answers.server_paper_versions = () => slow.promise;
  world.answers.pick_path = () => "D:\\地圖.zip";
  await open();
  await press("建立伺服器");
  await choose("原版", "Paper");
  await press("選 zip");
  const said = document.querySelector("dialog")?.textContent ?? "";
  slow.done(["1.21.11"]);
  await settle();
  expect(said).toBe("");
});

test("種類：改選 Fabric 之後才查失敗，不會換成原版", async () => {
  const slow = later<string[]>();
  world.answers.server_paper_versions = () => slow.promise;
  await open();
  await press("建立伺服器");
  await choose("原版", "Paper");
  await choose("Paper", "Fabric");
  slow.failed("沒有網路。");
  await settle();
  document.querySelector("dialog")?.close();
  await settle();
  await press("建立");
  expect(called("server_create")[0].args.wish.core).toBe("fabric");
});

test("設定：存檔途中再改的欄位會留著", async () => {
  await page("設定");
  const slow = later<void>();
  world.answers.server_save_settings = ({ changes }) => slow.promise.then(() => { Object.assign(world.values, changes); });
  await type(field("20"), "30");
  await press("存檔");
  await type(field("1"), "改過的");
  slow.done();
  await settle();
  expect(field("改過的"), "剛才打的不見了").toBeDefined();
  expect(button("存檔")!.disabled).toBe(false);
});

test("設定：存檔途中又改回原來的，也是還沒存的修改", async () => {
  await page("設定");
  const slow = later<void>();
  world.answers.server_save_settings = ({ changes }) => slow.promise.then(() => { Object.assign(world.values, changes); });
  await type(field("20"), "30");
  await press("存檔");
  field("30").focus();
  await type(field("30"), "20");
  slow.done();
  await settle();
  expect(world.values["max-players"]).toBe("30");
  expect((document.activeElement as HTMLInputElement).value).toBe("20");
  expect(button("存檔")!.disabled).toBe(false);
});

test("總覽：檢查失敗時說明原因，不說準備好了", async () => {
  add("a");
  world.answers.server_check = () => Promise.reject("讀不到設定檔。");
  await open();
  await enter("a");
  expect(shown()).toContain("讀不到設定檔");
  expect(shown()).not.toContain("準備好了，可以啟動");
});

test("資源包：存檔被拒絕時，說得出是哪一欄", async () => {
  await page("資料包與資源包");
  world.answers.server_set_resource = () => Promise.reject({ kind: "fields", fields: { "rcon.port": "和伺服器的連接埠相同" } });
  await type(document.querySelector<HTMLInputElement>("input[placeholder^=https]")!, "https://example.test/a.zip");
  await press("檢查");
  await press("使用這個資源包");
  expect(shown()).not.toContain("[object Object]");
  expect(shown()).toContain("和伺服器的連接埠相同");
});

test("資源包：詢問的文字以「[」開頭時，也存成遊戲讀得懂的", async () => {
  world.values["resource-pack"] = "https://example.test/a.zip";
  await page("資料包與資源包");
  const prompt = [...document.querySelectorAll<HTMLInputElement>("input[type=text]")].at(-1)!;
  await type(prompt, "[活動伺服器] 請使用資源包");
  prompt.dispatchEvent(new Event("change"));
  await settle();
  const saved = called("server_save_settings").at(-1)!.args.changes["resource-pack-prompt"];
  expect(() => JSON.parse(saved), saved).not.toThrow();
});

test("備份：連續改兩項設定，兩項都會存", async () => {
  await page("備份");
  const slow = later<void>();
  let first = true;
  world.answers.server_backup_plan = async ({ plan }) => {
    if (first) { first = false; await slow.promise; }
    world.plan = plan;
  };
  for (const [now, next] of [["04:00", "05:30"], ["10", "3"]]) {
    const input = field(now);
    await type(input, next);
    input.dispatchEvent(new Event("change"));
  }
  slow.done();
  await settle();
  const last = called("server_backup_plan").at(-1)!.args.plan;
  expect({ at: last.at, keep: last.keep }).toEqual({ at: "05:30", keep: 3 });
});

test("備份：問「一起放上去嗎」時按 Esc，選單回到本機", async () => {
  world.plan.cloud_folder = "D:\\同步";
  world.saved = [{ file: "a.zip", world: "world", version: "1.21.11", core: "vanilla", time: 1, manual: true, size: 1, sha256: "", local: "D:\\a.zip", cloud: null, here: true, there: false } as unknown as ServerBackup];
  await page("備份");
  await choose("本機", "雲端硬碟（同步資料夾）");
  expect(shown()).toContain("舊的備份要一起放上去嗎");
  document.querySelector("dialog")!.close();
  await settle();
  expect(called("server_backup_plan")).toHaveLength(0);
  expect(button("雲端硬碟（同步資料夾）"), "選單顯示雲端，實際是本機").toBeUndefined();
});

test("離開伺服器後，晚到的「換遊戲版本」不會跳出來", async () => {
  const slow = later<string[]>();
  world.answers.server_newer = () => slow.promise;
  add("b");
  await page("備份");
  await press("換成新的版本");
  await press("返回");
  await enter("b");
  slow.done(["26.4.1"]);
  await settle();
  expect(document.querySelector("dialog")?.textContent ?? "", "這時看的是伺服器 b，換的卻是 a").toBe("");
});

test("離開伺服器後，晚到的「換種類」和「更新 Paper」也不會跳出來；沒離開時標題有伺服器的名稱", async () => {
  const [addons, newer] = [later<ServerAddon[]>(), later<unknown>()];
  await page("備份", { core: "fabric" });
  await press("換成 原版");
  expect(document.querySelector("dialog")!.textContent).toContain("伺服器 a");
  await press("取消");
  world.answers.server_addons = () => addons.promise;
  await press("換成 原版");
  await press("返回");
  addons.done([]);
  await settle();
  expect(document.querySelector("dialog")).toBeNull();

  world.servers.get("a")!.card.core = "paper";
  world.answers.server_paper_newer = () => newer.promise;
  await wait(0);
  await enter("a");
  await press("備份");
  await press("檢查 Paper 更新");
  await press("返回");
  newer.done({ number: 134, stable: true });
  await settle();
  expect(document.querySelector("dialog")).toBeNull();
});

test("資源包：改了網址之後，不顯示上一個網址的錯誤", async () => {
  await page("資料包與資源包");
  const slow = later<never>();
  world.answers.server_check_resource = () => slow.promise;
  const url = document.querySelector<HTMLInputElement>("input[placeholder^=https]")!;
  await type(url, "https://example.test/a.zip");
  await press("檢查");
  await type(url, "https://example.test/b.zip");
  slow.failed({ kind: "failed", message: "這個網址不是 zip。" });
  await settle();
  expect(shown()).not.toContain("這個網址不是 zip");
});

test("資源包：「一定要使用」沒有存成功時，勾選會改回來", async () => {
  world.values["resource-pack"] = "https://example.test/a.zip";
  await page("資料包與資源包");
  world.answers.server_save_settings = () => Promise.reject({ kind: "failed", message: "磁碟滿了。" });
  await tick("一定要使用");
  expect(shown()).toContain("磁碟滿了");
  expect(document.querySelector<HTMLInputElement>("input[type=checkbox]")!.checked).toBe(false);
});

test("世界：刪掉再建立同名的，不顯示舊的大小", async () => {
  await page("世界");
  const worlds = COMMANDS.server_worlds({}) as any[];
  expect(shown()).toContain("5.0 GB");
  world.answers.server_worlds = () => worlds.map((one) => (one.name === "壞的" ? { ...one, fresh: true, problem: null } : one));
  const list = () => [...document.querySelectorAll<HTMLElement>(".kit-row")].find((node) => node.textContent?.startsWith("壞的"))!;
  [...list().querySelectorAll("button")].find((node) => node.textContent === "刪除")!.click();
  await settle();
  await press("刪除");
  expect(list().textContent).not.toContain("5.0 GB");
});

test("資料包：停止時記下來的可以不要了", async () => {
  await page("資料包與資源包");
  world.answers.server_pack_later = ({ act }) => { world.packs.pending = [act]; };
  await press("停用");
  expect(shown()).toContain("下次啟動後停用");
  const row = [...document.querySelectorAll<HTMLElement>(".kit-row")].find((node) => node.textContent?.startsWith("a.zip"))!;
  expect([...row.querySelectorAll("button")].map((node) => node.textContent)).toEqual(expect.arrayContaining([expect.stringMatching(/啟用|不要了|取消/)]));
  world.answers.server_pack_forget = () => { world.packs.pending = []; };
  await press("不要了");
  expect(called("server_pack_forget")[0].args).toEqual({ id: "a", act: { pack: "disable", name: "a.zip" } });
  expect(shown()).not.toContain("下次啟動後停用");
});

test("用地圖開伺服器：世界加入了，只是設定沒存時，說明是設定", async () => {
  await hosting("1.21.8");
  await tick("冒險模式");
  world.answers.server_save_settings = () => Promise.reject({ kind: "failed", message: "磁碟滿了。" });
  await press("建立");
  expect(called("server_world_switch")).toHaveLength(1);
  expect(shown()).toContain("磁碟滿了");
  expect(shown()).not.toContain("沒有加入世界");
});

/** 按最上面那個彈窗裡的按鈕。 */
const reply = async (label: string) => {
  const node = [...[...document.querySelectorAll("dialog")].at(-1)!.querySelectorAll("button")].find((node) => node.textContent === label);
  expect(node, `彈窗裡沒有「${label}」：${shown()}`).toBeDefined();
  node!.click();
  await settle();
};
/** 每個要求馬上回答做到了；`skip` 的不回答。 */
const answering = (...skip: string[]) => {
  world.answers.server_ask = ({ ask }) => { if (!skip.includes(ask.do)) setTimeout(() => world.out.at(-1)!.send({ told: { is: "answer", id: ask.id, error: null } })); };
};
const asks = (what: string) => called("server_ask").filter(({ args }) => args.ask.do === what);

test("建立頁填到一半時從地圖頁再開一次：先問，取消的話填過的還在", async () => {
  await open();
  enableHosting(() => {});
  await press("建立伺服器");
  await type(document.querySelector<HTMLInputElement>("input[type=text]")!, "填到一半");
  hostMap("D:\\地圖.zip");
  await settle();
  expect(field("填到一半"), "填過的內容不見了，也沒有問").toBeDefined();
  await reply("取消");
  expect(field("填到一半")).toBeDefined();
  hostMap("D:\\地圖.zip");
  await settle();
  await reply("使用地圖");
  expect(field("地圖")).toBeDefined();
  // 地圖自己填的不算，不用問。
  hostMap("D:\\另一張.zip");
  await settle();
  expect(document.querySelector("dialog")).toBeNull();
  expect(field("另一張")).toBeDefined();
});

test("資源包：詢問的文字再打開時是原本打的字；自己寫的文字元件照原樣", async () => {
  world.values["resource-pack"] = "https://example.test/a.zip";
  world.values["resource-pack-prompt"] = JSON.stringify({ text: "請使用「自編」資源包" });
  await page("資料包與資源包");
  expect(field("請使用「自編」資源包"), shown()).toBeDefined();
  const reopen = async (prompt: string) => {
    world.values["resource-pack-prompt"] = prompt;
    await press("總覽");
    await press("資料包與資源包");
  };
  for (const prompt of ['{"text":"紅字","color":"red"}', '{"text":"{\\"text\\":\\"甲\\"}"}', '["甲","乙"]', "沒有包過的"]) {
    await reopen(prompt);
    expect(field(prompt), prompt).toBeDefined();
  }
});

test("加入資料包：複製途中離開，說明加入了但是沒有啟用", async () => {
  packError = null;
  const slow = later<unknown>();
  const events = await packing();
  world.answers.server_pack_add = () => slow.promise;
  events.unshift({ time: 2, what: "backed_up", detail: "這一次.zip" });
  await status({});
  await wait(300);
  expect(called("server_pack_add")).toHaveLength(1);
  await press("返回");
  slow.done({ name: "新的.zip", about: "", fits: true, terrain: false, problem: null });
  await settle();
  expect(document.querySelector("dialog"), shown()).toBeNull();
  expect(shown()).toContain("還沒有啟用");
});

test("離開時還在等回答的要求照樣有結果，「正在備份…」不會一直留著", async () => {
  answering("backup");
  await kept("資料包與資源包");
  world.answers.pick_path = () => "D:\\新的.zip";
  await press("加入 zip");
  await press("加入");
  const [{ args }] = asks("backup");
  await press("返回");
  await told({ told: { is: "answer", id: args.ask.id, error: null } });
  await wait(300);
  expect(shown()).not.toContain("正在備份…");
  expect(called("server_pack_add")).toHaveLength(0);
  expect(called("server_leave")).toHaveLength(1);
});

test("總覽：當掉之後才寫下的備份和雲端結果，不會蓋掉當掉的說明", async () => {
  const fake = add("a");
  fake.last = "最後一行";
  fake.events = [{ time: 9, what: "cloud_failed", detail: "放不進去" }, { time: 8, what: "backup_failed", detail: "中斷了" }, { time: 7, what: "crashed", detail: "結束代碼 1" }];
  await open();
  await enter("a");
  expect(shown()).toContain("上次自己當掉了（結束代碼 1）");
  expect(shown()).toContain("最後一行");
  fake.events = [{ time: 9, what: "cloud_failed", detail: "放不進去" }, { time: 8, what: "gave_up", detail: "試了三次" }, ...fake.events.slice(2)];
  await press("總覽");
  expect(shown()).toContain("不再自動重開：試了三次");
  expect(shown()).toContain("上次自己當掉了（結束代碼 1）");
  // 之後正常停止過就不說了。
  fake.events = [{ time: 11, what: "cloud_failed", detail: "放不進去" }, { time: 10, what: "stopped" }, ...fake.events];
  await press("總覽");
  expect(shown()).not.toContain("上次自己當掉了");
});

test("伺服器停好了還在放上雲端：說得出原因，可以再按停止來略過", async () => {
  await kept("");
  answering();
  await status({ state: "stopping" });
  expect(button("停止")!.disabled).toBe(true);
  await status({ state: "stopping", sending: true });
  expect(shown()).toContain("雲端");
  expect(shown()).not.toContain("正在存檔並關閉");
  expect(button("停止")!.disabled).toBe(false);
  await press("停止");
  expect(asks("stop")).toHaveLength(1);
});

test("停止再關閉：只剩放上雲端時就關閉視窗，也不取消它", async () => {
  add("a", { condition: "kept", status: { ...RUNNING, state: "stopping", sending: true } });
  add("b", { condition: "kept", status: { ...RUNNING } });
  answering();
  const leave = vi.fn();
  await askBeforeClosing(leave, () => {});
  await reply("停止再關閉");
  expect(asks("stop")).toHaveLength(1);
  expect(called("server_open").at(-1)!.args.id).toBe("b");
  world.servers.get("b")!.card.status = { ...RUNNING, state: "stopping", sending: true };
  await wait(600);
  expect(leave).toHaveBeenCalledTimes(1);
});

test("啟動前補做備份：說明正在備份，而且可以停止", async () => {
  await kept("");
  answering();
  await status({ state: "starting", saving: 40 });
  expect(shown()).toContain("補做");
  expect(shown()).toContain("40%");
  expect(shown()).not.toContain("第一次要產生世界");
  expect(button("停止")!.disabled).toBe(false);
  await press("停止");
  expect(asks("stop")).toHaveLength(1);
  await press("備份");
  expect(shown()).not.toContain("玩家可以繼續玩");
});

test("設定：存檔途中選「放棄修改」，存好之後不會多出一項修改", async () => {
  await page("設定");
  const slow = later<void>();
  world.answers.server_save_settings = ({ changes }) => slow.promise.then(() => { Object.assign(world.values, changes); });
  await type(field("20"), "30");
  await press("存檔");
  await press("主控台");
  await reply("放棄修改");
  slow.done();
  await settle();
  await press("設定");
  expect(shown()).not.toContain("還沒存檔");
  expect(field("30")).toBeDefined();
});

test("設定：存好之後、重讀之前改回原來的，也會留著", async () => {
  await page("設定");
  await type(field("20"), "30");
  const slow = later<void>();
  world.answers.server_settings = () => slow.promise.then(() => COMMANDS.server_settings({}));
  await press("存檔");
  await type(field("30"), "20");
  slow.done();
  await settle();
  expect(field("20"), "剛才打的不見了").toBeDefined();
  expect(button("存檔")!.disabled).toBe(false);
});

test("設定：晚到的舊內容不會蓋掉剛存好的", async () => {
  await page("設定");
  const slow = later<void>();
  const old = COMMANDS.server_settings({});
  world.answers.server_settings = () => slow.promise.then(() => old);
  await press("總覽");
  await press("設定");
  delete world.answers.server_settings;
  await type(field("20"), "30");
  await press("存檔");
  slow.done();
  await settle();
  expect(field("30")).toBeDefined();
});

test("備份：晚到的舊內容不會把剛存好的設定改回去", async () => {
  await page("備份");
  const slow = later<void>();
  const old = structuredClone(COMMANDS.server_backups({}));
  world.answers.server_backups = () => slow.promise.then(() => old);
  await press("總覽");
  await press("備份");
  delete world.answers.server_backups;
  const change = async (from: string, to: string) => { const node = field(from); node.value = to; node.dispatchEvent(new Event("change")); await settle(); };
  await change("10", "5");
  slow.done();
  await settle();
  expect(field("5")).toBeDefined();
  await change("04:00", "05:00");
  expect(world.plan).toMatchObject({ keep: 5, at: "05:00" });
});

test("建立好之後才換到別的畫面，晚到的清單不會蓋掉它", async () => {
  await open();
  enableHosting(() => {});
  await press("建立伺服器");
  const slow = later<void>();
  world.answers.server_list = () => slow.promise.then(() => COMMANDS.server_list({}));
  await press("建立");
  hostMap("D:\\地圖.zip");
  await settle();
  slow.done();
  await settle();
  expect(field("地圖"), shown()).toBeDefined();
});

test("還在看地圖的版本時不能建立，否則伺服器裡沒有地圖", async () => {
  const slow = later<void>();
  world.answers.server_peek = () => slow.promise.then(() => COMMANDS.server_peek({}));
  await hosting("1.21.11");
  expect(button("建立")!.disabled).toBe(true);
  slow.done();
  await settle();
  expect(button("建立")!.disabled).toBe(false);
  world.answers.server_peek = () => Promise.reject("不是世界。");
  world.answers.pick_path = () => "D:\\壞的.zip";
  await press("選 zip");
  document.querySelector("dialog")!.close();
  expect(button("建立")!.disabled).toBe(false);
});

test("按了取消，伺服器剛好建立好：不再複製世界", async () => {
  const slow = later<string>();
  world.answers.server_create = () => slow.promise;
  await hosting("1.21.11");
  await press("建立");
  await press("取消");
  add("new");
  slow.done("new");
  await settle();
  expect(called("server_world_import")).toHaveLength(0);
});

test("設定：讀不到時可以打字搜尋，但是不能存檔", async () => {
  world.answers.server_settings = () => Promise.reject("讀不到設定檔。");
  await page("設定");
  await type(document.querySelector<HTMLInputElement>("input[placeholder=搜尋設定]")!, "人數");
  expect(shown()).toContain("讀不到設定檔");
  expect(button("存檔")!.disabled).toBe(true);
});

test("資源包：清掉之後讀不到設定時說明原因", async () => {
  world.values["resource-pack"] = "https://example.test/a.zip";
  await page("資料包與資源包");
  world.answers.server_settings = () => Promise.reject("讀不到設定檔。");
  await press("不用資源包");
  expect(shown()).toContain("讀不到設定檔");
});

test("資源包：檢查可以取消；離開這個伺服器也會取消", async () => {
  await page("資料包與資源包");
  const slow = later<never>();
  world.answers.server_check_resource = () => slow.promise;
  world.answers.server_cancel = () => slow.failed({ kind: "cancelled" });
  await type(document.querySelector<HTMLInputElement>("input[placeholder^=https]")!, "https://example.test/a.zip");
  await press("檢查");
  await press("取消檢查");
  expect(called("server_cancel")).toHaveLength(1);
  expect(shown()).not.toContain("正在下載並檢查");
  expect(button("檢查")!.disabled).toBe(false);
  expect(button("取消檢查")).toBeUndefined();

  const other = later<never>();
  world.answers.server_check_resource = () => other.promise;
  await press("檢查");
  await press("返回");
  expect(called("server_cancel"), "還在檢查的話，建立、備份等工作都不能做").toHaveLength(2);
});

test("資源包：還沒使用的網址和檢查結果，換到別頁再回來還在", async () => {
  await page("資料包與資源包");
  await type(document.querySelector<HTMLInputElement>("input[placeholder^=https]")!, "https://example.test/a.zip");
  await press("檢查");
  await press("世界");
  await press("資料包與資源包");
  expect(document.querySelector<HTMLInputElement>("input[placeholder^=https]")!.value).toBe("https://example.test/a.zip");
  expect(button("使用這個資源包")!.disabled).toBe(false);
});

test("資料包：停止時記下來的，啟動後做好了就不再列成「下次啟動後」", async () => {
  world.packs.pending = [{ pack: "disable", name: "a.zip" }];
  await page("資料包與資源包");
  expect(shown()).toContain("下次啟動後停用");
  await press("啟動");
  await status({ state: "running" });
  world.packs.pending = [];
  await told({ told: { is: "packs", enabled: ["vanilla", "file/b.zip"] } });
  expect(shown()).not.toContain("下次啟動後停用");
});

test("移除要等一下時先離開，做完不會把別的伺服器關掉", async () => {
  const slow = later<void>();
  world.answers.server_remove = () => slow.promise;
  add("b");
  await page("總覽");
  await press("移除");
  await press("移除");
  await press("返回");
  await enter("b");
  slow.done();
  await settle();
  expect(button("建立伺服器"), "正在看伺服器 b，卻回到清單").toBeUndefined();
});

test("停止再關閉：伺服器一直停不下來時，有按鈕可以不關了", async () => {
  add("a", { condition: "kept", status: RUNNING });
  const [leave, stay] = [vi.fn(), vi.fn()];
  await askBeforeClosing(leave, stay);
  await press("停止再關閉");
  await press("先不關閉");
  expect(document.querySelector("dialog")).toBeNull();
  expect([leave.mock.calls.length, stay.mock.calls.length]).toEqual([0, 1]);
});

test("停止再關閉：改成不關閉之後，為了停止開的連線會關掉", async () => {
  add("a", { condition: "kept", status: RUNNING });
  const left: number[] = [];
  world.answers.server_leave = ({ link }) => { left.push(link); };
  await askBeforeClosing(vi.fn(), vi.fn());
  await press("停止再關閉");
  await press("先不關閉");
  await vi.waitFor(() => expect(left).toHaveLength(1));
});

test("建立：先選的世界比較慢才看完時，用的是後來選的", async () => {
  const slow = later<unknown>();
  const picks = ["D:\\慢的", "D:\\快的"];
  world.answers.pick_path = () => picks.shift();
  world.answers.server_peek = ({ path }) => (path === "D:\\慢的" ? slow.promise : COMMANDS.server_peek({}));
  await open();
  await press("建立伺服器");
  await press("選世界資料夾");
  await press("選世界資料夾");
  slow.done(COMMANDS.server_peek({}));
  await settle();
  expect(shown()).toContain("世界：D:\\快的");
});

test("建立：世界的名稱太長時，不會把表情符號切成一半", async () => {
  world.answers.pick_path = () => `D:\\${"a".repeat(59)}😀後面`;
  await open();
  await press("建立伺服器");
  await press("選世界資料夾");
  await press("建立");
  expect(called("server_create")[0].args.wish.name).toBe(`${"a".repeat(59)}😀`);
});

/** 像真的滑鼠按一下。 */
const tap = async (node: HTMLElement) => {
  node.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
  if (!(node as HTMLButtonElement).disabled) node.dispatchEvent(new MouseEvent("click", { detail: 1, bubbles: true, cancelable: true }));
  await settle();
};
test("連按：「啟動」換成「停止」、停好換回「啟動」、只剩放上雲端時，等的時候一直點都不算", async () => {
  const { card } = await page("");
  await tap(button("啟動")!);
  await status({ state: "starting" });
  await tap(button("停止")!);
  expect(asks("stop")).toHaveLength(0);
  await status({ state: "running" });
  await wait(550);
  await tap(button("停止")!);
  expect(asks("stop")).toHaveLength(1);
  await status({ state: "stopping" });
  await tap(button("停止")!);
  await status({ state: "stopping", sending: true });
  await tap(button("停止")!);
  expect(asks("stop"), "一直點就不等雲端了").toHaveLength(1);
  card.condition = "stopped";
  card.status = null;
  await told("gone");
  await tap(button("啟動")!);
  expect(called("server_start")).toHaveLength(1);
  await wait(550);
  await tap(button("啟動")!);
  expect(called("server_start")).toHaveLength(2);
});

const copies = () => document.getElementById([...document.querySelectorAll("label")].find((node) => node.textContent === "每個世界留幾份自動備份")!.htmlFor) as HTMLInputElement;
test("備份：打到一半時伺服器的狀態變了，正在打的字和焦點都還在，也不會存起來", async () => {
  await kept("備份");
  const node = copies();
  node.focus();
  await type(node, "1");
  await status({ saving: 50 });
  await status({});
  world.servers.get("a")!.card.condition = "stopped";
  await told("gone");
  expect([copies() === node, node.value, document.activeElement === node]).toEqual([true, "1", true]);
  expect(called("server_backup_plan")).toHaveLength(0);
  await type(node, "15");
  node.dispatchEvent(new Event("change"));
  await settle();
  expect(world.plan.keep).toBe(15);
});

test("備份：用上下鍵改份數，離開那一欄就存；停止中的伺服器也說存好了", async () => {
  await page("備份");
  const node = copies();
  node.focus();
  for (let i = 0; i < 2; i++) node.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowUp" }));
  node.blur();
  await settle();
  expect([node.value, world.plan.keep]).toEqual(["12", 12]);
  expect(document.querySelector(".kit-toasts")!.textContent).toContain("已經存檔");
});

test("備份：份數改小、會刪掉現有的備份時先問；不要的話換回原來的", async () => {
  world.saved = Array.from({ length: 6 }, (_, at) => copy({ file: `${at}.zip`, world: at < 4 ? "world" : "另一個" }));
  await page("備份");
  const change = async (value: string) => { await type(copies(), value); copies().dispatchEvent(new Event("change")); await settle(); };
  await change("4");
  expect(world.plan.keep, "沒有超過的不用問").toBe(4);
  await change("1");
  expect(shown()).toContain("有 4 份超過");
  await press("取消");
  expect([copies().value, world.plan.keep]).toEqual(["4", 4]);
  await change("1");
  await press("改成 1 份");
  expect([copies().value, world.plan.keep]).toEqual(["1", 1]);
});

test("備份：填錯時說得出原因，改好就不見", async () => {
  await page("備份");
  const at = field("04:00");
  for (const [node, bad, good, why] of [[at, "4:00", "05:00", "00:00 到 23:59"], [copies(), "0", "5", "1 到 1000 的整數"]] as const) {
    await type(node, bad);
    node.dispatchEvent(new Event("change"));
    await settle();
    expect(shown()).toContain(why);
    expect(called("server_backup_plan").every(({ args }) => args.plan.at !== bad && args.plan.keep !== 0)).toBe(true);
    await type(node, good);
    node.dispatchEvent(new Event("change"));
    await settle();
    expect(shown()).not.toContain(why);
  }
  expect(world.plan).toMatchObject({ at: "05:00", keep: 5 });
});

test("送到伺服器：按下之後才換選單，也送給按下時選的那一位，通知寫的也是同一位", async () => {
  add("a", { condition: "kept", status: { ...RUNNING, players: ["Alex", "Steve"] } });
  add("b", { condition: "kept", status: { ...RUNNING, players: ["Bob"] } });
  const slow = later<void>();
  world.answers.server_open = (args) => slow.promise.then(() => COMMANDS.server_open(args));
  await sendDialog("/give @p stone", "1.21.11");
  await press("送出");
  const menus = [...document.querySelectorAll<HTMLButtonElement>("dialog .kit-dropdown")];
  expect(menus.map((node) => node.disabled)).toEqual([true, true]);
  // 選單在按下之前就打開著，照樣選得到。
  menus[1].disabled = false;
  await choose("給：Alex", "Steve");
  slow.done();
  await settle();
  expect(called("server_ask").at(-1)!.args.ask).toMatchObject({ do: "deliver", to: "Alex" });
  await told({ told: { is: "answer", id: 1, error: null } });
  expect(document.querySelector(".kit-toasts")!.textContent).toContain("送出去了Alex");
});

test("物品產生器：「送到伺服器」連按，只開一個彈窗", async () => {
  add("a", { condition: "kept", status: { ...RUNNING, players: ["Alex"] } });
  const { nodes, show } = output({ version: "1.21.11" } as never, document.createElement("div"), async () => {}, () => "");
  document.body.append(...nodes);
  show("/give @p stone", []);
  const slow = later<void>();
  world.answers.server_list = () => slow.promise.then(() => COMMANDS.server_list({}));
  for (let i = 0; i < 3; i++) await press("送到伺服器");
  slow.done();
  await settle();
  expect(document.querySelectorAll("dialog")).toHaveLength(1);
});

test("玩家：清單檔在外面已經改好了，按「移除壞掉的」時不會再動它", async () => {
  world.players.broken = [{ file: "banned-players.json", index: 0, who: "", reason: "沒有名稱" }];
  await page("玩家");
  world.players.broken = [];
  await press("移除壞掉的");
  expect(document.querySelector("dialog")).toBeNull();
  expect(called("server_repair")).toHaveLength(0);
  expect(document.querySelector(".kit-toasts")!.textContent).toContain("已經沒有壞掉的");
  expect(button("移除壞掉的")).toBeUndefined();
});

test("備份：另一個視窗剛改成雲端，這裡改份數不會把它改回本機", async () => {
  await page("備份");
  world.plan = { ...world.plan, to: "cloud_folder", cloud_folder: "D:\\雲端" };
  await type(copies(), "20");
  copies().dispatchEvent(new Event("change"));
  await settle();
  expect(world.plan).toMatchObject({ keep: 20, to: "cloud_folder", cloud_folder: "D:\\雲端" });
  expect(button("雲端硬碟（同步資料夾）"), "畫面也要換成現在的").toBeDefined();
});

test("備份：打開這一頁時正在備份，做完之後清單也有新的那一份", async () => {
  await kept("");
  await status({ saving: 99 });
  await press("備份");
  expect(shown()).toContain("還沒有備份");
  world.saved = [copy({ manual: true })];
  await status({});
  expect(shown()).not.toContain("還沒有備份");
});

test("匯入：核對途中按取消就停下來；那一刻剛好做完的話，從清單拿掉，不會跳過去", async () => {
  world.answers.pick_path = () => "D:\\舊的伺服器";
  await open();
  for (const finished of [false, true]) {
    const slow = later<string>();
    world.answers.server_adopt = () => slow.promise;
    await press("匯入現有的伺服器");
    await press("匯入");
    expect(called("server_cancel")).toHaveLength(finished ? 1 : 0);
    await press("取消");
    expect(document.querySelector("dialog")).toBeNull();
    expect(called("server_cancel")).toHaveLength(finished ? 2 : 1);
    if (finished) { add("new"); slow.done("new"); } else slow.failed({ kind: "cancelled" });
    await settle();
    expect(document.querySelector("dialog")).toBeNull();
    expect(button("建立伺服器"), "取消之後跳到別的畫面").toBeDefined();
  }
  expect(called("server_remove").map(({ args }) => args.id)).toEqual(["new"]);
  expect(shown()).not.toContain("正在核對");
  // 沒有按取消的照常。
  world.answers.server_adopt = () => { add("own"); return "own"; };
  await press("匯入現有的伺服器");
  await press("匯入");
  expect(button("返回")!.parentElement!.textContent).toContain("伺服器 own");
  expect(called("server_cancel")).toHaveLength(2);
});

test("建立：網路不通、還在查有哪些版本時也能返回", async () => {
  world.answers.server_choices = () => new Promise(() => {});
  await open();
  await press("建立伺服器");
  expect(shown()).toContain("正在向 Mojang 查有哪些版本");
  await press("返回");
  expect(button("建立伺服器")).toBeDefined();
});

test("建立：加入世界之前或途中按取消，說明伺服器已經建立好、沒有世界", async () => {
  for (const copying of [false, true]) {
    document.body.replaceChildren();
    const [making, bringing] = [later<string>(), later<void>()];
    world.answers.server_create = () => making.promise;
    world.answers.server_world_import = () => bringing.promise;
    world.answers.pick_path = () => "D:\\地圖.zip";
    await open();
    await press("建立伺服器");
    await press("選 zip");
    await press("建立");
    if (!copying) await press("取消");
    add("new", { name: "地圖" });
    making.done("new");
    await settle();
    if (copying) {
      expect(shown()).toContain("正在複製世界");
      await press("取消");
      bringing.failed({ kind: "cancelled" });
      await settle();
    }
    expect(document.querySelector("dialog")!.textContent).toMatch(/沒有加入世界.*會產生全新的世界/);
    await press("知道了");
    expect(button("返回")!.parentElement!.textContent).toContain("地圖");
  }
});

test("停止再關閉：有一個已經自己停了或連不上，其他的照樣停；都停了就關閉", async () => {
  for (const id of ["a", "b", "c"]) add(id, { condition: "kept", status: RUNNING });
  const stop = (id: string) => Object.assign(world.servers.get(id)!.card, { condition: "stopped", status: null });
  const asked: string[] = [];
  world.answers.server_open = ({ id }) => {
    // 正要連線時剛好停好。
    if (id === "b") { stop("b"); throw "連不上伺服器。"; }
    asked.push(id);
    return 1;
  };
  world.answers.server_ask = () => { stop("c"); };
  const leave = vi.fn();
  await askBeforeClosing(leave, () => {});
  stop("a");
  await press("停止再關閉");
  await vi.waitFor(() => expect(leave).toHaveBeenCalledTimes(1), 3000);
  expect(asked).toEqual(["c"]);
  expect(shown()).not.toContain("沒有停止");
});

test("備份：還原別的世界或別種伺服器的備份時說清楚，說的和真正換掉的是同一個世界", async () => {
  world.saved = [copy({ file: "1", world: "乙", core: "fabric" })];
  await page("備份");
  await press("還原");
  const said = () => document.querySelector("dialog")!.textContent!;
  expect(said()).toContain("這是「乙」的備份，不是目前使用的「world」");
  expect(said()).toContain("「world」裡面會變成「乙」");
  expect(said()).toContain("這一份是 Fabric 做的，現在是 原版");
  await press("取消");
  // 另一個視窗切換了世界，這一頁還沒有重讀。
  world.answers.server_backups = () => ({ ...COMMANDS.server_backups({}) as ServerBackups, world: "乙", core: "fabric" });
  await press("還原");
  expect(said()).toContain("目前的世界「乙」會換成");
  expect(said()).not.toContain("不是目前使用的");
  await press("還原");
  expect(called("server_restore").at(-1)!.args).toMatchObject({ file: "1", world: "乙" });
});

test("有背景程序但是一直連不上：說明原因和怎麼停止，不說「啟動中」；連上之後就不見", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  add("a", { condition: "kept", status: null });
  world.answers.server_open = () => Promise.reject("連不上伺服器（存取被拒）。");
  await open();
  expect(shown()).toContain("忙碌中");
  await enter("a");
  expect(shown(), "只有一次連不上時，還不用說").toContain("正在備份、還原，或準備啟動");
  await vi.advanceTimersByTimeAsync(5000);
  expect(shown()).toContain("連不上它的背景程序：連不上伺服器（存取被拒）。");
  expect(shown()).toContain("在遊戲裡輸入 /stop");
  expect(shown()).not.toContain("啟動中");
  delete world.answers.server_open;
  await vi.advanceTimersByTimeAsync(2500);
  await status({});
  expect(shown()).not.toContain("連不上它的背景程序");
  expect(button("停止")!.disabled).toBe(false);
});

test("時間：不是今年的寫出年份", () => {
  const at = (year: number) => timeText(new Date(year, 0, 2, 3, 4).getTime() / 1000);
  const now = new Date().getFullYear();
  expect(at(now)).not.toContain(String(now));
  expect(at(now - 1)).toContain(String(now - 1));
  expect(at(2099)).toContain("2099");
});

test("清單：一次讀不到之後又讀得到，錯誤要消失", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  add("a");
  await open();
  world.answers.server_list = () => Promise.reject("測試的失敗");
  await vi.advanceTimersByTimeAsync(3000);
  expect(shown()).toContain("讀不到伺服器的清單");
  delete world.answers.server_list;
  await vi.advanceTimersByTimeAsync(3000);
  expect(shown()).not.toContain("讀不到伺服器的清單");
  expect(shown()).toContain("伺服器 a");
});

test("加入世界：名稱是空的不能按「加入」", async () => {
  await page("世界");
  world.answers.pick_path = () => "D:\\地圖";
  await press("加入世界資料夾");
  await type(document.querySelector<HTMLInputElement>("dialog input")!, "  ");
  expect(button("加入")!.disabled).toBe(true);
});

test("玩家：做完之前再按 Enter 或「取消 OP」都不理會；名稱不對時說得出原因", async () => {
  world.players.ops = [{ name: "Alex", level: 4, bypass: false }, { name: "Steve", level: 4, bypass: false }];
  await kept("玩家");
  await press("OP");
  for (let i = 0; i < 3; i++) await press("取消 OP");
  expect(asks("player")).toHaveLength(1);
  await press("白名單");
  const input = await typeName("Notch");
  for (let i = 0; i < 2; i++) input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
  expect(asks("player")).toHaveLength(2);
  await press("OP");
  await typeName("a b");
  expect(document.querySelector(".kit-toasts")!.textContent).toContain("3 到 16 個英文字母");
});

test("玩家、模組、死亡紀錄、資料包：晚到的舊內容不會蓋掉新的", async () => {
  await page("", { core: "fabric" });
  const old = { ...world.players, broken: [{ file: "ops.json", index: 0, who: "", reason: "舊的" }] };
  for (const [tab, command, stale, sign] of [
    ["玩家", "server_players", old, "舊的"], ["模組", "server_addons", [], "還沒有模組"], ["死亡紀錄", "server_deaths", [], "還沒有人死亡"], ["資料包與資源包", "server_packs", { ...world.packs, world: "舊的世界" }, "舊的世界"],
  ] as [string, string, unknown, string][]) {
    const slow = later<void>();
    world.answers[command] = () => slow.promise.then(() => stale);
    await press(tab);
    delete world.answers[command];
    await press("總覽");
    await press(tab);
    slow.done();
    await settle();
    expect(shown(), tab).not.toContain(sign);
  }
});

test("主控台：斷線時還有好幾個指令在等，同樣的說明只跳一次", async () => {
  await kept("主控台");
  const input = document.querySelector<HTMLInputElement>("input[placeholder^=輸入指令]")!;
  for (const command of ["say 1", "say 2", "say 3"]) {
    await type(input, command);
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    await settle();
  }
  expect(asks("command")).toHaveLength(3);
  await told("gone");
  expect(document.querySelectorAll("dialog")).toHaveLength(1);
});

test("設定：記憶體不是整數或超出範圍時，用中文說明，不送出", async () => {
  await page("設定");
  for (const bad of ["4096.5", "-5", "99999999"]) {
    await type(document.querySelector<HTMLInputElement>("[role=spinbutton]")!, bad);
    await press("存檔");
    expect(shown(), bad).toContain("記憶體要是 1024 到 14336 的整數");
  }
  expect(called("server_configure")).toHaveLength(0);
});

test("備份：換過本機的位置之後可以改回預設", async () => {
  world.plan.folder = "E:\\別的";
  await page("備份");
  await press("改回預設的位置");
  expect(world.plan.folder).toBeNull();
  expect(button("改回預設的位置")).toBeUndefined();
});

test("資料包：問要不要移除的時候在遊戲裡啟用了，也會先停用再移除", async () => {
  await kept("資料包與資源包");
  answering();
  const enabled = async (...names: string[]) => { await told({ told: { is: "packs", enabled: names } }); };
  await enabled("file/b.zip");
  await press("移除");
  await enabled("file/a.zip", "file/b.zip");
  await reply("移除");
  await vi.waitFor(() => expect(called("server_pack_remove")).toHaveLength(1));
  expect(asks("pack").map(({ args }) => args.ask.act)).toEqual([{ pack: "disable", name: "a.zip" }]);
});

test("備份：換同步資料夾時說清楚舊的不會搬過去；取消就不換", async () => {
  world.plan = { ...world.plan, to: "cloud_folder", cloud_folder: "D:\\舊的雲端" };
  world.saved = [copy({ here: true, there: true, cloud: "D:\\舊的雲端\\a.zip" }), copy({ file: "world-2.zip", here: false, there: true, cloud: "D:\\舊的雲端\\b.zip" })];
  world.answers.pick_path = () => "E:\\新的雲端";
  await page("備份");
  await press("換同步資料夾");
  expect(shown()).toContain("以前的 2 份不會搬過去，還留在 D:\\舊的雲端");
  await press("取消");
  expect(called("server_backup_plan")).toHaveLength(0);
  await press("換同步資料夾");
  await press("換過去");
  expect(called("server_backup_plan").at(-1)!.args).toMatchObject({ plan: { to: "cloud_folder", cloud_folder: "E:\\新的雲端" } });
});

test("備份：換本機的位置時，說以前的還在原來的地方", async () => {
  world.saved = [copy()];
  world.answers.pick_path = () => "E:\\備份";
  await page("備份");
  await press("換本機的備份位置");
  expect(document.querySelector(".kit-toasts")!.textContent).toContain("以前的備份還在原來的位置");
});

test("備份：壓縮好之後還要核對，不會一直停在 100%", async () => {
  await kept("備份");
  await status({ saving: 40 });
  expect(shown()).toContain("正在備份，40%");
  await status({ saving: 100 });
  expect(shown()).toContain("壓縮好了，正在核對");
  expect(shown()).not.toContain("100%");
});

test("備份：先說哪些不在裡面、哪些不能直接還原", async () => {
  world.answers.server_backups = () => ({ ...COMMANDS.server_backups({}) as ServerBackups, core: "paper", world: "../外面", outside: true });
  await page("備份");
  expect(shown()).toContain("外掛另外開的世界");
  expect(shown()).toContain("世界「../外面」放在伺服器的資料夾外面");
});

test("總覽：伺服器的檔案放在會同步到雲端的資料夾時提醒", async () => {
  world.answers.server_place = () => ({ lan: null, port: 25565, allowed: null, files: "C:\\OneDrive\\桌面\\伺服器", synced: true });
  await page("總覽");
  expect(shown()).toContain("看起來會同步到雲端");
});

test("剪貼簿被占用時，複製位址和主控台要說沒有成功", async () => {
  await kept("總覽");
  const write = vi.spyOn(navigator.clipboard, "writeText").mockRejectedValue(new Error("被占用"));
  await press("localhost:25570");
  expect(document.querySelector(".kit-toasts")!.textContent).toContain("沒有複製成功");
  await press("主控台");
  await press("複製");
  expect(write).toHaveBeenCalledTimes(2);
  expect(document.querySelector(".kit-toasts")!.textContent).not.toContain("已複製");
  write.mockRestore();
});

test("讀不到事件、紀錄和模組時說讀不到，不說沒有", async () => {
  world.answers.server_events = () => Promise.reject("檔案被占用。");
  world.answers.server_history = () => Promise.reject("檔案被占用。");
  world.answers.server_addons = () => Promise.reject("檔案被占用。");
  await page("總覽", { core: "fabric" });
  expect(shown()).toContain("讀不到：檔案被占用。");
  await press("玩家");
  await press("紀錄");
  expect(shown()).toContain("讀不到紀錄：檔案被占用。");
  expect(shown()).not.toContain("沒有紀錄");
  await press("備份");
  await press("換成 原版");
  expect(shown()).toContain("讀不到現在有哪些模組");
});

test("設定還沒存檔就按啟動，要先說這次用的是原來的", async () => {
  await page("設定");
  await fill("最多幾位玩家", "33");
  await press("啟動");
  expect(shown()).toContain("這次會用原來的設定啟動");
  expect(called("server_start")).toHaveLength(0);
  await press("取消");
  expect(field("33"), "改到一半的不會不見").toBeDefined();
  await press("啟動");
  await press("照樣啟動");
  expect(called("server_start")).toHaveLength(1);
});

test("在另一個視窗換成原版之後，不會停在已經沒有的「模組」頁", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const fake = await page("模組", { core: "fabric" });
  fake.card.core = "vanilla";
  await vi.advanceTimersByTimeAsync(2500);
  await settle();
  expect(document.querySelector("[aria-current=page]")!.textContent).toBe("總覽");
});

test("世界的大小還在算的時候一直換頁，不會重複要後端算", async () => {
  const slow = later<number>();
  world.answers.server_world_size = () => slow.promise;
  await page("世界");
  const first = called("server_world_size").length;
  for (let i = 0; i < 5; i++) { await press("總覽"); await press("世界"); }
  expect(called("server_world_size")).toHaveLength(first);
  slow.done(5e6);
  await settle();
  expect(shown()).toContain("5.0 MB");
});

test("狀態來得比後端回答快時，總覽照樣會更新", async () => {
  await kept("總覽");
  await status({ state: "starting" });
  expect(shown()).toContain("正在啟動");
  // 每次都還沒回答完，就又有新的狀態。
  world.answers.server_events = () => new Promise((done) => setTimeout(() => done({ events: [], last: "" }), 120));
  for (let i = 0; i < 20; i++) {
    world.out.at(-1)!.send({ told: { is: "state", ...RUNNING, players: [`P${i}`] } });
    await new Promise((done) => setTimeout(done, 20));
  }
  expect(shown()).toContain("可以加入了");
});
