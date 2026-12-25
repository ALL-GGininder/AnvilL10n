// 顯示用的元件：圖示、訊息、進度、說明框、附魔列、物品格、選色器、拖放。
import { type Tone, el, text } from "./base";
import { textField } from "./controls";
import { popup } from "./overlay";

// ---------- 圖示與訊息 ----------

export type IconName = "info" | "warning" | "warning-ink" | "error" | "done" | "gear";

/** 9×9 的小圖示（齒輪是 14×14），螢幕閱讀器會略過，旁邊一定要有文字。 */
export function icon(name: IconName): HTMLElement {
  const node = el("b", { className: "kit-icon", ariaHidden: "true" });
  node.style.setProperty("--image", `var(--u-${name})`);
  return node;
}

/** 只有圖示的方形按鈕。`label` 給滑鼠提示和螢幕閱讀器。 */
export function iconButton(name: IconName, label: string, onClick: () => void): HTMLButtonElement {
  return el("button", { type: "button", className: "kit-button kit-square skin", onclick: onClick, title: label, ariaLabel: label }, icon(name));
}

/**
 * 物品圖示，預設 16×16；要放大時設 `size`（GUI 像素）。沒有圖片或讀不到時，
 * 顯示「？」；附魔列用 `fallback: "book"`，否則整排都是問號。
 */
export function itemIcon(url: string | null, options: { size?: number; glint?: boolean; fallback?: "unknown" | "book" } = {}): HTMLElement {
  const node = el("b", { className: "kit-item", ariaHidden: "true" });
  const show = (image: string) => node.style.setProperty("--image", image);
  const missing = () => {
    show(`var(--u-${options.fallback ?? "unknown"})`);
    node.classList.remove("kit-glint");
  };
  if (options.size) node.style.setProperty("--size", String(options.size));
  if (url === null) {
    missing();
    return node;
  }
  show(`url("${encodeURI(url)}")`);
  node.classList.toggle("kit-glint", options.glint ?? false);
  const probe = new Image();
  probe.onerror = missing;
  probe.src = url;
  return node;
}

export type MessageKind = "info" | "warning" | "error" | "done";

/** 一行說明。狀態一定同時有文字或圖示，不只靠顏色（計畫 3.5）。只能放在深色背景。 */
export function message(kind: MessageKind, content: string): HTMLParagraphElement {
  const tone = kind === "info" ? "soft" : kind;
  return el("p", { className: `kit-message kit-${kind}`, role: kind === "error" ? "alert" : "status" },
    icon(kind), text(content, tone, { wrap: true }));
}

/** 進度條，`percent` 是 0～100。之後直接改回傳元素的 `value`。最寬 182 個 GUI 像素。 */
export function progress(label: string, percent: number): HTMLProgressElement {
  return el("progress", { className: "kit-progress", max: 100, value: percent, ariaLabel: label });
}

// ---------- 說明框 ----------

/** 說明框裡一段相同樣式的字。`color` 是遊戲的顏色名稱或 `#RRGGBB`。 */
export interface TipText {
  text: string;
  color?: string;
  bold?: boolean;
  italic?: boolean;
  underlined?: boolean;
  strikethrough?: boolean;
}

/** 遊戲的 16 種文字顏色。 */
export const COLORS: Record<string, string> = {
  black: "#000000", dark_blue: "#0000AA", dark_green: "#00AA00", dark_aqua: "#00AAAA",
  dark_red: "#AA0000", dark_purple: "#AA00AA", gold: "#FFAA00", gray: "#AAAAAA",
  dark_gray: "#555555", blue: "#5555FF", green: "#55FF55", aqua: "#55FFFF",
  red: "#FF5555", light_purple: "#FF55FF", yellow: "#FFFF55", white: "#FFFFFF",
};
const COLOR_NAMES: Record<string, string> = {
  black: "黑色", dark_blue: "深藍色", dark_green: "深綠色", dark_aqua: "深青色",
  dark_red: "深紅色", dark_purple: "深紫色", gold: "金色", gray: "灰色",
  dark_gray: "深灰色", blue: "藍色", green: "綠色", aqua: "青色",
  red: "紅色", light_purple: "粉紅色", yellow: "黃色", white: "白色",
};
const HEX = /^#[0-9a-f]{6}$/i;

