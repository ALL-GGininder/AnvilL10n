// 介面元件（S1 負責）。各工具只從這裡取用元件，不自己寫樣式，S2 換外觀時才不必改工具。
//
// 目前是簡單樣式。S1 換成像素材質時，保持這些函式的參數，並繼續用原生元素，
// 鍵盤操作和螢幕閱讀器才不會失效。

type Child = Node | string;

/** 建立元素。`props` 直接設到元素的屬性上。 */
export function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Partial<Omit<HTMLElementTagNameMap[K], "style">> = {},
  ...children: Child[]
): HTMLElementTagNameMap[K] {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...children);
  return node;
}

export function button(label: string, onClick: () => void): HTMLButtonElement {
  return el("button", { type: "button", className: "kit-button", onclick: onClick }, label);
}

/** 標題和欄位配成一組，點標題會跳到欄位。 */
export function field(label: string, control: HTMLElement): HTMLLabelElement {
  return el("label", { className: "kit-field" }, el("span", {}, label), control);
}

export function textField(value: string, onInput: (value: string) => void): HTMLInputElement {
  const input = el("input", { type: "text", className: "kit-text", value });
  input.addEventListener("input", () => onInput(input.value));
  return input;
}

/** 清空時回報 `undefined`，代表照原版。 */
export function numberField(
  value: number | undefined,
  onInput: (value: number | undefined) => void,
  range: { min?: number; max?: number; step?: number } = {},
): HTMLInputElement {
  const input = el("input", { type: "number", className: "kit-text", value: value?.toString() ?? "" });
  for (const [name, limit] of Object.entries(range)) input.setAttribute(name, String(limit));
  input.addEventListener("input", () => {
    const number = input.valueAsNumber;
    onInput(Number.isNaN(number) ? undefined : number);
  });
  return input;
}

export function checkbox(label: string, checked: boolean, onChange: (checked: boolean) => void): HTMLLabelElement {
  const input = el("input", { type: "checkbox", checked });
  input.addEventListener("change", () => onChange(input.checked));
  return el("label", { className: "kit-checkbox" }, input, el("span", {}, label));
}

export function dropdown<T extends string>(
  options: { value: T; label: string }[],
  value: T,
  onChange: (value: T) => void,
): HTMLSelectElement {
  const select = el("select", { className: "kit-dropdown" },
    ...options.map((option) => el("option", { value: option.value }, option.label)));
  select.value = value;
  select.addEventListener("change", () => onChange(select.value as T));
  return select;
}

/** 一行說明。狀態一定同時有文字或圖示，不只靠顏色（計畫 3.5）。 */
export function message(kind: "info" | "warning" | "error" | "done", text: string): HTMLParagraphElement {
  const mark = { info: "i", warning: "!", error: "×", done: "✓" }[kind];
  return el("p", { className: `kit-message kit-${kind}`, role: kind === "error" ? "alert" : "status" },
    el("span", { className: "kit-mark", ariaHidden: "true" }, mark), text);
}

/** 進度條，`percent` 是 0～100。 */
export function progress(label: string, percent: number): HTMLProgressElement {
  return el("progress", { className: "kit-progress", max: 100, value: percent, ariaLabel: label });
}

export interface Tab { id: string; title: string; mount(panel: HTMLElement): void }

/** 頁籤。第一次切到時才建立內容；左右鍵切換。 */
export function tabs(list: Tab[]): HTMLElement {
  const mounted = new Set<string>();
  const buttons = list.map((tab) =>
    el("button", { type: "button", role: "tab", id: `tab-${tab.id}`, className: "kit-tab" }, tab.title));
  const panels = list.map((tab) => {
    const panel = el("section", { role: "tabpanel", id: `panel-${tab.id}`, className: "kit-panel" });
    panel.setAttribute("aria-labelledby", `tab-${tab.id}`);
    return panel;
  });
  const select = (index: number) => {
    list.forEach((tab, i) => {
      const active = i === index;
      buttons[i].ariaSelected = String(active);
      buttons[i].tabIndex = active ? 0 : -1;
      panels[i].hidden = !active;
      if (active && !mounted.has(tab.id)) {
        mounted.add(tab.id);
        tab.mount(panels[i]);
      }
    });
  };
  buttons.forEach((node, i) => {
    node.setAttribute("aria-controls", `panel-${list[i].id}`);
    node.addEventListener("click", () => select(i));
    node.addEventListener("keydown", (event) => {
      const step = { ArrowLeft: -1, ArrowRight: 1 }[event.key];
      if (!step) return;
      const next = (i + step + list.length) % list.length;
      select(next);
      buttons[next].focus();
    });
  });
  select(0);
  return el("div", { className: "kit-tabs" }, el("div", { role: "tablist", className: "kit-tablist" }, ...buttons), ...panels);
}
