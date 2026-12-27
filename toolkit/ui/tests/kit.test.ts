// 元件的行為：鍵盤操作、ARIA、回報的值。長相由 tests-pixel 檢查。
import { beforeAll, beforeEach, expect, test, vi } from "vitest";
import {
  type TableRow, button, checkbox, colorButton, colorPicker, dialog, draggable, dropTarget, dropdown, enchantRow, entry, field, filters, flyout, fresh, numberField,
  progress, scale, scaleChoice, scrollArea, searchField, setScale, sideMenu, slider, slot, slotGrid, steady, tabs, textArea, textField, toast, tooltipBox, translationTable, virtualList,
} from "../src/kit";

beforeAll(() => {
  // happy-dom 沒有排版，這幾個用不到畫面的函式補成空的。
  Element.prototype.scrollIntoView ??= () => {};
  Element.prototype.setPointerCapture ??= () => {};
});
beforeEach(() => document.body.replaceChildren());

const show = <E extends HTMLElement>(node: E): E => { document.body.append(node); return node; };
const press = (node: Element, key: string, more: KeyboardEventInit = {}) =>
  node.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...more }));
const type = (input: HTMLInputElement | HTMLTextAreaElement, value: string) => {
  input.value = value;
  input.dispatchEvent(new Event("input", { bubbles: true }));
};
const pointer = (target: EventTarget, name: string, x: number, y = 0) =>
  target.dispatchEvent(new PointerEvent(name, { clientX: x, clientY: y, button: 0, pointerId: 1, bubbles: true, cancelable: true }));
const focused = () => document.activeElement as HTMLElement;

test("頁籤第一次切到時才建立內容，左右鍵可以切換", () => {
  const mountA = vi.fn();
  const mountB = vi.fn();
  show(tabs([{ id: "a", title: "甲", mount: mountA }, { id: "b", title: "乙", mount: mountB }]));
  const [a, b] = document.querySelectorAll<HTMLButtonElement>("[role=tab]");
  const [panelA, panelB] = document.querySelectorAll<HTMLElement>("[role=tabpanel]");
  expect(mountA).toHaveBeenCalledOnce();
  expect(mountB).not.toHaveBeenCalled();

  press(a, "ArrowRight");
  expect(mountB).toHaveBeenCalledOnce();
  expect(focused()).toBe(b);
  expect([panelA.hidden, panelB.hidden]).toEqual([true, false]);
  expect([a.ariaSelected, b.ariaSelected, a.tabIndex, b.tabIndex]).toEqual(["false", "true", -1, 0]);

  press(b, "ArrowRight");
  expect([panelA.hidden, panelB.hidden]).toEqual([false, true]);
  expect(mountA).toHaveBeenCalledOnce();
});

test("頁籤可以顯示下載進度，做完恢復原來的標題", () => {
  const node = show(tabs([{ id: "a", title: "甲", mount() {} }, { id: "b", title: "乙", mount() {} }]));
  const tab = document.querySelector("#tab-b")!;
  node.setProgress("b", "正在下載", 43.9);
  expect(tab.textContent).toContain("正在下載 43%");
  node.setProgress("b", "正在下載", 60);
  expect(tab.querySelectorAll("progress")).toHaveLength(1);
  expect(tab.querySelector("progress")!.value).toBe(60);
  node.setProgress("b", null);
  expect([tab.textContent, tab.querySelector("progress")]).toEqual(["乙", null]);
});

test("按鈕與欄位標題", () => {
  const click = vi.fn();
  show(button("複製", click)).click();
  expect(click).toHaveBeenCalledOnce();
  show(button("複製", click, { disabled: true })).click();
  expect(click).toHaveBeenCalledOnce();

  const box = textField("", () => {});
  const label = show(field("名稱", box)).querySelector("label")!;
  expect(label.htmlFor).toBe(box.input.id);
});

test("文字欄回報內容，畫面上的字跟著更新；錯誤要讓螢幕閱讀器讀到", () => {
  const seen: string[] = [];
  const box = show(textField("王", (value) => seen.push(value), { label: "名稱", placeholder: "可留空" }));
  const drawn = () => box.querySelector(".kit-mirror")!.textContent;
  expect([box.input.ariaLabel, drawn()]).toEqual(["名稱", "王"]);
  type(box.input, "王者");
  expect([seen, drawn()]).toEqual([["王者"], "王者"]);
  type(box.input, "");
  expect(drawn()).toBe("可留空");

  box.setInvalid("太長");
  expect([box.input.getAttribute("aria-invalid"), box.input.getAttribute("aria-description")]).toEqual(["true", "太長"]);
  box.setInvalid(null);
  expect(box.input.getAttribute("aria-invalid")).toBe("false");

  // 很長的指令不逐字畫，否則會拖慢畫面。
  box.setValue("字".repeat(30_000));
  expect([drawn(), box.input.value.length]).toEqual(["", 30_000]);
  expect(seen).toEqual(["王者", ""]);
});

test("多行文字保留換行", () => {
  const seen = vi.fn();
  const box = show(textArea("一\n二", seen, { label: "敘述" }));
  expect(box.querySelector(".kit-mirror")!.textContent).toBe("一\n二");
  type(box.input, "一\n二\n三");
  expect(seen).toHaveBeenLastCalledWith("一\n二\n三");
});

test("清空數字欄代表照原版", () => {
  const seen: (number | undefined)[] = [];
  const { input } = show(numberField(5, (value) => seen.push(value), { min: 0, max: 255 }));
  expect([input.value, input.getAttribute("aria-valuemin"), input.getAttribute("aria-valuemax"), input.getAttribute("aria-valuenow")]).toEqual(["5", "0", "255", "5"]);
  type(input, "7");
  type(input, "");
  expect(seen).toEqual([7, undefined]);
});

