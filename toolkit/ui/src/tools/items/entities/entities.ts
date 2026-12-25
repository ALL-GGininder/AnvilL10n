// 村民商人與生怪磚共用的骨架：編輯中的內容、指令、匯入、重置，以及兩邊都有的欄位。
import {
  type Catalog, type EntityCatalog, type EntityOptions, type EntityPreview, type FieldError, type Item, type ParsedEntity, type SaveKind, type Text,
  entityCatalog, itemCatalog,
} from "../../../api";
import * as kit from "../../../kit";
import { confirmDialog, importDialog, notesDialog } from "../shared/dialogs";
import { type Note, clean, itemLabel, latest, lines, plainText } from "../shared/draft";
import { library } from "../shared/library";
import { type Kind, type Page, type Shell, Things, kindMenu, output, pageMenu, pictures, reasonOf } from "../shared/shell";

/** 召喚或放置、給予、只有 NBT。 */
type Form = "command" | "give" | "nbt";
const FORMS: Form[] = ["command", "give", "nbt"];
/** 超過聊天欄的指令要貼到指令方塊。 */
const CHAT = 256;
/** 會讓結果和預期不同的排在前面。這兩種指令幾乎都要貼到指令方塊，所以那一則放在它們後面，複製時還會再提醒一次。 */
const URGENT = ["op_only", "no_trades", "may_take_job", "may_level_up", "no_weapon", "min_over_max", "experimental", "unsupported", "ignored", "over_stack", "exact_cost", "use_command_block"];
/** Rust 端用 32 位元整數記錄這些數字。 */
const MOST = 2_147_483_647;

/** 畫面的一部分可以拿到的東西。 */
export interface Editor<T> {
  read(): T;
  /** 改了內容：更新指令。欄位的樣子不變，要重畫時自己呼叫 `draw`。 */
  change(changes: Partial<T>): void;
  readonly things: Things;
  /** 物品的附魔與屬性清單。 */
  catalog(): Catalog;
  lists(): EntityCatalog;
  where(): { version: string; at: string };
  readonly fields: Fields;
  /** 切到物品畫面完整設定一個物品。 */
  edit(item: Item, title: string, done: (item: Item) => void): void;
}

/** 畫面的三塊，內容由村民商人和生怪磚各自決定。 */
export interface View {
  left: HTMLElement[];
  main: HTMLElement;
  right: HTMLElement;
  /** 內容整個換了：重畫全部。 */
  draw(): void;
  /** 欄位在畫面上叫什麼。不認得的是 `undefined`。 */
  label(field: string): string | undefined;
  /** 出錯的欄位畫紅框。 */
  mark(errors: FieldError[]): void;
}

export interface EntityKind<T> {
  kind: Kind;
  /** 畫面上的稱呼，例如「村民商人」。 */
  title: string;
  /** `command` 是召喚或放置，`give` 是給予的物品。 */
  forms: Record<"command" | "give", string>;
  first(): T;
  clean(value: T): T;
  preview(value: T, version: string, options: EntityOptions): Promise<EntityPreview>;
  parse(command: string, version: string): Promise<ParsedEntity<T>>;
  /** 匯入欄位裡的提示。 */
  example: string;
  view(editor: Editor<T>): View;
  /** 存檔時建議的名稱。 */
  suggest(value: T, things: Things): string;
}

/** 預設放在上面一格：從指令方塊執行時，才不會把它自己蓋掉。 */
const ABOVE = "~ ~1 ~";

