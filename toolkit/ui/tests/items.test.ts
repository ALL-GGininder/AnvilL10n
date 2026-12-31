// 物品產生器的畫面邏輯。主程式的回答由測試給；真的 Rust 由 tests-pixel/items.test.ts 檢查。
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { afterEach, beforeAll, beforeEach, expect, test, vi } from "vitest";
import type { Built, Catalog, Enchantment, FieldError, Item, Notice, Preview, Saved, SavedRow } from "../src/api";
import { watchFocus } from "../src/api";
import shared from "./library.json";
import { type Draft, clean, isTouched, notes, previewer } from "../src/tools/items/shared/draft";
import { enchantmentPanel } from "../src/tools/items/item/enchantments";
import { joinWords, splitWords } from "../src/tools/items/item/form";
import { items } from "../src/tools/items";
import { extrude, turning } from "../src/tools/items/item/model";
import { CRUISE, Spin } from "../src/tools/items/item/spin";
import { loreEditor } from "../src/tools/items/shared/texts";

beforeAll(() => {
  Element.prototype.scrollIntoView ??= () => {};
  Element.prototype.setPointerCapture ??= () => {};
});
beforeEach(() => { document.body.replaceChildren(); localStorage.clear(); });
afterEach(clearMocks);

const enchantment = (id: string, name: string, exclusive: string[] = []): Enchantment => ({ id, name, max_level: 5, curse: false, exclusive });
const catalog: Catalog = {
  enchantments: [enchantment("sharpness", "測試鋒利", ["smite"]), enchantment("smite", "測試剋星", ["sharpness"]), enchantment("unbreaking", "測試耐久")],
  attributes: [{ id: "max_health", name: "測試生命" }], source: { game: { version: "98.1", pictures: true } },
};
const draft = (item: Partial<Item> = {}): Draft => ({
  item: { id: "iron_sword", ...item }, version: "1.0", selector: "@p", form: "command", catalog,
  native: { id: "iron_sword", max_stack_size: 1, enchantments: [{ id: "sharpness" }, { id: "smite" }], look: { layers: [], flat: false } } as unknown as Draft["native"],
});
const built = (command: string, warnings: Notice[] = []): Built => ({ command, argument: "參數", stack_snbt: "實體", length_utf16: command.length, warnings });
const preview = (errors: FieldError[], warnings: Notice[] = []): Preview => ({ built: errors.length > 0 ? null : built("指令", warnings), errors, tooltip: { lines: [], glint: false } });
const press = (node: Element, key: string) => {
  const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true });
  node.dispatchEvent(event);
  return event;
};
const type = (input: HTMLInputElement, value: string) => {
  input.value = value;
  input.dispatchEvent(new Event("input", { bubbles: true }));
};
const button = (name: string) => [...document.querySelectorAll("button")].findLast((b) => b.textContent === name)!;

// ---------- 編輯中的物品 ----------

test("沒有填的欄位不送出，明確關閉的光澤要送出", () => {
  expect(clean({
    id: "stone", custom_name: { text: "" }, lore: [{ text: "甲" }, { text: "" }, { text: "乙" }, { text: "" }], enchantments: {},
    base_stats: { attack_damage: undefined }, unbreakable: false, hidden: [], glint: false, damage: undefined,
  })).toEqual({ id: "stone", lore: [{ text: "甲" }, { text: "" }, { text: "乙" }], glint: false });
  expect(isTouched({ id: "stone", count: 1, unbreakable: false })).toBe(false);
  expect(isTouched({ id: "stone", count: 2 })).toBe(true);
});

test("訊息：錯誤在前，指令方塊的提醒其次，欄位用看得懂的名稱", () => {
  const warnings = [{ field: "enchantments.minecraft:sharpness", code: "above_max", message: "太高" }, { field: "", code: "use_command_block", message: "太長" }];
  expect(notes(preview([], warnings), catalog).map((n) => n.text)).toEqual(["太長", "測試鋒利：太高"]);
  const errors = [{ field: "lore.1", message: "壞了" }, { field: "attributes.0.amount", message: "壞了" }, { field: "count", message: "數量不對" }, { field: "extra.foo", message: "「foo」不能用" }];
  expect(notes(preview(errors), catalog)).toMatchObject([
    { kind: "error", text: "敘述第 2 行：壞了" }, { text: "第 1 條屬性加成：壞了" }, { text: "數量：數量不對" }, { text: "「foo」不能用" }]);
});

test("連續修改時一次只問一個，只顯示最後的內容", async () => {
  const asked: { id: string; answer: (value: Preview) => void }[] = [];
  mockIPC((_, args) => new Promise((answer) => { asked.push({ id: (args as { item: Item }).item.id, answer }); }));
  const now = draft();
  const show = vi.fn();
  const { refresh, settled } = previewer(() => now, show, () => {});
  for (const id of ["a", "b", "c", "d"]) { now.item = { id }; refresh(); }
  await vi.waitFor(() => expect(asked).toHaveLength(1));
  asked[0].answer(preview([]));
  await vi.waitFor(() => expect(asked).toHaveLength(2));
  expect(show).not.toHaveBeenCalled();
  const last = preview([]);
  asked[1].answer(last);
  await settled();
  expect(asked.map(({ id }) => id)).toEqual(["a", "d"]);
  expect(show.mock.calls).toEqual([[last]]);
});

// ---------- 附魔 ----------

function panel(start: Draft) {
  const set = vi.fn();
  const replace = vi.fn((enchantments: Record<string, number>) => { start.item = { ...start.item, enchantments }; });
  const control = enchantmentPanel(() => start, set, replace);
  document.body.append(control.node);
  control.draw();
  const row = (id: string) => control.node.querySelector<HTMLElement>(`[data-id="${id}"]`)!;
  return { set, replace, row, ...control };
}
const words = () => [...document.querySelectorAll("dialog .kit-message")].map((m) => [m.classList.contains("kit-error") ? "錯誤" : "提醒", m.textContent]);

