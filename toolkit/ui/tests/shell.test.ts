import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, expect, test } from "vitest";
import type { AppInfo } from "../src/api";
import { DISCLAIMER, start } from "../src/shell";

const root = () => document.querySelector<HTMLElement>("#app")!;

function answer(game: AppInfo["game"]) {
  mockIPC((command) => {
    if (command !== "app_info") throw new Error(`沒有預期的呼叫：${command}`);
    return { version: "1.0.0", home: "H", game } satisfies AppInfo;
  });
}

beforeEach(() => { document.body.innerHTML = '<div id="app"></div>'; });
afterEach(clearMocks);

test("兩個工具各一個頁籤，並顯示非官方聲明", async () => {
  answer({ found: { version: "98.2" } });
  await start(root());
  const titles = [...root().querySelectorAll("[role=tab]")].map((tab) => tab.textContent);
  expect(titles).toEqual(["物品產生器", "地圖翻譯"]);
  expect(root().textContent).toContain(DISCLAIMER);
  expect(root().querySelector("[role=status].kit-done")?.textContent).toContain("98.2");
});

test("找不到遊戲時顯示原因，介面照常可用", async () => {
  answer({ missing: { reason: "找不到遊戲，請手動指定。" } });
  await start(root());
  expect(root().querySelector(".kit-warning")?.textContent).toContain("找不到遊戲，請手動指定。");
  expect(root().querySelectorAll("[role=tab]")).toHaveLength(2);
});

test("主程式沒有回應時說明錯誤", async () => {
  mockIPC(() => { throw new Error("中斷"); });
  await start(root());
  expect(root().querySelector("[role=alert]")?.textContent).toContain("中斷");
});
