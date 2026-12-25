// 村民商人與生怪磚的畫面邏輯。主程式的回答由測試給；真的 Rust 由 tests-pixel/entities.test.ts 檢查。
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeAll, beforeEach, expect, test, vi } from "vitest";
import type { Catalog, EntityOptions, FieldError, Item, Notice, Spawner, Villager } from "../src/api";
import { items } from "../src/tools/items";
import shared from "./library.json";
import { summary, tidy } from "../src/tools/items/entities/entities";

beforeAll(() => {
  Element.prototype.scrollIntoView ??= () => {};
  Element.prototype.setPointerCapture ??= () => {};
});
beforeEach(() => { document.body.replaceChildren(); localStorage.clear(); });
afterEach(clearMocks);

const catalog: Catalog = {
  enchantments: [{ id: "sharpness", name: "測試鋒利", max_level: 5, curse: false, exclusive: [] }],
  attributes: [{ id: "max_health", name: "測試生命" }, { id: "movement_speed", name: "測試速度" }, { id: "scale", name: "測試大小" }], source: { game: { version: "98.1", pictures: true } },
};
const LOOK = { layers: [], flat: false };
const NAMES: Record<string, string> = { emerald: "綠寶石", bread: "麵包", diamond: "鑽石", bow: "弓", zombie: "殭屍", skeleton: "骷髏", cow: "牛", iron_sword: "鐵劍" };

interface Asked { value: Villager | Spawner; version: string; options: EntityOptions }

/** 打開畫面並切到村民商人或生怪磚。 */
async function open(kind: "村民商人" | "生怪磚", changes: Record<string, (args: any) => unknown> = {}) {
  const asked: Asked[] = [];
  const preview = (args: Asked) => {
    asked.push(args);
    return { built: { command: `指令 ${JSON.stringify(args.value)}`, give: "給予", nbt: "內容", length_utf16: 9, warnings: [] }, errors: [] };
  };
  const answers: Record<string, (args: any) => unknown> = {
    versions: () => [{ version: "1.0", syntax: "a", support: "verified" }, { version: "2.0", syntax: "b", support: "verified" }],
    item_catalog: () => catalog,
    entity_catalog: () => ({ professions: [{ id: "farmer", name: "農夫" }, { id: "cleric", name: "牧師" }, { id: "none", name: "村民" }], biomes: [{ id: "plains" }, { id: "snow" }], effects: [{ id: "speed", name: "加速" }, { id: "poison", name: "中毒" }] }),
    describe_item: ({ id }) => ({ description: { id, name: NAMES[id], max_stack_size: 64, enchantments: [] }, look: LOOK }),
    describe_mob: ({ id }) => ({ id, name: NAMES[id] ?? null, look: LOOK, baby: id !== "skeleton", ...(id === "skeleton" ? { weapon: "bow" } : {}) }),
    preview_item: ({ item }) => ({ built: { command: `/give ${item.id}`, argument: "", stack_snbt: "", length_utf16: 9, warnings: [] }, errors: [], tooltip: { lines: [[{ text: item.id, color: "white" }]], glint: false } }),
    search_items: ({ query }) => ({ items: [{ id: query, name: NAMES[query] ?? null, look: LOOK }], total: 1, approximate: false }),
    search_mobs: ({ query }) => ({ items: [{ id: query, name: NAMES[query] ?? null, look: LOOK }], total: 1, approximate: false }),
    preview_villager: preview, preview_spawner: preview,
    ...changes,
  };
  mockIPC((command, args) => {
    if (command.startsWith("plugin:")) return null;
    if (!answers[command]) throw new Error(`沒有預期的呼叫：${command}`);
    return answers[command](args);
  });
  const body = document.createElement("div");
  document.body.append(body);
  items.mount(body, document.createElement("div"), { setProgress() {} });
  await vi.waitFor(() => expect(body.querySelector(".kit-tip-line")?.textContent).toBe("iron_sword"));
  await choose("產生：", kind);
  await vi.waitFor(() => expect(command()).not.toBe(""));
  return { body, asked, value: <T extends Villager | Spawner>() => asked.at(-1)!.value as T };
}