test("數字欄：上下鍵與按鈕停在範圍內，打字可以超出，不是數字不回報", () => {
  const seen: (number | undefined)[] = [];
  const node = show(numberField(254, (value) => seen.push(value), { min: 0, max: 255, buttons: true, label: "等級" }));
  press(node.input, "ArrowUp");
  press(node.input, "ArrowUp");
  expect(node.input.value).toBe("255");
  const [less, more] = node.querySelectorAll("button");
  expect([less.ariaLabel, more.ariaLabel]).toEqual(["減少", "增加"]);
  less.click();
  expect(node.input.value).toBe("254");
  type(node.input, "300");
  expect(seen.at(-1)).toBe(300);
  const before = seen.length;
  type(node.input, "3x");
  expect(node.input.getAttribute("aria-invalid")).toBe("true");
  expect(seen).toHaveLength(before);

  // `Number()` 收得下、但寫進指令會出錯的，也當成不是數字。
  for (const bad of ["Infinity", "1e999", "0x10", "-", "."]) {
    type(node.input, bad);
    expect([node.input.getAttribute("aria-invalid"), seen.length], bad).toEqual(["true", before]);
  }
  // 由程式改值時清掉自己加的紅框，但不動呼叫的人設的。
  node.setNumber(7);
  expect([node.input.value, node.input.getAttribute("aria-invalid")]).toEqual(["7", "false"]);
  node.setInvalid("和其他設定衝突");
  node.setNumber(8);
  expect(node.input.getAttribute("aria-invalid")).toBe("true");
  for (const [typed, value] of [["-2.5", -2.5], [".5", 0.5], ["1e3", 1000]] as const) {
    type(node.input, typed);
    expect(seen.at(-1)).toBe(value);
  }

  const decimal = show(numberField(0.1, (value) => seen.push(value), { step: 0.2 }));
  press(decimal.input, "ArrowUp");
  expect(seen.at(-1)).toBe(0.3);
});

test("數字欄有「-」「+」時，標題連到輸入框，不是「-」", () => {
  const number = numberField(5, () => {}, { buttons: true });
  const label = show(field("記憶體", number)).querySelector("label")!;
  expect(document.getElementById(label.htmlFor)).toBe(number.input);
});

test("數字欄：上下鍵改的，離開或按 Enter 時和打字一樣送出 change", () => {
  const seen: string[] = [];
  const { input } = show(numberField(10, () => {}, { min: 1, max: 1000 }));
  input.addEventListener("change", () => seen.push(input.value));
  input.focus();
  press(input, "ArrowUp");
  press(input, "ArrowUp");
  expect(seen).toEqual([]);
  // 換到別的視窗時也有 blur，但是還在這一欄。
  input.dispatchEvent(new FocusEvent("blur"));
  expect(seen).toEqual([]);
  input.blur();
  expect(seen).toEqual(["12"]);
  input.focus();
  press(input, "ArrowDown");
  press(input, "Enter");
  input.blur();
  expect(seen).toEqual(["12", "11"]);
});

test("滑桿：直接打數字改值，可以超出範圍；清空照原版；Esc 放棄", () => {
  const seen: (number | undefined)[] = [];
  const node = show(slider("攻擊傷害", undefined, (value) => seen.push(value), { min: 0, max: 20, fallback: 6 }));
  const caption = () => node.querySelector(".t")!.textContent;
  expect([caption(), node.input.getAttribute("aria-valuetext")]).toEqual(["攻擊傷害：6（原版）", "6（原版）"]);

  press(node.input, "7");
  const box = () => node.querySelector<HTMLInputElement>("[role=spinbutton]")!;
  expect([focused(), box().value]).toEqual([box(), "7"]);
  type(box(), "75");
  press(box(), "Enter");
  expect([seen, caption(), focused()]).toEqual([[75], "攻擊傷害：75", node.input]);

  press(node.input, "Enter");
  type(box(), "8");
  press(box(), "Escape");
  expect([seen, caption()]).toEqual([[75], "攻擊傷害：75"]);

  // 不是數字時不存打到一半的「9」。
  press(node.input, "Enter");
  type(box(), "9");
  type(box(), "9x");
  press(box(), "Enter");
  expect([seen, caption()]).toEqual([[75], "攻擊傷害：75"]);

  press(node.input, "Enter");
  type(box(), "");
  box().blur();
  expect([seen, caption()]).toEqual([[75, undefined], "攻擊傷害：6（原版）"]);

  // 照原版時輸入框是空的，提示原版是多少。
  press(node.input, "Enter");
  expect([box().value, box().placeholder]).toEqual(["", "6（原版）"]);
  press(box(), "Escape");

  node.input.value = "9";
  node.input.dispatchEvent(new Event("input"));
  expect(seen.at(-1)).toBe(9);
  node.setNumber(3);
  expect([caption(), seen.at(-1)]).toEqual(["攻擊傷害：3", 9]);
});

test("滑桿：拖曳改值，點一下改成打字", () => {
  const seen: (number | undefined)[] = [];
  const node = show(slider("數量", 0, (value) => seen.push(value), { min: 0, max: 10 }));
  node.getBoundingClientRect = () => new DOMRect(0, 0, 100, 20);
  pointer(node, "pointerdown", 0);
  pointer(node, "pointermove", 50);
  pointer(node, "pointerup", 50);
  expect(seen).toEqual([5]);
  expect(node.querySelector("[role=spinbutton]")).toBeNull();
  pointer(node, "pointerdown", 50);
  pointer(node, "pointerup", 51);
  expect(focused()).toBe(node.querySelector("[role=spinbutton]"));
});