export function entityPage<T extends object>(shell: Shell, type: EntityKind<T>): Page {
  let value = type.first();
  let options: EntityOptions = { position: ABOVE, selector: "@p" };
  let form: Form = "command";
  let catalog: Catalog = { enchantments: [], attributes: [], source: { missing: { reason: "", game: true } } };
  let lists: EntityCatalog = { professions: [], biomes: [], effects: [] };

  const where = () => ({ version: shell.version, at: pictures(catalog) });
  const things = new Things(where);
  const refresh = () => preview.refresh();
  const fields = new Fields(refresh);

  // ---------- 底部 ----------

  const label = (field: string) => ({ position: "座標", selector: "給誰", version: "指令版本" })[field] ?? view.label(field);
  /** 只和其他輸出方式有關的提醒不用出現。 */
  const matters = ({ code }: Note) => (code === "op_only" ? form === "give" : code !== "use_command_block" || form === "command");
  const show = ({ built, errors }: EntityPreview) => {
    // 欄位打到一半時，回答裡的指令用的是舊值，不能拿出來。
    const all = [...fields.problems(), ...errors];
    const said = lines(all, built?.warnings ?? [], catalog, label, URGENT).filter(matters).map((note) => ({ ...note, text: things.translate(note.text) }));
    bottom.show(all.length > 0 || !built ? "" : built[form], said);
    const reason = (name: string) => all.find((e) => e.field === name)?.message ?? null;
    position.setInvalid(reason("position"));
    selector.setInvalid(reason("selector"));
    view.mark(all);
  };
  /** 只送出目前輸出方式用得到的；看不到的欄位打錯了，不能擋住指令。 */
  const used = (): EntityOptions => ({ position: form === "command" ? options.position : ABOVE, selector: form === "give" ? options.selector : "@p" });
  const preview = latest(() => type.preview(type.clean(value), shell.version, used()), show, (reason) => bottom.fail(reason));

  // ---------- 左側共用的欄位 ----------

  const position = kit.textField(ABOVE, (typed) => { options = { ...options, position: typed }; refresh(); }, { label: "座標", placeholder: ABOVE });
  const selector = kit.textField("@p", (typed) => { options = { ...options, selector: typed.trim() }; refresh(); }, { label: "給誰" });
  const places = { command: kit.field("座標", position), give: kit.field("給誰", selector) };
  const drawForm = () => {
    places.command.hidden = form !== "command";
    places.give.hidden = form !== "give";
  };
  const forms = kit.dropdown<Form>([{ value: "command", label: type.forms.command }, { value: "give", label: type.forms.give }, { value: "nbt", label: "只有 NBT" }], form, (next) => {
    form = next;
    drawForm();
    refresh();
  }, "輸出：");

  // ---------- 內容 ----------

  const editor: Editor<T> = {
    read: () => value,
    change(changes) {
      value = { ...value, ...changes };
      refresh();
    },
    things, where, fields, catalog: () => catalog, lists: () => lists,
    edit: (item, title, done) => shell.edit(item, title, done),
  };
  const view = type.view(editor);

  let turn = 0;
  let loading: Promise<void> | undefined;
  const reload = () => {
    menu.sync();
    things.clear();
    return (loading = load().catch((error) => bottom.fail(reasonOf(error))));
  };
  const load = async () => {
    const mine = ++turn;
    const { version } = shell;
    const [items, entities] = await Promise.all([itemCatalog(version), entityCatalog(version)]);
    // 等的時候又換了一次。
    if (mine !== turn) return;
    [catalog, lists] = [items, entities];
    draw();
  };
  const draw = () => {
    fields.clear();
    position.setValue(options.position);
    selector.setValue(options.selector);
    drawForm();
    view.draw();
    refresh();
  };
  const restore = (next: T, places: Partial<EntityOptions> = {}) => {
    value = next;
    options = { position: places.position ?? ABOVE, selector: places.selector ?? "@p" };
    draw();
  };

  // ---------- 箭頭選單與重置 ----------

  const isFresh = () => JSON.stringify(type.clean(value)) === JSON.stringify(type.clean(type.first()));
  const saves = library<T>({
    kind: type.kind as SaveKind, title: type.title,
    read: () => ({ value: type.clean(value), places: { position: options.position, selector: options.selector }, form, version: shell.version, name: type.suggest(value, things) }),
    problems: () => lines(fields.problems(), [], catalog, label),
    touched: () => !isFresh(),
    restore(saved) {
      form = FORMS.find((known) => known === saved.form) ?? "command";
      forms.setValue(form);
      restore(saved.value, saved.places ?? {});
    },
  });
  const menu = pageMenu(shell, () => importDialog(shell.version, type.example, type.parse, ({ value: read, position, selector, warnings }) => {
    saves.forget();
    restore(read, { position, selector });
    if (warnings.length > 0) notesDialog("已匯入，請留意", lines([], warnings, catalog, label, URGENT));
    else kit.toast("已匯入", type.title);
  }), saves);
  const clear = kit.button("重置", () => {
    const reset = () => {
      saves.forget();
      restore(type.first());
    };
    if (isFresh()) return reset();
    confirmDialog("清除全部設定？", `目前的${type.title}會變回剛打開的樣子。`, "清除", reset);
  });
  const ready = async () => {
    for (let waiting; waiting !== loading;) await (waiting = loading);
    await preview.settled();
  };
  const bottom = output(shell, clear, ready, (text) => (form !== "nbt" && text.length > CHAT ? "請貼到指令方塊執行。" : ""));

  const kinds = kindMenu(shell, type.kind);
  const node = kit.screen({
    left: kit.panel("menu", kinds, ...view.left, kit.text("輸出", "muted"), forms, places.command, places.give),
    main: view.main, right: view.right, corner: menu.node, footer: bottom.nodes,
  });
  void reload();
  return { node, reload: () => void reload(), focus: () => kinds.focus({ preventScroll: true }) };
}

