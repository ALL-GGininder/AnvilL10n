// 滑鼠放上去就打開的選單：平常只有一顆箭頭的 `flyout`，和往右打開的分欄選單 `sideMenu`。
import { el, newId, setText, text } from "./base";
import type { Option } from "./controls";

/** 放上去多久才打開、離開多久才關閉（毫秒）。離開也等一下，不小心滑出去才不會馬上收起來。 */
const PATIENCE = 200;

/**
 * 用 `trigger` 打開和關閉 `content`；兩個都在 `node` 裡，滑鼠從一個移到另一個時不會關閉。
 * 觸控和鍵盤沒有「放上去」：按一下打開，再按一次、按別的地方或按 Esc 關閉。
 */
function reveal(node: HTMLElement, trigger: HTMLElement, content: HTMLElement, onOpen: () => void = () => {}) {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const outside = (event: Event) => { if (!node.contains(event.target as Node)) set(false); };
  const set = (open: boolean) => {
    clearTimeout(timer);
    if (content.hidden === !open) return;
    // 焦點還在裡面就關閉的話，要回到按鈕上，否則鍵盤不能接著操作。
    if (!open && content.contains(document.activeElement)) trigger.focus();
    content.hidden = !open;
    trigger.ariaExpanded = String(open);
    if (open) {
      document.addEventListener("pointerdown", outside, true);
      onOpen();
    } else document.removeEventListener("pointerdown", outside, true);
  };
  const soon = (open: boolean) => (event: PointerEvent) => {
    // 按著滑鼠拖東西經過時不打開。
    if (event.pointerType === "touch" || (open && event.buttons !== 0)) return;
    clearTimeout(timer);
    timer = setTimeout(() => set(open), PATIENCE);
  };
  node.addEventListener("pointerenter", soon(true));
  node.addEventListener("pointerleave", soon(false));
  // 滑鼠放上去時已經打開了，再按一下不要收起來。
  trigger.addEventListener("click", (event) => set((event as PointerEvent).pointerType === "mouse" || content.hidden !== false));
  node.addEventListener("focusout", ({ relatedTarget }) => { if (relatedTarget && !node.contains(relatedTarget as Node)) set(false); });
  node.addEventListener("keydown", (event) => {
    if (event.key !== "Escape" || content.hidden) return;
    // 一次只關一層，外面的選單和彈窗不跟著關。
    event.preventDefault();
    event.stopPropagation();
    set(false);
  });
  return set;
}

/** 裡面的選單選好了，外層的 `flyout` 也要關閉。 */
const PICKED = "kit-picked";

export interface FlyoutControl extends HTMLDivElement {
  /** 給螢幕閱讀器的名稱。收起來時看不到內容，所以可以帶上目前的狀態。 */
  setLabel(label: string): void;
}

/** 平常只有一顆箭頭；滑鼠放上去，右邊就打開一直排的按鈕，離開箭頭和內容後關閉。選好或按了裡面的按鈕也會關閉。 */
export function flyout(label: string, ...items: HTMLElement[]): FlyoutControl {
  const content = el("div", { className: "kit-flyout-content", id: newId("flyout"), hidden: true }, ...items);
  const arrow = el("button", { type: "button", className: "kit-button kit-square kit-flyout-arrow skin", ariaExpanded: "false", ariaLabel: label }, el("b", { ariaHidden: "true" }));
  arrow.setAttribute("aria-controls", content.id);
  const node = el("div", { className: "kit-flyout" }, arrow, content);
  const set = reveal(node, arrow, content);
  // 要比按鈕自己的動作早：先把焦點還給箭頭，按鈕打開的彈窗關閉之後，焦點才有地方回去。
  content.addEventListener("click", (event) => {
    // 往右打開的選單自己會說什麼時候選好了。
    const target = event.target as Element;
    if (target.closest("button") && !target.closest(".kit-side")) set(false);
  }, true);
  content.addEventListener(PICKED, () => set(false));
  return Object.assign(node, { setLabel(next: string) { arrow.ariaLabel = next; } });
}

export interface OptionGroup<T extends string> { label: string; options: Option<T>[] }

export interface SideMenuControl<T extends string> extends HTMLDivElement { setValue(value: T): void }

/** 每一排由上往下最多幾個。 */
const ROWS = 5;
/** 滾輪一次不到這麼多（觸控板）就先累積。 */
const NOTCH = 40;

/**
 * 分組的選單，在按鈕右邊打開，和按鈕一樣寬。每組由上往下排，滿了往右換一排；滾輪往下是往右捲，一次一排。
 * 方向鍵移動，Enter 選取。`note` 寫在最下面；選項的 `note` 直接接在後面，只放得下一兩個字。
 */