test("開關", () => {
  const seen = vi.fn();
  const node = show(checkbox("無法破壞", false, seen));
  node.input.click();
  expect(seen).toHaveBeenLastCalledWith(true);
  node.setChecked(false);
  expect([node.input.checked, seen.mock.calls.length]).toEqual([false, 1]);
});

test("下拉選單：方向鍵與打字移動，Enter 選取，Esc 取消", () => {
  const seen: string[] = [];
  const node = show(dropdown([
    { value: "26.4", label: "26.4" }, { value: "26.1", label: "26.1", note: "已驗證" }, { value: "1.21.8", label: "1.21.8" },
  ], "26.4", (value) => seen.push(value), "版本："));
  const active = () => document.getElementById(node.getAttribute("aria-activedescendant") ?? "")?.textContent;
  expect([node.textContent, node.getAttribute("role"), node.ariaExpanded]).toEqual(["版本：26.4", "combobox", "false"]);

  press(node, "ArrowDown");
  expect([node.ariaExpanded, active(), document.querySelectorAll("[role=option]").length]).toEqual(["true", "26.4", 3]);
  press(node, "ArrowDown");
  expect(active()).toBe("26.1已驗證");
  press(node, "Escape");
  expect([node.ariaExpanded, document.querySelector("[role=listbox]"), seen]).toEqual(["false", null, []]);

  press(node, "ArrowDown");
  press(node, "1");
  expect(active()).toBe("1.21.8");
  press(node, "Enter");
  expect([seen, node.textContent, node.ariaExpanded]).toEqual([["1.21.8"], "版本：1.21.8", "false"]);

  node.click();
  document.querySelectorAll<HTMLElement>("[role=option]")[1].click();
  expect(seen).toEqual(["1.21.8", "26.1"]);
  node.click();
  pointer(document.body, "pointerdown", 0);
  expect(document.querySelector("[role=listbox]")).toBeNull();
});

test("篩選鈕同時只有一個按下", () => {
  const seen = vi.fn();
  const node = show(filters("篩選", [{ value: "all", label: "全部", count: 3 }, { value: "bad", label: "不合格" }], "all", seen));
  const pressed = () => [...node.querySelectorAll("button")].map((b) => b.ariaPressed);
  expect(pressed()).toEqual(["true", "false"]);
  node.querySelectorAll("button")[1].click();
  expect([pressed(), seen.mock.lastCall]).toEqual([["false", "true"], ["bad"]]);
  node.setCount("bad", 5);
  expect(node.querySelectorAll("button")[1].textContent).toBe("不合格5");
});

test("附魔列與物品格", () => {
  const click = vi.fn();
  const row = show(enchantRow({ name: "鋒利", level: "V", warning: "和「不死剋星」互斥", onClick: click }));
  expect([row.ariaPressed, row.getAttribute("aria-description")]).toEqual(["true", "和「不死剋星」互斥"]);
  row.click();
  expect(click).toHaveBeenCalledOnce();

  const slots = ["劍", "弓", "斧"].map((label) => slot({ label, icon: document.createElement("b"), onClick: click }));
  show(slotGrid("物品", slots));
  expect(slots.map((s) => s.tabIndex)).toEqual([0, -1, -1]);
  slots[0].focus();
  press(slots[0], "ArrowRight");
  expect([focused(), slots.map((s) => s.tabIndex)]).toEqual([slots[1], [-1, 0, -1]]);
  press(slots[1], "End");
  expect(focused()).toBe(slots[2]);
  press(slots[2], "ArrowRight");
  expect(focused()).toBe(slots[2]);
});

test("說明框照樣式標記，可以整個更新", () => {
  const box = show(tooltipBox([[{ text: "劍", color: "gold", bold: true }], []]));
  const part = box.querySelector<HTMLElement>(".t")!;
  expect([part.classList.contains("kit-bold"), part.style.getPropertyValue("--c")]).toEqual([true, "#FFAA00"]);
  box.setLines([[{ text: "弓", color: "#00ff00" }]]);
  expect([box.textContent, box.querySelector<HTMLElement>(".t")!.style.getPropertyValue("--c")]).toEqual(["弓", "#00FF00"]);
});

test("選色器：方向鍵選遊戲顏色，也能打色碼", () => {
  const seen: (string | undefined)[] = [];
  const node = show(colorPicker("black", (color) => seen.push(color)));
  const radios = [...node.querySelectorAll<HTMLElement>("[role=radio]")];
  expect(radios).toHaveLength(16);
  radios[0].focus();
  press(radios[0], "ArrowDown");
  expect([seen, focused(), radios[8].ariaChecked]).toEqual([["dark_gray"], radios[8], "true"]);
  const code = node.querySelector("input")!;
  type(code, "#12ab");
  expect([code.getAttribute("aria-invalid"), seen.length]).toEqual(["true", 1]);
  type(code, "#12abcd");
  type(code, "#ffaa00");
  type(code, "");
  expect(seen).toEqual(["dark_gray", "#12ABCD", "gold", undefined]);
});

test("選色按鈕：打開後焦點在目前的顏色，Esc 關閉並回到按鈕", () => {
  const seen = vi.fn();
  const node = show(colorButton("名稱顏色", "red", seen));
  node.focus();
  node.click();
  expect(focused().ariaLabel).toBe("紅色");
  press(focused(), "ArrowRight");
  expect(seen).toHaveBeenLastCalledWith("light_purple");
  press(focused(), "Escape");
  expect([focused(), document.querySelector("[role=radiogroup]"), node.ariaExpanded]).toEqual([node, null, "false"]);
});

