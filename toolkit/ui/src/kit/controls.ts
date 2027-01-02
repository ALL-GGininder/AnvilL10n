// 表單元件。每個函式都回傳可以直接放進畫面的元素；需要從外面改值時，用元素上的 `set…` 方法。
import { el, newId, setText, text } from "./base";
import { popup } from "./overlay";

export interface ButtonOptions { disabled?: boolean; icon?: Node; tone?: "normal" | "primary" }

/** 按鈕。`primary` 是畫面上最主要的一顆，一直用亮的樣式。只在真的不能按時才停用。 */
/** 很多人習慣按兩下。動作要等一下才完成時（回傳 Promise），做完之前再按都不理會。 */
const once = (onClick: () => unknown) => {
  let busy = false;
  return () => {
    if (busy) return;
    const work = onClick();
    if (!(work instanceof Promise)) return;
    busy = true;
    void work.finally(() => { busy = false; });
  };
};

/** `onClick` 要花時間的話就回傳 Promise，見 `once`。 */
export function button(label: string, onClick: () => unknown, options: ButtonOptions = {}): HTMLButtonElement {
  const node = el("button", { type: "button", className: "kit-button skin", onclick: once(onClick), disabled: options.disabled ?? false },
    ...(options.icon ? [options.icon] : []), text(label));
  if (options.tone === "primary") node.classList.add("kit-primary");
  return node;
}

/** 清單裡可以按的一大列：左邊標題、右邊補充，下面一行說明（可以是空的）。`selected` 用在挑選其中一列。 */
export function entry(title: string, note: string, detail: string, onClick: () => unknown, options: { icon?: HTMLElement; selected?: boolean } = {}): HTMLButtonElement {
  const node = el("button", { type: "button", className: "kit-button kit-entry skin", onclick: once(onClick) },
    el("span", {}, ...(options.icon ? [options.icon] : []), text(title, "normal", { wrap: true }), text(note)), ...(detail ? [text(detail, "normal", { wrap: true })] : []));
  if (options.selected !== undefined) node.ariaPressed = String(options.selected);
  return node;
}

/** 標題和欄位配成一組，點標題會跳到欄位。 */
export function field(label: string, control: HTMLElement): HTMLElement {
  // 數字欄的第一個是「-」按鈕，連到它的話，點標題就會減少。
  const inner = control.matches("input,textarea,button") ? control : control.querySelector<HTMLElement>("input,textarea") ?? control.querySelector<HTMLElement>("button");
  const title = el("label", { className: "kit-label" }, text(label, "soft"));
  if (inner) title.htmlFor = inner.id ||= newId("field");
  return el("div", { className: "kit-field" }, title, control);
}

// ---------- 文字欄 ----------

export interface TextOptions {
  placeholder?: string;
  readOnly?: boolean;
  /** 沒有用 `field` 加標題時一定要給，螢幕閱讀器才知道這一欄是什麼。 */
  label?: string;
  /** `system` 用系統字型，長文字和 `%s` 比較好讀。 */
  font?: "game" | "system";
}

export interface TextControl<I extends HTMLInputElement | HTMLTextAreaElement> extends HTMLDivElement {
  readonly input: I;
  setValue(value: string): void;
  /** 紅框加上原因；`null` 清除。原因要另外用 `message` 顯示，這裡只給螢幕閱讀器。 */
  setInvalid(reason: string | null): void;
  setFont(font: "game" | "system"): void;
}

/** 超過這個長度就不逐字畫陰影，否則一道 3 萬字的指令會拖慢畫面。 */
const MIRROR_LIMIT = 600;

/**
 * 輸入框裡的字沒辦法分段套用濾鏡，所以輸入框本身的字是透明的，由後面同樣排版的 `mirror` 畫出來；
 * 游標、選取和輸入法仍由真正的輸入框負責。
 */
