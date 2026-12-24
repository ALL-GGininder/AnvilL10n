// 長清單：只建立看得到的列。每列高度可以不同，第一次顯示時量好記下來。
import { type Tone, el, guiPixel, setText, text } from "./base";
import { type TextControl, textArea } from "./controls";
import { type TipText, icon, styledText } from "./display";

export interface ListControl extends HTMLDivElement {
  /**
   * 資料變了：重畫看得到的列，畫面停在原來的內容。筆數改變時一起給。
   * `find` 回答原來的某一列現在是第幾列（不在了就是 -1），沒給時當成順序沒變。
   * `keep` 那一列不重建，沿用同一個元素；它必須還在。
   */
  refresh(count?: number, find?: (row: HTMLElement, index: number) => number, keep?: HTMLElement): void;
  /** 捲到看得見第 `index` 列為止。 */
  reveal(index: number): void;
  /** 這一列的高度變了，重新量。 */
  measure(row: HTMLElement): void;
}

export interface ListOptions {
  label: string;
  count: number;
  /** 一列大約多高（GUI 像素），還沒顯示過的列先用這個高度。 */
  estimate: number;
  render(index: number): HTMLElement;
  /** 重新整理或寬度改變時，優先讓哪一列留在原處（看得到時）。沒給時是最上面那一列。 */
  anchor?(): number;
  /** 高度隨時會變的列（正在編輯）。照舊的高度算，它會被當成已經捲過去而拿掉。 */
  live?(): HTMLElement | undefined;
}

/** 看得到的範圍前後多畫多少（像素），快速捲動時才不會看到空白。 */
const MARGIN = 400;