/** 顏色名稱或 `#RRGGBB` → `#RRGGBB`；看不懂的回 `undefined`。 */
export const colorValue = (color: string): string | undefined => (Object.hasOwn(COLORS, color) ? COLORS[color] : HEX.test(color) ? color.toUpperCase() : undefined);

/** 套用顏色與粗斜體。沒有指定或看不懂的顏色維持原樣。 */
function styled(node: HTMLElement, part: TipText): HTMLElement {
  const color = part.color && colorValue(part.color);
  if (color) node.style.setProperty("--c", color);
  for (const style of ["bold", "italic", "underlined", "strikethrough"] as const) node.classList.toggle(`kit-${style}`, part[style] ?? false);
  return node;
}

/** 一行說明框文字，照遊戲的字型、陰影與粗斜體畫。 */
export function tipLine(parts: TipText[]): HTMLElement {
  return el("div", { className: "kit-tip-line" }, ...parts.map((part) => styled(text(part.text), { color: "white", ...part })));
}

/** 在深色的表格上看不清楚、墊淺色的底比較清楚的顏色，例如黑、深紅、藍。 */
const isDark = (color: string): boolean => {
  const [r, g, b] = [1, 3, 5].map((at) => (Number.parseInt(color.slice(at, at + 2), 16) / 255) ** 2.2);
  return 0.2126 * r + 0.7152 * g + 0.0722 * b < 0.2;
};

/** 會換行的彩色文字。沒有指定顏色的部分用 `tone`；太暗的顏色墊上淺色的底。 */
export function styledText(parts: TipText[], tone: Tone = "normal"): HTMLElement {
  return el("span", { className: "kit-styled" }, ...parts.map((part) => {
    const node = styled(text(part.text, tone, { wrap: true }), part);
    const color = part.color && colorValue(part.color);
    node.classList.toggle("kit-dark", Boolean(color) && isDark(color!));
    return node;
  }));
}

export interface TooltipControl extends HTMLDivElement { setLines(lines: TipText[][]): void }

/** 說明框。第一行是名稱，下面多空 2 個 GUI 像素；空陣列是空行。 */
export function tooltipBox(lines: TipText[][]): TooltipControl {
  const body = el("div", { className: "kit-tip-lines" });
  const setLines = (next: TipText[][]) => body.replaceChildren(...next.map(tipLine));
  setLines(lines);
  return Object.assign(el("div", { className: "kit-tooltip" },
    el("div", { className: "kit-tip-back skin" }), el("div", { className: "kit-tip-frame skin" }), body), { setLines });
}

// ---------- 附魔列與物品格 ----------

export interface EnchantOptions {
  name: string;
  /** 已套用的等級，例如「V」；沒有套用時不給。 */
  level?: string;
  /** 互斥等提醒：顯示驚嘆號，但仍然可以按。 */
  warning?: string;
  icon?: HTMLElement;
  onClick: () => void;
  /** 拖曳時交給拖放目標的資料。 */
  drag?: string;
}

/** 一列附魔。已套用的用亮的樣式。 */
export function enchantRow(options: EnchantOptions): HTMLButtonElement {
  const node = el("button", { type: "button", className: "kit-enchant skin", onclick: options.onClick, ariaPressed: String(options.level !== undefined) },
    options.icon ?? bookIcon(), text(options.name, "ink"),
    el("span", { className: "kit-level" },
      ...(options.warning ? [icon("warning-ink")] : []), ...(options.level ? [text(options.level, "ink")] : [])));
  node.title = options.name;
  if (options.warning) {
    node.title = options.warning;
    node.setAttribute("aria-description", options.warning);
  }
  if (options.drag !== undefined) draggable(node, options.drag, () => bookIcon());
  return node;
}