test("選色按鈕：焦點移到別的元件時關閉，而且不把焦點搶回來", () => {
  const node = show(colorButton("名稱顏色", "red", () => {}));
  const next = show(button("下一個", () => {}));
  node.click();
  node.focus();
  expect(document.querySelector("[role=radiogroup]")).not.toBeNull();
  next.focus();
  expect([document.querySelector("[role=radiogroup]"), node.ariaExpanded, focused()]).toEqual([null, "false", next]);
});

test("拖曳：放到目標才算，而且不會同時當成點選", () => {
  const click = vi.fn();
  const drop = vi.fn();
  const source = show(button("鋒利", click));
  draggable(source, "sharpness", () => document.createElement("b"));
  const target = show(dropTarget(document.createElement("b"), { hint: "放開以加上附魔", onDrop: drop, accepts: (payload) => payload !== "bad" }));
  document.elementFromPoint = (x) => (x > 100 ? target : document.body);

  pointer(source, "pointerdown", 0);
  pointer(window, "pointermove", 150);
  expect(target.classList.contains("kit-over")).toBe(true);
  pointer(window, "pointerup", 150);
  source.click();
  expect([drop.mock.calls, click.mock.calls.length, document.querySelector(".kit-ghost")]).toEqual([[["sharpness"]], 0, null]);

  pointer(source, "pointerdown", 0);
  pointer(window, "pointermove", 50);
  pointer(window, "pointerup", 50);
  expect(drop).toHaveBeenCalledOnce();
});

test("拖曳沒有移動就是點選", () => {
  const click = vi.fn();
  const source = show(button("鋒利", click));
  draggable(source, "x", () => document.createElement("b"));
  pointer(source, "pointerdown", 0);
  pointer(window, "pointermove", 2);
  pointer(window, "pointerup", 2);
  source.click();
  expect(click).toHaveBeenCalledOnce();
});

test("彈窗有名稱，關閉後移除並通知", () => {
  const closed = vi.fn();
  const box = dialog({ title: "附魔等級", body: ["說明"], actions: [button("取消", () => box.close())], onClose: closed });
  expect([box.open, document.getElementById(box.getAttribute("aria-labelledby")!)?.textContent]).toEqual([true, "附魔等級"]);
  box.querySelector("button")!.click();
  expect([closed.mock.calls.length, document.querySelector("dialog")]).toEqual([1, null]);
});

/** 像真的滑鼠在 (`x`, 0) 按一下；按鈕停用時收不到 `click`。 */
const tap = (node: HTMLButtonElement, x = 0) => {
  pointer(node, "pointerdown", x);
  if (!node.disabled) node.dispatchEvent(new MouseEvent("click", { detail: 1, bubbles: true, cancelable: true }));
};
const wait = (ms: number) => new Promise((done) => setTimeout(done, ms));

test("連按：彈窗剛打開時不收滑鼠，停手之後才收；鍵盤照常", async () => {
  const yes = vi.fn();
  const open = () => { const box = dialog({ title: "刪除？", body: [], actions: [button("刪除", yes)] }); return box.querySelector("button")!; };
  const from = show(button("刪除", () => {}));
  tap(from);
  const first = open();
  tap(first);
  await wait(300);
  tap(first);
  await wait(300);
  // 離打開已經超過半秒，但是一直沒有停手。
  tap(first);
  expect(yes).not.toHaveBeenCalled();
  await wait(550);
  tap(first);
  expect(yes).toHaveBeenCalledTimes(1);
  // 按 Enter 或由程式按的，`detail` 是 0。
  open().click();
  expect(yes).toHaveBeenCalledTimes(2);
  // 已經移到別的位置才按，不用等。
  tap(open(), 100);
  expect(yes).toHaveBeenCalledTimes(3);
});

test("連按：同一個位置換上來的按鈕不算，別的位置和沒有換過的照常", async () => {
  const [first, second, other] = [vi.fn(), vi.fn(), vi.fn()];
  const area = show(document.createElement("div"));
  steady(area);
  area.append(button("第一列", first));
  tap(area.querySelector("button")!, 200);
  tap(area.querySelector("button")!, 200);
  expect(first).toHaveBeenCalledTimes(2);
  area.replaceChildren(button("第二列", second), button("別的", other));
  const [next, far] = area.querySelectorAll("button");
  tap(next, 200);
  expect(second).not.toHaveBeenCalled();
  tap(far, 300);
  expect(other).toHaveBeenCalledTimes(1);
  tap(next, 200);
  expect(second).toHaveBeenCalledTimes(1);
  // 沒有換掉，但是意思變了。
  fresh(next);
  tap(next, 200);
  expect(second).toHaveBeenCalledTimes(1);
});

test("彈窗裡有欄位時，打開就能直接打字", () => {
  const level = numberField(5, () => {}, { label: "等級", buttons: true });
  dialog({ title: "附魔等級", body: [level], actions: [button("套用", () => {})] });
  expect(focused()).toBe(level.input);
});

test("彈窗沒有欄位時，焦點在第一顆按鈕，不在可以捲動的內容上", () => {
  dialog({ title: "檢查結果", wide: true, body: [scrollArea("結果", "很長的內容")], actions: [button("關閉", () => {})] });
  expect(focused().textContent).toBe("關閉");
});

