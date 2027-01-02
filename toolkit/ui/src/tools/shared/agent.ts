// 連接其他 Agent：各家的設定寫法、複製、測試連線（計畫 3.3、M6）。兩個工具共用。
import { agentCopied, agentSetup, changeSettings, getSettings, testConnection } from "../../api";
import * as kit from "../../kit";
import { PRIVACY } from "./privacy";

export type Server = "map" | "mods" | "items";
type Agent = "claude" | "antigravity" | "codex" | "desktop";

const SERVERS: Record<Server, { title: string; tools: string[] }> = {
  map: { title: "地圖翻譯", tools: ["component_info", "progress", "next_batch", "submit_translations", "lookup_names"] },
  mods: { title: "模組翻譯", tools: ["component_info", "progress", "next_batch", "submit_translations", "lookup_names"] },
  items: { title: "物品產生器", tools: ["search_items", "describe_item", "build_item", "parse_item", "build_villager", "build_spawner"] },
};
const AGENTS: { value: Agent; label: string }[] = [
  { value: "claude", label: "Claude Code" }, { value: "antigravity", label: "Antigravity CLI" },
  { value: "codex", label: "Codex" }, { value: "desktop", label: "Claude Desktop" },
];
/** 物品產生器沒有固定的流程，給一個可以照著改的例子。 */
const ITEM_PROMPT = "請用 anvilkit-items 的工具做一把 1.21.8 的鐵劍，名字叫霜刃，鋒利 5，把指令給我。";
const AGENT_KEY = "agent";
/** 以前的說明只提到地圖，所以第一次連接模組翻譯時再說一次。 */
const MODS_TOLD = "agent-mods-told";

/** 要複製的設定和使用說明。寫法照各家的說明文件。 */
export function setupFor(agent: Agent, server: Server, exe: string): { config: string; how: string; limit: string } {
  const name = `anvilkit-${server}`;
  const { tools } = SERVERS[server];
  const json = (more: object) => JSON.stringify({ mcpServers: { [name]: { command: exe, args: ["mcp", server], ...more } } }, null, 2);
  switch (agent) {
    case "claude":
      return {
        // 沒有 --scope user 時，只有執行指令的那個資料夾看得到。
        config: `claude mcp add --scope user ${name} -- "${exe}" mcp ${server}`,
        how: `以前加過的話，先執行 claude mcp remove --scope user ${name}`,
        limit: `建議這樣啟動，Agent 就只能用這個工具：claude --tools= --allowedTools mcp__${name}`,
      };
    case "antigravity":
      return {
        config: json({ enabledTools: tools }), how: "加進使用者資料夾的 .gemini\\config\\mcp_config.json。第一次用到時會問能不能使用，請選允許。",
        limit: "Agent 要求執行指令或改檔案時請拒絕，翻譯用不到。",
      };
    case "codex":
      return {
        // TOML 的雙引號字串和 JSON 的跳脫寫法相同；用單引號的話，路徑裡有單引號就會壞掉。
        config: `[mcp_servers.${name}]\ncommand = ${JSON.stringify(exe)}\nargs = ["mcp", "${server}"]\nenabled_tools = ${JSON.stringify(tools)}`,
        how: "加進使用者資料夾的 .codex\\config.toml。", limit: "建議這樣啟動，Agent 就不能改檔案：codex --sandbox read-only",
      };
    case "desktop":
      return {
        config: json({}), how: "設定 → 開發人員 → 編輯設定，存檔後重新開啟 Claude Desktop。",
        limit: "建議先關閉其他能執行指令或改檔案的工具。",
      };
  }
}

/** 第一次連接前先說明文字會送到哪裡；看過就不再問。讀不到設定時當成沒看過。 */
export async function agentDialog(first: Server): Promise<void> {
  const told = first !== "mods" || localStorage.getItem(MODS_TOLD) !== null;
  if (told && (await getSettings().catch(() => null))?.privacy_read) return openAgent(first);
  const box: HTMLDialogElement = kit.dialog({
    title: "連接之前",
    body: [kit.message("info", `接上 Agent 之後，${first === "mods" ? "模組" : "地圖"}的文字會離開這台電腦。`), ...PRIVACY.map((line) => kit.text(line, "soft", { wrap: true }))],
    actions: [kit.button("取消", () => box.close()), kit.button("知道了，繼續", () => {
      box.close();
      // 存不了就下次再問一次。
      void changeSettings({ privacy_read: true }).catch(() => {});
      localStorage.setItem(MODS_TOLD, "1");
      void openAgent(first);
    }, { tone: "primary" })],
  });
}