test("附魔彈窗：互斥與超過原生上限只提醒，超過 255 不能套用", () => {
  const { set, row } = panel(draft({ enchantments: { "minecraft:sharpness": 5 } }));
  row("smite").click();
  const level = document.querySelector<HTMLInputElement>("dialog input")!;
  expect(words()).toEqual([["提醒", expect.stringContaining("「測試鋒利」")]]);
  type(level, "10");
  expect(words().map(([kind]) => kind)).toEqual(["提醒", "提醒"]);
  expect(button("套用").disabled).toBe(false);
  for (const wrong of ["256", "0", "1.5", "", "abc"]) {
    type(level, wrong);
    expect([wrong, words()[0][0], button("套用").disabled]).toEqual([wrong, "錯誤", true]);
    press(level, "Enter");
    expect(set).not.toHaveBeenCalled();
  }
  type(level, "255");
  button("套用").click();
  expect(set.mock.calls).toEqual([["smite", 255]]);
});

test("附魔彈窗按 Enter 套用後，同一次按鍵不會再按到清單", () => {
  const { set, row } = panel(draft());
  row("sharpness").click();
  const event = press(document.querySelector("dialog input")!, "Enter");
  expect(event.defaultPrevented).toBe(true);
  expect(set.mock.calls).toEqual([["sharpness", 5]]);
  expect(document.querySelector("dialog")).toBeNull();
});

test("拖到物品上：沒有的直接加到原生上限，已經有的改等級，可以移除", () => {
  const { set, drop } = panel(draft({ enchantments: { sharpness: 3 } }));
  drop("unbreaking");
  expect(set.mock.calls).toEqual([["unbreaking", 5]]);
  drop("sharpness");
  expect(document.querySelector<HTMLInputElement>("dialog input")!.value).toBe("3");
  button("移除").click();
  expect(set).toHaveBeenLastCalledWith("sharpness", null);
});

test("一鍵最高附魔：只是再加上別的就直接套用；會移除或改等級時列出來先問；相同時只通知", async () => {
  const asked: unknown[] = [];
  mockIPC((command, args) => { expect(command).toBe("best_enchantments"); asked.push(args); return { sharpness: 5, unbreaking: 5 }; });
  const plain = panel(draft());
  button("一鍵最高附魔").click();
  await vi.waitFor(() => expect(plain.replace.mock.calls).toEqual([[{ sharpness: 5, unbreaking: 5 }]]));
  expect([asked, document.querySelector("dialog")]).toEqual([[{ id: "iron_sword", version: "1.0" }], null]);
  button("一鍵最高附魔").click();
  await vi.waitFor(() => expect(document.querySelector(".kit-toasts")!.textContent).toContain("已經是最高附魔"));
  expect(plain.replace).toHaveBeenCalledTimes(1);
  document.body.replaceChildren();

  // 互斥的、詛咒、超過上限的都會不見或改掉，要看得到。
  const mixed = panel(draft({ enchantments: { "minecraft:smite": 3, binding_curse: 1, sharpness: 10, unbreaking: 5 } }));
  button("一鍵最高附魔").click();
  await vi.waitFor(() => expect(document.querySelector("dialog")).not.toBeNull());
  const said = document.querySelector("dialog")!.textContent!;
  expect(said).toMatch(/移除：.*III、.*I/);
  expect(said).toMatch(/改等級：測試鋒利 X → V/);
  expect(said).not.toContain("測試耐久");
  button("取消").click();
  expect(mixed.replace).not.toHaveBeenCalled();
  button("一鍵最高附魔").click();
  await vi.waitFor(() => expect(document.querySelector("dialog")).not.toBeNull());
  button("換成最高附魔").click();
  expect(mixed.replace.mock.calls).toEqual([[{ sharpness: 5, unbreaking: 5 }]]);
});

test("一鍵最高附魔：附魔書和沒有附魔的物品不能按，並說明原因；等的時候換了物品就不套用", async () => {
  const book = panel(draft({ id: "minecraft:enchanted_book" }));
  expect([button("一鍵最高附魔").disabled, book.node.textContent]).toEqual([true, expect.stringContaining("附魔書不能一鍵加滿")]);
  document.body.replaceChildren();
  const stone = draft({ id: "stone" });
  stone.native = { ...stone.native!, enchantments: [] };
  expect([panel(stone).node.textContent, button("一鍵最高附魔").disabled]).toEqual([expect.stringContaining("沒有可以用的附魔"), true]);
  document.body.replaceChildren();

  let answer: (value: unknown) => void = () => {};
  mockIPC(() => new Promise((done) => { answer = done; }));
  const now = draft();
  const { replace } = panel(now);
  button("一鍵最高附魔").click();
  await vi.waitFor(() => expect(answer).not.toHaveLength(0));
  now.item = { id: "bow" };
  answer({ sharpness: 5 });
  await new Promise((done) => setTimeout(done, 0));
  expect([replace.mock.calls, document.querySelector("dialog")]).toEqual([[], null]);
});

test("匯入的不明附魔也列在清單裡，才能移除", () => {
  const { row } = panel(draft({ enchantments: { "pack:own": 2 } }));
  expect(row("pack:own").textContent).toContain("II");
});

// ---------- 敘述 ----------

test("敘述：一列一行，貼上多行會分開，空的一列按退格就刪掉", () => {
  const changed = vi.fn();
  const editor = loreEditor(changed);
  document.body.append(editor);
  const rows = () => [...editor.querySelectorAll("input")];
  const lines = () => changed.mock.lastCall![0].map((line: { text: string }) => line.text);
  type(rows()[0], "第一行");
  expect([rows().length, lines()]).toEqual([2, ["第一行"]]);

  rows()[1].focus();
  const pasted = Object.assign(new Event("paste", { bubbles: true, cancelable: true }), { clipboardData: { getData: () => "二\r\n三\n四" } });
  rows()[1].dispatchEvent(pasted);
  expect(pasted.defaultPrevented).toBe(true);
  expect(lines()).toEqual(["第一行", "二", "三", "四"]);
  expect(rows()).toHaveLength(5);

  type(rows()[2], "");
  press(rows()[2], "Backspace");
  expect(lines()).toEqual(["第一行", "二", "四"]);
});

// ---------- 3D ----------

test("擠出厚度：每個邊緣補一片側面，兩點之間不補", () => {
  const faces = (solid: string[]) => {
    const points = extrude((x, y) => solid[y]?.[x] === "#", solid.length);
    expect(points.length % 36).toBe(0);
    // 扣掉正面與背面。
    return points.length / 36 - 2;
  };
  expect(faces(["..", ".."])).toBe(0);
  expect(faces(["#.", ".."])).toBe(4);
  expect(faces(["##", ".."])).toBe(6);
  expect(faces(["##", "##"])).toBe(8);
});