function textControl<I extends HTMLInputElement | HTMLTextAreaElement>(
  input: I, value: string, onInput: (value: string) => void, options: TextOptions,
): TextControl<I> {
  input.value = value;
  input.placeholder = options.placeholder ?? "";
  input.readOnly = options.readOnly ?? false;
  input.spellcheck = false;
  if (options.label) input.ariaLabel = options.label;
  const letters = el("span", { className: "t" });
  const mirror = el("div", { className: "kit-mirror", ariaHidden: "true" }, letters);
  const node = el("div", { className: "kit-text skin" }, mirror, input);

  const follow = () => {
    mirror.scrollLeft = input.scrollLeft;
    mirror.scrollTop = input.scrollTop;
  };
  const draw = () => {
    const long = input.value.length > MIRROR_LIMIT;
    node.classList.toggle("kit-long", long);
    const empty = input.value === "";
    letters.classList.toggle("kit-tone-muted", empty);
    setText(letters, long ? "" : empty ? input.placeholder : input.value);
    follow();
  };
  const setFont = (font: "game" | "system") => {
    node.classList.toggle("kit-system", font === "system");
  };
  input.addEventListener("input", () => { draw(); onInput(input.value); });
  input.addEventListener("scroll", follow);
  // 失去焦點時輸入框會捲回開頭，不一定有 scroll 事件。
  for (const name of ["focus", "blur", "keyup", "pointerup"]) input.addEventListener(name, () => requestAnimationFrame(follow));
  setFont(options.font ?? "game");
  draw();
  return Object.assign(node, {
    input,
    setFont,
    setValue(next: string) {
      if (next === input.value) return;
      input.value = next;
      draw();
    },
    setInvalid(reason: string | null) {
      node.classList.toggle("kit-invalid", reason !== null);
      input.setAttribute("aria-invalid", String(reason !== null));
      input.setAttribute("aria-description", reason ?? "");
    },
  });
}

export function textField(value: string, onInput: (value: string) => void, options: TextOptions = {}): TextControl<HTMLInputElement> {
  return textControl(el("input", { type: "text" }), value, onInput, options);
}

/** 多行文字，高度跟著內容增加，最少 `rows` 行。 */
export function textArea(value: string, onInput: (value: string) => void, options: TextOptions & { rows?: number } = {}): TextControl<HTMLTextAreaElement> {
  const node = textControl(el("textarea", { rows: options.rows ?? 2 }), value, onInput, options);
  node.classList.add("kit-area");
  node.style.setProperty("--rows", String(options.rows ?? 2));
  return node;
}

export interface NumberRange { min?: number; max?: number; step?: number }

export interface NumberControl extends HTMLDivElement {
  readonly input: HTMLInputElement;
  setNumber(value: number | undefined): void;
  setInvalid(reason: string | null): void;
}

/** 只收一般的十進位數字：`Number()` 還會收 0x10 和 Infinity，寫進指令會出錯。 */
const parseNumber = (value: string) => {
  const typed = value.trim();
  if (typed === "") return undefined;
  const number = /^[-+]?(\d+\.?\d*|\.\d+)(e[-+]?\d+)?$/i.test(typed) ? Number(typed) : NaN;
  return Number.isFinite(number) ? number : NaN;
};
const showNumber = (value: number | undefined) => value?.toString() ?? "";
/** 去掉 0.1+0.2 這類浮點誤差。 */
const tidy = (value: number) => Number(value.toFixed(6));

/**
 * 數字欄。清空時回報 `undefined`，代表照原版；打到一半不是數字時顯示紅框，不回報，只呼叫 `onBroken`。
 * 上下鍵加減 `step`。`buttons` 會在兩側加上「-」「+」。
 *
 * 打出範圍的數字照樣回報，由呼叫的人決定要提醒還是擋下（`setInvalid`）；上下鍵和按鈕則停在範圍內。
 */