/** 畫面上看得到的（上層都沒有藏起來）。 */
const seen = (node: Element) => !node.closest("[hidden]");
const all = <T extends HTMLElement>(selector: string) => [...document.querySelectorAll<T>(selector)].filter(seen);
const button = (name: string) => all<HTMLButtonElement>("button").findLast((b) => b.textContent === name || b.title === name)!;
const input = (label: string) => all<HTMLInputElement>("input,textarea").findLast((i) => i.ariaLabel === label)!;
const command = () => input("指令").value;
const said = () => all(".kit-at-footer .kit-message").map((m) => m.textContent);
const type = (node: HTMLInputElement, text: string) => {
  node.value = text;
  node.dispatchEvent(new Event("input", { bubbles: true }));
};
const press = (node: Element, key: string) => node.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
async function choose(prefix: string, label: string) {
  all<HTMLButtonElement>("button").findLast((b) => b.textContent!.startsWith(prefix))!.click();
  [...document.querySelectorAll<HTMLElement>(".kit-popup [role=option]")].find((o) => o.firstElementChild!.textContent === label)!.click();
}
async function find(label: string, id: string) {
  const field = input(label);
  field.focus();
  type(field, id);
  await vi.waitFor(() => expect(document.querySelector(".kit-results [role=option]")).not.toBeNull());
  press(field, "Enter");
}
const slots = () => all(".kit-trade").map((row) => [...row.querySelectorAll("button")].map((b) => b.title));

test("沒有填的欄位不送出；0 是有意義的數字", () => {
  expect(tidy({ a: undefined, b: false, c: {}, d: [], e: 0, f: true, g: { x: 0 } })).toEqual({ e: 0, f: true, g: { x: 0 } });
});

test("物品的摘要說得出設定了什麼", () => {
  expect(summary({ id: "bow", count: 3 })).toBe("");
  const item: Item = { id: "bow", custom_name: { text: "甲" }, enchantments: { power: 1, flame: 1 }, unbreakable: true };
  expect(summary(item)).toBe("「甲」、附魔 2 種、其他設定");
});

test("切換三個畫面：各自記得自己的內容，選單顯示目前是哪一個", async () => {
  const { value } = await open("村民商人");
  type(input("名稱"), "老王的店");
  await vi.waitFor(() => expect(value<Villager>().name).toEqual({ text: "老王的店" }));
  await choose("產生：", "生怪磚");
  await vi.waitFor(() => expect(value<Spawner>().mobs).toEqual([{ id: "zombie" }]));
  expect(document.activeElement?.textContent).toBe("產生：生怪磚");
  await choose("產生：", "村民商人");
  expect([document.activeElement?.textContent, input("名稱").value]).toEqual(["產生：村民商人", "老王的店"]);
  await choose("產生：", "物品");
  expect(command()).toBe("/give iron_sword");
});

test("換版本時三個畫面一起換", async () => {
  const { asked } = await open("村民商人");
  expect(asked.at(-1)!.version).toBe("2.0");
  const mine = <T extends HTMLElement>(selector: string) => [...document.querySelectorAll<T>(`.kit-screen:not([hidden]) ${selector}`)];
  mine(".kit-side > button")[0].click();
  mine(".kit-side [role=option]").find((o) => o.textContent === "1.0")!.click();
  await vi.waitFor(() => expect(asked.at(-1)!.version).toBe("1.0"));
  await choose("產生：", "物品");
  const arrows = [...document.querySelectorAll<HTMLElement>(".kit-flyout-arrow")].map((a) => a.ariaLabel);
  expect(new Set(arrows)).toEqual(new Set(["功能，指令版本 1.0"]));
});

// ---------- 村民商人 ----------

test("新增交易：先選商品，沒選之前說明原因", async () => {
  const { value } = await open("村民商人");
  expect(slots()).toEqual([["付出：綠寶石", "第二種付出：沒有", "商品：麵包"]]);
  button("新增交易").click();
  await vi.waitFor(() => expect(slots()[1]).toEqual(["付出：綠寶石", "第二種付出：沒有", "商品：還沒選"]));
  await vi.waitFor(() => expect(document.activeElement).toBe(input("物品")));
  await find("物品", "diamond");
  await vi.waitFor(() => expect(slots()[1][2]).toBe("商品：鑽石"));
  // 右側重畫之後，焦點還在原來的欄位。
  expect(document.activeElement).toBe(input("物品"));
  type(input("數量"), "3");
  await vi.waitFor(() => expect(slots()[1][2]).toBe("商品：鑽石 × 3"));
  expect(value<Villager>().trades![1]).toEqual({ buy: { id: "emerald" }, sell: { id: "diamond", count: 3 } });
});