/** 虛擬捲動清單。 */
export function virtualList(options: ListOptions): ListControl {
  let count = options.count;
  let heights: (number | undefined)[] = [];
  const rows = new Map<number, HTMLElement>();
  const before = el("div", { ariaHidden: "true" });
  const after = el("div", { ariaHidden: "true" });
  // 瀏覽器會讓看得到的東西留在原處。只能對準資料列，對準這兩塊空白時整個清單會自己捲走。
  before.style.setProperty("overflow-anchor", "none");
  after.style.setProperty("overflow-anchor", "none");
  const node = el("div", { className: "kit-scroll kit-list", tabIndex: 0, role: "list", ariaLabel: options.label }, before, after);

  const height = (index: number) => heights[index] ?? options.estimate * guiPixel();
  /** 從 `from` 開始累加，找出第一個底部超過 `edge` 的列，回傳它的編號和頂端位置。 */
  const find = (edge: number, from = 0, top = 0): [number, number] => {
    let index = from;
    while (index < count - 1 && top + height(index) <= edge) top += height(index++);
    return [index, top];
  };
  const sum = (from: number, to: number) => {
    let total = 0;
    for (let index = from; index < to; index++) total += height(index);
    return total;
  };
  /** 沒有顯示（例如在別的頁籤）時量到的都是 0，不能用。 */
  const hidden = () => node.clientWidth === 0;
  const topOf = (row: HTMLElement) => row.getBoundingClientRect().top - node.getBoundingClientRect().top;

  /** 每列的高度是在這個寬度下量的。 */
  let width = 0;
  /** 最後一次顯示時看得到的列，和它們離清單頂端多遠。 */
  let seen: { index: number; row: HTMLElement; offset: number }[] = [];
  const look = () => {
    // 剛換寬度或剛重新顯示時位置已經亂了，留著原來的紀錄，等 `resized` 用它復原。
    if (hidden() || node.clientWidth !== width) return;
    const box = node.getBoundingClientRect();
    seen = [];
    for (const [index, row] of rows) {
      const { top, bottom } = row.getBoundingClientRect();
      if (bottom > box.top + 1 && top < box.bottom - 1) seen.push({ index, row, offset: top - box.top });
    }
    seen.sort((a, b) => a.index - b.index);
  };
  /** 捲到讓第 `index` 列離清單頂端 `offset`。 */
  const place = (index: number, offset: number) => {
    // 先把上下的空白撐到差不多的高度，否則捲不到那裡。
    before.style.height = `${sum(0, Math.min(index, ...rows.keys()))}px`;
    after.style.height = `${sum(Math.max(index - 1, ...rows.keys()) + 1, count) + node.clientHeight}px`;
    // 上方的列量好以後位置會再變，瀏覽器也可能自己移動，所以要修正幾次。
    for (let left = 8; left > 0; left--) {
      const from = node.scrollTop;
      const row = rows.get(index);
      node.scrollTop = row ? from + topOf(row) - offset : sum(0, index) - offset;
      draw();
      const now = rows.get(index);
      if (node.scrollTop === from || (now && Math.abs(topOf(now) - offset) < 1)) break;
    }
    look();
  };
  /** 從剛才看得到的列裡挑一列，讓它留在原處。 */
  const hold = () => {
    const wanted = options.anchor?.();
    const held = seen.find((item) => item.index === wanted) ?? seen[0];
    if (held) place(held.index, held.offset);
    else {
      draw();
      look();
    }
  };
  const remember = (wanted: HTMLElement | undefined) => {
    if (!wanted || hidden()) return;
    for (const [index, row] of rows) if (row === wanted) heights[index] = row.getBoundingClientRect().height;
  };
  const draw = () => {
    remember(options.live?.());
    if (count === 0) {
      rows.forEach((row) => row.remove());
      rows.clear();
      before.style.height = after.style.height = "0px";
      return;
    }
    // 量到的高度和估計不同時，底部可能還沒填滿，所以最多再排兩次。
    for (let pass = 0; pass < 3; pass++) {
      const [first, top] = find(node.scrollTop - MARGIN);
      const [last, lastTop] = find(node.scrollTop + node.clientHeight + MARGIN, first, top);
      for (const [index, row] of rows) {
        if (index >= first && index <= last) continue;
        // 焦點在捲走的列裡面時留給清單，才能繼續用鍵盤捲動。
        const focused = row.contains(document.activeElement);
        row.dispatchEvent(new Event("kit-remove"));
        row.remove();
        rows.delete(index);
        if (focused) node.focus({ preventScroll: true });
      }
      const added: number[] = [];
      let next: Element = after;
      for (let index = last; index >= first; index--) {
        let row = rows.get(index);
        if (!row) {
          row = options.render(index);
          rows.set(index, row);
          node.insertBefore(row, next);
          added.push(index);
        }
        next = row;
      }
      before.style.height = `${top}px`;
      after.style.height = `${sum(last + 1, count)}px`;
      if (hidden()) return;
      let changed = false;
      for (const index of added) {
        const measured = rows.get(index)!.getBoundingClientRect().height;
        changed ||= Math.abs(measured - height(index)) > 0.5;
        heights[index] = measured;
      }
      if (!changed || lastTop > node.scrollTop + node.clientHeight + MARGIN) break;
    }
  };
  node.addEventListener("scroll", draw);
  // 量位置要重新排版，所以停下來才量，不在每一格都做。
  node.addEventListener("scrollend", look);
  // 寬度或倍率改變時，每列的高度都要重量。
  const resized = new ResizeObserver(() => {
    const changed = node.clientWidth !== width;
    width = node.clientWidth;
    if (hidden()) return;
    if (!changed) {
      draw();
      return look();
    }
    heights = [];
    for (const [index, row] of rows) heights[index] = row.getBoundingClientRect().height;
    hold();
  });
  resized.observe(node);

  return Object.assign(node, {
    refresh(next = count, find = (_row: HTMLElement, index: number) => index, keep?: HTMLElement) {
      look();
      // 正在編輯的那一列不能被捲走，所以一定以它為準。
      const from = [...rows].find(([, row]) => row === keep);
      if (from) seen = [{ index: from[0], row: from[1], offset: hidden() ? 0 : topOf(from[1]) }];
      seen = seen.map((item) => ({ ...item, index: find(item.row, item.index) })).filter(({ index }) => index >= 0 && index < next);
      if (next !== count) heights = [];
      count = next;
      rows.forEach((row) => { if (row !== keep) row.remove(); });
      rows.clear();
      if (from) {
        rows.set(seen[0].index, from[1]);
        if (!hidden()) heights[seen[0].index] = from[1].getBoundingClientRect().height;
      }
      hold();
    },
    reveal(index: number) {
      // 還沒顯示過的列只有估計的高度，捲過去量完後目標可能又被推走，所以要重來幾次才會準。
      for (let left = 8; left > 0; left--) {
        let top = 0;
        for (let i = 0; i < index; i++) top += height(i);
        if (top < node.scrollTop) node.scrollTop = top;
        else if (top + height(index) > node.scrollTop + node.clientHeight) node.scrollTop = top + height(index) - node.clientHeight;
        draw();
        const row = rows.get(index);
        if (!row) continue;
        const before = node.scrollTop;
        row.scrollIntoView({ block: "nearest" });
        draw();
        if (node.scrollTop === before) break;
      }
      look();
    },
    measure(row: HTMLElement) {
      remember(row);
      draw();
      look();
    },
  });
}

