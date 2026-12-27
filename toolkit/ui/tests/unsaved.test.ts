// 關閉視窗之前先存好打到一半的字。
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { guardWindow, keep, working } from "../src/tools/shared/unsaved";

let answers: boolean[];
const ask = async () => {
  dispatchEvent(new Event("appclosing"));
  await vi.waitFor(() => expect(answers.length).toBeGreaterThan(0));
  await new Promise((done) => setTimeout(done, 5));
  return answers.splice(0);
};
guardWindow();
beforeEach(() => {
  answers = [];
  document.body.replaceChildren();
  mockIPC((command, args) => { if (command === "answer_close") answers.push((args as { close: boolean }).close); });
});
afterEach(clearMocks);
const button = (label: string) => [...document.querySelectorAll("button")].find((b) => b.textContent === label)!;

test("沒有沒存檔的字就直接關閉", async () => {
  expect(await ask()).toEqual([true]);
  const stop = keep({ unsaved: () => false, save: async () => {} });
  expect(await ask()).toEqual([true]);
  stop();
});

test("有打到一半的字：先說等一下，存好就關閉", async () => {
  let unsaved = true;
  const stop = keep({ unsaved: () => unsaved, save: async () => { unsaved = false; } });
  expect(await ask()).toEqual([false, true]);
  stop();
});

test("兩個分頁都有打到一半的字：都存好才關閉；沒有的不必存", async () => {
  const left = { map: true, mods: true };
  const saved: string[] = [];
  const stops = [
    ...(["map", "mods"] as const).map((name) => keep({ unsaved: () => left[name], save: async () => { saved.push(name); left[name] = false; } })),
    keep({ unsaved: () => false, save: async () => { saved.push("沒有要存的"); } }),
  ];
  expect(await ask()).toEqual([false, true]);
  expect(saved).toEqual(["map", "mods"]);
  // 其中一個存不了，就先不關。
  left.map = true;
  stops.push(keep({ unsaved: () => true, save: async () => {} }));
  expect(await ask()).toEqual([false]);
  expect(left.map).toBe(false);
  document.querySelector("dialog")!.close();
  for (const stop of stops) stop();
});

test("存不了的要使用者決定；說明還開著時再關一次，就是放棄", async () => {
  const stop = keep({ unsaved: () => true, save: async () => {} });
  expect(await ask()).toEqual([false]);
  expect(document.querySelector("dialog")!.textContent).toContain("還有譯文沒有存檔");
  button("回去處理").click();
  expect(await ask()).toEqual([false]);
  // 連按兩下的第二下還沒看到說明，不能當成放棄。
  expect(await ask()).toEqual([false]);
  expect(document.querySelectorAll("dialog")).toHaveLength(1);
  const now = vi.spyOn(performance, "now").mockReturnValue(performance.now() + 1500);
  expect(await ask()).toEqual([true]);
  now.mockRestore();
  button("放棄並關閉").click();
  await vi.waitFor(() => expect(answers).toEqual([true]));
  document.querySelector("dialog")!.close();
  stop();
});

test("正在存檔時又要求關閉：只存一次，也只說明一次", async () => {
  let done = () => {};
  const save = vi.fn(() => new Promise<void>((resolve) => { done = resolve; }));
  const stop = keep({ unsaved: () => true, save });
  for (let i = 0; i < 4; i++) dispatchEvent(new Event("appclosing"));
  await vi.waitFor(() => expect(answers).toEqual([false, false, false, false]));
  await vi.waitFor(() => expect(save).toHaveBeenCalled());
  done();
  await vi.waitFor(() => expect(document.querySelectorAll("dialog")).toHaveLength(1));
  expect(save).toHaveBeenCalledOnce();
  button("回去處理").click();
  expect(document.querySelector("dialog")).toBeNull();
  stop();
});

test("存檔一直沒有回應時，也要讓使用者決定", async () => {
  vi.useFakeTimers();
  const stop = keep({ unsaved: () => true, save: () => new Promise(() => {}) });
  dispatchEvent(new Event("appclosing"));
  await vi.advanceTimersByTimeAsync(6000);
  vi.useRealTimers();
  expect(document.querySelector("dialog")!.textContent).toContain("還有譯文沒有存檔");
  document.querySelector("dialog")!.close();
  stop();
});

test("登出或關機：只存檔，不關閉也不問；存檔失敗也要回答", async () => {
  let unsaved = true;
  const stops = [keep({ unsaved: () => unsaved, save: async () => { unsaved = false; } })];
  dispatchEvent(new Event("appending"));
  await vi.waitFor(() => expect(answers.splice(0)).toEqual([false]));
  expect([unsaved, document.querySelector("dialog")]).toEqual([false, null]);
  stops.push(keep({ unsaved: () => true, save: () => Promise.reject(new Error("壞了")) }));
  dispatchEvent(new Event("appending"));
  await vi.waitFor(() => expect(answers.splice(0)).toEqual([false]));
  for (const stop of stops) stop();
});

test("F5 和 Ctrl+R 不會重新載入畫面", () => {
  const press = (init: KeyboardEventInit) => !document.body.dispatchEvent(new KeyboardEvent("keydown", { ...init, bubbles: true, cancelable: true }));
  expect([press({ key: "F5" }), press({ key: "r", code: "KeyR", ctrlKey: true }), press({ key: "r", code: "KeyR" }), press({ key: "c", code: "KeyC", ctrlKey: true })])
    .toEqual([true, true, false, false]);
});

test("右鍵選單裡有「重新整理」，所以不打開；打字的地方要能貼上，照樣打開", () => {
  const right = (node: Element) => {
    document.body.append(node);
    const event = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
    node.dispatchEvent(event);
    return event.defaultPrevented;
  };
  const terminal = Object.assign(document.createElement("div"), { className: "xterm" });
  expect([right(document.createElement("button")), right(document.createElement("input")), right(document.createElement("textarea")), right(terminal)]).toEqual([true, false, false, false]);
  // 選了主控台的文字時，要能用滑鼠複製。
  const line = Object.assign(document.createElement("p"), { textContent: "主控台" });
  expect(right(line)).toBe(true);
  getSelection()!.selectAllChildren(line);
  expect(right(line)).toBe(false);
  getSelection()!.removeAllRanges();
});

test("工作做到一半時重新載入，也要先問", () => {
  const leave = () => { const event = new Event("beforeunload", { cancelable: true }); dispatchEvent(event); return event.defaultPrevented; };
  expect(leave()).toBe(false);
  const end = working("還原", () => {});
  expect(leave()).toBe(true);
  end();
  expect(leave()).toBe(false);
});
