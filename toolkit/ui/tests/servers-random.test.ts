// 伺服器分頁：用固定的亂數種子亂按、亂打字，後端晚到、失敗、斷線，中途切換伺服器和關閉視窗。
//
// 要多跑幾個種子時設 `ANVILKIT_SEEDS`；失敗的訊息裡有種子和做過的事。
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, expect, test, vi } from "vitest";
import type { ServerCard, ServerEvent, ServerHeard, ServerStatus } from "../src/api";

const SEEDS = Number((globalThis as unknown as { process: { env: Record<string, string> } }).process.env.ANVILKIT_SEEDS ?? 6);
const STEPS = 100;

/** 每個種子的結果都相同的亂數（mulberry32）。 */
const dice = (seed: number) => () => {
  seed = (seed + 0x6d2b79f5) | 0;
  let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
  return ((t ^ (t >>> 14)) >>> 0) / 2 ** 32;
};
const pause = (ms = 0) => new Promise((done) => setTimeout(done, ms));

interface Fake { card: ServerCard; events: ServerEvent[]; values: Record<string, string>; memory: number; plan: Record<string, unknown> }
/** 會改變東西的指令；一按就送出時，一定要是畫面上的那一個伺服器。 */
const CHANGES = new Set(["server_save_settings", "server_configure", "server_start", "server_pack_later", "server_pack_forget", "server_pack_remove", "server_pack_add", "server_backup", "server_restore",
  "server_backup_plan", "server_world_switch", "server_world_delete", "server_upgrade", "server_switch_core", "server_player_act", "server_remove", "server_rename", "server_accept_eula", "server_ask"]);
/** 會換到別的分頁或打開別的程式，和這裡無關。 */
const SKIP = new Set(["翻譯這些模組"]);