test("第二種付出可以加上，也可以拿掉", async () => {
  const { value } = await open("村民商人");
  button("第二種付出：沒有").click();
  await vi.waitFor(() => expect(all(".kit-tone-warning").at(-1)!.textContent).toBe("第 1 筆的第二種付出"));
  expect(input("數量")).toBeUndefined();
  await find("物品", "diamond");
  await vi.waitFor(() => expect(value<Villager>().trades![0].buy_b).toEqual({ id: "diamond" }));
  await vi.waitFor(() => button("不用第二種").click());
  await vi.waitFor(() => expect(value<Villager>().trades![0]).toEqual({ buy: { id: "emerald" }, sell: { id: "bread" } }));
});

test("交易的順序、次數和刪除", async () => {
  const { value } = await open("村民商人");
  type(input("最多次數"), "5");
  type(input("村民經驗"), "0");
  button("新增交易").click();
  await vi.waitFor(() => expect(slots()).toHaveLength(2));
  await find("物品", "diamond");
  await vi.waitFor(() => expect(button("上移")?.disabled).toBe(false));
  button("上移").click();
  await vi.waitFor(() => expect(value<Villager>().trades!.map((t) => [t.sell.id, t.max_uses, t.xp])).toEqual([["diamond", undefined, undefined], ["bread", 5, 0]]));
  // 選取的跟著移動。
  await vi.waitFor(() => expect(all(".kit-tone-warning").at(-1)!.textContent).toBe("第 1 筆的商品"));
  for (const left of [1, 0]) {
    button("刪除這筆交易").click();
    await vi.waitFor(() => expect(value<Villager>().trades ?? []).toHaveLength(left));
    await vi.waitFor(() => expect(all(".kit-trade")).toHaveLength(left));
  }
  expect(document.body.textContent).toContain("還沒有交易");
});

test("借用物品畫面：完成後帶回設定，物品畫面恢復原來的內容", async () => {
  const { value } = await open("村民商人");
  button("商品：麵包").click();
  await vi.waitFor(() => expect(all(".kit-tone-warning").at(-1)!.textContent).toBe("第 1 筆的商品"));
  button("名稱、附魔等設定").click();
  await vi.waitFor(() => expect(input("物品").value).toBe("麵包"));
  // 借用時不能切換，也沒有自己的指令。
  expect([button("產生：物品"), input("指令"), input("給誰")]).toEqual([undefined, undefined, undefined]);
  type(input("名稱"), "特製麵包");
  button("完成").click();
  await vi.waitFor(() => expect(value<Villager>().trades![0].sell).toEqual({ id: "bread", custom_name: { text: "特製麵包" } }));
  await vi.waitFor(() => expect(document.activeElement?.textContent).toBe("名稱、附魔等設定"));
  expect(document.body.textContent).toContain("已設定：「特製麵包」");

  // 剛改的數量也要帶過去，不能變回原來的。
  type(input("數量"), "5");
  button("名稱、附魔等設定").click();
  await vi.waitFor(() => expect(input("名稱").value).toBe("特製麵包"));
  button("完成").click();
  await vi.waitFor(() => expect(value<Villager>().trades![0].sell).toEqual({ id: "bread", count: 5, custom_name: { text: "特製麵包" } }));
  await vi.waitFor(() => expect(input("數量").value).toBe("5"));
  type(input("數量"), "");

  // 取消時不變。
  button("名稱、附魔等設定").click();
  await vi.waitFor(() => expect(input("名稱").value).toBe("特製麵包"));
  type(input("名稱"), "不要的");
  button("取消").click();
  await vi.waitFor(() => expect(button("新增交易")).toBeDefined());
  expect(value<Villager>().trades![0].sell.custom_name).toEqual({ text: "特製麵包" });
  await choose("產生：", "物品");
  await vi.waitFor(() => expect([command(), input("名稱").value]).toEqual(["/give iron_sword", ""]));
});

test("名稱預設不是斜體：勾選斜體才送出", async () => {
  const { value } = await open("村民商人");
  type(input("名稱"), "店");
  all<HTMLButtonElement>("button").find((b) => b.ariaLabel === "名稱的顏色與樣式")!.click();
  const italic = [...document.querySelectorAll<HTMLLabelElement>(".kit-popup label")].find((l) => l.textContent === "斜體")!.querySelector("input")!;
  expect(italic.checked).toBe(false);
  italic.click();
  await vi.waitFor(() => expect(value<Villager>().name).toEqual({ text: "店", italic: true }));
});