/** 附魔書的圖示：有遊戲時是原版的，否則是自製的書。 */
export function bookIcon(): HTMLElement {
  const node = el("b", { className: "kit-item", ariaHidden: "true" });
  node.style.setProperty("--image", "var(--u-book)");
  return node;
}

export interface SlotOptions {
  /** 物品名稱，給螢幕閱讀器和滑過時的提示。 */
  label: string;
  icon: HTMLElement;
  onClick: () => void;
  selected?: boolean;
  /** 右下角的數量；1 個不顯示，和遊戲相同。 */
  count?: number;
}

/** 物品格，18×18。 */
export function slot(options: SlotOptions): HTMLButtonElement {
  const node = el("button", { type: "button", className: "kit-slot skin", title: options.label, ariaLabel: options.label, onclick: options.onClick },
    el("span", { className: "kit-slot-back skin" }), options.icon, el("span", { className: "kit-slot-front skin" }),
    ...((options.count ?? 1) === 1 ? [] : [el("span", { className: "kit-count", ariaHidden: "true" }, text(String(options.count)))]));
  if (options.selected !== undefined) node.ariaPressed = String(options.selected);
  return node;
}

/** 一筆交易：付出的一或兩格 → 得到的一格，右邊一句補充。放在淺色面板裡。 */
export function tradeRow(label: string, pays: HTMLElement[], gets: HTMLElement, note: string): HTMLDivElement {
  return el("div", { className: "kit-trade", role: "group", ariaLabel: label }, ...pays, el("b", { className: "kit-trade-arrow", ariaHidden: "true" }), gets, text(note, "ink"));
}

/** 排成格子的一組物品格。方向鍵移動，Tab 直接離開。 */
export function slotGrid(label: string, slots: HTMLButtonElement[]): HTMLDivElement {
  const node = el("div", { className: "kit-slots", role: "group", ariaLabel: label }, ...slots);
  roving(slots, () => {
    const top = slots[0]?.offsetTop;
    const wrap = slots.findIndex((s) => s.offsetTop !== top);
    return wrap < 0 ? slots.length : wrap;
  });
  return node;
}

/** 一組元素只占一個 Tab 停留點，裡面用方向鍵移動。`columns` 是一排有幾個。 */
function roving(nodes: HTMLElement[], columns: () => number, onMove: (index: number) => void = () => {}): (index: number) => void {
  const focusable = (index: number) => nodes.forEach((node, i) => { node.tabIndex = i === index ? 0 : -1; });
  nodes.forEach((node, i) => {
    node.addEventListener("focus", () => focusable(i));
    node.addEventListener("keydown", (event) => {
      const step = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -columns(), ArrowDown: columns() }[event.key];
      const to = event.key === "Home" ? 0 : event.key === "End" ? nodes.length - 1 : step === undefined ? undefined : i + step;
      if (to === undefined) return;
      event.preventDefault();
      if (!nodes[to]) return;
      nodes[to].focus();
      onMove(to);
    });
  });
  focusable(0);
  return focusable;
}

// ---------- 選色器 ----------

export interface ColorControl extends HTMLDivElement { setColor(color: string | undefined): void }

/**
 * 選色器：16 種遊戲顏色，或輸入 `#RRGGBB`。回報顏色名稱或大寫的 `#RRGGBB`；清空時回報 `undefined`。
 */
