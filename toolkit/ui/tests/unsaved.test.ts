// 關閉視窗之前先存好打到一半的字。
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { guardWindow, keep } from "../src/tools/shared/unsaved";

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
  expect(await ask()).toEqual([true]);
  button("放棄並關閉").click();
  await vi.waitFor(() => expect(answers).toEqual([true]));
  document.querySelector("dialog")!.close();
  stop();
});

test("F5 和 Ctrl+R 不會重新載入畫面", () => {
  const press = (init: KeyboardEventInit) => !document.body.dispatchEvent(new KeyboardEvent("keydown", { ...init, bubbles: true, cancelable: true }));
  expect([press({ key: "F5" }), press({ key: "r", code: "KeyR", ctrlKey: true }), press({ key: "r", code: "KeyR" }), press({ key: "c", code: "KeyC", ctrlKey: true })])
    .toEqual([true, true, false, false]);
});