test("旋轉：正面看到正面，左右轉半圈後左右相反", () => {
  const turn = (m: number[], [x, y, z]: number[]) => [0, 1, 2].map((i) => Math.round((m[i] * x + m[3 + i] * y + m[6 + i] * z) * 1000) / 1000 + 0);
  expect(turn(turning(0, 0), [1, 2, 3])).toEqual([1, 2, 3]);
  expect(turn(turning(Math.PI, 0), [1, 0, 1])).toEqual([-1, 0, -1]);
  // 往右拖，正面朝右；往下拖，正面朝下。
  expect(turn(turning(Math.PI / 2, 0), [0, 0, 1])).toEqual([1, 0, 0]);
  expect(turn(turning(0, Math.PI / 2), [0, 0, 1])).toEqual([0, -1, 0]);
});

test("一開始有沒有焦點，照主程式說的，不照 Tauri 的 is_focused；問的時候又變了就照事件", async () => {
  let answer: (front: boolean) => void = () => {};
  mockWindows("main");
  mockIPC((command) => {
    if (command === "in_front") return new Promise<boolean>((done) => { answer = done; });
    // 焦點在 WebView2 裡面時，Tauri 會這樣回答。
    if (command === "plugin:window|is_focused") return false;
  }, { shouldMockEvents: true });
  const start = async () => {
    const heard: boolean[] = [];
    answer = () => {};
    const waiting = watchFocus((focused) => heard.push(focused));
    const idle = answer;
    await vi.waitFor(() => expect(answer).not.toBe(idle));
    return { heard, waiting };
  };

  const first = await start();
  answer(true);
  (await first.waiting)();
  expect(first.heard).toEqual([true]);

  const second = await start();
  await emit("tauri://focus");
  answer(false);
  (await second.waiting)();
  expect(second.heard).toEqual([true]);
});

/** 每 `step` 毫秒算一次，共 `ms` 毫秒；回傳左右轉了多少（弧度）。`look` 每次都會呼叫。 */
const pass = (spin: Spin, ms: number, step = 10, look = () => {}) => {
  let turned = 0;
  for (let i = 0; i < ms / step; i++) {
    const before = spin.yaw;
    spin.advance(step / 1000);
    look();
    // 轉滿一圈會從 0 重新算。
    turned += Math.atan2(Math.sin(spin.yaw - before), Math.cos(spin.yaw - before));
  }
  return turned;
};
/** 現在左右的轉速（弧度／秒）。 */
const rate = (spin: Spin) => pass(spin, 1, 1) * 1000;
/** 用固定的速度拖曳 `ms` 毫秒，每 10 毫秒一個事件，從 0 開始；回傳結束的時間。 */
const pull = (spin: Spin, yaw: number, pitch: number, ms: number) => {
  for (let at = 10; at <= ms; at += 10) spin.drag(yaw / 100, pitch / 100, at);
  return ms;
};
/** 離正面多遠（弧度），兩個方向一起算。 */
const away = (spin: Spin) => Math.hypot(Math.atan2(Math.sin(spin.yaw), Math.cos(spin.yaw)), spin.pitch);

test("物品平常照掉落物的速度水平旋轉，和每秒畫幾格無關", () => {
  for (const step of [4, 16, 40]) {
    const spin = new Spin();
    expect(pass(spin, 8000, step)).toBeCloseTo(8 * CRUISE, 5);
    expect(spin.pitch).toBe(0);
    expect(Math.abs(spin.yaw)).toBeLessThan(2 * Math.PI);
  }
});

test("按住時不自己轉，只跟著滑鼠", () => {
  const spin = new Spin();
  spin.grab(0);
  expect(pass(spin, 1000)).toBe(0);
  pull(spin, 3, 1, 500);
  expect([spin.yaw, spin.pitch]).toEqual([expect.closeTo(1.5), expect.closeTo(0.5)]);
  expect(pass(spin, 1000)).toBe(0);
});

test.each([["往右甩", 9], ["往左甩", -9]])("%s：放開時是滑鼠的速度，再一路接近平常的轉速", (_name, speed) => {
  const spin = new Spin();
  spin.grab(0);
  spin.release(pull(spin, speed, 0, 300));
  let last = rate(spin);
  expect(last).toBeCloseTo(speed, 0);
  for (let i = 0; i < 25; i++) {
    pass(spin, 200);
    const now = rate(spin);
    // 差距每次都變小，而且不會超過頭。
    expect(Math.abs(now - CRUISE)).toBeLessThan(Math.abs(last - CRUISE));
    expect(Math.sign(now - CRUISE)).toBe(Math.sign(speed - CRUISE));
    last = now;
  }
  expect(last).toBeCloseTo(CRUISE, 1);
});

test("停住再放開不會甩出去；從停住慢慢恢復平常的轉速", () => {
  const spin = new Spin();
  spin.grab(0);
  spin.release(pull(spin, 9, 0, 300) + 150);
  expect(rate(spin)).toBeCloseTo(0, 1);
  pass(spin, 5000);
  expect(rate(spin)).toBeCloseTo(CRUISE, 1);
});

test("拖歪之後放開：慢慢回到直立，轉一圈內會經過正面", () => {
  const spin = new Spin();
  spin.grab(0);
  spin.release(pull(spin, 4, 4, 250) + 200);
  let last = spin.pitch;
  expect(last).toBeGreaterThan(0.9);
  pass(spin, 5000, 10, () => {
    expect(spin.pitch).toBeLessThanOrEqual(last);
    last = spin.pitch;
  });
  expect(last).toBeGreaterThan(0);
  expect(last).toBeLessThan(0.02);
  let nearest = Infinity;
  pass(spin, 7000, 10, () => { nearest = Math.min(nearest, away(spin)); });
  expect(nearest).toBeLessThan(0.01);
});

test("上下拖到底會越來越重，不會翻過去；甩過頭也會回來", () => {
  const spin = new Spin();
  spin.grab(0);
  let [last, step] = [0, Infinity];
  for (let at = 10; at <= 1000; at += 10) {
    spin.drag(0, 0.03, at);
    expect(spin.pitch - last).toBeLessThanOrEqual(step + 1e-9);
    [last, step] = [spin.pitch, spin.pitch - last];
  }
  expect(last).toBeLessThan(1.4);
  spin.release(1000);
  pass(spin, 6000, 10, () => expect(spin.pitch).toBeLessThan(1.4));
  expect(spin.pitch).toBeLessThan(0.02);
});

