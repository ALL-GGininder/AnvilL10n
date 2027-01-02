// 在 AnvilKit 裡叫 Claude Code 翻譯的那一排按鈕（P4-U3）。真的程序在 crates/agent 和 tests-pixel/map.test.ts 測。
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { AgentCheck, AgentRefusal, AgentState } from "../src/api";
import { type ClaudeControl, claudeRow } from "../src/tools/shared/translate/claude";
import { createDesk } from "../src/tools/shared/translate/dialogs";
import shared from "./agent.json";

/** 只記下寫了什麼的終端機；真的 xterm 要有畫布，在 tests-pixel 測。 */
const typed = vi.hoisted(() => ({ data: (_: string) => {}, shown: [] as string[], keys: (_: KeyboardEvent): boolean => true, selection: "" }));
vi.mock("@xterm/xterm", () => ({
  Terminal: class {
    cols = 100; rows = 30; options = {};
    loadAddon() {}
    onData(listen: (text: string) => void) { typed.data = listen; }
    onResize() {}
    attachCustomKeyEventHandler(listen: typeof typed.keys) { typed.keys = listen; }
    open() {} focus() {} dispose() {} clearSelection() { typed.selection = ""; }
    hasSelection() { return typed.selection !== ""; }
    getSelection() { return typed.selection; }
    write(text: string) { typed.shown.push(text); }
  },
}));
vi.mock("@xterm/addon-fit", () => ({ FitAddon: class { fit() {} } }));
vi.mock("@xterm/xterm/css/xterm.css", () => ({}));

const IDLE: AgentState = { active: null, last: null, terminal: null };
const running = shared.running as AgentState;
const report = (serial: number, outcome: object, more: object = {}): AgentState =>
  ({ ...IDLE, last: { ...(shared.done as AgentState).last!, serial, kind: "map", workspace: "first", outcome, ...more } as AgentState["last"] });

let calls: { command: string; args: any }[];
let check: AgentCheck;
let state: AgentState | (() => never);
let answers: Record<string, (args: any) => unknown>;
let serial = 100;
const called = (command: string) => calls.filter((call) => call.command === command);

beforeEach(() => {
  vi.useFakeTimers();
  document.body.replaceChildren();
  localStorage.clear();
  [calls, check, state, answers, typed.shown] = [[], shared.check as AgentCheck, IDLE, {}, []];
  mockIPC((command, args) => {
    calls.push({ command, args });
    if (answers[command]) return answers[command](args);
    if (command === "agent_check") return check;
    if (command === "agent_state") return typeof state === "function" ? state() : state;
    if (["agent_start", "agent_stop", "terminal_open", "terminal_write", "terminal_resize", "terminal_close", "change_settings"].includes(command)) return null;
    if (command.startsWith("plugin:")) return null;
    throw new Error(`沒有預期的呼叫：${command}`);
  });
});
let row: ClaudeControl | undefined;
afterEach(() => {
  row?.leave();
  for (const box of document.querySelectorAll("dialog")) box.close();
  clearMocks();
  vi.useRealTimers();
});

const wait = (ms = 0) => vi.advanceTimersByTimeAsync(ms);
const changed = vi.fn();
const show = async (stage: Parameters<ClaudeControl["setStage"]>[0] = "names") => {
  row = claudeRow({ kind: "map", workspace: "first", onChange: changed, say: createDesk("map", document.body, () => {}).notice });
  document.body.append(row);
  row.setStage(stage);
  await wait(5);
  return row;
};
const box = () => [...document.querySelectorAll("dialog")].at(-1);
const button = (label: string) => [...(box() ?? document).querySelectorAll("button")].find((b) => b.textContent === label)!;
const refuse = (kind: AgentRefusal["kind"]) => { throw shared.refusals.find((one) => one.kind === kind); };

test("按鈕跟著階段：名稱、其他文字；等人確認和做完時不顯示", async () => {
  const row = await show("names");
  expect(button("翻譯名稱")).toBeDefined();
  row.setStage("text");
  expect(button("翻譯其他文字")).toBeDefined();
  for (const stage of ["waiting_for_person", "done"] as const) {
    row.setStage(stage);
    expect(row.hidden).toBe(true);
  }
});

