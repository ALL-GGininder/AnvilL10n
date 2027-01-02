// 在瀏覽器裡扮演主程式，讓伺服器分頁有東西可以操作。由 `use.test.ts` 載入到頁面，掛在 `window.fake`。
type Any = any;
const RUNNING = { state: "running", since: 0, stuck: false, players: ["Alex", "Steve"] };
const servers = new Map<string, Any>();
/** 收到的 command，和送給背景程序的要求。 */
const calls: { name: string; args: Any }[] = [];
const asks: Any[] = [];
/** 每個 command 多久才回答（毫秒）；`answers` 換掉回答。 */
const delay: Record<string, number> = {};
const answers: Record<string, (args: Any) => unknown> = {};
const links: { id: string; open: boolean; send(message: Any): void }[] = [];
const heard: Record<number, (message: Any) => void> = {};
let next = 0;

const here = (id: string) => servers.get(id);
function add(id: string, more: Any = {}) {
  const server = {
    card: { id, name: `伺服器 ${id}`, version: "1.21.11", core: "vanilla", condition: "stopped", status: null, problem: null, ...more },
    plan: { every: "day", number: 1, at: "04:00", keep: 10, folder: null, to: "local", cloud_folder: null }, saved: [] as Any[], previous: null as Any,
    players: { allowed: [{ name: "Alex" }, { name: "Bob" }], ops: [{ name: "Alex", level: 4 }], banned: [], banned_ips: [], broken: [], pending: [], whitelist: true } as Any,
    worlds: [{ name: "world", active: true, fresh: true, level: null, problem: null }, { name: "第二個", active: false, fresh: true, level: null, problem: null }],
  };
  servers.set(id, server);
  return server;
}
/** 狀態變了；`null` 是停止。 */
function become(id: string, status: Any) {
  const { card } = here(id);
  [card.condition, card.status] = [status ? "kept" : "stopped", status];
  for (const link of links.filter((one) => one.id === id && one.open)) {
    link.send(status ? { told: { is: "state", ...status } } : "gone");
    link.open = status !== null;
  }
}
const COMMANDS: Record<string, (args: Any) => unknown> = {
  server_list: () => [...servers.values()].map(({ card }) => card), server_check: () => [], server_events: () => ({ events: [], last: "" }), server_place: () => ({ lan: null, port: 25565, allowed: null, files: "D:\\x" }),
  server_choices: () => ({ versions: ["26.4.1", "1.21.11"], memory_mb: 4096, total_mb: 16384, command_blocks: [], data_versions: {} }),
  server_start: ({ id }) => become(id, { ...RUNNING, state: "starting", players: [] }),
  server_open: ({ id, out }) => {
    let index = 0;
    links.push({ id, open: true, send: (message) => heard[out.id]?.({ index: index++, message: structuredClone(message) }) });
    const link = links.at(-1)!;
    setTimeout(() => { link.send({ run: "1" }); if (here(id).card.status) link.send({ told: { is: "state", ...here(id).card.status } }); });
    return links.length;
  },
  server_ask: ({ link, ask }) => {
    asks.push(ask);
    const { card } = here(links[link - 1].id);
    if (ask.do === "stop") become(card.id, { ...card.status, state: "stopping" });
    setTimeout(() => links[link - 1].send({ told: { is: "answer", id: ask.id, error: null } }));
  },
  server_backups: ({ id }) => { const { plan, saved, worlds, card, previous } = here(id); return { plan, folder: "D:\\備份", synced: false, world: worlds.find((one: Any) => one.active).name, saved, core: card.core, build: null, previous }; },
  server_backup_plan: ({ id, plan }) => { here(id).plan = plan; },
  server_players: ({ id }) => here(id).players, server_repair: () => "D:\\原檔", server_worlds: ({ id }) => here(id).worlds,
  server_settings: () => ({ groups: [], values: {}, secrets: [], others: [], stamp: "s", running: {}, memory_mb: 4096, total_mb: 16384, java: null, awake: "off", restart: false, has_icon: false }), server_icon: () => new ArrayBuffer(0),
};
Object.assign(window, {
  fake: { servers, calls, asks, delay, answers, RUNNING, add, become, here },
  __TAURI_INTERNALS__: {
    transformCallback: (one: (message: Any) => void) => { heard[++next] = one; return next; }, unregisterCallback: () => {},
    invoke: async (name: string, args: Any) => {
      calls.push({ name, args });
      if (delay[name]) await new Promise((done) => setTimeout(done, delay[name]));
      return structuredClone((await (answers[name] ?? COMMANDS[name] ?? (() => null))(args)) ?? null);
    },
  },
});