test("按兩下平順地轉回正面，走比較近的一邊，停一下再繼續轉", () => {
  for (const start of [2.5, 4]) {
    const spin = new Spin();
    pass(spin, start * 1000);
    spin.grab(0);
    spin.release(pull(spin, 0, 5, 200) + 200);
    spin.home();
    const turned = pass(spin, 3000);
    expect(Math.abs(turned)).toBeLessThan(Math.PI);
    expect(away(spin)).toBeLessThan(0.5);
    pass(spin, 5000);
    expect(rate(spin)).toBeCloseTo(CRUISE, 1);
  }
});

test("方向鍵連按會累加", () => {
  const spin = new Spin();
  spin.grab(0);
  spin.release(100);
  for (let i = 0; i < 3; i++) spin.nudge(0.2, -0.1);
  let [most, lowest] = [0, 0];
  pass(spin, 1500, 10, () => { [most, lowest] = [Math.max(most, spin.yaw), Math.min(lowest, spin.pitch)]; });
  expect(most).toBeCloseTo(0.6, 1);
  expect(lowest).toBeCloseTo(-0.3, 1);
});

/** 拖曳 `ms` 毫秒之後放開；`rest` 是放開前停住多久。 */
const fling = (yaw: number, pitch: number, ms: number, rest = 0) => ({
  before: (spin: Spin, mark: () => void) => {
    spin.grab(0);
    for (let at = 5; at <= ms + rest; at += 5) {
      if (at <= ms) spin.drag(yaw / 200, pitch / 200, at);
      mark();
    }
  },
  act: (spin: Spin) => spin.release(ms + rest),
});
const spinning = (ms: number, act: (spin: Spin) => void) => ({ before: (spin: Spin, mark: () => void) => void pass(spin, ms, 5, mark), act });

test.each([
  ["甩向斜下", fling(9, 6, 150)],
  ["甩向左上", fling(-12, -8, 200)],
  ["拖歪、停住再放開", fling(5, 5, 300, 200)],
  ["轉到一半按兩下", spinning(2500, (spin) => spin.home())],
  ["轉到一半按方向鍵", spinning(700, (spin) => spin.nudge(-0.2, 0.2))],
  ["正在轉過去時又按兩下", spinning(700, (spin) => { spin.nudge(1, 1); pass(spin, 200, 5); spin.home(); })],
])("動作沒有割裂感：%s，角度和速度都沒有突然跳", (_name, { before, act }) => {
  const spin = new Spin();
  let last = [spin.yaw, spin.pitch];
  let speed: number[] = [];
  // 每 5 毫秒記一次速度（弧度／秒）。
  const mark = () => {
    speed = [Math.atan2(Math.sin(spin.yaw - last[0]), Math.cos(spin.yaw - last[0])), spin.pitch - last[1]].map((turned) => turned / 0.005);
    last = [spin.yaw, spin.pitch];
  };
  before(spin, mark);
  let was = speed;
  // 動作本身不能改變角度，否則就是跳過去；「正在轉過去」那一項自己走了一小段，重新記。
  const place = [...last];
  act(spin);
  if (_name.startsWith("正在")) [last, was] = [[spin.yaw, spin.pitch], []];
  else expect([spin.yaw, spin.pitch]).toEqual(place);
  pass(spin, 9000, 5, () => {
    mark();
    // 這裡的速度是 1～12，瞬間停住或跳過去都會超過。最急的是往下甩：離極限只剩約半弧度，要在 0.2 秒左右停下來。
    was.forEach((value, i) => expect(Math.abs(speed[i] - value)).toBeLessThan(0.35));
    was = speed;
  });
});

test("瞬間甩很快也有上限；關掉動畫效果時不自己轉，但能拖曳，指定的角度直接到", () => {
  const spin = new Spin();
  spin.grab(0);
  spin.drag(3, 0, 0);
  spin.release(0);
  expect(rate(spin)).toBeLessThan(26);
  spin.moving = false;
  expect(pass(spin, 1000)).toBe(0);
  spin.home();
  expect(away(spin)).toBeCloseTo(0);
  spin.grab(0);
  spin.release(pull(spin, 9, 3, 100));
  expect(pass(spin, 1000)).toBe(0);
  expect([Math.atan2(Math.sin(spin.yaw), Math.cos(spin.yaw)), spin.pitch]).toEqual([expect.closeTo(0.9), expect.closeTo(0.3)]);
});

// ---------- 整個畫面 ----------