test("第一次先說明文字送到哪裡：記下來才開始，記不下來就停在這裡", async () => {
  let read = false;
  answers.agent_start = () => (read ? null : refuse("unread"));
  answers.change_settings = () => { throw "設定沒有存檔（測試）"; };
  await show();
  button("翻譯名稱").click();
  await wait();
  expect(box()!.textContent).toContain("Anthropic");
  button("知道了，繼續").click();
  await wait();
  expect(box()!.textContent).toContain("設定沒有存檔（測試）");
  expect(called("agent_start")).toHaveLength(1);
  answers.change_settings = ({ changes }) => { expect(changes).toEqual({ agent_read: true }); read = true; return null; };
  button("知道了，繼續").click();
  await wait();
  expect(box()).toBeUndefined();
  expect(called("agent_start").at(-1)!.args).toEqual({ kind: "map", task: "names", model: null, allowApiKey: false });
});

test("翻譯時每交回一批，「停止」都是同一顆按鈕，焦點不會不見", async () => {
  state = running;
  await show();
  const halt = button("停止");
  const inside = halt.querySelector(".t")!.firstChild;
  halt.focus();
  state = { ...running, active: { ...running.active!, accepted: running.active!.accepted + 40 } };
  await wait(1100);
  expect(row!.textContent).toContain(`已交回 ${running.active!.accepted + 40} 筆`);
  expect([button("停止"), document.activeElement]).toEqual([halt, halt]);
  // 按下的當時指著的是裡面的字，換掉的話放開時就不算按了。
  expect(halt.querySelector(".t")!.firstChild).toBe(inside);
  halt.click();
  await wait();
  expect(called("agent_stop")).toHaveLength(1);
});

test("停下來的說明不打斷正在打的字，改完這一筆才顯示", async () => {
  await show();
  const area = document.createElement("textarea");
  const editor = document.createElement("div");
  editor.className = "kit-tr";
  editor.append(area);
  document.body.append(editor);
  area.focus();
  state = report(++serial, { kind: "no_progress" });
  await wait(2500);
  expect([box(), document.activeElement]).toEqual([undefined, area]);
  editor.remove();
  await wait(2500);
  expect(box()!.textContent).toContain("沒有翻成");
});

test("另外收費時要先同意；取消就不開始", async () => {
  answers.agent_start = ({ allowApiKey }) => (allowApiKey ? null : refuse("metered"));
  await show("text");
  button("翻譯其他文字").click();
  await wait();
  expect(box()!.textContent).toContain("另外收費");
  button("取消").click();
  await wait();
  expect(called("agent_start")).toHaveLength(1);
  expect(button("翻譯其他文字").disabled).toBe(false);
  button("翻譯其他文字").click();
  await wait();
  button("我知道，繼續").click();
  await wait();
  expect(called("agent_start").at(-1)!.args).toEqual({ kind: "map", task: "text", model: null, allowApiKey: true });
});

test("還不能用 Claude 時，也看得出三種翻法；按了翻譯就帶到缺的那一步", async () => {
  const labels = () => [...row!.querySelectorAll("button")].map((b) => b.textContent);
  check = { ...check, claude: false, billing: null };
  await show();
  expect(labels()).toEqual(["翻譯名稱", "怎麼安裝", "連接其他 Agent"]);
  expect(row!.textContent).toContain("可以在這裡用 Claude 翻（要先安裝）、交給其他 Agent，或自己在表格裡填。");
  answers.agent_start = () => refuse("no_claude");
  button("翻譯名稱").click();
  await wait();
  expect(box()!.textContent).toContain("先安裝 Claude Code");
  box()!.close();
  row!.leave();
  row!.remove();

  check = { ...check, claude: true };
  await show("text");
  expect(labels()).toEqual(["翻譯其他文字", "登入 Claude", "連接其他 Agent"]);
  answers.agent_start = () => refuse("logged_out");
  button("翻譯其他文字").click();
  await wait(5);
  expect(box()!.textContent).toContain("登入由 Claude Code 處理");
});

test("在別的地方裝好之後直接按翻譯：開始了就不再叫人安裝", async () => {
  check = { ...check, claude: false, billing: null };
  await show();
  check = shared.check as AgentCheck;
  answers.agent_start = () => null;
  button("翻譯名稱").click();
  await wait();
  expect([called("agent_check").length, button("怎麼安裝")]).toEqual([2, undefined]);
  expect(row!.textContent).toContain("模型：");
});

test("還沒問到 Claude 能不能用時，就可以連接其他 Agent", async () => {
  answers.agent_check = () => new Promise(() => {});
  await show();
  expect([...row!.querySelectorAll("button")].map((b) => b.textContent)).toEqual(["連接其他 Agent"]);
  expect(row!.hidden).toBe(false);
});

