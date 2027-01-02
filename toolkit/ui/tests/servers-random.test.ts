// 伺服器分頁：用固定的亂數種子亂按、亂打字，後端晚到、失敗、斷線，中途切換伺服器和關閉視窗。
//
// 時間是假的，所以很快，同一個種子每次都做一樣的事。要多跑幾個種子時設 `ANVILKIT_SEEDS`，只跑一個設
// `ANVILKIT_SEED`；失敗的訊息裡有種子和做過的事。
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, expect, test, vi } from "vitest";
import type { BackupPlan, PackAct, PlayerAct, PlayerEntry, ServerAddon, ServerBackup, ServerCard, ServerCore, ServerEvent, ServerHeard, ServerLine, ServerStatus, ServerWorld } from "../src/api";

interface Node { env: Record<string, string>; on(name: string, listener: (error: unknown) => void): void; off(name: string, listener: (error: unknown) => void): void }
const { process } = globalThis as unknown as { process: Node };
const SEEDS = Number(process.env.ANVILKIT_SEEDS ?? 12);
const ONLY = Number(process.env.ANVILKIT_SEED ?? 0);
const STEPS = 160;

/** 每個種子的結果都相同的亂數（mulberry32）。 */
const dice = (seed: number) => () => {
  seed = (seed + 0x6d2b79f5) | 0;
  let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
  return ((t ^ (t >>> 14)) >>> 0) / 2 ** 32;
};
/** 假的時間往前走。 */
const pause = (ms = 0) => vi.advanceTimersByTimeAsync(ms);
/** 後端做一件事要多久。 */
const work = (ms: number) => new Promise((done) => setTimeout(done, ms));

interface Fake {
  card: ServerCard; events: ServerEvent[]; values: Record<string, string>; memory: number; plan: BackupPlan; eula: boolean;
  worlds: ServerWorld[]; saved: ServerBackup[]; previous: { version: string; core: ServerCore; build: null } | null;
  packs: string[]; enabled: string[]; later: PackAct[]; addons: ServerAddon[];
  people: Record<"allowed" | "ops" | "banned" | "banned_ips", PlayerEntry[]>; waiting: PlayerAct[]; broken: { file: string; index: number | null; who: string; reason: string }[]; whitelist: boolean;
  run: string; lines: ServerLine[];
}
/** 會改變東西的指令；一按就送出時，一定要是畫面上的那一個伺服器。 */
const CHANGES = new Set(["server_save_settings", "server_configure", "server_start", "server_pack_later", "server_pack_forget", "server_pack_remove", "server_pack_add", "server_backup", "server_restore",
  "server_backup_plan", "server_world_switch", "server_world_delete", "server_world_create", "server_world_import", "server_upgrade", "server_switch_core", "server_update_paper", "server_go_back", "server_player_act", "server_player_forget", "server_repair",
  "server_addon_add", "server_addon_toggle", "server_addon_remove", "server_set_resource", "server_set_icon", "server_end_lost", "server_install_java", "server_download_again", "server_remove", "server_rename", "server_accept_eula", "server_ask"]);
/** 一次只做一個、可以取消的。 */
const JOBS = /create$|_import$|restore|upgrade|switch_core|server_backup$|update_paper|go_back|install_java|download_again|pack_add|check_resource/;
/** 會換到別的分頁或打開別的程式，和這裡無關；圖片要真的瀏覽器才縮得了。 */
const SKIP = new Set(["翻譯這些模組", "換圖示"]);
const PAGES = ["總覽", "主控台", "設定", "玩家", "備份", "世界", "資料包與資源包", "模組", "外掛", "死亡紀錄"];

/** 加在視窗上的處理，下一次開始之前要拿掉。 */
const heard: Parameters<typeof removeEventListener>[] = [];
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  clearMocks();
});

/** 重新開啟程式：模組裡記住的都從頭開始。 */
async function restart() {
  heard.splice(0).forEach((one) => removeEventListener(...one));
  localStorage.clear();
  vi.resetModules();
  const [{ tabs }, { servers }, { askBeforeClosing }, host, { beforeClosing, guardWindow }] = await Promise.all([
    import("../src/kit"), import("../src/tools/servers"), import("../src/tools/servers/closing"), import("../src/tools/servers/host"), import("../src/tools/shared/unsaved")]);
  const real = globalThis.addEventListener;
  globalThis.addEventListener = (...one: unknown[]) => { heard.push(one as never); real.apply(globalThis, one as never); };
  guardWindow();
  globalThis.addEventListener = real;
  beforeClosing(askBeforeClosing);
  return { page: () => tabs([servers]), ...host };
}