function mount(changes: Record<string, (args: any) => unknown> = {}) {
  const answers: Record<string, (args: any) => unknown> = {
    versions: () => [{ version: "1.0", syntax: "a", support: "verified" }, { version: "2.0", syntax: "b", support: "inferred" }],
    item_catalog: () => catalog,
    describe_item: ({ id }) => ({ description: { ...draft().native, id, name: `測試${id}` }, look: { layers: [], flat: false } }),
    preview_item: ({ item, version }) => ({ built: built(`${version} ${JSON.stringify(item)}`), errors: [], tooltip: { lines: [[{ text: item.id, color: "white" }]], glint: false } }),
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
  const command = () => [...body.querySelectorAll("input")].find((i) => i.ariaLabel === "指令")!.value;
  return { body, command };
}

test("版本選單照大版本分組，新的在前；只有一部分是推定時，那幾個後面有「?」並說明意思", async () => {
  const { body, command } = mount();
  await vi.waitFor(() => expect(command()).toContain("2.0"));
  [...body.querySelectorAll("button")].find((b) => b.textContent!.startsWith("指令版本"))!.click();
  const listed = [...document.querySelectorAll("[role=option]")].map((o) => o.textContent);
  expect(listed).toEqual(["2.0?", "1.0"]);
  expect([...document.querySelectorAll(".kit-group-title")].map((t) => t.textContent)).toEqual(["2", "1.0"]);
  expect(body.querySelector(".kit-side-note")!.textContent).toBe("有 ? 的是推定");
  document.querySelectorAll<HTMLElement>("[role=option]")[1].click();
  await vi.waitFor(() => expect(command()).toContain("1.0"));
  expect(localStorage.getItem("items-version")).toBe("1.0");
  // 選好就收起來；收起來時箭頭的名稱仍然說得出版本。
  const arrow = body.querySelector<HTMLButtonElement>(".kit-flyout-arrow")!;
  expect([arrow.ariaExpanded, arrow.ariaLabel]).toEqual(["false", "功能，指令版本 1.0"]);
});

test("全部都是推定時只寫一行，不必每個都標", async () => {
  const { body } = mount({ versions: () => ["1.21.4", "1.21.11", "26.4.1"].map((version) => ({ version, syntax: "a", support: "inferred" })) });
  await vi.waitFor(() => expect(body.querySelector(".kit-side")).not.toBeNull());
  expect([...body.querySelectorAll(".kit-side [role=option]")].map((o) => o.textContent)).toEqual(["26.4.1", "1.21.11", "1.21.4"]);
  expect([...body.querySelectorAll(".kit-group-title")].map((t) => t.textContent)).toEqual(["26", "1.21"]);
  expect(body.querySelector(".kit-side-note")!.textContent).toBe("以上都是推定");
});

test("有錯誤時不顯示指令，也不能複製", async () => {
  const { body } = mount({ preview_item: () => preview([{ field: "count", message: "太多" }]) });
  await vi.waitFor(() => expect(body.querySelector(".kit-error")?.textContent).toBe("數量：太多"));
  expect(button("複製指令").disabled).toBe(true);
});

test("只和其他輸出方式有關的提醒，選了那一種才出現", async () => {
  const warnings = [{ field: "count", code: "no_stack_form", message: "沒有實體寫法" }, { field: "", code: "use_command_block", message: "太長" }];
  const { body } = mount({ preview_item: () => ({ ...preview([], warnings), built: { ...built("指令"), warnings } }) });
  const said = () => [...body.querySelectorAll(".kit-at-footer .kit-message")].map((m) => m.textContent);
  await vi.waitFor(() => expect(said()).toEqual(["太長"]));
  const form = async (label: string) => {
    [...body.querySelectorAll("button")].find((b) => b.textContent!.startsWith("輸出："))!.click();
    [...document.querySelectorAll<HTMLElement>(".kit-popup [role=option]")].find((o) => o.textContent === label)!.click();
  };
  await form("實體寫法");
  await vi.waitFor(() => expect(said()).toEqual(["數量：沒有實體寫法"]));
  await form("物品參數");
  await vi.waitFor(() => expect(said()).toEqual([]));
});

test("複製失敗時選取指令，請使用者自己按 Ctrl+C", async () => {
  const { command } = mount();
  await vi.waitFor(() => expect(command()).not.toBe(""));
  vi.spyOn(navigator.clipboard, "writeText").mockRejectedValue(new Error("不行"));
  button("複製指令").click();
  await vi.waitFor(() => expect(document.querySelector(".kit-toast")?.textContent).toContain("Ctrl+C"));
  expect((document.activeElement as HTMLInputElement).value).toBe(command());
});

test("主程式沒有回應時說明原因", async () => {
  const { body } = mount({ versions: () => { throw new Error("中斷"); } });
  await vi.waitFor(() => expect(body.textContent).toContain("中斷"));
});

const input = (body: Element, label: string) => [...body.querySelectorAll("input")].find((i) => i.ariaLabel === label)!;
const saidIn = (body: Element) => body.querySelector(".kit-at-footer .kit-message")?.textContent;
const invalid = (body: Element, label: string) => input(body, label).getAttribute("aria-invalid") === "true";

test.each([
  ["數量", "abc", "數量：這裡只能填數字"], ["數量", "1.5", "數量：要填整數"], ["數量", "-3", "數量：至少是 1"],
  ["損耗", "99999999999", "損耗：數字太大"], ["堆疊上限", "0x10", "堆疊上限：這裡只能填數字"],
  ["自訂模型資料的數字", "1, 二", "自訂模型資料：這裡只能填數字"],
])("%s填「%s」：不輸出舊指令，說明原因；改別的欄位後仍然標著，改對才恢復", async (label, typed, reason) => {
  const sent: Item[] = [];
  const { body, command } = mount({
    preview_item: ({ item }) => { sent.push(item); return { built: built(`指令 ${JSON.stringify(item)}`), errors: [], tooltip: { lines: [[{ text: item.custom_name?.text ?? item.id, color: "white" }]], glint: false } }; },
  });
  await vi.waitFor(() => expect(command()).toContain("iron_sword"));
  type(input(body, label), "1");
  await vi.waitFor(() => expect(command()).not.toBe(""));
  type(input(body, label), typed);
  const blocked = () => {
    expect(saidIn(body)).toContain(reason);
    expect([command(), button("複製指令").disabled, invalid(body, label)]).toEqual(["", true, true]);
  };
  await vi.waitFor(blocked);

  // 說明框照樣跟著其他欄位更新。
  type(input(body, "名稱"), "自編之劍");
  await vi.waitFor(() => expect(body.querySelector(".kit-tip-line")!.textContent).toBe("自編之劍"));
  blocked();
  expect(JSON.stringify(sent)).not.toMatch(/abc|1\.5|-3|99999999999/);

  type(input(body, label), "2");
  await vi.waitFor(() => expect(command()).toContain("自編之劍"));
  expect([button("複製指令").disabled, invalid(body, label), saidIn(body)]).toEqual([false, false, undefined]);
});

test("耐久上限打小數時也說明原因", async () => {
  const { body, command } = mount();
  await vi.waitFor(() => expect(command()).not.toBe(""));
  press(input(body, "耐久上限"), "Enter");
  const typing = body.querySelector<HTMLInputElement>(".kit-typing [role=spinbutton]")!;
  type(typing, "1.5");
  press(typing, "Enter");
  await vi.waitFor(() => expect(saidIn(body)).toContain("耐久上限：要填整數"));
  expect(command()).toBe("");
  // 改別的欄位時，這一條要留在原來的樣子，否則看起來是好的，指令卻一直是空白。
  button("新增屬性").click();
  button("套用").click();
  expect(input(body, "耐久上限").closest(".kit-invalid")).not.toBeNull();
  press(input(body, "耐久上限"), "Enter");
  const again = body.querySelector<HTMLInputElement>(".kit-typing [role=spinbutton]")!;
  type(again, "15");
  press(again, "Enter");
  await vi.waitFor(() => expect(command()).toContain("15"));
});

test("從箭頭選單打開彈窗之前，焦點先回到箭頭，關閉後才有地方回去；存檔的清單讀好就能用鍵盤選", async () => {
  const { answers } = saves({ name: "舊的", version: "1.0", form: "argument", value: { id: "stone" } });
  const { body, command } = mount(answers);
  await vi.waitFor(() => expect(command()).toContain("iron_sword"));
  const arrow = body.querySelector<HTMLButtonElement>(".kit-flyout-arrow")!;
  // 彈窗關閉時，瀏覽器把焦點還給打開當時的元素；測試環境沒有這個功能，所以只看打開當時。
  let from: Element | null = null;
  const { showModal } = HTMLDialogElement.prototype;
  const watched = vi.spyOn(HTMLDialogElement.prototype, "showModal").mockImplementation(function (this: HTMLDialogElement) {
    from = document.activeElement;
    showModal.call(this);
  });
  for (const name of ["匯入指令", "存檔", "開啟存檔"]) {
    arrow.click();
    const chosen = button(name);
    chosen.focus();
    chosen.click();
    expect([name, chosen.closest<HTMLElement>(".kit-flyout-content")!.hidden]).toEqual([name, true]);
    if (name === "開啟存檔") await vi.waitFor(() => expect(document.activeElement!.textContent).toContain("舊的"));
    expect([name, from]).toEqual([name, arrow]);
    document.querySelector("dialog")!.close();
  }
  watched.mockRestore();
});

test("剛換版本就複製：等新的指令，不會複製到舊的", async () => {
  let release = () => {};
  const { body, command } = mount({
    item_catalog: ({ version }) => (version === "1.0" ? new Promise((done) => { release = () => done(catalog); }) : catalog),
  });
  await vi.waitFor(() => expect(command()).toContain("2.0"));
  const copied = vi.spyOn(navigator.clipboard, "writeText").mockResolvedValue();
  [...body.querySelectorAll("button")].find((b) => b.textContent!.startsWith("指令版本"))!.click();
  document.querySelectorAll<HTMLElement>("[role=option]")[1].click();
  button("複製指令").click();
  await new Promise((done) => setTimeout(done, 20));
  expect(copied).not.toHaveBeenCalled();
  release();
  await vi.waitFor(() => expect(copied).toHaveBeenCalledOnce());
  expect(copied.mock.calls[0][0]).toMatch(/^1\.0 /);
});

test("版本的資料晚一點才到時，正在打的物品名稱和搜尋結果都還在", async () => {
  let release = () => {};
  const { body, command } = mount({
    item_catalog: ({ version }) => (version === "1.0" ? new Promise((done) => { release = () => done(catalog); }) : catalog),
    search_items: () => ({ items: [{ id: "bow", name: "弓", look: { layers: [], flat: false } }], total: 1, approximate: false }),
  });
  await vi.waitFor(() => expect(command()).toContain("2.0"));
  [...body.querySelectorAll("button")].find((b) => b.textContent!.startsWith("指令版本"))!.click();
  document.querySelectorAll<HTMLElement>("[role=option]")[1].click();
  const search = body.querySelector<HTMLInputElement>("[role=combobox]")!;
  search.focus();
  search.value = "bow";
  search.dispatchEvent(new Event("input", { bubbles: true }));
  await vi.waitFor(() => expect(document.querySelector("[role=option]")).not.toBeNull());
  release();
  await vi.waitFor(() => expect(command()).toContain("1.0"));
  expect([document.activeElement, search.value]).toEqual([search, "bow"]);
  expect(document.querySelector("[role=option]")).not.toBeNull();
});

test("在啟動器裝好目標版本，切回來就換成新的譯名；沒有改變時不重畫", async () => {
  let installed = "98.1";
  let pictures = true;
  const asked: string[] = [];
  const { body, command } = mount({
    item_catalog: () => { asked.push("catalog"); return { ...catalog, source: { game: { version: installed, pictures } } }; },
    describe_item: ({ id }) => { asked.push("describe"); return { description: { ...draft().native, id, name: `${installed} 的譯名` }, look: { layers: [], flat: false } }; },
  });
  await vi.waitFor(() => expect(command()).toContain("2.0"));
  const name = () => body.querySelector<HTMLInputElement>("input[role=combobox]")!.value;
  expect(name()).toBe("98.1 的譯名");
  const settle = () => new Promise((done) => setTimeout(done, 20));
  await settle();
  const back = async () => { asked.length = 0; dispatchEvent(new Event("focus")); await settle(); };
  await back();
  expect(asked).toEqual(["catalog"]);
  // 名稱有了，但是圖還讀不到：先用別的圖，之後要再看一次。
  [installed, pictures] = ["2.0", false];
  await back();
  expect(name()).toBe("2.0 的譯名");
  pictures = true;
  await back();
  expect(asked).toContain("describe");
  // 已經是目標版本的，不會有更合適的，不必再問。
  await back();
  expect(asked).toEqual([]);
});

test("換了物品，原版數值晚一點才到時，附魔清單仍會重新分組", () => {
  const start = draft();
  const { draw, node } = panel(start);
  const heading = () => [...node.querySelectorAll(".kit-scroll > .t")].map((t) => t.textContent);
  expect(heading()).toEqual(["其他附魔"]);
  start.item = { id: "stone" };
  draw();
  start.native = { ...start.native!, id: "stone", enchantments: [] };
  draw();
  expect(heading()).toEqual([]);
});

test("屬性彈窗：不是數字時停用「套用」並說明，做完後焦點回到清單", async () => {
  const { body, command } = mount();
  await vi.waitFor(() => expect(command()).not.toBe(""));
  const add = button("新增屬性");
  add.focus();
  add.click();
  const value = input(document.querySelector("dialog")!, "數值");
  for (const wrong of ["abc", ""]) {
    type(value, wrong);
    expect([words()[0], button("套用").disabled]).toEqual([["錯誤", expect.stringContaining("數值")], true]);
    press(value, "Enter");
    expect(document.querySelector("dialog")).not.toBeNull();
  }
  type(value, "6");
  expect(words()).toEqual([]);
  press(value, "Enter");
  expect(document.activeElement).toBe(button("新增屬性"));
  const made = [...body.querySelectorAll<HTMLElement>(".kit-entry")].find((b) => b.textContent!.includes("測試生命"))!;
  made.focus();
  made.click();
  type(input(document.querySelector("dialog")!, "數值"), "8");
  button("套用").click();
  expect(document.activeElement!.textContent).toContain("+8");
});

test("自訂模型的文字：有逗號或引號的一項不會被拆開", () => {
  for (const words of [["a", "b"], ["a,b", "c"], ['說"好"', " 前後 "], ["，"], [""], []]) expect(splitWords(joinWords(words))).toEqual(words);
  expect(joinWords(["a", "b"])).toBe("a, b");
  expect(splitWords("甲，乙 , , \"沒有關")).toEqual(["甲", "乙", '"沒有關']);
});

test("匯入時空白的名稱和敘述結尾的空白行不會保留，要說出來", async () => {
  const imported = { id: "stone", custom_name: { text: "" }, lore: [{ text: "甲" }, { text: "" }] };
  mount({ parse_item: () => ({ item: imported, selector: "@p", warnings: [] }) });
  await vi.waitFor(() => expect(button("匯入指令")).toBeDefined());
  button("匯入指令").click();
  type(document.querySelector<HTMLInputElement>("dialog textarea")!, "/give …");
  button("匯入").click();
  await vi.waitFor(() => expect(document.querySelector("dialog")?.textContent).toContain("空白的名稱沒有保留"));
  expect(document.querySelector("dialog")!.textContent).toContain("敘述結尾的空白行沒有保留");
});

test("屬性由別處決定時，滑桿和清單不顯示會誤導的原版數值", async () => {
  let next: Partial<Item> = { extra: { attribute_modifiers: null } };
  const { body } = mount({ parse_item: () => ({ item: { id: "iron_sword", ...next }, selector: "@p", warnings: [] }) });
  await vi.waitFor(() => expect(input(body, "攻擊傷害")).toBeDefined());
  const load = async () => {
    button("匯入指令").click();
    type(document.querySelector<HTMLInputElement>("dialog textarea")!, "/give …");
    button("匯入").click();
    await vi.waitFor(() => expect(document.querySelector("dialog")).toBeNull());
  };
  await load();
  await vi.waitFor(() => expect(body.textContent).toContain("屬性由「其他元件」的 attribute_modifiers 決定"));
  expect([input(body, "攻擊傷害"), body.textContent!.includes("（原版）")]).toEqual([undefined, false]);
  next = { attributes: [{ attribute: "attack_damage", id: "base_attack_damage", amount: 19, operation: "add_value", slot: "any" }] };
  await load();
  await vi.waitFor(() => expect(body.textContent).toContain("攻擊傷害：在下面的「屬性加成」設定"));
  expect([input(body, "攻擊傷害"), input(body, "攻擊速度") !== undefined]).toEqual([undefined, true]);
});

test("新增同一個元件時先說，不會蓋掉原來的；帶不帶 minecraft: 都算同一個", async () => {
  const { body } = mount();
  await vi.waitFor(() => expect(button("新增元件")).toBeDefined());
  const fields = () => [...document.querySelectorAll<HTMLInputElement>("dialog input:not([type=checkbox]), dialog textarea")];
  const add = (id: string, content: string) => {
    [...body.querySelectorAll("button")].find((b) => b.textContent === "新增元件")!.click();
    type(fields()[0], id);
    type(fields()[1], content);
  };
  add("custom_data", "{a:1}");
  button("套用").click();
  for (const same of ["custom_data", "minecraft:custom_data"]) {
    add(same, "{b:2}");
    expect([same, button("套用").disabled]).toEqual([same, true]);
    button("取消").click();
  }
  // 改原來那一項仍然可以。
  [...body.querySelectorAll<HTMLElement>(".kit-entry")].find((b) => b.textContent!.startsWith("custom_data"))!.click();
  type(fields()[1], "{c:3}");
  expect(button("套用").disabled).toBe(false);
});

test("附魔的訊息用譯名；有設定被省略的提醒排在前面", () => {
  const warnings = [
    { field: "enchantments.sharpness", code: "over_native_max", message: "太高" },
    { field: "enchantments.smite", code: "exclusive", message: "原版不能同時有「sharpness」和「smite」；指令可以。" },
    { field: "enchantments.lunge", code: "unsupported", message: "1.0 沒有「lunge」這個附魔。已省略。" },
  ];
  expect(notes(preview([], warnings), catalog).map((n) => n.text)).toEqual([
    "1.0 沒有「lunge」這個附魔。已省略。", "測試鋒利：太高", "原版不能同時有「測試鋒利」和「測試剋星」；指令可以。"]);
});

// ---------- 存檔（P4-U1） ----------

/** 假的存檔資料夾，行為和 Rust 的 `library.rs` 相同；欄位由 `library.json` 兩邊一起核對。 */
function saves(...start: Partial<Saved<Item>>[]) {
  const files = new Map<string, Saved<Item>>(start.map((one) => [one.name!, { ...shared.saved, ...one } as Saved<Item>]));
  const broken: SavedRow[] = [];
  const taken = (name: string, except?: string) => [...files.keys()].find((file) => file.toLowerCase() === name.toLowerCase() && file !== except);
  const answers = {
    library_list: () => [...[...files].map(([file, { name, version, saved_at }]) => ({ ...shared.listed[0], file, name, version, saved_at })), ...broken],
    library_load: ({ file }: any) => files.get(file),
    library_save: ({ draft: { name, ...draft }, replace }: any) => {
      const old = taken(name);
      if (old && !replace) throw shared.exists.kind === "exists" && { ...shared.exists, name: old };
      if (old) files.delete(old);
      files.set(name, { ...shared.saved, ...draft, name });
      return name;
    },
    library_rename: ({ file, name, replace }: any) => {
      const old = taken(name, file);
      if (old && !replace) throw { ...shared.exists, name: old };
      const one = files.get(file)!;
      files.delete(file);
      if (old) files.delete(old);
      files.set(name, { ...one, name });
      return name;
    },
    library_delete: ({ file }: any) => { files.delete(file); return null; },
  };
  return { files, broken, answers };
}
const box = () => [...document.querySelectorAll("dialog")].at(-1);
const inBox = (label: string) => [...box()!.querySelectorAll("button")].find((b) => b.textContent === label)!;
const rowsIn = () => [...box()!.querySelectorAll(".kit-scroll button")].map((b) => b.textContent);
const nameIn = () => box()!.querySelector("input")!;

test("存檔再開啟：內容、給誰和輸出方式都放回去；再存一次沿用名稱，同名先問", async () => {
  const { files, answers } = saves();
  const { body, command } = mount(answers);
  await vi.waitFor(() => expect(command()).toContain("iron_sword"));
  type(input(body, "名稱"), "自編之劍");
  type(input(body, "給誰"), "@a");
  await vi.waitFor(() => expect(command()).toContain("自編之劍"));
  const before = command();
  button("存檔").click();
  expect(nameIn().value).toBe("自編之劍");
  type(nameIn(), "守夜人");
  press(nameIn(), "Enter");
  await vi.waitFor(() => expect(box()).toBeUndefined());
  expect(files.get("守夜人")).toMatchObject({ kind: "item", version: "2.0", places: { selector: "@a" }, form: "command", value: { id: "iron_sword", custom_name: { text: "自編之劍" } } });

  type(input(body, "名稱"), "改過了");
  await vi.waitFor(() => expect(command()).toContain("改過了"));
  button("開啟存檔").click();
  await vi.waitFor(() => expect(rowsIn()).toHaveLength(1));
  inBox("開啟").click();
  // 沒存檔的修改會不見，要先問。
  await vi.waitFor(() => expect(box()!.textContent).toContain("還沒存檔的修改會不見"));
  inBox("取消").click();
  expect(command()).toContain("改過了");
  button("開啟存檔").click();
  await vi.waitFor(() => expect(inBox("開啟").disabled).toBe(false));
  inBox("開啟").click();
  await vi.waitFor(() => expect(box()!.textContent).toContain("還沒存檔的修改會不見"));
  inBox("開啟").click();
  await vi.waitFor(() => expect(command()).toBe(before));
  expect(input(body, "給誰").value).toBe("@a");

  button("存檔").click();
  expect(nameIn().value).toBe("守夜人");
  inBox("存檔").click();
  await vi.waitFor(() => expect(box()!.textContent).toContain("已經有「守夜人」了"));
  inBox("取消").click();
  expect([files.size, nameIn().value]).toEqual([1, "守夜人"]);
  inBox("存檔").click();
  await vi.waitFor(() => expect(box()!.textContent).toContain("已經有「守夜人」了"));
  inBox("取代").click();
  await vi.waitFor(() => expect(box()).toBeUndefined());
  // 重置之後是另一個東西，不再沿用原來的名稱。
  button("重置").click();
  inBox("清除").click();
  button("存檔").click();
  expect(nameIn().value).toBe("測試iron_sword");
});

test("存檔時的版本不同：維持目前的版本並說明；打到一半的欄位不能存", async () => {
  const { answers } = saves({ name: "舊的", version: "1.0", form: "argument", value: { id: "stone" } });
  const { body, command } = mount(answers);
  await vi.waitFor(() => expect(command()).toContain("iron_sword"));
  button("開啟存檔").click();
  await vi.waitFor(() => expect(inBox("開啟").disabled).toBe(false));
  inBox("開啟").click();
  await vi.waitFor(() => expect(command()).toBe("參數"));
  expect(document.querySelector(".kit-toasts")!.textContent).toContain("存檔時的版本是 1.0，現在用 2.0 輸出");
  type(input(body, "數量"), "abc");
  button("存檔").click();
  expect(box()!.textContent).toContain("還不能存檔");
  expect(box()!.textContent).toContain("數量：這裡只能填數字");
});

test("清單：壞掉的看得到原因但不能開啟；改名撞名先問；刪除先確認，失敗時說明", async () => {
  const { files, broken, answers } = saves({ name: "甲" }, { name: "乙" });
  broken.push(shared.listed[1] as SavedRow);
  let fail = true;
  const { command } = mount({ ...answers, library_delete: (args: any) => { if (fail) throw { ...shared.failed, message: "沒有刪除，檔案還在（測試）。" }; return answers.library_delete(args); } });
  await vi.waitFor(() => expect(command()).toContain("iron_sword"));
  button("開啟存檔").click();
  await vi.waitFor(() => expect(rowsIn()).toHaveLength(3));
  const choose = (name: string) => [...box()!.querySelectorAll<HTMLElement>(".kit-scroll button")].find((b) => b.textContent!.startsWith(name))!.click();
  choose("壞掉");
  expect(rowsIn()[2]).toContain("檔案損壞");
  expect(["開啟", "改名", "刪除", "在資料夾顯示"].map((name) => inBox(name).disabled)).toEqual([true, true, false, false]);

  choose("乙");
  inBox("改名").click();
  expect(nameIn().value).toBe("乙");
  type(nameIn(), "甲");
  inBox("改名").click();
  await vi.waitFor(() => expect(box()!.textContent).toContain("已經有「甲」了"));
  inBox("取消").click();
  expect([...files.keys()]).toEqual(["甲", "乙"]);
  type(nameIn(), "丙");
  inBox("改名").click();
  await vi.waitFor(() => expect(rowsIn().some((row) => row!.startsWith("丙"))).toBe(true));
  expect([...files.keys()]).toEqual(["甲", "丙"]);

  choose("丙");
  inBox("刪除").click();
  expect(box()!.textContent).toContain("資源回收筒");
  inBox("取消").click();
  expect(files.size).toBe(2);
  inBox("刪除").click();
  inBox("刪除").click();
  await vi.waitFor(() => expect(box()!.textContent).toContain("檔案還在"));
  expect(files.size).toBe(2);
  inBox("關閉").click();
  fail = false;
  inBox("刪除").click();
  inBox("刪除").click();
  await vi.waitFor(() => expect(rowsIn()).toHaveLength(2));
  expect([...files.keys()]).toEqual(["甲"]);
});

test("還沒有存檔、讀不到資料夾時都說明", async () => {
  const { answers } = saves();
  let broken = false;
  const { command } = mount({ ...answers, library_list: () => { if (broken) throw { ...shared.failed, message: "讀不到存檔的資料夾（測試）。" }; return []; } });
  await vi.waitFor(() => expect(command()).toContain("iron_sword"));
  button("開啟存檔").click();
  await vi.waitFor(() => expect(box()!.textContent).toContain("還沒有存檔"));
  expect(inBox("開啟").disabled).toBe(true);
  inBox("取消").click();
  broken = true;
  button("開啟存檔").click();
  await vi.waitFor(() => expect(box()!.textContent).toContain("讀不到存檔的資料夾（測試）"));
  expect(document.querySelectorAll("dialog")).toHaveLength(1);
});
