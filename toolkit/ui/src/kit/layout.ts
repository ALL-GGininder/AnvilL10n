// 版面：頁籤、面板、排列。工具只用這裡的排版，不自己寫樣式。
import { type Child, content, el, setText, text } from "./base";
import { progress } from "./display";

/** 工具用來改自己頁籤的進度，見 `TabsControl.setProgress`。 */
export interface TabHandle { setProgress(label: string | null, percent?: number): void }

export interface Tab {
  id: string;
  title: string;
  /** 第一次切到這個頁籤時呼叫。`tools` 是右上角的位置，只在這個頁籤顯示。 */
  mount(panel: HTMLElement, tools: HTMLElement, tab: TabHandle): void;
}

export interface TabsControl extends HTMLDivElement {
  select(id: string): void;
  /** 在頁籤裡顯示進度，例如 `("map", "正在下載", 43)`；`null` 恢復原來的標題。 */
  setProgress(id: string, label: string | null, percent?: number): void;
}

/** 頁籤。左右鍵、Home、End 切換。`before` 放在頁籤的左邊，例如設定的按鈕。 */
export function tabs(list: Tab[], ...before: HTMLElement[]): TabsControl {
  const mounted = new Set<string>();
  const labels = list.map((tab) => text(tab.title));
  const buttons = list.map((tab, i) =>
    el("button", { type: "button", role: "tab", id: `tab-${tab.id}`, className: "kit-tab skin" }, labels[i]));
  const panels = list.map((tab) => {
    const panel = el("section", { role: "tabpanel", id: `panel-${tab.id}`, className: "kit-panel" });
    panel.setAttribute("aria-labelledby", `tab-${tab.id}`);
    return panel;
  });
  const tools = list.map(() => el("div", { className: "kit-tools" }));
  const setProgress = (index: number, label: string | null, percent = 0) => {
    setText(labels[index], label === null ? list[index].title : `${label} ${Math.floor(percent)}%`);
    const bar = buttons[index].querySelector("progress");
    if (label === null) bar?.remove();
    else if (bar) bar.value = percent;
    else buttons[index].append(progress(label, percent));
  };
  const select = (index: number) => {
    list.forEach((tab, i) => {
      const active = i === index;
      buttons[i].ariaSelected = String(active);
      buttons[i].tabIndex = active ? 0 : -1;
      panels[i].hidden = !active;
      tools[i].hidden = !active;
      if (active && !mounted.has(tab.id)) {
        mounted.add(tab.id);
        tab.mount(panels[i], tools[i], { setProgress: (label, percent) => setProgress(i, label, percent) });
      }
    });
  };
  buttons.forEach((node, i) => {
    node.setAttribute("aria-controls", `panel-${list[i].id}`);
    node.addEventListener("click", () => select(i));
    node.addEventListener("keydown", (event) => {
      const last = list.length - 1;
      const next = { ArrowLeft: i === 0 ? last : i - 1, ArrowRight: i === last ? 0 : i + 1, Home: 0, End: last }[event.key];
      if (next === undefined) return;
      event.preventDefault();
      select(next);
      buttons[next].focus();
    });
  });
  select(0);
  const node = el("div", { className: "kit-tabs" },
    el("div", { className: "kit-top" }, ...before, el("div", { role: "tablist", className: "kit-tablist" }, ...buttons), ...tools),
    el("div", { className: "kit-line-top" }), ...panels);
  const at = (id: string) => list.findIndex((tab) => tab.id === id);
  return Object.assign(node, {
    select(id: string) { select(at(id)); },
    setProgress(id: string, label: string | null, percent?: number) { setProgress(at(id), label, percent); },
  });
}

/**
 * 面板。`menu` 是深色半透明，放表單、清單和長文字；`container` 是像背包的淺灰面板，
 * 只用在挑選物品和附魔，裡面的字用 `ink`。
 */
export function panel(kind: "menu" | "container", ...children: Child[]): HTMLDivElement {
  const tone = kind === "container" ? "ink" : "normal";
  return el("div", { className: kind === "container" ? "kit-container skin" : "kit-menu-panel" }, ...children.map((child) => content(child, tone)));
}