async function play(seed: number): Promise<void> {
  const random = dice(seed);
  const chance = (part: number) => random() < part;
  const pick = <T>(all: T[]): T => all[Math.floor(random() * all.length)];
  const story: string[] = [];
  const fakes = new Map<string, Fake>();
  const links = new Map<number, { id: string; send(heard: ServerHeard): void; open: boolean; left: boolean }>();
  let [closed, calm, clock, clicking, runs] = [false, false, 100, null as string | null, 0];
  /** 上次換頁之後有沒有失敗過；失敗的說明會留在畫面上。 */
  let stumbled = false;
  const wrong: string[] = [];
  const level = { data_version: 4671, version: "1.21.11", name: null, mode: 0, difficulty: 2, hardcore: false, seed: "1", played: 5 };
  const make = (id: string, name: string, core = pick<ServerCore>(["vanilla", "fabric", "paper"])) => fakes.set(id, {
    card: { id, name, version: "1.21.11", core, condition: "stopped", status: null, problem: null, port: 25565 }, events: [], eula: chance(0.8),
    values: { "online-mode": "true", "max-players": "20", "resource-pack": chance(0.5) ? "https://example.test/a.zip" : "", "white-list": "true" }, memory: 4096,
    plan: { every: pick(["day", "week", "hours", "month", "off"]), number: 1, at: "04:00", keep: 10, folder: null, to: "local", cloud_folder: null },
    worlds: [{ name: "world", active: true, fresh: false, problem: null, level }, { name: "另一個", active: false, fresh: false, problem: null, level }],
    saved: [{ file: "1.zip", time: 1, world: "world", version: "1.21.11", core, size: 5, manual: true, here: true, there: false, local: "D:\\1.zip", cloud: null }],
    previous: null, packs: ["a.zip", "b.zip"], enabled: ["file/a.zip", "file/b.zip"], later: [],
    addons: [{ file: "m.jar", enabled: true, id: "m", name: "模組甲", version: "1", game: "", client_only: false, missing: ["fabric-api"], problem: null }],
    people: { allowed: [{ name: "Alex" }], ops: [{ name: "Alex", level: 4, bypass: false }], banned: [{ name: "Steve", reason: "測試" }], banned_ips: [{ name: "192.0.2.7" }] },
    waiting: [], broken: chance(0.2) ? [{ file: "ops.json", index: 0, who: "", reason: "沒有名稱" }] : [], whitelist: true, run: "0", lines: [],
  });
  make("a", "甲號");
  make("b", "乙號");
  const running = (more: Partial<ServerStatus> = {}): ServerStatus => ({ state: "running", since: Date.now() / 1000, stuck: false, players: ["Alex"], ...more });
  const each = (id: string, done: (link: { send(heard: ServerHeard): void; open: boolean }) => void) => links.forEach((link) => { if (link.id === id && link.open) done(link); });
  const tell = (id: string) => {
    const status = fakes.get(id)?.card.status;
    if (status) each(id, (link) => link.send({ told: { is: "state", ...structuredClone(status) } }));
  };
  const cut = (id: string) => each(id, (link) => { link.open = false; link.send("gone"); });
  const become = (id: string, status: ServerStatus | null) => {
    const fake = fakes.get(id)!;
    if (status && !fake.card.status) [fake.run, fake.lines] = [String(++runs), []];
    [fake.card.condition, fake.card.status] = [status ? "kept" : "stopped", status];
    if (status) tell(id);
    else cut(id);
  };
  if (chance(0.7)) become("a", running());
  const note = (id: string, what: ServerEvent["what"], detail = "") => fakes.get(id)?.events.unshift({ time: ++clock, what, detail });
  /** 伺服器自己會發生的事。 */
  const live = (id: string) => {
    const fake = fakes.get(id);
    if (!fake) return;
    const { status, condition } = fake.card;
    if (!status) {
      // 在外面開著、保管程序不見了，或又好了。
      if (condition !== "stopped") fake.card.condition = "stopped";
      else if (!calm && chance(0.15)) fake.card.condition = pick(["outside", "lost", "unusable"]);
      return;
    }
    if (chance(0.4)) {
      const line: ServerLine = { number: (fake.lines.at(-1)?.number ?? 0) + 1, level: pick(["info", "warn", "error", null]), text: `第 ${++clock} 行` };
      fake.lines.push(line);
      each(id, (link) => link.send({ told: { is: "lines", lines: [line] } }));
    }
    if (status.saving !== undefined) { note(id, chance(0.7) ? "backed_up" : "backup_failed", "測試"); become(id, { ...status, saving: undefined, lists: (status.lists ?? 0) }); }
    else if (status.state === "starting") {
      note(id, "ready");
      // 記下來的，可以加入之後才送出。
      setTimeout(() => {
        fake.later.splice(0).forEach((act) => packed(fake, act));
        each(id, (link) => link.send({ told: { is: "packs", enabled: [...fake.enabled] } }));
      }, 40);
      fake.waiting.splice(0).forEach((act) => people(fake, act));
      become(id, running({ lists: (status.lists ?? 0) + 1 }));
    }
    else if (status.state === "stopping") { note(id, "stopped"); become(id, null); }
    else if (!calm && chance(0.15)) { note(id, "crashed"); note(id, "cloud_failed"); become(id, null); }
    else if (!calm && chance(0.3)) cut(id);
    else if (!calm && chance(0.3)) become(id, { ...status, players: chance(0.5) ? [] : ["Alex", "Steve"], deaths: (status.deaths ?? 0) + 1 });
  };
  const packed = (fake: Fake, act: PackAct) => {
    const own = `file/${act.name}`;
    const without = fake.enabled.filter((name) => name !== own);
    if (act.pack === "move") without.splice(act.after === null ? 0 : without.indexOf(act.after) + 1, 0, own);
    fake.enabled = act.pack === "enable" ? [...without, own] : without;
  };
  const people = (fake: Fake, act: PlayerAct) => {
    const put = (list: keyof Fake["people"], name: string, entry: PlayerEntry | null) => { fake.people[list] = [...fake.people[list].filter((one) => one.name !== name), ...(entry ? [entry] : [])]; };
    switch (act.act) {
      case "allow": return put("allowed", act.name, { name: act.name });
      case "disallow": return put("allowed", act.name, null);
      case "op": return put("ops", act.name, { name: act.name, level: 4, bypass: false });
      case "deop": return put("ops", act.name, null);
      case "level": return put("ops", act.name, { name: act.name, level: act.level, bypass: act.bypass });
      case "ban": return put("banned", act.name, { name: act.name, reason: act.reason });
      case "pardon": return put("banned", act.name, null);
      case "ban_ip": return put("banned_ips", act.target, { name: act.target });
      case "pardon_ip": return put("banned_ips", act.ip, null);
      case "gate": fake.whitelist = act.on;
    }
  };
  /** 要停止時才能做的。 */
  const still = (id: string) => {
    const fake = fakes.get(id);
    if (!fake) throw "找不到這個伺服器，可能已經被移走。";
    if (fake.card.condition !== "stopped") throw { kind: "failed", message: "請先停止伺服器。" };
    return fake;
  };
  const here = (id: string) => fakes.get(id) ?? (() => { throw "找不到這個伺服器，可能已經被移走。"; })();
  const commands: Record<string, (args: any) => unknown> = {
    server_list: () => [...fakes.values()].map(({ card }) => card),
    server_choices: () => ({ versions: ["26.4.1", "1.21.11"], memory_mb: 4096, total_mb: 16384, command_blocks: ["1.21.11"], data_versions: { "26.4.1": 5141, "1.21.11": 4671 } }),
    server_create: ({ wish }) => { const id = `new${fakes.size}${++clock}`; make(id, `${wish.name}${clock}`, wish.core); return id; },
    server_adopt: ({ name }) => { const id = `own${fakes.size}${++clock}`; make(id, `${name}${clock}`); return id; },
    server_accept_eula: ({ id }) => { here(id).eula = true; },
    server_check: ({ id }) => (here(id).eula ? [] : [{ what: "eula" }, { what: "no_java", needs: 21 }]),
    server_install_java: () => null,
    server_download_again: () => null,
    server_start: ({ id }) => { still(id); note(id, "started"); become(id, { state: "starting", since: 0, stuck: false, players: [], ...(chance(0.3) ? { saving: 5 } : {}) }); },
    server_end_lost: ({ id }) => { here(id).card.condition = "stopped"; },
    server_open: ({ id, run, after, out }) => {
      const fake = here(id);
      if (fake.card.condition !== "kept") throw "連不上。";
      const number = links.size + 1;
      const link = { id, open: true, left: false, send: (heard: ServerHeard) => out.onmessage(heard) };
      links.set(number, link);
      setTimeout(() => {
        if (!link.open) return;
        link.send({ run: fake.run });
        tell(id);
        const lines = fake.lines.filter((line) => run !== fake.run || line.number > after);
        if (lines.length) link.send({ told: { is: "lines", lines } });
      });
      return number;
    },
    server_leave: ({ link }) => { Object.assign(links.get(link)!, { open: false, left: true }); },
    server_ask: ({ link, ask }) => {
      const to = links.get(link)!;
      if (!to.open) throw "已經沒有連線了。";
      const fake = fakes.get(to.id)!;
      const { status } = fake.card;
      const error = chance(0.15) && !calm ? "做不到。" : null;
      if (error) stumbled = true;
      if (status && !error) {
        if (ask.do === "stop") become(to.id, { ...status, state: "stopping", saving: undefined });
        if (ask.do === "backup") become(to.id, { ...status, saving: 1 });
        if (ask.do === "cancel_backup" && status.saving !== undefined) { note(to.id, "backup_failed", "取消了"); become(to.id, { ...status, saving: undefined }); }
        if (ask.do === "kill") become(to.id, null);
        if (ask.do === "player") { people(fake, ask.act); become(to.id, { ...status, lists: (status.lists ?? 0) + 1 }); }
        if (ask.do === "pack") packed(fake, ask.act);
        if (ask.do === "pack" || ask.do === "packs") setTimeout(() => { if (to.open) to.send({ told: { is: "packs", enabled: [...fake.enabled] } }); });
      }
      setTimeout(() => { if (to.open) to.send({ told: { is: "answer", id: ask.id, error } }); }, calm ? 0 : random() * 6);
    },
    server_events: ({ id }) => ({ events: here(id).events, last: "最後" }),
    server_place: () => ({ lan: null, port: 25565, allowed: null, files: "D:\\x" }),
    server_remove: ({ id }) => { still(id); fakes.delete(id); },
    // 名稱相同的話，下面就分不出是哪一個。
    server_rename: ({ id, name }) => { here(id).card.name = `${name}${++clock}`; },
    server_settings: ({ id }) => ({
      groups: [{ title: "玩法", fields: [{ key: "online-mode", name: "正版", kind: "bool" }, { key: "max-players", name: "人數", kind: "number" }] }], values: here(id).values,
      secrets: [], others: [], stamp: "s", running: {}, memory_mb: here(id).memory, total_mb: 16384, java: null, awake: "off", restart: false, has_icon: false,
    }),
    server_save_settings: ({ id, changes }) => { Object.assign(here(id).values, changes); },
    server_configure: ({ id, machine }) => { here(id).memory = machine.memory_mb; },
    server_icon: () => new ArrayBuffer(0),
    server_backups: ({ id }) => {
      const { plan, card, previous, saved, worlds } = here(id);
      return { plan, folder: "D:\\備份", synced: false, world: worlds.find((world) => world.active)!.name, core: card.core, build: null, previous, saved };
    },
    server_backup_plan: ({ id, plan }) => { here(id).plan = plan; },
    server_backup: ({ id }) => {
      const { saved } = still(id);
      saved.unshift({ ...structuredClone(saved.at(-1)!), file: `${++clock}.zip`, time: clock });
      return saved[0].file;
    },
    server_restore: ({ id }) => { still(id); },
    server_upgrade: ({ id, version }) => { const fake = still(id); fake.previous = { version: fake.card.version, core: fake.card.core!, build: null }; fake.card.version = version; },
    server_switch_core: ({ id, core }) => { const fake = still(id); fake.previous = { version: fake.card.version, core: fake.card.core!, build: null }; fake.card.core = core; },
    server_update_paper: ({ id }) => { still(id); },
    server_go_back: ({ id }) => { const fake = still(id); if (fake.previous) [fake.card.version, fake.card.core, fake.previous] = [fake.previous.version, fake.previous.core, null]; },
    server_paper_versions: () => (chance(0.8) ? ["26.4.1", "1.21.11"] : ["1.21.11"]),
    server_paper_builds: () => ({ stable: chance(0.7) ? { number: 1, stable: true } : null, test: chance(0.5) ? { number: 2, stable: false } : null }),
    server_paper_newer: () => (chance(0.5) ? { number: 3, stable: chance(0.5) } : null),
    server_paper_files: () => ["bukkit.yml"],
    server_newer: ({ id }) => (here(id).card.version === "26.4.1" ? [] : ["26.4.1"]),
    server_addons: ({ id }) => here(id).addons,
    server_addon_add: ({ id }) => { const { addons } = still(id); addons.push({ ...addons[0] ?? { id: "n", version: "1", game: "", client_only: false, missing: [], problem: null, enabled: true }, file: `${++clock}.jar`, name: `模組${clock}` } as ServerAddon); },
    server_addon_toggle: ({ id, file, on }) => { still(id).addons.find((one) => one.file === file)!.enabled = on; },
    server_addon_remove: ({ id, file }) => { const fake = still(id); fake.addons = fake.addons.filter((one) => one.file !== file); },
    server_players: ({ id }) => { const { people, broken, waiting, whitelist } = here(id); return { ...people, broken, pending: waiting, whitelist }; },
    server_player_act: ({ id, act }) => {
      const fake = act.act === "level" ? here(id) : still(id);
      if (fake.card.condition === "stopped" && chance(0.5)) { people(fake, act); return true; }
      fake.waiting.push(act);
      return false;
    },
    server_player_forget: ({ id, act }) => { const fake = here(id); fake.waiting = fake.waiting.filter((one) => JSON.stringify(one) !== JSON.stringify(act)); },
    server_repair: ({ id }) => { still(id).broken = []; return "D:\\原檔"; },
    server_history: () => [{ time: 5, act: "op", who: "Alex", here: true }],
    server_worlds: ({ id }) => here(id).worlds,
    server_world_size: () => 5,
    server_world_switch: ({ id, world }) => { still(id).worlds.forEach((one) => { one.active = one.name === world; }); },
    server_world_create: ({ id, name }) => { here(id).worlds.push({ name: `${name}${++clock}`, active: false, fresh: true, problem: null, level: null }); },
    server_world_import: ({ id, name }) => { still(id).worlds.push({ name, active: false, fresh: false, problem: null, level }); },
    server_world_delete: ({ id, world }) => { const fake = still(id); if (fake.worlds.find((one) => one.name === world)?.active) throw "正在使用這個世界。"; fake.worlds = fake.worlds.filter((one) => one.name !== world); },
    server_deaths: ({ id }) => Array.from({ length: here(id).card.status?.deaths ?? 0 }, (_, time) => ({ time, player: "Alex", key: "k", args: [], text: "t", say: "死了", place: { dimension: "minecraft:overworld", x: 1, y: 2, z: 3 } })),
    server_packs: ({ id }) => {
      const { packs, enabled, later, worlds } = here(id);
      return { world: worlds.find((world) => world.active)!.name, enabled, pending: later, packs: packs.map((name) => ({ name, about: "", fits: true, terrain: name === "b.zip", problem: null })) };
    },
    server_pack_later: ({ id, act }) => { const fake = still(id); fake.later = [...fake.later.filter((one) => one.name !== act.name), act]; },
    server_pack_forget: ({ id, act }) => { const fake = here(id); fake.later = fake.later.filter((one) => one.name !== act.name); },
    server_pack_remove: ({ id, name }) => { const fake = here(id); fake.packs = fake.packs.filter((one) => one !== name); fake.enabled = fake.enabled.filter((one) => one !== `file/${name}`); fake.later = fake.later.filter((one) => one.name !== name); },
    server_pack_add: ({ id }) => { const fake = here(id); fake.packs = [...fake.packs.filter((one) => one !== "c.zip"), "c.zip"]; return { name: "c.zip", about: "", fits: true, terrain: false, problem: null }; },
    server_check_resource: () => ({ sha1: "a", id: "b", size: 1, about: "", fits: true }),
    server_set_resource: ({ id, url }) => { here(id).values["resource-pack"] = url ?? ""; },
    server_peek: () => ({ level: chance(0.3) ? { ...level, version: "26.4.1", data_version: 5141 } : level, resources: chance(0.5) }),
    server_usage: () => null,
    pick_path: () => (chance(0.3) ? null : "D:\\東西.zip"),
    pick_files: () => (chance(0.5) ? [] : ["D:\\n.jar"]),
    answer_close: ({ close }) => { closed ||= close; },
  };
  /** 這些在後端不會失敗，或失敗時介面本來就不處理。 */
  const sure = new Set(["server_list", "server_leave", "answer_close", "pick_path", "pick_files", "server_cancel"]);
  let job: { cancelled: boolean } | null = null;
  const missing = new Set<string>();
  mockIPC(async (name, args: any) => {
    const about = args?.id ?? links.get(args?.link)?.id;
    if (clicking !== null && CHANGES.has(name) && about !== clicking) wrong.push(`畫面是 ${clicking}，${name} 送給「${about}」`);
    if (name === "server_cancel") { if (job) job.cancelled = true; return null; }
    const mine = JOBS.test(name) ? { cancelled: false } : null;
    if (mine) {
      if (job) { stumbled = true; throw { kind: "failed", message: "正在做別的事，請等它完成。" }; }
      job = mine;
    }
    try {
      if (!calm && name !== "server_ask" && name !== "answer_close" && chance(0.6)) await work(chance(0.05) ? 4000 : random() * 12);
      if (mine) for (let i = 0; i < 10 && !mine.cancelled; i++) await work(calm ? 1 : random() * 20);
      if (mine?.cancelled) throw { kind: "cancelled" };
      if (!sure.has(name) && !calm && chance(0.1)) { stumbled = true; throw name === "server_save_settings" && chance(0.5) ? pick([{ kind: "changed" }, { kind: "fields", fields: { "max-players": "太大" } }]) : { kind: "failed", message: `測試的失敗（${name}）。` }; }
      if (!commands[name] && !/show|open_paper|plugin/.test(name)) missing.add(name);
      return structuredClone(commands[name]?.(args) ?? null);
    } finally { if (mine) job = null; }
  });

  const { page, enableHosting, hostMap } = await restart();
  vi.useFakeTimers({ now: 1_700_000_000_000, toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date", "performance", "requestAnimationFrame", "cancelAnimationFrame"] });
  const broke = (event: unknown) => { const one = (event as { error?: unknown }).error ?? event; wrong.push(`沒有處理的例外：${(one as Error)?.stack ?? JSON.stringify(one)}`); };
  addEventListener("error", broke);
  process.on("unhandledRejection", broke);
  document.body.replaceChildren(page());
  enableHosting(() => {});
  await pause(5);
  const back = () => [...document.querySelectorAll("button")].find((node) => node.textContent === "返回");
  const title = () => {
    const name = back()?.nextElementSibling?.textContent ?? null;
    return [...fakes.values()].some(({ card }) => card.name === name) ? name : null;
  };
  const named = (name: string | null) => [...fakes.values()].find(({ card }) => card.name === name);
  /** 設定頁的人數欄；不在畫面上時是 `null`。 */
  const count = () => {
    const search = document.querySelector<HTMLInputElement>("input[placeholder=搜尋設定]");
    if (!search?.isConnected || search.value) return null;
    const at = [...document.querySelectorAll("label")].find((node) => node.textContent === "人數");
    return at ? document.getElementById(at.getAttribute("for")!) as HTMLInputElement : null;
  };
  /** 設定頁沒有未存的修改時，顯示的要和後端相同。 */
  const settled = () => {
    const input = count();
    const fake = named(title());
    if (!input || !fake || document.body.textContent!.includes("還沒存檔")) return;
    expect(input.value, "設定頁和檔案不同").toBe(fake.values["max-players"]);
  };
  /** 打在人數欄、還沒存的。沒有問過就不見是錯的。 */
  let typed: { name: string; value: string } | null = null;
  const kept = () => {
    if (!typed) return;
    const fake = named(typed.name);
    if (!fake || fake.values["max-players"] === typed.value) typed = null;
    else if (title() !== typed.name) wrong.push(`離開「${typed.name}」，沒有問就丟掉還沒存的設定`);
    else if (count() && count()!.value !== typed.value) wrong.push(`人數打了「${typed.value}」，沒有存就變成「${count()!.value}」`);
  };
  /** 最上面的彈窗，沒有的話就是整個畫面。 */
  const top = (): ParentNode => [...document.querySelectorAll("dialog")].at(-1) ?? document;
  const buttons = () => [...top().querySelectorAll<HTMLButtonElement>("button")].filter((node) => !node.disabled && !node.closest("[hidden]") && !SKIP.has(node.textContent ?? ""));
  /** 彈窗打開時，畫面上是哪一個伺服器的編號。 */
  const owners = new WeakMap<Element, string | null>();
  const own = () => document.querySelectorAll("dialog").forEach((box) => { if (!owners.has(box)) owners.set(box, named(title())?.card.id ?? null); });
  const click = (node: HTMLElement) => {
    const words = node.textContent!;
    story.push(`按「${words}」`);
    if (["復原", "放棄修改", "重新讀取", "移除", "改名", "放棄並關閉"].includes(words)) typed = null;
    const box = node.closest("dialog");
    clicking = box ? owners.get(box) ?? null : named(title())?.card.id ?? null;
    try { node.click(); } finally { clicking = null; }
  };
  const fill = (input: HTMLInputElement, value: string) => {
    input.value = value;
    story.push(`填「${value}」`);
    const at = input === count() ? title() : null;
    input.dispatchEvent(new Event("input"));
    if (at) typed = { name: at, value };
  };
  /** 畫面上的字，以及按鈕能不能按。會隨時間改變的不算。 */
  const screen = () => {
    const all = [...document.querySelectorAll<HTMLElement>(".t, button")].filter((node) => !node.closest("[hidden], .kit-toasts, .kit-mirror"));
    const words = all.map((node) => (node.matches("button") ? `[${node.textContent}${(node as HTMLButtonElement).disabled ? "　停用" : ""}]` : node.textContent!.replace(/已經執行.*/, "已經執行")));
    const end = words.indexOf("伺服器資源包");
    return end < 0 ? words : words.slice(0, end);
  };
  const press = (words: string) => buttons().find((node) => node.textContent === words)?.click();
  try {
    // 途中關掉了視窗，就到此為止。
    const favourite = pick(PAGES);
    for (let step = 0; step < STEPS && !closed; step++) {
      own();
      const what = random();
      const options = [...top().querySelectorAll<HTMLElement>(".kit-option")];
      if (options.length) { const one = pick(options); story.push(`選「${one.textContent}」`); one.click(); }
      else if (count() && !document.querySelector("dialog") && chance(0.35)) {
        // 設定頁多改、多存，存檔途中也繼續改。
        const save = buttons().find((node) => node.textContent === "存檔");
        if (save && chance(0.5)) click(save);
        else fill(count()!, pick(["20", "30", "40"]));
      } else if (what < 0.62) {
        const all = buttons();
        // 會離開伺服器的少按一點，才做得到裡面的事；多看這個種子選的那一頁。
        const inside = all.filter((node) => !["返回", "伺服器", "建立伺服器", "匯入現有的伺服器"].includes(node.textContent!));
        const entry = !title() && chance(0.5) ? all.find((node) => node.matches(".kit-entry")) ?? all.find((node) => ["返回", "使用地圖"].includes(node.textContent!)) : undefined;
        const there = entry ?? (chance(0.12) ? all.find((node) => node.textContent === favourite) : undefined);
        const deep = inside.filter((node) => !PAGES.includes(node.textContent!));
        if (there) { stumbled = false; click(there); }
        else if (all.length) {
          const one = pick(deep.length && chance(0.7) ? deep : inside.length && chance(0.9) ? inside : all);
          if (PAGES.includes(one.textContent!)) stumbled = false;
          click(one);
        }
      } else if (what < 0.76) {
        const input = pick([...top().querySelectorAll<HTMLInputElement>("input")].filter((node) => !node.disabled));
        if (input?.type === "checkbox") click(input);
        else if (input) {
          fill(input, pick(["20", "30", "2048", "Notch", "名稱", "05:00", "https://example.test/b.zip", ""]));
          if (chance(0.5)) input.dispatchEvent(new Event("change"));
          // 填錯的原因會留到改好或換頁為止。
          if (input.getAttribute("aria-invalid") === "true") stumbled = true;
          if (chance(0.3)) input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
        }
      } else if (what < 0.92) { const id = pick([...fakes.keys(), "a"]); story.push(`${id} 改變`); live(id); }
      else if (what < 0.985) { const box = top(); if (box !== document) { story.push("按 Esc"); (box as HTMLDialogElement).close(); } }
      else if (what < 0.995) { story.push("用地圖開"); if (top() === document) hostMap(`D:\\地圖${step}.zip`); }
      else { story.push("關閉視窗"); dispatchEvent(new Event("appclosing")); }
      await pause(chance(0.3) ? 15 : chance(0.05) ? 2500 : 0);
      own();
      kept();
      expect(wrong).toEqual([]);
    }
    // 都穩定下來：做到一半的要做完，然後一定關得掉視窗。
    calm = true;
    story.push("穩定下來");
    for (let i = 0; i < 12; i++) { [...fakes.keys()].forEach(live); await pause(1500); }
    expect(document.body.textContent, "有一直留著的「正在…」").not.toMatch(/正在(備份|核對伺服器|向 PaperMC 查|向 Mojang 查|看選的世界|下載並檢查|取消|建立「)/);
    expect([...missing], "假的後端沒有這些").toEqual([]);
    kept();
    expect(wrong).toEqual([]);
    settled();

    // 重新打開同一頁，看到的要相同：沒有過期的內容，也沒有一直停用的按鈕。
    for (let i = 0; i < 20 && !closed; i++) { [...document.querySelectorAll("dialog")].at(-1)?.close(); await pause(20); }
    if (!closed) expect([...document.querySelectorAll("dialog")].map((box) => box.textContent), "彈窗關不掉").toEqual([]);
    const name = title();
    const shown = document.querySelector("[aria-current=page]")?.textContent;
    if (!closed && !document.querySelector("dialog") && name && shown && !(shown === "死亡紀錄" && !buttons().some((node) => node.textContent === "全部的玩家")) && !document.body.textContent!.includes("還沒存檔")) {
      story.push(`比對「${name}」的「${shown}」`);
      const view = buttons().find((node) => node.ariaPressed === "true")?.textContent;
      document.querySelectorAll<HTMLInputElement>("input[placeholder^=搜尋]").forEach((input) => { input.value = ""; input.dispatchEvent(new Event("input")); });
      document.querySelectorAll<HTMLInputElement>("input[type=checkbox]:checked").forEach((input) => { if (shown === "主控台") input.click(); });
      if (stumbled) press(shown);
      await pause(100);
      const before = screen();
      press("返回");
      // 在別頁也可能有還沒存的設定。
      press("放棄修改");
      await pause(3100);
      expect(title(), "回不到清單").toBe(null);
      expect([...links.values()].filter((link) => !link.left && link.open).length, "離開之後連線還開著").toBe(0);
      await pause(12_000);
      expect(vi.getTimerCount(), "離開之後還有計時器").toBeLessThanOrEqual(1);
      buttons().find((node) => node.querySelector(".t")?.textContent === name)!.click();
      await pause(50);
      press(shown);
      await pause(50);
      if (view) press(view);
      await pause(2100);
      const after = screen();
      const only = (some: string[], others: string[]) => some.filter((one) => !others.includes(one));
      expect({ 只有原本: only(before, after), 只有重開: only(after, before) }, "和重新打開的不同").toEqual({ 只有原本: [], 只有重開: [] });
      expect(before, "和重新打開的順序不同").toEqual(after);
    }
    for (let i = 0; i < 60 && !closed; i++) {
      const last = [...document.querySelectorAll("dialog")].at(-1);
      const leave = last && [...last.querySelectorAll("button")].find((node) => ["放棄並關閉", "取消後關閉", "讓它繼續"].includes(node.textContent!));
      if (leave) click(leave);
      else if (last) last.close();
      else dispatchEvent(new Event("appclosing"));
      await pause(30);
    }
    expect(closed, "視窗關不掉").toBe(true);
    expect(wrong).toEqual([]);
  } catch (error) {
    const { message, actual } = error as Error & { actual?: unknown };
    throw new Error(`種子 ${seed}：${message}${actual && typeof actual === "object" ? `\n${JSON.stringify(actual)}` : ""}\n${story.slice(-40).join(" → ")}`);
  } finally {
    removeEventListener("error", broke);
    process.off("unhandledRejection", broke);
    vi.useRealTimers();
  }
}

test("亂按、晚到、失敗、斷線、切換和關閉視窗之後，指令沒有送錯伺服器，畫面沒有過期，視窗關得掉", { timeout: 20_000 * SEEDS }, async () => {
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: vi.fn(async () => {}) } });
  if (ONLY) return play(ONLY);
  const failed: string[] = [];
  for (let seed = 1; seed <= SEEDS; seed++) await play(seed).catch((error) => failed.push((error as Error).message));
  expect(failed.join("\n\n"), `${failed.length} 個種子失敗`).toBe("");
});
