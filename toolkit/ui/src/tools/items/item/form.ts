// 左側的參數。
import type { AttributeModifier, FieldError, Item, Preview } from "../../../api";
import * as kit from "../../../kit";
import type { Draft, Form } from "../shared/draft";
import { OPERATIONS, SLOTS, amountText, fromShown, toShown } from "../shared/labels";
import { loreEditor, textLine } from "../shared/texts";

export interface ItemForm {
  /** 由上往下的欄位。 */
  nodes: HTMLElement[];
  /** 換了物品、版本，或匯入之後，把全部欄位換成目前的內容。 */
  draw(): void;
  /** 打到一半、還不能用的欄位。物品裡仍是上一次能用的內容，所以這時不能輸出指令。 */
  problems(): FieldError[];
  /** 在出錯的欄位畫紅框。 */
  mark(preview: Preview): void;
  /** 借給其他畫面設定物品時，和 `/give` 有關的欄位沒有用，要藏起來。 */
  setLent(lent: boolean): void;
}

/** 隱藏說明的選項；`null` 是整個說明框。 */
const HIDABLE: [string | null, string][] = [[null, "隱藏整個說明框"], ["enchantments", "隱藏附魔"], ["attribute_modifiers", "隱藏屬性"], ["unbreakable", "隱藏「無法破壞」"]];
const short = (id: string) => id.replace(/^minecraft:/, "");
/** Rust 端用 32 位元整數記錄這些數字。 */
const MOST = 2_147_483_647;
const NOT_NUMBER = "這裡只能填數字。請改成數字，或清空改回原版。";
const list = (typed: string) => typed.split(/[,，]/).map((part) => part.trim()).filter((part) => part !== "");
/** 內容有逗號、引號或前後空白的文字用引號包起來，才分得出是一項還是兩項。 */
export const joinWords = (words: string[]) => words.map((word) => (word === "" || /[,，"]|^\s|\s$/.test(word) ? JSON.stringify(word) : word)).join(", ");
export const splitWords = (typed: string): string[] =>
  [...typed.matchAll(/\s*("(?:[^"\\]|\\.)*"(?=\s*(?:[,，]|$))|[^,，]*)\s*(?:[,，]|$)/g)].flatMap(([, word]) => {
    if (!word.startsWith('"')) return word.trim() === "" ? [] : [word.trim()];
    try { return [JSON.parse(word) as string]; } catch { return [word]; }
  });

export function itemForm(read: () => Draft, change: (changes: Partial<Item>) => void, set: (changes: Partial<Draft>) => void): ItemForm {
  const item = () => read().item;
  const native = () => read().native;
  const heading = (title: string) => kit.text(title, "muted");

  const problems = new Map<string, string>();
  /** 記下或清掉這一欄的問題；沒有問題時是 `true`。 */
  const accept = (field: string, reason: string | null): boolean => {
    if (reason === null) {
      problems.delete(field);
      return true;
    }
    problems.set(field, reason);
    // 物品沒有變，但是底部的訊息和指令要跟著換。
    set({});
    return false;
  };
  /** 整數欄：格式不對的不送出去，直接說明原因。其他限制由 Rust 檢查。 */
  const whole = (field: string, least: number, apply: (value: number | undefined) => void) => (value: number | undefined) => {
    const reason = value === undefined ? null
      : !Number.isInteger(value) ? "要填整數。請去掉小數點後面的數字。"
        : value < least ? `至少是 ${least}。`
          : value > MOST ? `數字太大，最多 ${MOST}。` : null;
    if (accept(field, reason)) apply(value);
  };

  const name = textLine("名稱", undefined, (custom_name) => change({ custom_name }));
  const lore = loreEditor((lines) => change({ lore: lines }));

  const holder = () => kit.stack();
  /** 滑桿的範圍和原版數值跟著物品變，所以換物品時重做。攻擊的兩條還會跟著屬性變，所以分開。 */
  const sliders = holder();
  const durability = holder();
  /** 整組屬性寫在「其他元件」裡（匯入的原文，或整組移除），這裡的欄位都沒有作用。 */
  const overridden = () => Object.keys(item().extra ?? {}).some((id) => short(id) === "attribute_modifiers");
  const drawSliders = () => {
    const base = native()?.base_stats;
    const stat = (label: string, key: "attack_damage" | "attack_speed", max: number, step: number) =>
      // 同一條屬性已經在下面改過時，滑桿顯示的會是錯的數字，再拉也會衝突。
      (item().attributes ?? []).some((a) => short(a.id ?? "") === `base_${key}`) ? kit.text(`${label}：在下面的「屬性加成」設定`, "muted", { wrap: true }) : kit.slider(label, item().base_stats?.[key], (value) => change({ base_stats: { ...item().base_stats, [key]: value } }),
        { min: 0, max, step, fallback: base?.[key] });
    sliders.replaceChildren(...(overridden() ? [] : [stat("攻擊傷害", "attack_damage", 20, 0.5), stat("攻擊速度", "attack_speed", 4, 0.1)]));
  };
  const drawDurability = () => {
    const own = native()?.max_damage;
    durability.replaceChildren(kit.slider("耐久上限", item().max_damage, whole("max_damage", 1, (max_damage) => change({ max_damage })),
      { min: 1, max: Math.max(1000, (own ?? 0) * 2), fallback: own }));
  };
  const unbreakable = kit.checkbox("無法破壞", false, (on) => change({ unbreakable: on }));

  const number = (label: string, field: string, apply: (value: number | undefined) => void, min: number, max: number, placeholder = "照原版") =>
    kit.numberField(undefined, whole(field, min, apply), { label, min, max, placeholder, onBroken: () => accept(field, NOT_NUMBER) });
  const count = number("數量", "count", (value) => change({ count: value ?? 1 }), 1, 9900, "1");
  const damage = number("損耗", "damage", (value) => change({ damage: value }), 0, 1_000_000);
  const stack = number("堆疊上限", "max_stack_size", (value) => change({ max_stack_size: value }), 1, 99);
  const glint = kit.dropdown([{ value: "", label: "照原版" }, { value: "true", label: "發光" }, { value: "false", label: "不發光" }], "",
    (value) => change({ glint: value === "" ? undefined : value === "true" }), "光澤：");

  const hides = HIDABLE.map(([id, label]) => kit.checkbox(label, false, (on) => change(id === null ? { hide_tooltip: on }
    : { hidden: [...(item().hidden ?? []).filter((other) => short(other) !== id), ...(on ? [id] : [])] })));

  /** 清單重做時原來的按鈕會消失，要把焦點還給同一個位置，才能繼續用鍵盤操作。 */
  const redraw = (holder: HTMLElement, opened: number, draw: () => void) => {
    draw();
    const at = Math.min(opened, holder.childElementCount - 1);
    // 從最後一顆「新增」打開的，做完仍然回到「新增」。
    (holder.children[at] as HTMLElement).focus({ preventScroll: true });
  };
  const opener = (holder: HTMLElement) => {
    const at = [...holder.children].indexOf(document.activeElement as Element);
    return at < 0 || at === holder.childElementCount - 1 ? Infinity : at;
  };

  // ---------- 屬性加成 ----------

  const attributes = holder();
  const attributeName = (id: string) => read().catalog.attributes.find((a) => a.id === short(id))?.name ?? short(id);
  const slotName = (slot = "any") => SLOTS.find((s) => s.value === slot)?.label ?? slot;
  const drawAttributes = () => {
    if (overridden()) return attributes.replaceChildren(kit.text("屬性由「其他元件」的 attribute_modifiers 決定。", "muted", { wrap: true }));
    const own = item().attributes ?? [];
    const same = (a: AttributeModifier, b: AttributeModifier) => short(a.attribute) === short(b.attribute) && a.id !== undefined && short(a.id) === short(b.id ?? "");
    const untouched = (native()?.attributes ?? []).filter((n) => !n.hidden && !own.some((a) => same(n, a)));
    const entry = (a: AttributeModifier, detail: string, edit: () => void) =>
      kit.entry(attributeName(a.attribute), amountText(a.amount, a.operation), detail, edit);
    attributes.replaceChildren(
      ...untouched.map((a) => entry(a, `${slotName(a.slot)}（原版）`, () => {
        const { hidden: _, ...copy } = a;
        editAttribute(copy, null, true);
      })),
      ...own.map((a, i) => entry(a, slotName(a.slot), () => editAttribute(a, i))),
      kit.button("新增屬性", () => editAttribute({ attribute: "max_health", amount: 4, operation: "add_value", slot: "any" }, null)));
  };
  /** `at` 是第幾條自己加的；`null` 是新增。原版的只能改數值、算法和部位，改完會取代原來那一條。 */
  const editAttribute = (start: AttributeModifier, at: number | null, fixed = false) => {
    let now = { ...start };
    let shown: number | undefined = toShown(start.amount, start.operation);
    const opened = opener(attributes);
    const said = kit.stack();
    said.hidden = true;
    const check = () => {
      const wrong = shown === undefined ? "請填數值。" : Number.isNaN(shown) ? "數值只能填數字，例如 4 或 -0.5。" : null;
      input.setInvalid(wrong);
      ok.disabled = wrong !== null;
      said.hidden = wrong === null;
      said.replaceChildren(...(wrong ? [kit.message("error", wrong)] : []));
    };
    const input = kit.numberField(shown, (value) => { shown = value; check(); }, { label: "數值", buttons: true, onBroken: () => { shown = NaN; check(); } });
    const finish = (next: AttributeModifier[]) => {
      box.close();
      change({ attributes: next });
      redraw(attributes, opened, drawAttributes);
      drawSliders();
    };
    const save = () => {
      if (shown === undefined || Number.isNaN(shown)) return;
      const done = { ...now, amount: fromShown(shown, now.operation) };
      const own = [...(item().attributes ?? [])];
      if (at === null) own.push(done);
      else own[at] = done;
      finish(own);
    };
    const ok = kit.button("套用", save, { tone: "primary" });
    input.input.addEventListener("keydown", (event) => {
      if (event.key !== "Enter" || event.isComposing) return;
      // 關閉後焦點會回到按鈕，不擋下的話，同一次 Enter 又會按下它。
      event.preventDefault();
      save();
    });
    const names = read().catalog.attributes.map(({ id, name }) => ({ value: id, label: name, ...(name === id ? {} : { note: id }) }));
    if (!names.some((n) => n.value === short(now.attribute))) names.unshift({ value: short(now.attribute), label: short(now.attribute) });
    const box: HTMLDialogElement = kit.dialog({
      title: fixed || at !== null ? attributeName(now.attribute) : "新增屬性",
      body: [
        ...(fixed ? [] : [kit.field("屬性", kit.dropdown(names, short(now.attribute), (attribute) => { now = { ...now, attribute }; }))]),
        kit.field("數值", input), said,
        kit.field("算法", kit.dropdown(OPERATIONS, now.operation, (operation) => { now = { ...now, operation }; })),
        kit.field("部位", kit.dropdown(SLOTS, now.slot ?? "any", (slot) => { now = { ...now, slot }; })),
      ],
      actions: [
        ...(at === null ? [] : [kit.button("移除", () => finish((item().attributes ?? []).filter((_, i) => i !== at)))]),
        kit.button("取消", () => box.close()), ok],
    });
    input.input.select();
  };

  // ---------- 自訂模型資料、其他元件 ----------

  const model = (changes: Item["custom_model_data"]) => {
    const next = Object.entries({ ...item().custom_model_data, ...changes }).filter(([, value]) => value.length > 0);
    change({ custom_model_data: next.length > 0 ? Object.fromEntries(next) : undefined });
  };
  const floats = kit.textField("", (typed) => {
    const numbers = list(typed).map(Number);
    const reason = numbers.some((n) => !Number.isFinite(n)) ? "這裡只能填數字，用逗號分開。" : null;
    floats.setInvalid(reason);
    if (accept("custom_model_data.floats", reason)) model({ floats: numbers });
  }, { label: "自訂模型資料的數字", placeholder: "例如 1001" });
  const strings = kit.textField("", (typed) => model({ strings: splitWords(typed) }), { label: "自訂模型資料的文字", placeholder: "文字，用逗號分開" });

  const extra = holder();
  const drawExtra = () => {
    const all = Object.entries(item().extra ?? {});
    extra.replaceChildren(
      ...all.map(([id, value]) => kit.entry(short(id), "", value === null ? "移除這個元件" : value.length > 60 ? `${value.slice(0, 60)}…` : value, () => editExtra(id, value))),
      kit.button("新增元件", () => editExtra("", "")));
  };
  const editExtra = (id: string, value: string | null) => {
    let [key, raw, removed] = [id, value ?? "", value === null];
    const opened = opener(extra);
    const finish = (add: boolean) => {
      const next = { ...item().extra };
      delete next[id];
      if (add) next[key.trim()] = removed ? null : raw;
      box.close();
      change({ extra: next });
      redraw(extra, opened, drawExtra);
      drawSliders();
      drawAttributes();
    };
    const said = kit.el("div");
    const check = () => {
      const name = short(key.trim());
      const taken = name !== short(id) && Object.keys(item().extra ?? {}).some((other) => short(other) === name);
      said.replaceChildren(...(taken ? [kit.message("error", `已經有「${name}」了。請改原來那一項，或換別的元件。`)] : []));
      ok.disabled = taken || key.trim() === "" || (!removed && raw.trim() === "");
      content.hidden = removed;
    };
    const ok = kit.button("套用", () => finish(true), { tone: "primary" });
    const content = kit.field("內容（SNBT）", kit.textArea(raw, (typed) => { raw = typed; check(); }, { rows: 3, placeholder: "例如 {potion:\"minecraft:healing\"}" }));
    const box: HTMLDialogElement = kit.dialog({
      title: id === "" ? "新增元件" : short(id),
      body: [
        kit.field("元件 ID", kit.textField(key, (typed) => { key = typed; check(); }, { placeholder: "例如 potion_contents" })), said, content,
        kit.checkbox("移除物品原本的這個元件", removed, (on) => { removed = on; check(); }),
        kit.text("內容照原文輸出，不核對欄位。", "muted", { wrap: true })],
      actions: [...(id === "" ? [] : [kit.button("移除", () => finish(false))]), kit.button("取消", () => box.close()), ok],
    });
    check();
  };

  const selector = kit.textField("@p", (typed) => set({ selector: typed.trim() }), { label: "給誰" });
  const form = kit.dropdown<Form>([{ value: "command", label: "完整指令" }, { value: "argument", label: "物品參數" }, { value: "stack_snbt", label: "實體寫法" }],
    "command", (value) => set({ form: value }), "輸出：");

  const giving = [kit.field("給誰", selector), form];

  const fields: [field: string, control: { setInvalid(reason: string | null): void }][] = [
    ["custom_name", name], ["count", count], ["damage", damage], ["max_stack_size", stack], ["custom_model_data.floats", floats],
    ["custom_model_data.strings", strings], ["selector", selector]];

  return {
    nodes: [
      kit.field("名稱", name), kit.field("敘述", lore), sliders, durability, unbreakable,
      kit.columns(kit.field("數量", count), kit.field("損耗", damage), kit.field("堆疊上限", stack)),
      heading("屬性加成"), attributes,
      heading("外觀與說明框"), glint, ...hides,
      kit.field("自訂模型資料", kit.stack(floats, strings)),
      heading("其他元件"), extra,
      ...giving,
    ],
    setLent(lent) { giving.forEach((node) => { node.hidden = lent; }); },
    problems: () => [...problems].map(([field, message]) => ({ field, message })),
    draw() {
      const now = item();
      problems.clear();
      name.setText(now.custom_name);
      lore.setLines(now.lore ?? []);
      drawSliders();
      drawDurability();
      unbreakable.setChecked(now.unbreakable ?? false);
      count.setNumber(now.count ?? 1);
      damage.setNumber(now.damage);
      stack.setNumber(now.max_stack_size);
      glint.setValue(now.glint === undefined ? "" : (String(now.glint) as "true" | "false"));
      HIDABLE.forEach(([id], i) => hides[i].setChecked(id === null ? now.hide_tooltip ?? false : (now.hidden ?? []).some((other) => short(other) === id)));
      floats.setValue((now.custom_model_data?.floats ?? []).join(", "));
      strings.setValue(joinWords(now.custom_model_data?.strings ?? []));
      drawAttributes();
      drawExtra();
      selector.setValue(read().selector);
      form.setValue(read().form);
    },
    mark({ errors }) {
      const reason = (prefix: string) => errors.find(({ field }) => field === prefix || field.startsWith(`${prefix}.`))?.message ?? null;
      for (const [prefix, control] of fields) control.setInvalid(reason(prefix));
      lore.setInvalid((item().lore ?? []).map((_, i) => reason(`lore.${i}`)));
      durability.lastElementChild?.classList.toggle("kit-invalid", reason("max_damage") !== null);
    },
  };
}