test("流浪商人沒有職業、外觀和等級", async () => {
  const { value } = await open("村民商人");
  const jobs = () => all("button").map((b) => b.textContent!).filter((t) => /^(職業|外觀|等級)：/.test(t));
  expect(jobs()).toEqual(["職業：農夫", "外觀：不指定", "等級：1（最低）"]);
  await choose("種類：", "流浪商人");
  await vi.waitFor(() => expect(value<Villager>()).toEqual({ kind: "wandering_trader", trades: [{ buy: { id: "emerald" }, sell: { id: "bread" } }] }));
  expect(jobs()).toEqual([]);
  // 換回來時，原來選的還在。
  await choose("種類：", "村民");
  await vi.waitFor(() => expect(value<Villager>().profession).toBe("farmer"));
});

test("錯誤和提醒用看得懂的欄位名稱與譯名", async () => {
  const errors: FieldError[] = [{ field: "trades.0.sell.enchantments.minecraft:sharpness", message: "附魔「sharpness」重複了。" }];
  await open("村民商人", { preview_villager: () => ({ built: null, errors }) }).catch(() => {});
  await vi.waitFor(() => expect(said()).toEqual(["第 1 筆交易的商品的「測試鋒利」：附魔「測試鋒利」重複了。"]));
  expect([command(), button("複製指令").disabled]).toEqual(["", true]);
});

test("只和給予有關的提醒，選了給予才出現", async () => {
  const warnings: Notice[] = [{ field: "give", code: "op_only", message: "要由管理員放置。" }, { field: "", code: "use_command_block", message: "太長。" }];
  await open("生怪磚", { preview_spawner: () => ({ built: { command: "放", give: "給", nbt: "內容", length_utf16: 1, warnings }, errors: [] }) });
  await vi.waitFor(() => expect(said()).toEqual(["太長。"]));
  expect([input("座標") !== undefined, input("給誰") !== undefined]).toEqual([true, false]);
  await choose("輸出：", "給予生怪磚");
  await vi.waitFor(() => expect([command(), said()]).toEqual(["給", ["給予生怪磚：要由管理員放置。"]]));
  expect([input("座標") !== undefined, input("給誰") !== undefined]).toEqual([false, true]);
  await choose("輸出：", "只有 NBT");
  await vi.waitFor(() => expect([command(), said()]).toEqual(["內容", []]));
});

test("結果會和預期不同的提醒，排在「貼到指令方塊」前面", async () => {
  const warnings: Notice[] = [
    { field: "", code: "use_command_block", message: "太長" }, { field: "trades.0.buy", code: "exact_cost", message: "要拿一樣的" },
    { field: "trades.0.buy.count", code: "over_stack", message: "超過一疊" }];
  await open("村民商人", { preview_villager: () => ({ built: { command: "指令", give: "", nbt: "", length_utf16: 300, warnings }, errors: [] }) });
  await vi.waitFor(() => expect(said()[0]).toContain("超過一疊"));
  button("全部 3 則").click();
  expect([...document.querySelectorAll("dialog .kit-message")].map((m) => m.textContent!.slice(-3))).toEqual(["過一疊", "一樣的", "太長"].map((t) => t.slice(-3)));
});

test("看不到的欄位打錯了，不會擋住指令", async () => {
  const { asked } = await open("村民商人");
  type(input("座標"), "亂填");
  await vi.waitFor(() => expect(asked.at(-1)!.options).toEqual({ position: "亂填", selector: "@p" }));
  await choose("輸出：", "給予生怪蛋");
  await vi.waitFor(() => expect(asked.at(-1)!.options).toEqual({ position: "~ ~1 ~", selector: "@p" }));
  type(input("給誰"), "@a");
  await vi.waitFor(() => expect(asked.at(-1)!.options.selector).toBe("@a"));
  await choose("輸出：", "只有 NBT");
  await vi.waitFor(() => expect(asked.at(-1)!.options).toEqual({ position: "~ ~1 ~", selector: "@p" }));
});

