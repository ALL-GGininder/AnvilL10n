import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, expect, test } from "vitest";
import type { AppInfo } from "../src/api";
import { DISCLAIMER } from "../src/about";
import { start } from "../src/shell";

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

test("「關於」有非官方聲明、隱私說明和資料的位置；介面大小照設定檔", async () => {
  mockIPC((command) => {
    if (command === "app_info") return { version: "1.0.0", home: "D:\\資料", game: { found: { version: "98.2" } } } satisfies AppInfo;
    if (command === "get_settings") return { scale: 4 };
    throw new Error(`沒有預期的呼叫：${command}`);
  });
  await start(root());
  expect(document.documentElement.style.getPropertyValue("--g")).toBe(`${4 / devicePixelRatio}px`);
  root().querySelector<HTMLButtonElement>(".shell-about")!.click();
  await new Promise((done) => setTimeout(done, 0));
  const text = document.querySelector("dialog")!.textContent;
  for (const expected of [DISCLAIMER, "沒有經過 Mojang 或 Microsoft 認可", "地圖裡的文字，並送到它的服務", "D:\\資料"]) expect(text).toContain(expected);
  document.querySelector("dialog")!.close();
});

test("最下面隨時能改介面大小：馬上套用並存檔，選「自動」時存 null", async () => {
  const saved: unknown[] = [];
  mockIPC((command, args) => {
    if (command === "app_info") return { version: "1.0.0", home: "H", game: { found: { version: "98.2" } } } satisfies AppInfo;
    if (command === "get_settings") return { scale: null };
    if (command === "change_settings") return void saved.push((args as { changes: unknown }).changes);
    throw new Error(`沒有預期的呼叫：${command}`);
  });
  await start(root());
  const size = () => document.documentElement.style.getPropertyValue("--g");
  const automatic = size();
  root().querySelector<HTMLButtonElement>(".shell-size")!.click();
  const box = document.querySelector("dialog")!;
  const choose = async (from: string, to: string) => {
    [...box.querySelectorAll("button")].find((b) => b.textContent === `介面大小：${from}`)!.click();
    [...box.querySelectorAll<HTMLElement>("[role=option]")].find((o) => o.textContent === to)!.click();
    await new Promise((done) => setTimeout(done, 0));
  };
  await choose("自動", "4 倍（大）");
  expect(size()).toBe(`${4 / devicePixelRatio}px`);
  await choose("4 倍（大）", "自動");
  expect(size()).toBe(automatic);
  expect(saved).toEqual([{ scale: 4 }, { scale: null }]);
  box.close();
});

test("主程式沒有回應時說明錯誤", async () => {
  mockIPC(() => { throw new Error("中斷"); });
  await start(root());
  expect(root().querySelector("[role=alert]")?.textContent).toContain("中斷");
});