test("清單項目：名稱、狀態和說明都讀得到，按下時通知", () => {
  const click = vi.fn();
  const node = show(entry("海風小鎮", "使用中", "已翻好 2／8", click));
  for (const part of ["海風小鎮", "使用中", "已翻好 2／8"]) expect(node.textContent).toContain(part);
  node.click();
  expect(click).toHaveBeenCalledOnce();
});

test("通知由螢幕閱讀器讀出，時間到自動消失", () => {
  vi.useFakeTimers();
  toast("交回 40 筆", "2 筆要修改");
  const region = document.querySelector(".kit-toasts")!;
  expect([region.role, region.textContent]).toEqual(["status", "交回 40 筆2 筆要修改"]);
  vi.advanceTimersByTime(5000);
  expect(region.childElementCount).toBe(0);
  vi.useRealTimers();
});

test("相同的通知只留一則，最多三則", () => {
  vi.useFakeTimers();
  const shown = () => [...document.querySelectorAll(".kit-toast")].map((node) => node.textContent);
  for (const title of ["甲", "甲", "乙", "甲"]) toast(title);
  expect(shown()).toEqual(["乙", "甲"]);
  toast("丙");
  toast("丁");
  expect(shown()).toEqual(["甲", "丙", "丁"]);
  vi.advanceTimersByTime(5000);
  expect(shown()).toEqual([]);
  vi.useRealTimers();
});

test("進度條有名稱與數值", () => {
  const bar = show(progress("翻譯進度", 40));
  expect([bar.ariaLabel, bar.value, bar.max]).toEqual(["翻譯進度", 40, 100]);
});

test("長清單只建立看得到的列", () => {
  const render = vi.fn((index: number) => { const row = document.createElement("div"); row.textContent = String(index); return row; });
  const list = show(virtualList({ label: "清單", count: 5000, estimate: 20, render }));
  list.refresh();
  expect(list.children.length).toBeLessThan(100);
  expect(list.textContent!.startsWith("0")).toBe(true);
  list.refresh(0);
  expect(list.textContent).toBe("");
});

// ---------- 譯文表格 ----------

const data = (count: number): TableRow[] => Array.from({ length: count }, (_, i) => ({ id: `r${i}`, where: "告示牌", text: `Text ${i}`, translation: `譯文 ${i}` }));

function table(rows: TableRow[]) {
  const source = { rows };
  const edits: [string, string][] = [];
  const node = show(translationTable({
    label: "譯文", count: rows.length, row: (i) => source.rows[i],
    onEdit: (id, value) => { edits.push([id, value]); const row = source.rows.find((r) => r.id === id); if (row) row.translation = value; },
  }));
  const grid = node.querySelector<HTMLElement>("[role=grid]")!;
  return { node, grid, edits, source, editor: () => node.querySelector("textarea") };
}

test("譯文表格：鍵盤選列、編輯、儲存後到下一列", () => {
  const { node, grid, edits, editor } = table(data(3));
  grid.focus();
  press(grid, "ArrowDown");
  expect([node.selected, grid.getAttribute("aria-activedescendant")]).toEqual([1, "kit-row-1"]);
  press(grid, "Enter");
  expect([focused(), editor()!.value]).toEqual([editor(), "譯文 1"]);
  type(editor()!, "改好了");
  press(editor()!, "Enter", { shiftKey: true });
  expect(edits).toEqual([]);
  press(editor()!, "Enter");
  expect([edits, node.selected, editor(), focused()]).toEqual([[["r1", "改好了"]], 2, null, grid]);
  expect(grid.textContent).toContain("改好了");

  press(grid, "F2");
  type(editor()!, "不要這個");
  press(editor()!, "Escape");
  expect([edits.length, editor()]).toEqual([1, null]);
  press(grid, "Home");
  expect(node.selected).toBe(0);
});

test("譯文表格：輸入法選字時的 Enter 不會送出", () => {
  const { grid, edits, editor } = table(data(2));
  press(grid, "Enter");
  type(editor()!, "選字中");
  press(editor()!, "Enter", { isComposing: true });
  expect([edits, editor()?.value]).toEqual([[], "選字中"]);
  editor()!.blur();
  expect(edits).toEqual([["r0", "選字中"]]);
});

test("譯文表格：重新整理時，正在打的字跟著原來那一筆", () => {
  const { node, edits, source, editor } = table(data(3));
  node.select(2);
  node.edit();
  type(editor()!, "打到一半");
  source.rows = source.rows.slice(1);
  node.refresh(2);
  expect([node.selected, editor()?.value, edits]).toEqual([1, "打到一半", []]);
  // 那一筆不見了：先存起來，不能丟掉使用者打的字。
  source.rows = source.rows.slice(0, 1);
  node.refresh(1);
  expect([edits, editor()]).toEqual([[["r2", "打到一半"]], null]);
});

test("譯文表格：編輯框開著但沒打字，重新整理後顯示新的譯文，不會蓋掉它", () => {
  const { node, edits, source, editor } = table(data(4));
  node.select(2);
  node.edit();
  source.rows[2].translation = "Agent 的新譯文";
  node.refresh(4);
  expect([editor()!.value, focused()]).toEqual(["Agent 的新譯文", editor()]);
  editor()!.blur();
  expect([edits, node.querySelector("#kit-row-2")!.textContent!.includes("Agent 的新譯文")]).toEqual([[], true]);

  // 還沒重新整理就移開焦點，也一樣。
  node.edit();
  source.rows[2].translation = "Agent 又改了一次";
  editor()!.blur();
  expect(edits).toEqual([]);

  // 打開空白的一筆，Agent 翻好後它離開「待翻」清單。
  source.rows[3].translation = "";
  node.refresh();
  node.select(3);
  node.edit();
  expect(editor()!.value).toBe("");
  source.rows = source.rows.slice(0, 3);
  node.refresh(3);
  expect([edits, editor(), node.selected]).toEqual([[], null, 2]);
});