export function colorPicker(value: string | undefined, onChange: (color: string | undefined) => void): ColorControl {
  let current = value;
  const names = Object.keys(COLORS);
  const swatches = names.map((name) => {
    const node = el("button", { type: "button", className: "kit-swatch", role: "radio", title: COLOR_NAMES[name], ariaLabel: COLOR_NAMES[name] });
    node.style.background = COLORS[name];
    node.addEventListener("click", () => pick(name));
    return node;
  });
  const code = textField("", (typed) => {
    const color = typed.trim() === "" ? undefined : colorValue(typed.trim());
    const broken = typed.trim() !== "" && color === undefined;
    code.setInvalid(broken ? "請輸入 # 加上 6 位數字或 A～F，例如 #FFAA00" : null);
    if (broken) return;
    current = names.find((name) => COLORS[name] === color) ?? color;
    mark();
    onChange(current);
  }, { label: "色碼", placeholder: "#RRGGBB" });
  const mark = () => {
    const at = names.indexOf(current ?? "");
    swatches.forEach((node, i) => { node.ariaChecked = String(i === at); });
    focusable(Math.max(0, at));
  };
  const setColor = (color: string | undefined) => {
    current = names.find((name) => color !== undefined && COLORS[name] === colorValue(color)) ?? color;
    code.setValue(color === undefined ? "" : colorValue(color) ?? color);
    code.setInvalid(null);
    mark();
  };
  const pick = (name: string) => {
    setColor(name);
    onChange(name);
  };
  const focusable = roving(swatches, () => 8, (index) => pick(names[index]));
  setColor(value);
  return Object.assign(el("div", { className: "kit-colors", role: "group", ariaLabel: "顏色" },
    el("div", { className: "kit-swatches", role: "radiogroup", ariaLabel: "遊戲顏色" }, ...swatches), code), { setColor });
}

export interface ColorButtonControl extends HTMLButtonElement { setColor(color: string | undefined): void }

/** 顯示目前顏色的小按鈕，按下後彈出選色器。`more` 是接在選色器下面的內容，例如粗體。 */
export function colorButton(
  label: string, value: string | undefined, onChange: (color: string | undefined) => void, more: () => HTMLElement[] = () => [],
): ColorButtonControl {
  let current = value;
  let close: (() => void) | null = null;
  const sample = el("b");
  const draw = () => {
    sample.style.background = (current && colorValue(current)) || "transparent";
    node.setAttribute("aria-description", current ? COLOR_NAMES[current] ?? current : "沒有指定");
  };
  const node = el("button", { type: "button", className: "kit-color skin", ariaLabel: label, title: label, ariaHasPopup: "dialog", ariaExpanded: "false" }, sample);
  node.addEventListener("click", () => {
    if (close) return close();
    const picker = colorPicker(current, (color) => {
      current = color;
      draw();
      onChange(color);
    });
    const box = el("div", { className: "kit-menu skin", role: "dialog", ariaLabel: label }, el("div", { className: "kit-menu-body" }, picker, ...more()));
    close = popup(node, box, () => {
      close = null;
      node.ariaExpanded = "false";
    });
    node.ariaExpanded = "true";
    picker.querySelector<HTMLElement>("[role=radio][tabindex='0']")?.focus();
  });
  draw();
  return Object.assign(node, { setColor(color: string | undefined) { current = color; draw(); } });
}

// ---------- 拖放 ----------
//
// 用指標事件自己做，不用瀏覽器的拖放：Tauri 預設會攔下它，而且拖曳時的圖沒辦法照像素畫。

/**
 * 讓 `node` 可以拖曳，放到 `dropTarget` 時交出 `payload`。拖曳只是捷徑：
 * 同一件事一定要也能用點選或 Enter 完成。
 */