test("沒有安裝：說明去哪裡裝，再檢查一次就好；不能開始的其他原因照樣說明", async () => {
  check = { ...check, claude: false, billing: null };
  await show();
  button("怎麼安裝").click();
  expect(box()!.querySelector("input")!.value).toBe("https://example.com/");
  check = shared.check as AgentCheck;
  button("再檢查一次").click();
  await wait();
  answers.agent_start = () => refuse("other");
  button("翻譯名稱").click();
  await wait();
  expect(box()!.textContent).toContain("原因");
});

test("沒有登入：在終端機登入，結束後按鈕自動變成可以用", async () => {
  check = { ...check, billing: null };
  await show();
  let screen: any;
  answers.terminal_open = (args) => { expect(args).toMatchObject({ login: true, columns: 100, rows: 30, model: null }); screen = args.screen; return null; };
  button("登入 Claude").click();
  await vi.waitFor(() => expect(screen).toBeDefined());
  await wait();
  screen.onmessage({ kind: "text", text: "請在瀏覽器登入" });
  expect(typed.shown).toEqual(["請在瀏覽器登入"]);
  expect([...box()!.querySelectorAll("button")].map((b) => b.textContent)).toEqual(["關閉"]);
  check = shared.check as AgentCheck;
  screen.onmessage({ kind: "ended" });
  await wait(10);
  expect(box()).toBeUndefined();
  expect(called("terminal_close")).toHaveLength(0);
  expect(button("翻譯名稱").disabled).toBe(false);
});

test("對話：開好之前打的字不會不見，照順序送；按鈕只送一行；有選取時 Ctrl+C 是複製；結束後不能再輸入", async () => {
  check = { ...check, prompt: "第一行\n第二行" };
  await show();
  let opened!: () => void;
  let screen: any;
  answers.terminal_open = (args) => { screen = args.screen; return new Promise<void>((done) => { opened = done; }); };
  button("和 Claude 對話").click();
  await vi.waitFor(() => expect(screen).toBeDefined());
  typed.data("早");
  typed.data("安");
  expect(called("terminal_write")).toHaveLength(0);
  opened();
  await wait(5);
  button("送出翻譯指示").click();
  await wait(5);
  expect(called("terminal_write").map(({ args }) => args.text)).toEqual(["早安", "第一行 第二行\r"]);
  const copied: string[] = [];
  vi.stubGlobal("navigator", { clipboard: { writeText: async (text: string) => { copied.push(text); } } });
  typed.selection = "https://claude.example/login";
  const press = (key: string) => typed.keys(new KeyboardEvent("keydown", { key, ctrlKey: true, cancelable: true }));
  expect([press("c"), press("c"), press("v")]).toEqual([false, true, false]);
  expect(copied).toEqual(["https://claude.example/login"]);
  vi.unstubAllGlobals();
  // Esc 要交給 Claude，不能關掉視窗。
  const cancel = new Event("cancel", { cancelable: true });
  box()!.dispatchEvent(cancel);
  expect(cancel.defaultPrevented).toBe(true);
  screen.onmessage({ kind: "ended" });
  expect(button("送出翻譯指示").disabled).toBe(true);
  expect(box()!.textContent).toContain("不能再輸入");
  typed.data("還在嗎");
  await wait(5);
  expect(called("terminal_write")).toHaveLength(2);
  button("關閉").click();
  await wait(5);
  expect(called("terminal_close")).toHaveLength(0);
});

test("翻譯中：顯示交回幾筆與等待重試，交回時更新表格；可以停止", async () => {
  await show();
  changed.mockClear();
  state = running;
  button("翻譯名稱").click();
  await wait(5);
  expect(row!.textContent).toContain("Claude 正在翻名稱，已交回 3 筆");
  expect(row!.busy).toBe(true);
  expect(changed).toHaveBeenCalledTimes(1);
  state = { ...running, active: { ...running.active!, accepted: 5, retrying: true } };
  await wait(1000);
  expect(row!.textContent).toContain("已交回 5 筆。服務忙碌，正在等待重試");
  expect(changed).toHaveBeenCalledTimes(2);
  answers.agent_stop = () => { state = report(++serial, { kind: "stopped" }, { accepted: 5 }); return null; };
  button("停止").click();
  await wait(5);
  expect(document.querySelector(".kit-toasts")!.textContent).toContain("已停止翻譯");
  expect([row!.busy, button("翻譯名稱").disabled]).toEqual([false, false]);
});

test("問不到狀態時留著原來的畫面，下次再問", async () => {
  await show();
  state = running;
  button("翻譯名稱").click();
  await wait(5);
  const stop = button("停止");
  state = () => { throw new Error("問不到（測試）"); };
  await wait(3000);
  expect(button("停止")).toBe(stop);
  expect(box()).toBeUndefined();
  state = report(++serial, { kind: "done" }, { task: "names" });
  await wait(1000);
  expect(document.querySelector(".kit-toasts")!.textContent).toContain("全部確認");
});