test("匯入後欄位全部換掉，重置要先確認", async () => {
  const { value } = await open("村民商人", {
    parse_villager: () => ({ value: { name: { text: "匯入的店" }, profession: "cleric", trades: [{ buy: { id: "diamond" }, sell: { id: "bow" } }] }, position: "1 2 3", warnings: [] }),
  });
  all<HTMLElement>(".kit-flyout-arrow")[0].click();
  button("匯入指令").click();
  type(input("指令"), "/summon …");
  button("匯入").click();
  await vi.waitFor(() => expect(slots()).toEqual([["付出：鑽石", "第二種付出：沒有", "商品：弓"]]));
  expect([input("名稱").value, input("座標").value, button("職業：牧師") !== undefined]).toEqual(["匯入的店", "1 2 3", true]);
  button("重置").click();
  expect(document.querySelector("dialog")!.textContent).toContain("村民商人");
  button("清除").click();
  await vi.waitFor(() => expect(value<Villager>()).toEqual({ profession: "farmer", trades: [{ buy: { id: "emerald" }, sell: { id: "bread" } }] }));
  expect(input("座標").value).toBe("~ ~1 ~");
});

test("匯入沒有交易的村民，不會留下原來的交易和職業", async () => {
  const { value } = await open("村民商人", { parse_villager: () => ({ value: { silent: true }, warnings: [] }) });
  all<HTMLElement>(".kit-flyout-arrow")[0].click();
  button("匯入指令").click();
  type(input("指令"), "{Silent:1b}");
  button("匯入").click();
  await vi.waitFor(() => expect(value<Villager>()).toEqual({ silent: true }));
  await vi.waitFor(() => expect(all(".kit-trade")).toHaveLength(0));
  expect(button("職業：沒有")).toBeDefined();
});

// ---------- 生怪磚 ----------

test.each([["1.5", "每次幾隻：要填整數"], ["abc", "每次幾隻：這裡只能填數字"], ["0", "每次幾隻：至少是 1"]])("每次幾隻填「%s」：不輸出舊指令，說明原因，改對才恢復", async (typed, reason) => {
  const { value } = await open("生怪磚");
  type(input("每次幾隻"), typed);
  await vi.waitFor(() => expect(said()[0]).toContain(reason));
  expect([command(), input("每次幾隻").getAttribute("aria-invalid")]).toEqual(["", "true"]);
  type(input("每次幾隻"), "2");
  await vi.waitFor(() => expect(command()).not.toBe(""));
  expect([value<Spawner>().count, said()]).toEqual([2, []]);
});

test("間隔用秒填，送出的是 tick；清空就照原版", async () => {
  const { value } = await open("生怪磚");
  type(input("最短間隔"), "0.5");
  type(input("最長間隔"), "3");
  type(input("第一次生成"), "0");
  await vi.waitFor(() => expect(value<Spawner>()).toMatchObject({ min_delay: 10, max_delay: 60, delay: 0 }));
  type(input("最短間隔"), "");
  await vi.waitFor(() => expect(value<Spawner>()).not.toHaveProperty("min_delay"));
});

test("亮度：不限送出空的限制，自訂可以只填一邊", async () => {
  const { value } = await open("生怪磚");
  await choose("亮度與地形：", "不限");
  await vi.waitFor(() => expect(value<Spawner>().light).toEqual({}));
  expect(input("天空的光最低")).toBeUndefined();
  await choose("亮度與地形：", "自訂");
  type(input("天空的光最低"), "4");
  await vi.waitFor(() => expect(value<Spawner>().light).toEqual({ block_max: 7, sky_min: 4 }));
  await choose("亮度與地形：", "照原版");
  await vi.waitFor(() => expect(value<Spawner>()).not.toHaveProperty("light"));
  // 打錯之後改成別種，藏起來的欄位不能繼續擋住指令。
  await choose("亮度與地形：", "自訂");
  type(input("火把等光源最高"), "99");
  await vi.waitFor(() => expect(command()).toBe(""));
  await choose("亮度與地形：", "不限");
  await vi.waitFor(() => expect(command()).toContain('"light":{}'));
});