export function draggable(node: HTMLElement, payload: string, ghost: () => HTMLElement): void {
  node.addEventListener("pointerdown", (event) => {
    if (event.button !== 0) return;
    let image: HTMLElement | null = null;
    let over: DropControl | null = null;
    const move = (moved: PointerEvent) => {
      if (!image) {
        if (Math.hypot(moved.clientX - event.clientX, moved.clientY - event.clientY) < 5) return;
        node.setPointerCapture(event.pointerId);
        image = el("div", { className: "kit-ghost" }, ghost());
        (document.querySelector("#app") ?? document.body).append(image);
        document.documentElement.classList.add("kit-dragging");
      }
      image.style.left = `${moved.clientX}px`;
      image.style.top = `${moved.clientY}px`;
      const next = document.elementFromPoint(moved.clientX, moved.clientY)?.closest<DropControl>(".kit-drop") ?? null;
      const target = next?.accepts(payload) ? next : null;
      if (target === over) return;
      over?.classList.remove("kit-over");
      target?.classList.add("kit-over");
      over = target;
    };
    const end = (up: Event) => {
      removeEventListener("pointermove", move);
      removeEventListener("pointerup", end);
      removeEventListener("pointercancel", end);
      if (!image) return;
      image.remove();
      document.documentElement.classList.remove("kit-dragging");
      over?.classList.remove("kit-over");
      // 放開後瀏覽器會補一個 click，不能當成點選。
      const swallow = (click: Event) => { click.preventDefault(); click.stopImmediatePropagation(); };
      node.addEventListener("click", swallow, { capture: true, once: true });
      setTimeout(() => node.removeEventListener("click", swallow, true));
      if (up.type === "pointerup") over?.drop(payload);
    };
    addEventListener("pointermove", move);
    addEventListener("pointerup", end);
    addEventListener("pointercancel", end);
  });
}

export interface DropControl extends HTMLDivElement {
  accepts(payload: string): boolean;
  drop(payload: string): void;
}

/** 拖放目標。拖曳中顯示外框，移到上面時亮起並顯示 `hint`，例如「放開以加上附魔」。 */
export function dropTarget(
  child: HTMLElement, options: { hint: string; onDrop: (payload: string) => void; accepts?: (payload: string) => boolean },
): DropControl {
  const hint = text(options.hint, "soft");
  hint.classList.add("kit-drop-hint");
  return Object.assign(el("div", { className: "kit-drop skin" }, child, hint), {
    accepts: options.accepts ?? (() => true),
    drop: options.onDrop,
  });
}

// ---------- 主控台 ----------

export interface LogLine { text: string; tone: "normal" | "warning" | "error" }

export interface LogControl extends HTMLDivElement {
  /** 全部換掉，並捲到最下面。 */
  setLines(lines: LogLine[]): void;
  /** 接在後面。原本停在最下面時跟著往下捲；使用者往上看時不動。 */
  addLines(lines: LogLine[]): void;
}

/** 很多行的紀錄，用系統字型，可以選取和用鍵盤捲動。只留最後 `limit` 行。 */
export function logView(label: string, limit = 2000): LogControl {
  const node = el("div", { className: "kit-scroll kit-log", tabIndex: 0, role: "log", ariaLabel: label });
  // 一直有新內容，唸出來會停不下來；要聽的人自己捲動。
  node.ariaLive = "off";
  const rows = (lines: LogLine[]) => lines.slice(-limit).map(({ text, tone }) => el("div", { className: `kit-log-${tone}` }, text || "\u00a0"));
  /** 停在最下面，有新內容就跟著捲動。分頁藏著時量不到位置，所以要記住。 */
  let following = true;
  const down = () => { node.scrollTop = node.scrollHeight; };
  // 差一點點也算在最下面：縮放時的位置不是整數。
  node.addEventListener("scroll", () => { if (node.clientHeight) following = node.scrollHeight - node.scrollTop - node.clientHeight < 8; });
  // 藏著時不能捲動，重新看得到或大小改變時補一次。
  new ResizeObserver(() => { if (following && node.clientHeight) down(); }).observe(node);
  return Object.assign(node, {
    setLines(lines: LogLine[]) {
      node.replaceChildren(...rows(lines));
      following = true;
      down();
    },
    addLines(lines: LogLine[]) {
      node.append(...rows(lines));
      while (node.childElementCount > limit) node.firstElementChild!.remove();
      if (following) down();
    },
  });
}