test("每一種結束都說明，而且只說一次；別的專案的不在這裡說", async () => {
  for (const [outcome, said] of [
    [{ kind: "back" }, "要先處理名稱"], [{ kind: "no_progress" }, "沒有交回合格的譯文"],
    [(shared.failed as any).last.outcome, "額度用完了"],
  ] as const) {
    state = report(++serial, outcome);
    await show("text");
    expect(box()!.textContent).toContain(said);
    box()!.close();
    row!.leave();
    row!.remove();
    // 換了畫面再回來。
    await show("text");
    expect(box()).toBeUndefined();
    row!.leave();
    row!.remove();
  }
  state = report(++serial, { kind: "no_progress" }, { workspace: "second" });
  await show("text");
  expect(box()).toBeUndefined();
});

test("登入過期：說明之後，按鈕換成登入", async () => {
  state = report(++serial, { kind: "failed", reason: "login", message: "登入已經過期" });
  await show();
  expect(box()!.textContent).toContain("登入已經過期");
  box()!.close();
  await wait(5);
  expect(row!.textContent).toContain("要先登入");
  expect(button("登入 Claude")).toBeDefined();
});

test("離開專案時停止翻譯，之後不再問", async () => {
  state = running;
  await show();
  row!.leave();
  expect(called("agent_stop")).toHaveLength(1);
  const asked = called("agent_state").length;
  await wait(5000);
  expect(called("agent_state")).toHaveLength(asked);
});

test("終端機還沒開好就按關閉：開好之後馬上關掉，按鈕恢復可用", async () => {
  await show();
  let opened = () => {};
  answers.terminal_open = () => new Promise<void>((done) => { opened = () => { state = { ...IDLE, terminal: { login: false, kind: "map" } }; done(); }; });
  answers.terminal_close = () => { state = IDLE; };
  button("和 Claude 對話").click();
  await wait(30);
  button("關閉").click();
  await wait(30);
  expect(box()).toBeUndefined();
  opened();
  await wait(50);
  expect(called("terminal_close")).toHaveLength(1);
  await wait(3000);
  expect([button("翻譯名稱").disabled, button("和 Claude 對話").disabled]).toEqual([false, false]);
});

test("終端機開不起來時，已經按了關閉就不再跳出說明", async () => {
  await show();
  let fail = (_: unknown) => {};
  answers.terminal_open = () => new Promise((_, refused) => { fail = refused; });
  button("和 Claude 對話").click();
  await wait(30);
  button("關閉").click();
  fail(shared.refusals.find((one) => one.kind === "failed"));
  await wait(50);
  expect(box()).toBeUndefined();
  expect(button("翻譯名稱").disabled).toBe(false);
});

test("還在準備時就換了地圖：開始之後馬上停下來；換之前會先問", async () => {
  const row = await show();
  let started = () => {};
  answers.agent_start = () => new Promise<void>((done) => { started = done; });
  button("翻譯名稱").click();
  await wait(10);
  expect(row.busy).toBe(true);
  row.leave();
  await wait(10);
  const before = called("agent_stop").length;
  started();
  await wait(10);
  expect(called("agent_stop").length).toBe(before + 1);
});

test("另一個分頁開始翻：這邊的按鈕停用並說明原因，翻完就恢復", async () => {
  await show();
  expect(button("翻譯名稱").disabled).toBe(false);
  state = { ...running, active: { ...running.active!, kind: "mods" } } as AgentState;
  await wait(2500);
  expect(button("翻譯名稱").disabled).toBe(true);
  expect(document.body.textContent).toContain("Claude 正在翻另一個分頁的");
  state = IDLE;
  await wait(2500);
  expect(button("翻譯名稱").disabled).toBe(false);
  // 藏起來的分頁不必一直問。
  document.body.hidden = true;
  await wait(100);
  const asked = called("agent_state").length;
  await wait(5000);
  expect(called("agent_state").length - asked).toBeLessThanOrEqual(1);
  document.body.hidden = false;
});

test("模型選了就記住", async () => {
  await show();
  button("模型：帳號預設").click();
  [...document.querySelectorAll<HTMLElement>("[role=option]")].find((o) => o.textContent!.startsWith("Haiku"))!.click();
  button("翻譯名稱").click();
  await wait();
  expect(called("agent_start")[0].args.model).toBe("haiku");
  row!.leave();
  document.body.replaceChildren();
  await show();
  expect(button("模型：Haiku（最省額度）")).toBeDefined();
});