test("譯文表格：改過的字連同開始編輯時的版本一起交出去", () => {
  const rows = data(2).map((row) => ({ ...row, version: 3 }));
  const edits: unknown[] = [];
  const node = show(translationTable({ label: "譯文", count: 2, row: (i) => rows[i], onEdit: (...edit) => edits.push(edit) }));
  const editor = () => node.querySelector("textarea")!;
  node.edit();
  type(editor(), "我的譯文");
  Object.assign(rows[0], { translation: "Agent 的譯文", version: 4, note: { kind: "warning", text: "請確認" } });
  node.refresh();
  expect([editor().value, node.querySelector("#kit-row-0")!.textContent!.includes("請確認")]).toEqual(["我的譯文", true]);
  editor().blur();
  expect(edits).toEqual([["r0", "我的譯文", 3]]);

  // 沒改過就換成新的譯文，之後再改要用新的版本。
  node.edit();
  Object.assign(rows[0], { translation: "再一次", version: 5 });
  node.refresh();
  type(editor(), "再一次，改");
  editor().blur();
  expect(edits.at(-1)).toEqual(["r0", "再一次，改", 5]);

  // 改了又改回來，或剛好和新的譯文一樣，都不算修改。
  node.edit();
  type(editor(), "x");
  type(editor(), "再一次");
  editor().blur();
  node.edit();
  type(editor(), "相同");
  rows[0].translation = "相同";
  node.refresh();
  editor().blur();
  expect(edits).toHaveLength(2);
});

test("譯文表格：重新整理時沿用同一個輸入框，前後的列照順序重畫", () => {
  const { node, source, editor } = table(data(6));
  node.select(3);
  node.edit();
  const input = editor();
  type(input!, "打到一半");
  source.rows = [{ id: "new", where: "書本", text: "New", translation: "新的" }, ...source.rows.slice(2)];
  node.refresh(5);
  expect([editor(), focused(), node.selected]).toEqual([input, input, 2]);
  const rows = [...node.querySelectorAll("[role=grid] [role=row]")];
  expect(rows.map((row) => row.id)).toEqual([0, 1, 2, 3, 4].map((i) => `kit-row-${i}`));
  expect(rows.map((row) => row.children[1].textContent)).toEqual(["New", "Text 2", "Text 3", "Text 4", "Text 5"]);
  expect(rows.map((row) => row.getAttribute("aria-selected"))).toEqual(["false", "false", "true", "false", "false"]);
  // 存檔後到下一筆，用的是新的位置。
  press(input!, "Enter");
  expect(node.selected).toBe(3);
});

test("譯文表格：選字時那一筆不見了，等選完字再存", () => {
  const { node, edits, source, editor } = table(data(3));
  node.select(2);
  node.edit();
  const input = editor()!;
  input.dispatchEvent(new CompositionEvent("compositionstart"));
  type(input, "譯文 2ㄍㄞ");
  source.rows = source.rows.slice(0, 2);
  node.refresh(2);
  expect([edits, editor()]).toEqual([[], input]);
  type(input, "譯文 2改");
  input.dispatchEvent(new CompositionEvent("compositionend"));
  expect([edits, editor(), node.selected]).toEqual([[["r2", "譯文 2改"]], null, 1]);
});

test("譯文表格：點譯文開始編輯，點其他欄只選取", () => {
  const { node, editor } = table(data(3));
  const [, source, translation] = node.querySelector("#kit-row-1")!.children;
  pointer(source, "pointerdown", 0);
  (source as HTMLElement).click();
  expect([node.selected, editor()]).toEqual([1, null]);
  pointer(translation.firstElementChild!, "pointerdown", 0);
  (translation.firstElementChild as HTMLElement).click();
  expect(editor()?.value).toBe("譯文 1");
});

test("譯文表格：沒有資料時說明，內容不當成 HTML", () => {
  const { node, source } = table([]);
  expect([node.selected, node.querySelector<HTMLElement>(".kit-empty")!.hidden]).toEqual([-1, false]);
  source.rows = [{ id: "x", where: "書本", text: "<b>a</b>", translation: "<img src=x>" }];
  node.refresh(1);
  expect([node.querySelector("img"), node.selected, node.textContent!.includes("<img src=x>")]).toEqual([null, 0, true]);
});

/** 每次查詢都由測試決定什麼時候回答。 */
function searching() {
  const asked: { query: string; answer: (...labels: string[]) => Promise<void> }[] = [];
  const picked = vi.fn();
  const control = show(searchField("目前的", {
    label: "物品", onPick: picked,
    search: (query) => new Promise((done) => {
      asked.push({ query, answer: async (...labels) => {
        done({ hits: labels.map((label) => ({ value: `id-${label}`, label })), message: labels.length === 0 ? "沒有找到" : undefined });
        await vi.waitFor(() => {});
      } });
    }),
  }));
  const rows = () => [...document.querySelectorAll("[role=option]")].map((row) => row.textContent);
  return { ...control, input: control.input, setValue: control.setValue, asked, picked, rows };
}

test("搜尋欄：上下鍵移動，Enter 選取，選完顯示選到的字", async () => {
  const { input, asked, picked, rows } = searching();
  input.focus();
  type(input, "劍");
  expect(asked[0].query).toBe("劍");
  await asked[0].answer("鐵劍", "木劍");
  expect([rows(), input.ariaExpanded]).toEqual([["鐵劍", "木劍"], "true"]);
  press(input, "ArrowDown");
  press(input, "ArrowDown");
  const chosen = document.querySelector("[role=option].kit-on")!;
  expect([chosen.textContent, input.getAttribute("aria-activedescendant")]).toEqual(["木劍", chosen.id]);
  press(input, "Enter");
  expect(picked.mock.calls).toEqual([["id-木劍"]]);
  expect([input.value, rows(), input.ariaExpanded]).toEqual(["木劍", [], "false"]);
});