test("多種生物顯示機率；選了另一種，右側換成它的設定", async () => {
  const { value } = await open("生怪磚");
  const rows = () => all(".kit-deck .kit-entry").map((b) => b.textContent);
  expect(rows()).toEqual(["殭屍"]);
  button("新增生物").click();
  await vi.waitFor(() => expect(rows()).toEqual(["殭屍50%", "還沒選50%"]));
  await find("生物", "cow");
  await vi.waitFor(() => expect(rows()[1]).toBe("牛50%"));
  type(input("機率（比重）"), "3");
  await vi.waitFor(() => expect(rows()).toEqual(["殭屍25%", "牛75%"]));
  // 打錯的數字，換去看另一種之後不會一直擋著。
  type(input("血量"), "abc");
  await vi.waitFor(() => expect(command()).toBe(""));
  all<HTMLElement>(".kit-deck .kit-entry")[0].click();
  await vi.waitFor(() => expect([input("生物").value, command() !== ""]).toEqual(["殭屍", true]));
  button("移除這種生物").click();
  await vi.waitFor(() => expect(value<Spawner>().mobs).toEqual([{ id: "cow", weight: 3 }]));
});

test("會空手的生物可以一鍵拿回武器；裝備可以設定掉落機率，也可以拿掉", async () => {
  const { value } = await open("生怪磚");
  await find("生物", "skeleton");
  await vi.waitFor(() => expect(input("生物").value).toBe("骷髏"));
  await vi.waitFor(() => expect([button("主手拿弓"), all("label").some((l) => l.textContent === "幼年")]).toEqual([undefined, false]));
  type(input("血量"), "40");
  await vi.waitFor(() => button("主手拿弓").click());
  await vi.waitFor(() => expect(value<Spawner>().mobs[0]).toEqual({ id: "skeleton", health: 40, equipment: { mainhand: { id: "bow" } } }));
  await vi.waitFor(() => expect(button("主手拿弓")).toBeUndefined());
  button("主手：弓").click();
  type(input("死亡時掉落的機率"), "150");
  expect(button("套用").disabled).toBe(true);
  type(input("死亡時掉落的機率"), "50");
  button("套用").click();
  await vi.waitFor(() => expect(value<Spawner>().mobs[0].drop_chances).toEqual({ mainhand: 0.5 }));
  // 清空是照原版，不能留著原來的。
  await vi.waitFor(() => button("主手：弓").click());
  type(input("死亡時掉落的機率"), "");
  button("套用").click();
  await vi.waitFor(() => expect(value<Spawner>().mobs[0]).not.toHaveProperty("drop_chances"));
  await vi.waitFor(() => button("主手：弓").click());
  button("拿掉").click();
  await vi.waitFor(() => expect(value<Spawner>().mobs[0]).toEqual({ id: "skeleton", health: 40 }));
});

test("選好裝備再去設定附魔：那邊取消時，選好的物品和機率還在；數字打到一半不能完成", async () => {
  const { value } = await open("生怪磚");
  button("主手：沒有").click();
  await find("物品", "bow");
  type(input("死亡時掉落的機率"), "50");
  await vi.waitFor(() => expect(button("名稱、附魔等設定").disabled).toBe(false));
  button("名稱、附魔等設定").click();
  await vi.waitFor(() => expect(input("物品").value).toBe("弓"));
  type(input("數量"), "12a");
  await vi.waitFor(() => expect(button("完成").disabled).toBe(true));
  type(input("數量"), "1");
  await vi.waitFor(() => expect(button("完成").disabled).toBe(false));
  button("取消").click();
  await vi.waitFor(() => expect(value<Spawner>().mobs[0]).toMatchObject({ equipment: { mainhand: { id: "bow" } }, drop_chances: { mainhand: 0.5 } }));
});

test("連點兩下換畫面時，第二下不會按到新畫面的按鈕", async () => {
  const { body } = await open("村民商人");
  const panel = body.querySelector<HTMLElement>(".kit-screen:not([hidden])")!.parentElement!;
  const press = (node: Element, x: number) => {
    node.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, clientX: x, clientY: 9 }));
    node.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 1, clientX: x, clientY: 9 }));
  };
  const under = vi.fn();
  const below = document.createElement("button");
  below.addEventListener("click", under);
  panel.append(below);
  press(button("名稱、附魔等設定"), 50);
  await vi.waitFor(() => expect(button("完成")).toBeDefined());
  press(below, 50);
  expect(under).not.toHaveBeenCalled();
  // 換個地方按，或用鍵盤按，都照常。
  press(below, 200);
  below.click();
  expect(under).toHaveBeenCalledTimes(2);
});