export function numberField(
  value: number | undefined,
  onInput: (value: number | undefined) => void,
  options: NumberRange & TextOptions & { buttons?: boolean; onBroken?: () => void } = {},
): NumberControl {
  const { min = -Infinity, max = Infinity, step = 1 } = options;
  const box = textField(showNumber(value), (typed) => {
    const number = parseNumber(typed);
    broken = Number.isNaN(number);
    setInvalid(broken ? "這裡只能填數字" : null);
    if (broken) return options.onBroken?.();
    announce(number);
    onInput(number);
  }, options);
  const { input, setInvalid } = box;
  /** 目前的紅框是這裡自己加的，不是呼叫的人。 */
  let broken = false;
  const announce = (number: number | undefined) => {
    if (number === undefined) input.removeAttribute("aria-valuenow");
    else input.setAttribute("aria-valuenow", String(number));
  };
  input.inputMode = "decimal";
  input.setAttribute("role", "spinbutton");
  if (options.min !== undefined) input.setAttribute("aria-valuemin", String(min));
  if (options.max !== undefined) input.setAttribute("aria-valuemax", String(max));
  announce(value);

  const change = (by: number) => {
    const now = parseNumber(input.value);
    const start = now === undefined || Number.isNaN(now) ? Math.max(min, Math.min(max, 0)) - by : now;
    box.setValue(showNumber(tidy(Math.max(min, Math.min(max, start + by)))));
    input.dispatchEvent(new Event("input", { bubbles: true }));
  };
  // 上下鍵改的不算使用者打的字，瀏覽器離開時不會送出 `change`，所以自己補上，聽的人才存得到。
  let stepped = false;
  const commit = () => { if (stepped) input.dispatchEvent(new Event("change", { bubbles: true })); };
  input.addEventListener("change", () => { stepped = false; });
  // 換到別的視窗也會有 `blur`，這時還在這一欄。
  input.addEventListener("blur", () => { if (document.activeElement !== input) commit(); });
  input.addEventListener("keydown", (event) => {
    if (event.key === "Enter") return commit();
    const by = { ArrowUp: step, ArrowDown: -step }[event.key];
    if (by === undefined || input.readOnly) return;
    event.preventDefault();
    change(by);
    stepped = true;
  });
  let node: HTMLDivElement = box;
  if (options.buttons) {
    const side = (label: string, name: string, by: number) => {
      const node = button(label, () => change(by));
      node.ariaLabel = name;
      node.classList.add("kit-square");
      return node;
    };
    node = el("div", { className: "kit-row kit-number" }, side("-", "減少", -step), box, side("+", "增加", step));
  }
  return Object.assign(node, {
    input,
    setInvalid(reason: string | null) {
      broken = false;
      setInvalid(reason);
    },
    setNumber(next: number | undefined) {
      box.setValue(showNumber(next));
      if (broken) setInvalid(null);
      broken = false;
      announce(next);
    },
  });
}

// ---------- 滑桿 ----------

export interface SliderOptions {
  min: number;
  max: number;
  step?: number;
  /** 沒有指定數值時顯示的原版數值。 */
  fallback?: number;
}

export interface SliderControl extends HTMLDivElement {
  readonly input: HTMLInputElement;
  setNumber(value: number | undefined): void;
}

/**
 * 滑桿：拖曳改值，點一下（或按 Enter、直接打數字）改成輸入數字，可以超出滑桿的範圍。
 * 清空代表照原版，回報 `undefined`。
 */