// ---------- 數字欄 ----------

/** 打到一半、還不能用的欄位。內容裡仍是上一次能用的數字，所以這時不能輸出指令。 */
export class Fields {
  #problems = new Map<string, string>();

  constructor(private readonly refresh: () => void) {}

  /** 選取的東西換了，欄位會重畫成能用的數字，原來的問題要一起清掉。 */
  clear(prefix = ""): void {
    const gone = [...this.#problems.keys()].filter((field) => field.startsWith(prefix));
    gone.forEach((field) => this.#problems.delete(field));
    if (gone.length > 0) this.refresh();
  }
  problems(): FieldError[] { return [...this.#problems].map(([field, message]) => ({ field, message })); }

  /** 數字欄。`field` 是錯誤的欄位路徑，用函式是因為選取的東西會換。範圍以外的仍然交給 Rust 說明原因。 */
  number(label: string, field: () => string, apply: (value: number | undefined) => void, options: { placeholder?: string; min?: number; max?: number; whole?: boolean; step?: number } = {}): kit.NumberControl {
    const { min = 0, max = MOST, whole = true, step, placeholder = "照原版" } = options;
    const accept = (reason: string | null) => {
      if (reason === null) this.#problems.delete(field());
      else this.#problems.set(field(), reason);
      node.setInvalid(reason);
      return reason === null;
    };
    const node = kit.numberField(undefined, (value) => {
      const reason = value === undefined ? null : whole && !Number.isInteger(value) ? "要填整數。請去掉小數點後面的數字。"
        : value < min ? `至少是 ${min}。` : value > max ? `最多 ${max}。` : null;
      // 物品沒有變，但是底部的訊息和指令要跟著換。
      if (accept(reason)) apply(value);
      else this.refresh();
    }, { label, min, max, step, placeholder, onBroken: () => {
      accept("這裡只能填數字。請改成數字，或清空。");
      this.refresh();
    } });
    return node;
  }
}

// ---------- 兩邊都有的內容 ----------

export const heading = (title: string) => kit.text(title, "muted");

/** 沒有對應欄位的 NBT。`read` 是目前的內容。 */
export function extraEditor(read: () => Record<string, string>, change: (extra: Record<string, string>) => void, example: string): { node: HTMLElement; draw(): void } {
  const node = kit.stack();
  const draw = () => node.replaceChildren(
    ...Object.entries(read()).map(([key, raw]) => kit.entry(key, "", raw.length > 60 ? `${raw.slice(0, 60)}…` : raw, () => edit(key, raw))),
    kit.button("新增 NBT", () => edit("", "")));
  const edit = (from: string, raw: string) => {
    let [key, text] = [from, raw];
    const at = [...node.children].indexOf(document.activeElement as Element);
    const finish = (add: boolean) => {
      const { [from]: _, ...next } = read();
      if (add) next[key.trim()] = text;
      box.close();
      change(next);
      draw();
      (node.children[Math.max(0, Math.min(at, node.childElementCount - 1))] as HTMLElement).focus({ preventScroll: true });
    };
    const said = kit.el("div");
    const check = () => {
      const taken = key.trim() !== from && key.trim() in read();
      said.replaceChildren(...(taken ? [kit.message("error", `已經有「${key.trim()}」了。請改原來那一項，或換別的名稱。`)] : []));
      ok.disabled = taken || key.trim() === "" || text.trim() === "";
    };
    const ok = kit.button("套用", () => finish(true), { tone: "primary" });
    const box: HTMLDialogElement = kit.dialog({
      title: from === "" ? "新增 NBT" : from,
      body: [
        kit.field("名稱", kit.textField(key, (typed) => { key = typed; check(); }, { placeholder: example.split("=")[0] })), said,
        kit.field("內容（SNBT）", kit.textArea(text, (typed) => { text = typed; check(); }, { rows: 3, placeholder: example.split("=")[1] })),
        kit.text("內容照原文輸出，不核對。", "muted", { wrap: true })],
      actions: [...(from === "" ? [] : [kit.button("移除", () => finish(false))]), kit.button("取消", () => box.close()), ok],
    });
    check();
  };
  return { node, draw };
}

/** 重畫 `node` 裡面時，焦點留在同一個欄位；按鈕重做過，就找字相同的那一顆。 */
export function keepFocus(node: HTMLElement, redraw: () => void): void {
  const focused = document.activeElement as HTMLElement | null;
  const inside = focused !== null && focused !== node && node.contains(focused);
  redraw();
  if (!inside) return;
  const again = node.contains(focused) ? focused : [...node.querySelectorAll("button")].find((b) => b.textContent === focused.textContent && !b.disabled);
  (again ?? node).focus({ preventScroll: true });
}

/** 幾個開關。`value` 是目前的內容，鍵是欄位。 */
export function flags<K extends string>(list: [key: K, label: string][], change: (key: K, on: boolean) => void): { nodes: kit.CheckboxControl[]; draw(value: Partial<Record<K, unknown>>): void } {
  const nodes = list.map(([key, label]) => kit.checkbox(label, false, (on) => change(key, on)));
  return { nodes, draw(value) { list.forEach(([key], i) => nodes[i].setChecked(Boolean(value[key]))); } };
}

/** 物品設定了什麼，用在還沒打開完整編輯的地方。 */
export function summary(item: Item): string {
  const { id: _, count: __, custom_name, lore = [], enchantments = {}, ...rest } = clean(item);
  const parts = [
    ...(custom_name ? [`「${plainText(custom_name)}」`] : []), ...(lore.length > 0 ? ["敘述"] : []),
    ...(Object.keys(enchantments).length > 0 ? [`附魔 ${Object.keys(enchantments).length} 種`] : []),
    ...(Object.keys(rest).length > 0 ? ["其他設定"] : [])];
  return parts.join("、");
}

/** 去掉沒有填的欄位：空的文字、關閉的開關、空的清單。 */
export function tidy<T extends object>(value: T): T {
  const empty = (v: unknown) => v === undefined || v === false || v === null || (typeof v === "object" && Object.keys(v as object).length === 0);
  return Object.fromEntries(Object.entries(value).filter(([, v]) => !empty(v))) as T;
}
export const named = (name: Text | undefined): Text | undefined => (name && plainText(name) !== "" ? name : undefined);

/** 物品裡面的欄位，例如 `trades.0.buy.count` 去掉前面之後的 `count`。 */
export const inside = (rest: string, catalog: Catalog): string => {
  const label = rest === "" ? undefined : itemLabel(rest, catalog);
  return label ? `的「${label}」` : "";
};