test("效果與屬性：新增、修改、移除", async () => {
  const { value } = await open("生怪磚");
  button("新增效果").click();
  await choose("加速", "中毒");
  type(input("等級"), "3");
  for (const wrong of ["0", "999999999"]) {
    type(input("持續幾秒"), wrong);
    expect(button("套用").disabled).toBe(true);
  }
  type(input("持續幾秒"), "1.5");
  button("套用").click();
  await vi.waitFor(() => expect(value<Spawner>().mobs[0].effects).toEqual([{ id: "poison", level: 3, duration: 30 }]));
  const row = () => all<HTMLElement>(".kit-entry").find((b) => b.textContent!.startsWith("中毒"))!;
  expect(row().textContent).toBe("中毒III1.5 秒");
  row().click();
  button("移除").click();
  await vi.waitFor(() => expect(value<Spawner>().mobs[0]).toEqual({ id: "zombie" }));

  button("新增屬性").click();
  // 血量有自己的欄位，不在這裡選。
  expect(button("測試生命")).toBeUndefined();
  type(input("數值"), "0.35");
  button("套用").click();
  await vi.waitFor(() => expect(value<Spawner>().mobs[0].attributes).toEqual({ movement_speed: 0.35 }));

  // 再加一項，原來的還在；已經有的不能再選，否則會蓋掉它。
  button("新增屬性").click();
  expect(button("測試速度")).toBeUndefined();
  type(input("數值"), "2");
  button("套用").click();
  await vi.waitFor(() => expect(value<Spawner>().mobs[0].attributes).toEqual({ movement_speed: 0.35, scale: 2 }));
  all<HTMLElement>(".kit-entry").find((b) => b.textContent!.startsWith("測試速度"))!.click();
  button("移除").click();
  await vi.waitFor(() => expect(value<Spawner>().mobs[0].attributes).toEqual({ scale: 2 }));
});

test("其他 NBT 照原文送出", async () => {
  const { value } = await open("生怪磚");
  button("新增 NBT").click();
  const [name, content] = [...document.querySelectorAll<HTMLInputElement>("dialog input, dialog textarea")];
  type(name, "powered");
  expect(button("套用").disabled).toBe(true);
  type(content, "1b");
  button("套用").click();
  await vi.waitFor(() => expect(value<Spawner>().mobs[0].extra).toEqual({ powered: "1b" }));
  // 名稱相同會蓋掉原來那一項，要先說。
  button("新增 NBT").click();
  const [again, other] = [...document.querySelectorAll<HTMLInputElement>("dialog input, dialog textarea")];
  type(other, "0b");
  type(again, "powered");
  expect([button("套用").disabled, document.querySelector("dialog .kit-error")?.textContent]).toEqual([true, expect.stringContaining("已經有「powered」")]);
  type(again, "Tags");
  expect([button("套用").disabled, document.querySelector("dialog .kit-error")]).toEqual([false, null]);
});

// ---------- 存檔（P4-U1） ----------

const stored = (value: object, more: object = {}) => ({ ...shared.saved, value, ...more });
const box = () => [...document.querySelectorAll("dialog")].at(-1);
const inBox = (label: string) => [...box()!.querySelectorAll("button")].find((b) => b.textContent === label)!;
/** 箭頭選單裡的按鈕；選單平常是收起來的。 */
const inMenu = (label: string) => [...document.querySelectorAll<HTMLElement>(".kit-screen:not([hidden]) .kit-flyout-content button")].find((b) => b.textContent === label)!;
/** 從清單選第一個存檔。 */
const pickFirst = async () => {
  await vi.waitFor(() => expect(inBox("放進去").disabled).toBe(false));
  inBox("放進去").click();
};

test("交易格：從存檔選，空的格子也可以；帶著全部設定和數量，改存檔不影響放進去的", async () => {
  const sword = stored({ id: "iron_sword", count: 100, enchantments: { sharpness: 5 } });
  const { value } = await open("村民商人", { library_list: () => [shared.listed[0]], library_load: () => sword });
  button("新增交易").click();
  await vi.waitFor(() => expect(slots()).toHaveLength(2));
  button("從存檔選").click();
  await vi.waitFor(() => expect(box()!.textContent).toContain("複本"));
  await pickFirst();
  const sold = () => value<Villager>().trades!.at(-1)!.sell;
  // 超過 99 由主程式的檢查說明，數量不能自己改掉。
  await vi.waitFor(() => expect(sold()).toEqual({ id: "iron_sword", count: 100, enchantments: { sharpness: 5 } }));
  (sword.value as any).enchantments.sharpness = 1;
  type(input("名稱"), "老王");
  await vi.waitFor(() => expect(value<Villager>().name).toEqual({ text: "老王" }));
  expect(sold().enchantments).toEqual({ sharpness: 5 });
});