export function slider(
  label: string, value: number | undefined, onInput: (value: number | undefined) => void, options: SliderOptions,
): SliderControl {
  const { min, max, step = 1, fallback } = options;
  const input = el("input", { type: "range", min: String(min), max: String(max), step: String(step), ariaLabel: label });
  const caption = text("");
  const knob = el("div", { className: "kit-knob skin" });
  const node = el("div", { className: "kit-slider skin" }, knob, caption, input);
  let current = value;

  const draw = () => {
    const shown = current ?? fallback;
    const note = current === undefined ? "（原版）" : "";
    const words = shown === undefined ? "照原版" : `${shown}${note}`;
    setText(caption, `${label}：${words}`);
    input.value = String(shown ?? min);
    input.setAttribute("aria-valuetext", words);
    const part = (Math.max(min, Math.min(max, shown ?? min)) - min) / (max - min || 1);
    node.style.setProperty("--part", String(part));
  };
  const change = (next: number | undefined) => {
    if (next === current) return;
    current = next;
    draw();
    onInput(next);
  };
  input.addEventListener("input", () => change(input.valueAsNumber));

  const type = (first?: string) => {
    let draft = current;
    // 照原版時輸入框是空的，要看得到原版是多少。
    const box = numberField(current, (next) => { draft = next; }, { label, step, placeholder: fallback === undefined ? "照原版" : `${fallback}（原版）` });
    let closed = false;
    const close = (keep: boolean) => {
      // 移除輸入框時會再觸發一次 blur。
      if (closed) return;
      closed = true;
      const focused = box.contains(document.activeElement);
      box.remove();
      node.classList.remove("kit-typing");
      // 內容不是數字時，`draft` 是打到一半的舊值，不能存。
      if (keep && !box.classList.contains("kit-invalid")) change(draft);
      if (focused) input.focus();
    };
    box.input.addEventListener("keydown", (event) => {
      if (event.isComposing || !["Enter", "Escape"].includes(event.key)) return;
      event.preventDefault();
      event.stopPropagation();
      close(event.key === "Enter");
    });
    box.input.addEventListener("blur", () => close(true));
    node.classList.add("kit-typing");
    node.append(box);
    box.input.focus();
    box.input.select();
    if (first !== undefined) {
      box.input.value = first;
      box.input.dispatchEvent(new Event("input"));
    }
  };
  input.addEventListener("keydown", (event) => {
    if (event.ctrlKey || event.altKey || event.metaKey) return;
    if (event.key !== "Enter" && !/^[-.\d]$/.test(event.key)) return;
    event.preventDefault();
    type(event.key === "Enter" ? undefined : event.key);
  });

  node.addEventListener("pointerdown", (event) => {
    if (event.button !== 0 || node.classList.contains("kit-typing")) return;
    event.preventDefault();
    input.focus({ focusVisible: false } as FocusOptions);
    node.setPointerCapture(event.pointerId);
    let dragged = false;
    const move = (moved: PointerEvent) => {
      dragged ||= Math.abs(moved.clientX - event.clientX) > 3;
      if (!dragged) return;
      const box = node.getBoundingClientRect();
      const half = knob.getBoundingClientRect().width / 2;
      const part = Math.max(0, Math.min(1, (moved.clientX - box.left - half) / (box.width - 2 * half)));
      change(tidy(min + Math.round((part * (max - min)) / step) * step));
    };
    const end = (up: Event) => {
      node.removeEventListener("pointermove", move);
      node.removeEventListener("pointerup", end);
      node.removeEventListener("pointercancel", end);
      if (!dragged && up.type === "pointerup") type();
    };
    node.addEventListener("pointermove", move);
    node.addEventListener("pointerup", end);
    node.addEventListener("pointercancel", end);
  });
  draw();
  return Object.assign(node, {
    input,
    setNumber(next: number | undefined) {
      current = next;
      draw();
    },
  });
}

// ---------- 開關與選單 ----------

export interface CheckboxControl extends HTMLLabelElement {
  readonly input: HTMLInputElement;
  setChecked(checked: boolean): void;
}

export function checkbox(label: string, checked: boolean, onChange: (checked: boolean) => void): CheckboxControl {
  const input = el("input", { type: "checkbox", checked });
  input.addEventListener("change", () => onChange(input.checked));
  const node = el("label", { className: "kit-checkbox" }, input, el("span", { className: "kit-check skin" }), text(label));
  return Object.assign(node, { input, setChecked(next: boolean) { input.checked = next; } });
}

export interface Option<T extends string> {
  value: T;
  label: string;
  /** 靠右的補充，例如「已驗證」。 */
  note?: string;
  noteTone?: "done" | "muted" | "warning";
}

export interface DropdownControl<T extends string> extends HTMLButtonElement {
  setValue(value: T): void;
  setOptions(options: Option<T>[]): void;
}

/**
 * 下拉選單。`prefix` 是按鈕上選項前面的字，例如「指令版本：」；沒有 `field` 標題時一定要給。
 * 上下鍵、Home、End 或打字移動，Enter 選取，Esc 取消。
 */
