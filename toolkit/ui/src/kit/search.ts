// 搜尋欄：打字時在下方列出結果。
import { type Child, el, newId, text } from "./base";
import { textField } from "./controls";
import { popup } from "./overlay";

export interface Hit { value: string; label: string; /** 靠右的補充，例如 ID。 */ note?: string; icon?: HTMLElement }

/** `message` 顯示在結果下面，例如「共 120 個，只列出前 40 個」或找不到的原因。 */
export interface Results { hits: Hit[]; message?: Child }

export interface SearchOptions {
  label?: string;
  placeholder?: string;
  search: (query: string) => Promise<Results>;
  onPick: (value: string) => void;
}

export interface SearchControl extends HTMLDivElement {
  readonly input: HTMLInputElement;
  /** 紅框加上原因；`null` 清除。 */
  setInvalid(reason: string | null): void;
  /** 平常顯示的字，通常是目前選了什麼。 */
  setValue(value: string): void;
}

/**
 * 搜尋欄。上下鍵移動，Enter 選取，Esc 或離開時恢復原來的字。
 * 只顯示最後一次查詢的結果；注音還沒選字時不查。
 */
export function searchField(value: string, options: SearchOptions): SearchControl {
  let current = value;
  let hits: Hit[] = [];
  let at = 0;
  let turn = 0;
  let pending = false;
  /** 結果還沒回來就按了 Enter，回來後直接選第一個。 */
  let entered = false;
  let close: (() => void) | null = null;
  const list = el("div", { role: "listbox", id: newId("results"), ariaLabel: options.label ?? "搜尋結果" });
  const note = el("div", { className: "kit-results-note", role: "status" });
  const menu = el("div", { className: "kit-menu kit-results skin" }, list, note);
  // 焦點留在輸入框，否則按下結果時會先失去焦點而關閉。
  menu.addEventListener("pointerdown", (event) => event.preventDefault());

  const box = textField(value, () => { if (!composing) void run(); }, options);
  const { input } = box;
  const write = box.setValue;
  let composing = false;
  input.addEventListener("compositionstart", () => { composing = true; });
  input.addEventListener("compositionend", () => { composing = false; void run(); });
  input.setAttribute("role", "combobox");
  input.setAttribute("aria-autocomplete", "list");
  input.setAttribute("aria-controls", list.id);
  input.ariaExpanded = "false";

  const mark = (index: number) => {
    at = index;
    [...list.children].forEach((row, i) => {
      row.classList.toggle("kit-on", i === index);
      row.ariaSelected = String(i === index);
    });
    list.children[index]?.scrollIntoView({ block: "nearest" });
    const id = list.children[index]?.id;
    if (id) input.setAttribute("aria-activedescendant", id);
    else input.removeAttribute("aria-activedescendant");
  };
  const show = (results: Results) => {
    hits = results.hits;
    list.replaceChildren(...hits.map((hit, index) => {
      const row = el("div", { className: "kit-option", role: "option", id: newId("result") },
        ...(hit.icon ? [hit.icon] : []), text(hit.label), ...(hit.note ? [text(hit.note, "muted")] : []));
      row.addEventListener("pointermove", () => { if (at !== index) mark(index); });
      row.addEventListener("click", () => pick(index));
      return row;
    }));
    note.replaceChildren(...(results.message === undefined ? [] : [typeof results.message === "string" ? text(results.message, "muted", { wrap: true }) : results.message]));
    if (!close) {
      // 按 Esc 或點外面時，由彈出清單自己關閉。
      close = popup(box, menu, () => {
        close = null;
        input.ariaExpanded = "false";
        leave();
      });
      input.ariaExpanded = "true";
    }
    mark(0);
  };
  const run = async () => {
    const mine = ++turn;
    const query = input.value.trim();
    entered = false;
    pending = query !== "";
    if (!pending) {
      close?.();
      // 使用者正在清空，不要恢復。
      return write("");
    }
    const results = await options.search(query).catch((error): Results => ({ hits: [], message: String(error) }));
    if (mine !== turn) return;
    pending = false;
    show(results);
    if (entered) pick(0);
  };
  const leave = () => {
    turn++;
    pending = false;
    close?.();
    write(current);
  };
  const pick = (index: number) => {
    const hit = hits[index];
    if (!hit) return;
    current = hit.label;
    leave();
    input.select();
    options.onPick(hit.value);
  };

  input.addEventListener("focus", () => input.select());
  input.addEventListener("blur", leave);
  input.addEventListener("keydown", (event) => {
    if (event.isComposing) return;
    const last = hits.length - 1;
    if (event.key === "ArrowDown" && !close) void run();
    else if (event.key === "ArrowDown") mark(Math.min(last, at + 1));
    else if (event.key === "ArrowUp" && close) mark(Math.max(0, at - 1));
    else if (event.key === "Enter" && pending) entered = true;
    else if (event.key === "Enter" && close) pick(at);
    else if (event.key === "Escape" && (close || input.value !== current)) {
      event.stopPropagation();
      leave();
    } else return;
    event.preventDefault();
  });
  return Object.assign(box, {
    setValue(next: string) {
      // 正在打字時不要蓋掉，離開時才換。
      const typing = close !== null || input.value !== current;
      current = next;
      if (!typing) write(next);
    },
  });
}