test("搜尋欄：只顯示最後一次查詢，注音還沒選字時不查", async () => {
  const { input, asked, rows } = searching();
  input.focus();
  type(input, "鐵");
  type(input, "鐵劍");
  await asked[1].answer("鐵劍");
  await asked[0].answer("鐵錠", "鐵鎬");
  expect(rows()).toEqual(["鐵劍"]);

  input.dispatchEvent(new CompositionEvent("compositionstart"));
  type(input, "ㄇㄨ");
  expect(asked).toHaveLength(2);
  input.value = "木";
  input.dispatchEvent(new CompositionEvent("compositionend"));
  expect(asked.at(-1)!.query).toBe("木");
});

test("搜尋欄：結果還沒回來就按 Enter，回來後選第一個", async () => {
  const { input, asked, picked } = searching();
  input.focus();
  type(input, "劍");
  press(input, "Enter");
  expect(picked).not.toHaveBeenCalled();
  await asked[0].answer("鐵劍", "木劍");
  expect(picked.mock.calls).toEqual([["id-鐵劍"]]);
});

test("搜尋欄：找不到時說明，Esc 恢復原來的字而且不關閉外面的彈窗", async () => {
  const { input, asked, picked } = searching();
  const outside = vi.fn();
  document.body.addEventListener("keydown", outside);
  input.focus();
  type(input, "沒有的");
  await asked[0].answer();
  expect(document.querySelector(".kit-results-note")!.textContent).toBe("沒有找到");
  press(input, "Escape");
  document.body.removeEventListener("keydown", outside);
  expect([input.value, document.querySelector(".kit-results"), outside.mock.calls.length, picked.mock.calls.length]).toEqual(["目前的", null, 0, 0]);
});

test("搜尋欄：正在打字時，外面換了名稱不會蓋掉", async () => {
  const { input, setValue } = searching();
  input.focus();
  type(input, "打到一半");
  setValue("新的");
  expect(input.value).toBe("打到一半");
  type(input, "");
  expect(input.value).toBe("");
  input.blur();
  expect(input.value).toBe("新的");
});

test.each([
  ["1920×1080、100%，視窗最大化", 1920, 1000, 1, 2],
  ["剛好排得下 4 倍", 1920, 1080, 1, 4],
  ["2560×1600、150%，預設的視窗", 1280, 800, 1.5, 4],
  ["寬度不夠", 1279, 900, 1.5, 2],
  ["縮放 175% 時邏輯像素有捨去", 1097, 618, 1.75, 4],
  ["最小的視窗", 960, 540, 1, 2],
])("自動的介面大小：%s", (_name, width, height, ratio, expected) => {
  vi.stubGlobal("innerWidth", width);
  vi.stubGlobal("innerHeight", height);
  vi.stubGlobal("devicePixelRatio", ratio);
  try {
    setScale(null);
    expect([scaleChoice(), scale()]).toEqual([null, expected]);
    expect(document.documentElement.style.getPropertyValue("--g")).toBe(`${expected / ratio}px`);
    // 自己選過的不受視窗影響。
    for (const chosen of [2, 4] as const) {
      setScale(chosen);
      expect([scaleChoice(), scale()]).toEqual([chosen, chosen]);
    }
  } finally {
    vi.unstubAllGlobals();
    setScale(null);
  }
});

test("彈出選單跟著畫面一起被拿掉之後，不會再攔住 Esc", () => {
  const node = show(dropdown([{ value: "a", label: "甲" }, { value: "b", label: "乙" }], "a", () => {}));
  node.click();
  document.body.replaceChildren();
  const seen = vi.fn();
  document.body.addEventListener("keydown", seen, { once: true });
  press(document.body, "Escape");
  expect(seen).toHaveBeenCalledTimes(1);
});

/** 滑鼠、觸控或筆進出 `node`。 */
const point = (node: Element, kind: "pointerenter" | "pointerleave", pointerType = "mouse", buttons = 0) =>
  node.dispatchEvent(new PointerEvent(kind, { pointerType, buttons }));

test("箭頭選單：放上去 0.2 秒才打開，離開 0.2 秒才關閉；滑過去、碰一下就走都不算", () => {
  vi.useFakeTimers();
  try {
    const picked = vi.fn();
    const node = show(flyout("功能", button("匯入指令", picked)));
    const [arrow, content] = node.children as unknown as [HTMLButtonElement, HTMLElement];
    const open = () => [!content.hidden, arrow.ariaExpanded];
    expect(open()).toEqual([false, "false"]);
    point(node, "pointerenter");
    vi.advanceTimersByTime(190);
    expect(open()).toEqual([false, "false"]);
    vi.advanceTimersByTime(20);
    expect(open()).toEqual([true, "true"]);
    // 滑出去一下又回來，不會關閉。
    point(node, "pointerleave");
    vi.advanceTimersByTime(150);
    point(node, "pointerenter");
    vi.advanceTimersByTime(1000);
    expect(open()).toEqual([true, "true"]);
    // 滑鼠已經放在上面時再按一下，不會收起來。
    arrow.dispatchEvent(new PointerEvent("click", { bubbles: true, pointerType: "mouse" }));
    expect(open()).toEqual([true, "true"]);
    point(node, "pointerleave");
    vi.advanceTimersByTime(210);
    expect(open()).toEqual([false, "false"]);
    // 只是路過，或按著滑鼠拖東西經過。
    point(node, "pointerenter");
    vi.advanceTimersByTime(100);
    point(node, "pointerleave");
    point(node, "pointerenter", "mouse", 1);
    vi.advanceTimersByTime(1000);
    expect(open()).toEqual([false, "false"]);
    // 按了裡面的按鈕就關閉。
    arrow.click();
    node.querySelector<HTMLButtonElement>(".kit-flyout-content button")!.click();
    expect([picked.mock.calls.length, ...open()]).toEqual([1, false, "false"]);
  } finally {
    vi.useRealTimers();
  }
});