test("裝備格：從存檔選，或在物品畫面開啟存檔，數量都是 1", async () => {
  const sword = stored({ id: "iron_sword", count: 64, custom_name: { text: "自編之劍" } });
  const { value } = await open("生怪磚", { library_list: () => [shared.listed[0]], library_load: () => sword });
  const worn = () => value<Spawner>().mobs[0].equipment;
  await vi.waitFor(() => expect(button("主手：沒有")).toBeDefined());
  button("主手：沒有").click();
  inBox("從存檔選").click();
  await pickFirst();
  await vi.waitFor(() => expect(box()!.querySelector("input")!.value).toBe("鐵劍"));
  expect(box()!.textContent).toContain("自編之劍");
  inBox("套用").click();
  await vi.waitFor(() => expect(worn()).toEqual({ mainhand: { id: "iron_sword", custom_name: { text: "自編之劍" } } }));

  button("頭：沒有").click();
  inBox("從存檔選").click();
  await pickFirst();
  await vi.waitFor(() => expect(inBox("名稱、附魔等設定").disabled).toBe(false));
  inBox("名稱、附魔等設定").click();
  await vi.waitFor(() => expect(button("完成")).toBeDefined());
  // 借用物品畫面時再開啟一次存檔，數量 64 也不能帶回來。
  inMenu("開啟存檔").click();
  await vi.waitFor(() => expect(inBox("開啟").disabled).toBe(false));
  inBox("開啟").click();
  await vi.waitFor(() => expect(box()!.textContent).toContain("還沒存檔的修改會不見"));
  inBox("開啟").click();
  await vi.waitFor(() => expect(box()).toBeUndefined());
  await vi.waitFor(() => expect(input("數量").value).toBe("64"));
  button("完成").click();
  await vi.waitFor(() => expect(worn()!.head).toEqual({ id: "iron_sword", custom_name: { text: "自編之劍" } }));

  // 上次借用時開啟的是別的存檔；這次要存的是這個物品，不能填上次的名稱，否則會蓋掉它。
  button("頭：鐵劍").click();
  await vi.waitFor(() => expect(inBox("名稱、附魔等設定").disabled).toBe(false));
  inBox("名稱、附魔等設定").click();
  await vi.waitFor(() => expect(button("完成")).toBeDefined());
  inMenu("存檔").click();
  await vi.waitFor(() => expect(box()!.querySelector("input")!.value).toBe("自編之劍"));
  inBox("取消").click();
});

test("生怪磚存檔：不限亮度照原樣；開啟時座標和輸出方式都放回去", async () => {
  const kept: any[] = [];
  const saved = stored({ mobs: [{ id: "cow" }], light: {} }, { kind: "spawner", name: "牧場", places: { position: "1 2 3", selector: "@a" }, form: "give" });
  const { value, asked } = await open("生怪磚", { library_list: () => [shared.listed[0]], library_load: () => saved, library_save: ({ draft }: any) => { kept.push(draft); return draft.name; } });
  await choose("亮度與地形：", "不限");
  await vi.waitFor(() => expect(value<Spawner>().light).toEqual({}));
  inMenu("存檔").click();
  expect(box()!.querySelector("input")!.value).toBe("殭屍");
  inBox("存檔").click();
  await vi.waitFor(() => expect(kept).toHaveLength(1));
  expect(kept[0]).toMatchObject({ name: "殭屍", form: "command", places: { position: "~ ~1 ~" }, value: { mobs: [{ id: "zombie" }], light: {} } });
  inMenu("開啟存檔").click();
  await vi.waitFor(() => expect(inBox("開啟").disabled).toBe(false));
  inBox("開啟").click();
  await vi.waitFor(() => expect(box()!.textContent).toContain("還沒存檔的修改會不見"));
  inBox("開啟").click();
  await vi.waitFor(() => expect(value<Spawner>()).toEqual({ mobs: [{ id: "cow" }], light: {} }));
  await vi.waitFor(() => expect(command()).toBe("給予"));
  expect(asked.at(-1)!.options.selector).toBe("@a");
  await choose("輸出：", "放置指令");
  expect(input("座標").value).toBe("1 2 3");
});