// ---------- 譯文表格 ----------

export interface TableRow {
  /** 重新整理後用它找回正在編輯和選取的列。 */
  id: string;
  /** 文字在哪裡，例如「書本，第 3 頁」。 */
  where: string;
  text: string;
  translation: string;
  /** 平常顯示的樣子，例如有顏色的文字。沒給時顯示 `text`、`translation`；編輯時一律改成顯示那兩個。 */
  shown?: { text?: string | TipText[]; translation?: string | TipText[] };
  /** 這份譯文的版本，存檔時原樣交回，用來發現別人同時改了同一筆。 */
  version?: number | string;
  /** 顯示在譯文下方的提醒或錯誤。 */
  note?: { kind: "info" | "warning" | "error" | "done"; text: string };
}

export interface TableOptions {
  label: string;
  count: number;
  /** 還沒載入時回傳 `undefined`，該列先顯示「讀取中」。 */
  row(index: number): TableRow | undefined;
  /**
   * 改完一筆，使用者真的改了內容才會呼叫。`version` 是**開始編輯時**的版本，直接當成 `edit_text` 的
   * `base_version`；不要改用現在的版本，否則會蓋掉編輯期間 Agent 交回的譯文。
   */
  onEdit(id: string, translation: string, version?: number | string): void;
  onSelect?(index: number): void;
  /** 沒有任何資料時顯示的說明；每次重新整理都會再問一次。 */
  empty?: () => string;
  font?: "system" | "game";
}

export interface TableControl extends HTMLDivElement {
  /** 選取的列；沒有資料時是 -1。 */
  readonly selected: number;
  /**
   * 資料或筆數變了。選取的列、正在打的字和捲動位置會跟著原來的那一筆走。
   * 編輯框開著但沒改過時，換成新的譯文；那一筆不見時關閉編輯框，改過的字先交給 `onEdit`。
   */
  refresh(count?: number): void;
  select(index: number): void;
  /** 開始編輯目前選取的列。 */
  edit(): void;
  /** 編輯框開著。 */
  readonly editing: boolean;
  /** 編輯框裡有還沒交給 `onEdit` 的修改。 */
  readonly changed: boolean;
  /** 關閉編輯框，改過的字交給 `onEdit`。 */
  commit(): void;
  setFont(font: "system" | "game"): void;
}

/** 開著的編輯框。 */
interface Editor {
  row: HTMLElement;
  id: string;
  box: TextControl<HTMLTextAreaElement>;
  /** 編輯框換掉的那段字，關閉時放回去。 */
  shown: HTMLElement;
  /** 平常顯示的原文，關閉時放回去。 */
  source: HTMLElement;
  /** 開始編輯時的譯文與版本；使用者有沒有改過，是和它比。 */
  start: Pick<TableRow, "translation" | "version">;
  /** 目前資料裡的譯文。 */
  latest: string;
  composing: boolean;
}

/**
 * 譯文對照表格。上下鍵、PageUp、PageDown、Home、End 選列；Enter、F2 或點譯文開始編輯；
 * 編輯中 Enter 儲存並移到下一列，Shift+Enter 換行，Esc 放棄，移開焦點也會儲存。
 */