/** 中央的淺色面板，像遊戲的箱子和交易視窗。太高時由裡面的 `scrollArea` 捲動。 */
export function deck(title: string, ...children: Child[]): HTMLDivElement {
  const node = panel("container", title, ...children);
  node.classList.add("kit-deck");
  return node;
}

/** 由上往下排。 */
export const stack = (...children: Child[]): HTMLDivElement => el("div", { className: "kit-stack" }, ...children.map((c) => content(c)));

/** 由左往右排。要把後面的推到右邊時，中間放 `spacer()`。文字欄會自動占滿剩下的寬度。 */
export const row = (...children: Child[]): HTMLDivElement => el("div", { className: "kit-row" }, ...children.map((c) => content(c)));

/** 等寬的幾欄，例如並列兩份譯文。 */
export const columns = (...children: Child[]): HTMLDivElement => el("div", { className: "kit-columns" }, ...children.map((c) => content(c)));

/** 置中的一欄，太高時自己捲動。用在還沒進入主要畫面的步驟，例如安裝、選地圖。 */
export const page = (...children: Child[]): HTMLDivElement => el("div", { className: "kit-page" }, panel("menu", ...children));

/** 占滿畫面中央的一欄，例如伺服器的主控台。裡面的 `scrollArea`、`logView` 會用掉剩下的高度。 */
export const fill = (...children: Child[]): HTMLDivElement => el("div", { className: "kit-fill" }, ...children.map((c) => content(c)));

export const spacer = (): HTMLDivElement => el("div", { className: "kit-spacer" });

/**
 * 清單裡的一列，例如一個世界，由上往下排。列之間有線，滑鼠移到或鍵盤走到時整列變亮，看得出按鈕是哪一列的。
 * 各列直接放在一起，不要再包一層 `stack()`，否則中間會有空隙。`label` 是名稱，給螢幕閱讀器。
 */
export const record = (label: string, ...children: Child[]): HTMLDivElement =>
  el("div", { className: "kit-record", role: "group", ariaLabel: label }, ...children.map((c) => content(c)));

/** 和左邊的按鈕隔開。用在一列裡會弄丟東西的按鈕，例如「刪除」。 */
export function apart<E extends HTMLElement>(node: E): E {
  node.classList.add("kit-apart");
  return node;
}

/** 可以捲動的區域，捲軸是像素樣式。能用鍵盤捲動，所以要給 `label`。 */
export function scrollArea(label: string, ...children: Child[]): HTMLDivElement {
  return el("div", { className: "kit-scroll", tabIndex: 0, role: "region", ariaLabel: label }, ...children.map((c) => content(c)));
}

type Nodes = HTMLElement | HTMLElement[];

export interface ScreenParts {
  /** 頁籤下方的一條，例如翻譯進度。 */
  header?: Nodes;
  /** 左側，通常是 `panel("menu", …)`。 */
  left?: HTMLElement;
  /** 左側寬度（GUI 像素），預設 150。 */
  leftWidth?: number;
  /** 中央。多個元素會由上往下置中排列；譯文表格會占滿。 */
  main: Nodes;
  /** 右側，通常是 `panel("container", …)`，寬 134。 */
  right?: HTMLElement;
  /** 疊在中央的左上角，例如 `flyout`。 */
  corner?: HTMLElement;
  /** 底部，例如指令列。 */
  footer?: Nodes;
}

/** 一個工具的整個畫面（計畫 3.5 的版面：左側參數、中央、右側、底部）。左右兩側自己捲動，整頁不捲動。 */
export function screen(parts: ScreenParts): HTMLDivElement {
  const place = (name: string, nodes?: Nodes) => (nodes ? [el("div", { className: `kit-at-${name}` }, ...[nodes].flat())] : []);
  const left = place("left", parts.left);
  const body = el("div", { className: "kit-body" }, ...left, ...place("main", parts.main), ...place("right", parts.right), ...place("corner", parts.corner));
  if (parts.leftWidth) body.style.setProperty("--left", String(parts.leftWidth));
  return el("div", { className: "kit-screen" },
    ...place("header", parts.header),
    body,
    ...(parts.footer ? [el("div", { className: "kit-line-bottom" }), ...place("footer", parts.footer)] : []));
}