export function dropdown<T extends string>(
  options: Option<T>[], value: T, onChange: (value: T) => void, prefix = "",
): DropdownControl<T> {
  const caption = text("");
  let list = options;
  let current = value;
  let at = 0;
  /** 打開時的選項清單；外框是另一層，才不會跟著捲動。 */
  let items: HTMLElement | null = null;
  let close = () => {};
  let typed = "";
  let typedAt = 0;

  const draw = () => setText(caption, prefix + (list.find((o) => o.value === current)?.label ?? ""));
  const mark = (index: number) => {
    at = index;
    [...items!.children].forEach((row, i) => {
      row.classList.toggle("kit-on", i === index);
      row.ariaSelected = String(list[i].value === current);
    });
    items!.children[index]?.scrollIntoView({ block: "nearest" });
    node.setAttribute("aria-activedescendant", items!.children[index]?.id ?? "");
  };
  const pick = (index: number) => {
    close();
    const next = list[index]?.value;
    if (next === undefined || next === current) return;
    current = next;
    draw();
    onChange(next);
  };
  const open = () => {
    items = el("div", { className: "kit-menu-body", role: "listbox", id: newId("menu") }, ...list.map((option, index) => {
      const row = el("div", { className: "kit-option", role: "option", id: newId("option") },
        text(option.label), ...(option.note ? [text(option.note, option.noteTone ?? "muted")] : []));
      row.addEventListener("pointermove", () => { if (at !== index) mark(index); });
      row.addEventListener("click", () => pick(index));
      return row;
    }));
    const menu = el("div", { className: "kit-menu skin" }, items);
    // 焦點留在按鈕上，否則按下選項時會先失去焦點。
    menu.addEventListener("pointerdown", (event) => event.preventDefault());
    close = popup(node, menu, () => {
      items = null;
      node.ariaExpanded = "false";
      node.removeAttribute("aria-activedescendant");
    });
    node.ariaExpanded = "true";
    node.setAttribute("aria-controls", items.id);
    mark(Math.max(0, list.findIndex((o) => o.value === current)));
  };

  const node = el("button", { type: "button", className: "kit-button kit-dropdown skin", ariaHasPopup: "listbox", ariaExpanded: "false" },
    caption, el("span", { className: "kit-arrow", ariaHidden: "true" }));
  node.setAttribute("role", "combobox");
  node.addEventListener("click", () => (items ? close() : open()));
  node.addEventListener("blur", () => close());
  node.addEventListener("keydown", (event) => {
    if (!items) {
      if (["ArrowDown", "ArrowUp"].includes(event.key)) {
        event.preventDefault();
        open();
      }
      return;
    }
    const last = list.length - 1;
    const to = { ArrowDown: Math.min(last, at + 1), ArrowUp: Math.max(0, at - 1), Home: 0, End: last,
      PageDown: Math.min(last, at + 10), PageUp: Math.max(0, at - 10) }[event.key];
    if (to !== undefined) mark(to);
    else if (event.key === "Enter" || event.key === " ") pick(at);
    else if (event.key.length === 1 && !event.ctrlKey) {
      typed = event.timeStamp - typedAt > 800 ? event.key : typed + event.key;
      typedAt = event.timeStamp;
      const found = list.findIndex((o) => o.label.toLowerCase().startsWith(typed.toLowerCase()));
      if (found >= 0) mark(found);
    } else return;
    event.preventDefault();
  });
  draw();
  return Object.assign(node, {
    setValue(next: T) { current = next; draw(); },
    setOptions(next: Option<T>[]) { close(); list = next; draw(); },
  });
}

/** 同一排的切換按鈕，例如「全部／待翻／不合格」，右側可以帶數字或「3/5」。 */
export interface FilterControl<T extends string> extends HTMLDivElement {
  setCount(value: T, count: number | string): void;
  /** 平常用不到的分類，有東西才顯示。 */
  setShown(value: T, shown: boolean): void;
  setValue(value: T): void;
}

export function filters<T extends string>(
  label: string, options: { value: T; label: string; count?: number }[], value: T, onChange: (value: T) => void,
): FilterControl<T> {
  const counts = new Map<T, HTMLElement>();
  const choose = (next: T) => {
    options.forEach((option, i) => { buttons[i].ariaPressed = String(option.value === next); });
  };
  const buttons = options.map((option) => {
    const node = button(option.label, () => { choose(option.value); onChange(option.value); });
    node.classList.add("kit-filter");
    const count = text(option.count?.toString() ?? "");
    counts.set(option.value, count);
    node.append(count);
    return node;
  });
  choose(value);
  return Object.assign(el("div", { className: "kit-stack", role: "group", ariaLabel: label }, ...buttons), {
    setCount(of: T, count: number | string) { setText(counts.get(of)!, String(count)); },
    setShown(of: T, shown: boolean) { buttons[options.findIndex((option) => option.value === of)].hidden = !shown; },
    setValue: choose,
  });
}