export function translationTable(options: TableOptions): TableControl {
  let count = options.count;
  let selected = count > 0 ? 0 : -1;
  let selectedId = options.row(selected)?.id;
  let editor: Editor | null = null;
  /** 選字時那一筆不見了：等選完字再用這個筆數重新整理。 */
  let waiting: number | null = null;
  /** 每一列顯示的是哪一筆。 */
  const ids = new WeakMap<Element, string>();
  const id = (index: number) => `kit-row-${index}`;
  const indexOf = (row: Element) => Number(row.id.slice(id(0).length - 1));
  const cell = (column: number, ...children: Node[]) => {
    const node = el("div", { className: "kit-cell", role: "gridcell" }, ...children);
    node.setAttribute("aria-colindex", String(column));
    return node;
  };

  const words = (content: string | TipText[], tone: Tone) => (typeof content === "string" ? text(content, tone, { wrap: true }) : styledText(content, tone));
  const render = (index: number) => {
    const data = options.row(index);
    const node = el("div", { className: "kit-tr", role: "row", id: id(index) });
    node.setAttribute("aria-selected", String(index === selected));
    node.setAttribute("aria-rowindex", String(index + 2));
    if (!data) {
      node.append(cell(1, text("讀取中", "muted")));
      return node;
    }
    ids.set(node, data.id);
    const translation = cell(3, words(data.shown?.translation ?? data.translation, "normal"));
    if (data.note) {
      translation.append(el("div", { className: "kit-message" }, icon(data.note.kind), text(data.note.text, data.note.kind === "info" ? "muted" : data.note.kind, { wrap: true })));
    }
    node.append(cell(1, text(data.where, "muted", { wrap: true })), cell(2, words(data.shown?.text ?? data.text, "soft")), translation);
    return node;
  };
  /** 編輯時原文改成顯示 `text`，看得到要保留的標記。回傳原來顯示的那一段。 */
  const showSource = (row: HTMLElement, data: TableRow) => {
    const shown = row.children[1].firstElementChild as HTMLElement;
    if (data.shown?.text !== undefined) shown.replaceWith(words(data.text, "soft"));
    return shown;
  };
  const list = virtualList({ label: options.label, count, estimate: 19, render, anchor: () => selected, live: () => editor?.row });
  list.role = "grid";
  list.setAttribute("aria-colcount", "3");

  const rowAt = (index: number) => list.querySelector<HTMLElement>(`[id="${id(index)}"]`);
  const describe = () => {
    list.setAttribute("aria-rowcount", String(count + 1));
    if (selected >= 0) list.setAttribute("aria-activedescendant", id(selected));
    else list.removeAttribute("aria-activedescendant");
    empty.hidden = count > 0;
    setText(nothing, options.empty?.() ?? "沒有符合的文字。");
  };
  const select = (index: number) => {
    if (index < 0 || index >= count) return;
    finish(true);
    if (index >= count) return;
    rowAt(selected)?.setAttribute("aria-selected", "false");
    selected = index;
    selectedId = options.row(index)?.id;
    list.reveal(index);
    rowAt(index)?.setAttribute("aria-selected", "true");
    describe();
    options.onSelect?.(index);
  };
  /** 關閉編輯框，回傳還沒交出去的修改。 */
  const close = (keep: boolean): (() => void) | undefined => {
    if (!editor) return;
    const { row, id, box, shown, source, start, latest } = editor;
    editor = null;
    const value = box.input.value;
    const changed = keep && value !== start.translation && value !== latest;
    const focused = box.contains(document.activeElement);
    box.replaceWith(changed ? words(value, "normal") : shown);
    if (!source.parentElement) row.children[1].firstElementChild!.replaceWith(source);
    if (focused) list.focus({ preventScroll: true });
    if (changed) return () => options.onEdit(id, value, start.version);
  };
  const finish = (keep: boolean) => {
    const row = editor?.row;
    close(keep)?.();
    // 編輯框可能很高，關閉後這一列變矮了。
    if (row && rowAt(selected) === row) list.measure(row);
    if (waiting !== null) refresh(waiting);
  };
  const edit = () => {
    const data = options.row(selected);
    const row = rowAt(selected);
    if (!data || !row || editor) return;
    const { translation, version } = data;
    const shown = row.lastElementChild!.firstElementChild as HTMLElement;
    const box = textArea(translation, () => {}, { label: `譯文，原文是：${data.text}`, font: row.closest(".kit-system") ? "system" : "game", rows: 2 });
    const now: Editor = { row, id: data.id, box, shown, source: showSource(row, data), start: { translation, version }, latest: translation, composing: false };
    const mine = (action: () => void) => () => { if (editor === now) action(); };
    editor = now;
    shown.replaceWith(box);
    box.input.focus({ preventScroll: true });
    box.input.setSelectionRange(translation.length, translation.length);
    list.reveal(selected);
    // 捲到看不見時，這一列馬上會拿掉，不能再捲回來。
    row.addEventListener("kit-remove", mine(() => close(true)?.()));
    box.input.addEventListener("blur", mine(() => finish(true)));
    box.input.addEventListener("compositionstart", () => { now.composing = true; });
    box.input.addEventListener("compositionend", () => {
      now.composing = false;
      if (waiting !== null) refresh(waiting);
    });
    box.input.addEventListener("keydown", (event) => {
      // 輸入法選字時的 Enter、Esc 不能當成儲存或放棄。
      if (event.isComposing) return;
      event.stopPropagation();
      if (event.key === "Escape") {
        finish(false);
        // 打了很多行再放棄時，畫面還停在很下面。
        list.reveal(selected);
      } else if (event.key === "Enter" && !event.shiftKey) {
        const next = indexOf(row) + 1;
        finish(true);
        select(next);
      } else return;
      event.preventDefault();
    });
  };
  /** 編輯中的那一列換成新資料：輸入框原封不動，選字、復原和游標才不會中斷。 */
  const update = (now: Editor, index: number) => {
    const fresh = render(index);
    const [where, source, translation] = [...fresh.children];
    const [oldWhere, oldSource, place] = [...now.row.children];
    for (const name of ["id", "aria-rowindex", "aria-selected"]) now.row.setAttribute(name, fresh.getAttribute(name)!);
    oldWhere.replaceWith(where);
    oldSource.replaceWith(source);
    const [shown, ...notes] = [...translation.children];
    [...place.children].slice(1).forEach((note) => note.remove());
    place.append(...notes);
    now.shown = shown as HTMLElement;
    const data = options.row(index)!;
    now.source = showSource(now.row, data);
    now.latest = data.translation;
    if (now.box.input.value !== now.start.translation) return;
    now.start = { translation: data.translation, version: data.version };
    now.box.setValue(data.translation);
  };
  const refresh = (next = count) => {
    // 筆數多，先看原來的位置，不在那裡才整份找。
    let index: Map<string, number> | undefined;
    const same = next === count;
    const find = (wanted: string | undefined, near: number) => {
      // 還沒載入的列不知道是哪一筆，筆數沒變就當成還在原處。
      if (wanted === undefined) return same ? near : -1;
      if (near < next && options.row(near)?.id === wanted) return near;
      if (!index) {
        index = new Map();
        for (let i = 0; i < next; i++) {
          const row = options.row(i);
          if (row) index.set(row.id, i);
        }
      }
      return index.get(wanted) ?? -1;
    };
    const at = find(editor?.id ?? selectedId, selected);
    waiting = editor?.composing && at < 0 ? next : null;
    if (waiting !== null) return;

    const report = at < 0 ? close(true) : undefined;
    count = next;
    selected = at >= 0 ? at : Math.min(Math.max(selected, 0), count - 1);
    selectedId = options.row(selected)?.id;
    if (editor) update(editor, at);
    list.refresh(count, (row, near) => find(ids.get(row), near), editor?.row);
    describe();
    report?.();
  };
  list.addEventListener("keydown", (event) => {
    if (event.target !== list || count === 0) return;
    const page = Math.max(1, Math.floor(list.querySelectorAll(".kit-tr").length / 2));
    const to = { ArrowUp: selected - 1, ArrowDown: selected + 1, PageUp: Math.max(0, selected - page),
      PageDown: Math.min(count - 1, selected + page), Home: 0, End: count - 1 }[event.key];
    if (to !== undefined) select(to);
    else if (event.key === "Enter" || event.key === "F2") edit();
    else return;
    event.preventDefault();
  });

  list.addEventListener("pointerdown", (event) => {
    const row = (event.target as Element).closest(".kit-tr");
    if (event.button === 0 && row && row !== editor?.row) select(indexOf(row));
  });
  list.addEventListener("click", (event) => {
    const place = (event.target as Element).closest(".kit-cell");
    if (place?.matches(".kit-tr > :nth-child(3)") && place.parentElement !== editor?.row) edit();
  });

  const head = el("div", { className: "kit-tr kit-th", ariaHidden: "true" }, text("位置", "muted"), text("原文", "muted"), text("譯文", "muted"));
  const nothing = text("", "muted", { wrap: true });
  const empty = el("div", { className: "kit-empty" }, nothing);
  const node = el("div", { className: "kit-table" }, head, empty, list);
  const setFont = (font: "system" | "game") => {
    finish(true);
    list.classList.toggle("kit-system", font === "system");
    list.refresh();
  };
  describe();
  setFont(options.font ?? "system");
  return Object.defineProperties(Object.assign(node, { select, edit, setFont, refresh, commit: () => finish(true) }), {
    selected: { get: () => selected },
    editing: { get: () => editor !== null },
    changed: { get: () => editor !== null && editor.box.input.value !== editor.start.translation },
  }) as unknown as TableControl;
}