export function sideMenu<T extends string>(groups: OptionGroup<T>[], value: T, onChange: (value: T) => void, prefix: string, note = ""): SideMenuControl<T> {
  const list = groups.flatMap((group) => group.options);
  const rows = list.map((option) => el("div", { className: "kit-option", role: "option", id: newId("option") }, text(option.label + (option.note ?? ""))));
  const columns: HTMLElement[] = [];
  let next = 0;
  const parts = groups.map((group) => {
    const mine = rows.slice(next, next += group.options.length);
    const own: HTMLElement[] = [];
    for (let from = 0; from < mine.length; from += ROWS) own.push(el("div", { className: "kit-column" }, ...mine.slice(from, from + ROWS)));
    columns.push(...own);
    return el("div", { className: "kit-option-group", role: "group", ariaLabel: group.label },
      el("div", { className: "kit-group-title", ariaHidden: "true" }, text(group.label, "warning")), el("div", { className: "kit-group-columns" }, ...own));
  });
  const view = el("div", { className: "kit-side-view", role: "listbox", id: newId("menu"), ariaLabel: prefix }, ...parts);
  const box = el("div", { className: "kit-menu kit-side-box skin", hidden: true }, view, ...(note ? [el("div", { className: "kit-side-note" }, text(note, "muted"))] : []));
  const caption = text("");
  const trigger = el("button", { type: "button", className: "kit-button skin", role: "combobox", ariaHasPopup: "listbox", ariaExpanded: "false" },
    caption, el("span", { className: "kit-side-arrow", ariaHidden: "true" }));
  trigger.setAttribute("aria-controls", view.id);
  const node = el("div", { className: "kit-side" }, trigger, box);

  let current = value;
  let at = 0;
  const index = () => Math.max(0, list.findIndex((option) => option.value === current));
  const draw = () => setText(caption, prefix + (list[index()]?.label ?? ""));

  /** 最左邊是第幾排。平順捲動的途中就是要去的那一排。 */
  let first = 0;
  const left = (column: number) => columns[column].offsetLeft - columns[0].offsetLeft;
  const shown = () => Math.max(1, Math.round(view.clientWidth / (columns[0].offsetWidth || 1)));
  const go = (column: number, behavior: ScrollBehavior = matchMedia("(prefers-reduced-motion: reduce)").matches ? "instant" : "smooth") => {
    first = Math.max(0, Math.min(columns.length - shown(), column));
    view.scrollTo({ left: left(first), behavior });
  };
  const columnOf = (row: number) => columns.findIndex((column) => column.contains(rows[row]));
  const mark = (row: number) => {
    at = row;
    rows.forEach((option, i) => {
      option.classList.toggle("kit-on", i === row);
      option.ariaSelected = String(list[i].value === current);
    });
    trigger.setAttribute("aria-activedescendant", rows[row].id);
  };
  /** 用鍵盤移動時，沒看到的那一排要捲進來。 */
  const move = (row: number, behavior?: ScrollBehavior) => {
    mark(row);
    const column = columnOf(row);
    if (column < first) go(column, behavior);
    else if (column >= first + shown()) go(column - shown() + 1, behavior);
  };
  const set = reveal(node, trigger, box, () => {
    // 隱藏時捲動的位置會歸零。
    first = 0;
    move(index(), "instant");
  });
  const pick = (row: number) => {
    const { value: chosen } = list[row];
    set(false);
    node.dispatchEvent(new Event(PICKED, { bubbles: true }));
    if (chosen === current) return;
    current = chosen;
    draw();
    onChange(chosen);
  };

  rows.forEach((row, i) => {
    row.addEventListener("pointermove", () => { if (at !== i) mark(i); });
    row.addEventListener("click", () => pick(i));
  });
  // 焦點留在按鈕上，否則按下選項時會先失去焦點。
  box.addEventListener("pointerdown", (event) => event.preventDefault());
  // 拖曳捲軸之後，從停下來的那一排接下去。
  view.addEventListener("scrollend", () => { first = columns.reduce((best, _, i) => (Math.abs(left(i) - view.scrollLeft) < Math.abs(left(best) - view.scrollLeft) ? i : best), 0); });
  let rolled = 0;
  box.addEventListener("wheel", (event) => {
    event.preventDefault();
    const by = event.deltaY || event.deltaX;
    rolled = Math.sign(by) === Math.sign(rolled) ? rolled + by : by;
    if (Math.abs(rolled) < NOTCH) return;
    go(first + Math.sign(rolled));
    rolled = 0;
  }, { passive: false });
  trigger.addEventListener("keydown", (event) => {
    if (box.hidden) {
      if (!["ArrowDown", "ArrowUp", "ArrowRight"].includes(event.key)) return;
      event.preventDefault();
      return set(true);
    }
    const column = columnOf(at);
    const row = [...columns[column].children].indexOf(rows[at]);
    /** 移到旁邊那一排的同一列；那一排比較短時是最後一個。 */
    const beside = (by: number) => {
      const other = columns[column + by];
      return other ? rows.indexOf(other.children[Math.min(row, other.childElementCount - 1)] as HTMLDivElement) : at;
    };
    const last = list.length - 1;
    const to = { ArrowDown: Math.min(last, at + 1), ArrowUp: Math.max(0, at - 1), ArrowRight: beside(1), ArrowLeft: beside(-1), Home: 0, End: last }[event.key];
    if (to !== undefined) move(to);
    else if (event.key === "Enter" || event.key === " ") pick(at);
    else return;
    event.preventDefault();
  });
  draw();
  return Object.assign(node, { setValue(value: T) { current = value; draw(); } });
}
