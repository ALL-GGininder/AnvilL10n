import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, expect, test } from "vitest";
import type { AppInfo } from "../src/api";
import { DISCLAIMER } from "../src/app/about";
import { start } from "../src/app/shell";

const root = () => document.querySelector<HTMLElement>("#app")!;

function answer(game: AppInfo["game"]) {
  mockIPC((command) => {
    if (command !== "app_info") throw new Error(`沒有預期的呼叫：${command}`);
    return { version: "1.0.0", home: "H", game } satisfies AppInfo;
  });
}

/** 頁籤左邊的齒輪。 */
const gear = () => root().querySelector<HTMLButtonElement>(".kit-top > button")!;
const box = () => [...document.querySelectorAll("dialog")].at(-1)!;
const button = (label: string) => [...box().querySelectorAll("button")].find((b) => b.textContent === label)!;

beforeEach(() => {
  localStorage.clear();
  document.body.innerHTML = '<div id="app"></div>';
});
afterEach(clearMocks);

test("齒輪在兩個工具的頁籤左邊；程式狀態、非官方聲明都在設定裡", async () => {
  answer({ found: { version: "98.2" } });
  await start(root());
  const titles = [...root().querySelectorAll("[role=tab]")].map((tab) => tab.textContent);
  expect(titles).toEqual(["物品產生器", "地圖翻譯"]);
  expect(root().querySelector(".kit-top")!.firstElementChild).toBe(gear());
  expect([gear().ariaLabel, gear().classList.contains("shell-attention")]).toEqual(["設定", false]);
  expect(root().querySelector("footer")).toBeNull();
  gear().click();
  expect(box().querySelector("[role=status].kit-done")?.textContent).toContain("98.2");
  expect(box().textContent).toContain(DISCLAIMER);
  button("關閉").click();
});

test("非官方聲明在第一次啟動時顯示一次", async () => {
  answer({ found: { version: "98.2" } });
  await start(root());
  expect(root().querySelector(".kit-toast")?.textContent).toContain(DISCLAIMER);
  document.body.innerHTML = '<div id="app"></div>';
  await start(root());
  expect(root().querySelector(".kit-toast")).toBeNull();
});

test("找不到遊戲時齒輪有驚嘆號，設定裡有原因，介面照常可用", async () => {
  answer({ missing: { reason: "找不到遊戲，請手動指定。" } });
  await start(root());
  expect(gear().classList.contains("shell-attention")).toBe(true);
  expect(gear().title).toContain("找不到遊戲，請手動指定。");
  gear().click();
  expect(box().querySelector(".kit-warning")?.textContent).toContain("找不到遊戲，請手動指定。");
  button("關閉").click();
  expect(root().querySelectorAll("[role=tab]")).toHaveLength(2);

  // 換了遊戲資料夾之後重新讀取。
  answer({ found: { version: "98.3" } });
  dispatchEvent(new Event("gamechange"));
  await new Promise((done) => setTimeout(done, 0));
  expect([gear().title, gear().classList.contains("shell-attention")]).toEqual(["設定", false]);
});

test("設定檔有讀不懂的地方時，一開啟就說明；改了設定、存好之後就不再提", async () => {
  let problem: string | null = "設定檔讀不懂，現在用的是預設值。";
  let broken = true;
  mockIPC((command) => {
    if (command === "app_info") return { version: "1.0.0", home: "H", game: { found: { version: "98.2" } }, settings_problem: problem } satisfies AppInfo;
    if (command === "get_settings") return { scale: null };
    if (command !== "change_settings") throw new Error(`沒有預期的呼叫：${command}`);
    if (broken) throw "設定沒有存檔";
    problem = null;
    return {};
  });
  await start(root());
  expect(root().querySelector(".kit-toast")?.textContent).toContain("讀不懂");
  expect(gear().classList.contains("shell-attention")).toBe(true);
  gear().click();
  const choose = async (label: string) => {
    [...box().querySelectorAll("button")].find((b) => b.textContent!.startsWith("介面大小"))!.click();
    [...document.querySelectorAll<HTMLElement>("[role=option]")].find((o) => o.textContent === label)!.click();
    await new Promise((done) => setTimeout(done, 0));
  };
  await choose("2 倍（小）");
  expect(box().textContent).toContain("設定沒有存檔");
  // 下一次存好了，上次的錯誤要拿掉。
  broken = false;
  await choose("自動");
  expect(box().textContent).not.toContain("設定沒有存檔");
  expect(box().textContent).not.toContain("讀不懂");
  expect(gear().classList.contains("shell-attention")).toBe(false);
});

test("「關於」有非官方聲明、隱私說明和資料的位置；介面大小照設定檔", async () => {
  mockIPC((command) => {
    if (command === "app_info") return { version: "1.0.0", home: "D:\\資料", game: { found: { version: "98.2" } } } satisfies AppInfo;
    if (command === "get_settings") return { scale: 4 };
    throw new Error(`沒有預期的呼叫：${command}`);
  });
  await start(root());
  expect(document.documentElement.style.getPropertyValue("--g")).toBe(`${4 / devicePixelRatio}px`);
  gear().click();
  button("關於").click();
  const text = box().textContent;
  for (const expected of [DISCLAIMER, "沒有經過 Mojang 或 Microsoft 認可", "地圖裡的文字，並送到它的服務", "D:\\資料"]) expect(text).toContain(expected);
  button("關閉").click();
  expect(document.querySelector("dialog")).toBeNull();
});

test("設定裡能改介面大小：馬上套用並存檔，選「自動」時存 null", async () => {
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
  gear().click();
  const choose = async (from: string, to: string) => {
    button(`介面大小：${from}`).click();
    [...box().querySelectorAll<HTMLElement>("[role=option]")].find((o) => o.textContent === to)!.click();
    await new Promise((done) => setTimeout(done, 0));
  };
  await choose("自動", "4 倍（大）");
  expect(size()).toBe(`${4 / devicePixelRatio}px`);
  await choose("4 倍（大）", "自動");
  expect(size()).toBe(automatic);
  expect(saved).toEqual([{ scale: 4 }, { scale: null }]);
  button("關閉").click();
});

test("主程式沒有回應時說明錯誤", async () => {
  mockIPC(() => { throw new Error("中斷"); });
  await start(root());
  expect(root().querySelector(".kit-toast")?.textContent).toContain("中斷");
  gear().click();
  expect(box().querySelector("[role=alert]")?.textContent).toContain("中斷");
  // 沒有資料可以顯示時，「關於」不能按。
  expect(button("關於").disabled).toBe(true);
  button("關閉").click();
});