test("箭頭選單：觸控按一下打開、再按一下或按別的地方關閉；Esc 一次關一層，焦點回到按鈕", () => {
  const side = sideMenu([{ label: "26", options: [{ value: "26.1", label: "26.1" }] }], "26.1", () => {}, "指令版本：");
  const node = show(flyout("功能", side));
  const other = show(button("別的", () => {}));
  const [arrow, content] = node.children as unknown as [HTMLButtonElement, HTMLElement];
  const [trigger, box] = side.children as unknown as [HTMLButtonElement, HTMLElement];
  const tap = (target: Element) => {
    target.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, pointerType: "touch" }));
    target.dispatchEvent(new PointerEvent("click", { bubbles: true, pointerType: "touch" }));
  };
  const open = () => [!content.hidden, !box.hidden];
  tap(arrow);
  expect(open()).toEqual([true, false]);
  tap(arrow);
  expect(open()).toEqual([false, false]);
  tap(arrow);
  tap(trigger);
  expect(open()).toEqual([true, true]);
  tap(other);
  expect(open()).toEqual([false, false]);
  arrow.click();
  trigger.focus();
  press(trigger, "ArrowRight");
  expect(open()).toEqual([true, true]);
  press(trigger, "Escape");
  expect([...open(), document.activeElement === trigger]).toEqual([true, false, true]);
  press(trigger, "Escape");
  expect([...open(), document.activeElement === arrow]).toEqual([false, false, true]);
  // 用 Tab 離開也會關閉。
  arrow.click();
  trigger.focus();
  other.focus();
  expect(open()).toEqual([false, false]);
});

test("往右打開的選單：每排 5 個，每組從新的一排開始；方向鍵左右換排，選好才回報", () => {
  const range = (name: string, count: number) => ({ label: name, options: Array.from({ length: count }, (_, i) => ({ value: `${name}.${i}`, label: `${name}.${i}` })) });
  const picked = vi.fn();
  const node = show(sideMenu([range("26", 7), range("1.21", 12), range("1.20", 2)], "26.0", picked, "版本："));
  const trigger = node.querySelector("button")!;
  const columns = [...node.querySelectorAll(".kit-column")].map((c) => [...c.children].map((o) => o.textContent));
  expect(columns.map((c) => c.length)).toEqual([5, 2, 5, 5, 2, 2]);
  expect([columns[1], columns[2][0], columns[5]]).toEqual([["26.5", "26.6"], "1.21.0", ["1.20.0", "1.20.1"]]);
  const on = () => node.querySelector(".kit-on")!.textContent;
  expect(trigger.textContent).toBe("版本：26.0");
  press(trigger, "ArrowDown");
  expect(on()).toBe("26.0");
  for (const [key, wanted] of [["ArrowDown", "26.1"], ["ArrowDown", "26.2"], ["ArrowRight", "26.6"], ["ArrowRight", "1.21.1"], ["ArrowLeft", "26.6"], ["End", "1.20.1"], ["ArrowRight", "1.20.1"], ["Home", "26.0"], ["ArrowUp", "26.0"], ["End", "1.20.1"]]) {
    press(trigger, key);
    expect([key, on()]).toEqual([key, wanted]);
  }
  expect(picked).not.toHaveBeenCalled();
  press(trigger, "Enter");
  expect(picked.mock.calls).toEqual([["1.20.1"]]);
  expect([trigger.textContent, trigger.ariaExpanded]).toEqual(["版本：1.20.1", "false"]);
  // 選同一個不算改變。
  trigger.click();
  press(trigger, "Enter");
  expect(picked).toHaveBeenCalledTimes(1);
});

test("選色器下面可以加上其他選項", () => {
  const node = show(colorButton("顏色", undefined, () => {}, () => [checkbox("粗體", false, () => {})]));
  node.click();
  expect(document.querySelector("[role=dialog] input[type=checkbox]")).not.toBeNull();
});

test("按兩下只做一次：動作做完之前不理會，做完就能再按；失敗了也一樣", async () => {
  let done!: () => void;
  let fail!: (reason: Error) => void;
  const slow = vi.fn(() => new Promise<void>((resolve, reject) => { done = resolve; fail = reject; }).catch(() => {}));
  const quick = vi.fn();
  const [a, b, c] = [button("還原", slow), button("加一", quick), entry("地圖", "", "", slow)];
  for (let i = 0; i < 3; i++) { a.click(); b.click(); }
  expect([slow.mock.calls.length, quick.mock.calls.length]).toEqual([1, 3]);
  done();
  await vi.waitFor(() => { a.click(); expect(slow).toHaveBeenCalledTimes(2); });
  fail(new Error("失敗"));
  await vi.waitFor(() => { a.click(); expect(slow).toHaveBeenCalledTimes(3); });
  c.click();
  c.click();
  expect(slow).toHaveBeenCalledTimes(4);
});