async function openAgent(first: Server): Promise<void> {
  let server = first;
  const saved = localStorage.getItem(AGENT_KEY);
  let agent: Agent = AGENTS.find(({ value }) => value === saved)?.value ?? "claude";
  let exe: string;
  let prompts: Record<Server, string>;
  try {
    const setup = await agentSetup();
    exe = setup.exe;
    prompts = { ...setup.prompts, items: ITEM_PROMPT };
  } catch (error) {
    return kit.toast("不能產生設定", String(error), 10);
  }

  const config = kit.textArea("", () => {}, { label: "設定", readOnly: true, rows: 3, font: "system" });
  const prompt = kit.textArea("", () => {}, { label: "提示詞", readOnly: true, rows: 3, font: "system" });
  const where = kit.el("div");
  const how = kit.el("div");
  const limit = kit.el("div");
  /** 複製和測試的結果，放在各自的按鈕附近。小視窗要捲動，所以捲到看得見。 */
  const [configSaid, promptSaid, testSaid] = [kit.el("div"), kit.el("div"), kit.el("div")];
  const tell = (at: HTMLElement, kind: kit.MessageKind, line: string) => {
    for (const one of [configSaid, promptSaid, testSaid]) one.replaceChildren();
    at.append(kit.message(kind, line));
    at.scrollIntoView({ block: "nearest" });
  };
  const draw = () => {
    const setup = setupFor(agent, server, exe);
    config.setValue(setup.config);
    prompt.setValue(prompts[server]);
    where.replaceChildren(kit.heading(agent === "claude" ? "1. 複製設定，在終端機執行一次" : "1. 複製設定，貼進設定檔"));
    how.replaceChildren(kit.text(setup.how, "soft", { wrap: true }));
    limit.replaceChildren(kit.text(setup.limit, "muted", { wrap: true }));
    for (const one of [configSaid, promptSaid, testSaid]) one.replaceChildren();
  };
  const copy = async (from: typeof config, at: HTMLElement, name: string, done: string): Promise<boolean> => {
    try {
      await navigator.clipboard.writeText(from.input.value);
      tell(at, "done", done);
      return true;
    } catch {
      from.input.focus();
      from.input.select();
      tell(at, "warning", `沒有複製成功。${name}已經選取，請按 Ctrl+C。`);
      return false;
    }
  };
  const copyConfig = async () => {
    // 記不下來只是以後不能提醒程式換了位置，不影響這次複製。
    if (await copy(config, configSaid, "設定", "設定已複製。主程式搬到別的資料夾後，要重新複製一次。")) await agentCopied().catch(() => {});
  };
  const copyPrompt = () => copy(prompt, promptSaid, "提示詞", "提示詞已複製。到 Agent 的對話貼上，再送出。");
  const test = async () => {
    const asked = server;
    testButton.disabled = true;
    tell(testSaid, "info", "正在測試，通常幾秒就好，最多 45 秒。");
    const { ok, message } = await testConnection(asked).catch((error) => ({ ok: false, message: String(error) }));
    testButton.disabled = false;
    // 等的時候換了另一個工具，結果就不是問它的了。
    if (asked === server) tell(testSaid, ok ? "done" : "error", `${SERVERS[asked].title}：${ok ? "AnvilKit 這邊正常，" : ""}${message}`);
  };
  const testButton = kit.button("測試連線", () => test());
  draw();
  const box: HTMLDialogElement = kit.dialog({
    title: "連接其他 Agent", wide: true,
    body: [
      kit.row(
        kit.dropdown(AGENTS, agent, (next) => { agent = next; localStorage.setItem(AGENT_KEY, next); draw(); }, "Agent："),
        kit.dropdown((["map", "mods", "items"] as const).map((value) => ({ value, label: SERVERS[value].title })), server, (next) => { server = next; draw(); }, "工具：")),
      where, how, kit.scrollArea("設定", config), kit.row(limit, kit.spacer(), kit.button("複製設定", () => copyConfig(), { tone: "primary" })), configSaid,
      kit.heading("2. 複製提示詞，貼進 Agent 的對話"),
      kit.text("Agent 已經開著的話，先關掉再開，才看得到新的工具。連上之後它不會自己開始，AnvilKit 也不能叫它開始，要在它的對話裡說。", "soft", { wrap: true }),
      kit.scrollArea("提示詞", prompt), kit.row(kit.spacer(), kit.button("複製提示詞", () => copyPrompt(), { tone: "primary" })), promptSaid,
      kit.text("一次只接一個 Agent。同時接兩個不會弄壞譯文，但會重複翻譯，浪費額度。", "muted", { wrap: true }), testSaid,
    ],
    actions: [testButton, kit.button("關閉", () => box.close())],
  });
}

/** 主程式搬過位置時，之前複製的設定已經失效，提醒重新複製。 */
export async function remindMoved(): Promise<void> {
  const { moved } = await agentSetup();
  if (!moved) return;
  const box: HTMLDialogElement = kit.dialog({
    title: "請重新複製 Agent 的設定",
    body: [kit.message("warning", "主程式換了位置，Agent 還在找原來的地方，所以會連不上。")],
    actions: [kit.button("稍後", () => box.close()), kit.button("連接其他 Agent", () => { box.close(); void agentDialog("map"); }, { tone: "primary" })],
  });
}