/** 加在視窗上的處理，下一次開始之前要拿掉。 */
const heard: Parameters<typeof removeEventListener>[] = [];
afterEach(() => {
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
  const links = new Map<number, { id: string; send(heard: ServerHeard): void; open: boolean }>();
  let [closed, calm, clock, clicking] = [false, false, 100, null as string | null];
  const wrong: string[] = [];
  const make = (id: string, name: string) => fakes.set(id, {
    card: { id, name, version: "1.21.11", core: pick(["vanilla", "fabric", "paper"]), condition: "stopped", status: null, problem: null }, events: [],
    values: { "online-mode": "true", "max-players": "20", "resource-pack": "https://example.test/a.zip" }, memory: 4096,
    plan: { every: "day", number: 1, at: "04:00", keep: 10, folder: null, to: "local", cloud_folder: null },
  });
  make("a", "甲號");
  make("b", "乙號");
  if (chance(0.7)) Object.assign(fakes.get("a")!.card, { condition: "kept", status: { state: "running", since: 0, stuck: false, players: ["Alex"] } });
  const tell = (id: string) => {
    const card = fakes.get(id)?.card;
    links.forEach((link) => { if (link.id === id && link.open && card?.status) link.send({ told: { is: "state", ...structuredClone(card.status) } }); });
  };
  const become = (id: string, status: ServerStatus | null) => {
    const { card } = fakes.get(id)!;
    [card.condition, card.status] = [status ? "kept" : "stopped", status];
    if (status) return tell(id);
    links.forEach((link) => { if (link.id === id && link.open) { link.open = false; link.send("gone"); } });
  };
  const note = (id: string, what: ServerEvent["what"], detail = "") => fakes.get(id)?.events.unshift({ time: ++clock, what, detail });
  /** 伺服器自己會發生的事。 */
  const live = (id: string) => {
    const fake = fakes.get(id);
    const status = fake?.card.status;
    if (!fake || !status) return;
    if (status.saving !== undefined) { note(id, chance(0.7) ? "backed_up" : "backup_failed", "測試"); become(id, { ...status, saving: undefined }); }
    else if (status.state === "starting") { note(id, "ready"); become(id, { ...status, state: "running", players: ["Alex"] }); }
    else if (status.state === "stopping") { note(id, "stopped"); become(id, null); }
    else if (!calm && chance(0.2)) { note(id, "crashed"); note(id, "cloud_failed"); become(id, null); }
    else if (!calm && chance(0.3)) links.forEach((link) => { if (link.id === id && link.open) { link.open = false; link.send("gone"); } });
  };
  const level = { data_version: 4671, version: "1.21.11", name: null, mode: 0, difficulty: 2, hardcore: false, seed: "1", played: 5 };
  const commands: Record<string, (args: any) => unknown> = {
    server_list: () => [...fakes.values()].map(({ card }) => card),
    server_choices: () => ({ versions: ["26.4.1", "1.21.11"], memory_mb: 4096, total_mb: 16384, command_blocks: [], data_versions: { "26.4.1": 5141, "1.21.11": 4671 } }),
    server_create: ({ wish }) => { const id = `new${fakes.size}${++clock}`; make(id, wish.name); return id; },
    server_check: () => (chance(0.3) ? [{ what: "eula" }] : []),
    server_start: ({ id }) => become(id, { state: "starting", since: 0, stuck: false, players: [], ...(chance(0.3) ? { saving: 5 } : {}) }),
    server_open: ({ id, out }) => {
      if (fakes.get(id)?.card.condition !== "kept") throw "連不上。";
      const number = links.size + 1;
      links.set(number, { id, open: true, send: (heard) => out.onmessage(heard) });
      setTimeout(() => tell(id));
      return number;
    },
    server_leave: ({ link }) => { links.get(link)!.open = false; },
    server_ask: ({ link, ask }) => {
      const to = links.get(link)!;
      if (!to.open) throw "已經沒有連線了。";
      const status = fakes.get(to.id)?.card.status;
      if (ask.do === "stop" && status) become(to.id, { ...status, state: "stopping" });
      if (ask.do === "backup" && status) become(to.id, { ...status, saving: 1 });
      setTimeout(() => { if (to.open) to.send({ told: { is: "answer", id: ask.id, error: chance(0.2) && !calm ? "做不到。" : null } }); }, random() * 6);
    },
    server_events: ({ id }) => ({ events: fakes.get(id)?.events ?? [], last: "最後" }),
    server_place: () => ({ lan: null, port: 25565, files: "D:\\x" }),
    server_remove: ({ id }) => { if (fakes.has(id)) become(id, null); fakes.delete(id); },
    server_rename: ({ id, name }) => { fakes.get(id)!.card.name = name; },
    server_settings: ({ id }) => ({
      groups: [{ title: "玩法", fields: [{ key: "online-mode", name: "正版", kind: "bool" }, { key: "max-players", name: "人數", kind: "number" }] }], values: fakes.get(id)!.values,
      secrets: [], others: [], stamp: "s", running: {}, memory_mb: fakes.get(id)!.memory, total_mb: 16384, java: null, awake: "off", restart: false, has_icon: false,
    }),
    server_save_settings: ({ id, changes }) => { Object.assign(fakes.get(id)!.values, changes); },
    server_configure: ({ id, machine }) => { fakes.get(id)!.memory = machine.memory_mb; },
    server_icon: () => new ArrayBuffer(0),
    server_backups: ({ id }) => ({ plan: fakes.get(id)!.plan, folder: "D:\\備份", synced: false, world: "world", core: fakes.get(id)!.card.core, build: null, previous: null, saved: [{ file: "1.zip", time: 1, world: "world", version: "1.21.11", size: 5, manual: true, here: true, there: false, local: "D:\\1.zip", cloud: null }] }),
    server_backup_plan: ({ id, plan }) => { fakes.get(id)!.plan = plan; },
    server_paper_versions: () => ["26.4.1", "1.21.11"],
    server_paper_builds: () => ({ stable: { number: 1, stable: true }, test: null }),
    server_paper_files: () => [],
    server_addons: () => [],
    server_newer: () => ["26.4.1"],
    server_players: () => ({ allowed: [{ name: "Alex" }], ops: [{ name: "Alex", level: 4, bypass: false }], banned: [], banned_ips: [], broken: [], pending: [], whitelist: true }),
    server_player_act: () => true,
    server_history: () => [],
    server_worlds: () => [{ name: "world", active: true, fresh: false, problem: null, level }, { name: "另一個", active: false, fresh: false, problem: null, level }],
    server_world_size: () => 5,
    server_deaths: () => [],
    server_packs: () => ({ world: "world", enabled: ["file/a.zip"], pending: [{ pack: "disable", name: "a.zip" }], packs: [{ name: "a.zip", about: "", fits: true, terrain: false, problem: null }] }),
    server_pack_add: () => ({ name: "b.zip", about: "", fits: true, terrain: false, problem: null }),
    server_check_resource: () => ({ sha1: "a", id: "b", size: 1, about: "", fits: true }),
    server_peek: () => ({ level, resources: false }),
    server_usage: () => null,
    pick_path: () => (chance(0.3) ? null : "D:\\東西.zip"),
    pick_files: () => [],
    answer_close: ({ close }) => { closed ||= close; },
  };
  /** 這些在後端不會失敗，或失敗時介面本來就不處理。 */
  const sure = new Set(["server_list", "server_leave", "answer_close", "pick_path", "pick_files", "server_cancel"]);
  let cancelled = false;
  mockIPC(async (name, args: any) => {
    const about = args?.id ?? links.get(args?.link)?.id;
    if (clicking !== null && CHANGES.has(name) && fakes.get(about)?.card.name !== clicking) wrong.push(`畫面是「${clicking}」，${name} 送給「${about}」`);
    if (name === "server_cancel") cancelled = true;
    else if (/create|import|restore|upgrade|switch_core|server_backup$/.test(name)) cancelled = false;
    if (name !== "server_ask" && name !== "answer_close" && chance(0.6)) await pause(random() * 12);
    if (cancelled && /create|import|restore|upgrade|switch_core|server_backup$/.test(name)) throw { kind: "cancelled" };
    if (!sure.has(name) && !calm && chance(0.12)) throw name === "server_save_settings" && chance(0.5) ? { kind: "changed" } : { kind: "failed", message: `測試的失敗（${name}）。` };
    return structuredClone(commands[name]?.(args) ?? null);
  });

  const { page, enableHosting, hostMap } = await restart();
  document.body.replaceChildren(page());
  enableHosting(() => {});
  await pause(5);
  const title = () => {
    const back = [...document.querySelectorAll("button")].find((node) => node.textContent === "返回");
    const name = back?.nextElementSibling?.textContent ?? null;
    return [...fakes.values()].some(({ card }) => card.name === name) ? name : null;
  };
  /** 設定頁沒有未存的修改時，顯示的要和後端相同。 */
  const settled = () => {
    const search = document.querySelector<HTMLInputElement>("input[placeholder=搜尋設定]");
    const name = title();
    if (!search?.isConnected || search.value || !name || document.body.textContent!.includes("還沒存檔")) return;
    const fake = [...fakes.values()].find(({ card }) => card.name === name)!;
    const at = [...document.querySelectorAll("label")].find((node) => node.textContent === "人數");
    if (at) expect(document.getElementById(at.getAttribute("for")!), "設定頁和檔案不同").toMatchObject({ value: fake.values["max-players"] });
  };
  /** 最上面的彈窗，沒有的話就是整個畫面。 */
  const top = (): ParentNode => [...document.querySelectorAll("dialog")].at(-1) ?? document;
  const buttons = () => [...top().querySelectorAll<HTMLButtonElement>("button")].filter((node) => !node.disabled && !node.closest("[hidden]") && !SKIP.has(node.textContent ?? ""));
  const click = (node: HTMLElement) => {
    story.push(`按「${node.textContent}」`);
    // 彈窗可能屬於先前的伺服器，只看直接在畫面上按的。
    clicking = node.closest("dialog") ? null : title();
    try { node.click(); } finally { clicking = null; }
  };
  try {
    // 途中關掉了視窗，就到此為止。
    for (let step = 0; step < STEPS && !closed; step++) {
      const what = random();
      if (what < 0.62) {
        const all = buttons();
        // 會離開伺服器的少按一點，才做得到裡面的事。
        const inside = all.filter((node) => !["返回", "伺服器", "建立伺服器", "匯入現有的伺服器"].includes(node.textContent!));
        if (all.length) click(pick(inside.length && chance(0.9) ? inside : all));
      } else if (what < 0.76) {
        const input = pick([...top().querySelectorAll<HTMLInputElement>("input")]);
        if (input?.type === "checkbox") click(input);
        else if (input) {
          input.value = pick(["20", "30", "2048", "名稱", "05:00", ""]);
          story.push(`填「${input.value}」`);
          input.dispatchEvent(new Event("input"));
          if (chance(0.5)) input.dispatchEvent(new Event("change"));
        }
      } else if (what < 0.92) { const id = pick([...fakes.keys(), "a"]); story.push(`${id} 改變`); live(id); }
      else if (what < 0.985) { story.push("用地圖開"); if (top() === document) hostMap(`D:\\地圖${step}.zip`); }
      else { story.push("關閉視窗"); dispatchEvent(new Event("appclosing")); }
      await pause(chance(0.3) ? 15 : 0);
    }
    // 都穩定下來：做到一半的要做完，然後一定關得掉視窗。
    calm = true;
    story.push("穩定下來");
    for (let i = 0; i < 4; i++) { [...fakes.keys()].forEach(live); await pause(300); }
    expect(document.body.textContent, "有一直留著的「正在…」通知").not.toMatch(/正在(備份|核對伺服器|向 PaperMC 查有沒有)…/);
    expect(wrong).toEqual([]);
    settled();
    for (let i = 0; i < 60 && !closed; i++) {
      const last = [...document.querySelectorAll("dialog")].at(-1);
      const leave = last && [...last.querySelectorAll("button")].find((node) => ["放棄並關閉", "取消後關閉", "讓它繼續"].includes(node.textContent!));
      if (leave) click(leave);
      else if (last) last.close();
      else dispatchEvent(new Event("appclosing"));
      await pause(30);
    }
    expect(closed, "視窗關不掉").toBe(true);
  } catch (error) {
    throw new Error(`種子 ${seed}：${(error as Error).message}\n${story.slice(-40).join(" → ")}`);
  }
}

test("亂按、晚到、失敗、斷線、切換和關閉視窗之後，指令沒有送錯伺服器，視窗關得掉", { timeout: 20_000 * SEEDS }, async () => {
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: vi.fn(async () => {}) } });
  for (let seed = 1; seed <= SEEDS; seed++) await play(seed);
});
