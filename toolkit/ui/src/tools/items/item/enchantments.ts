// 右側的附魔清單，以及設定等級的彈窗。
import { type Enchantment, bestEnchantments } from "../../../api";
import * as kit from "../../../kit";
import type { Draft } from "../shared/draft";
import { confirmDialog } from "../shared/dialogs";
import { levelText } from "../shared/labels";
import { reasonOf } from "../shared/shell";

/** 指令的格式上限；超過時遊戲會拒絕。 */
const MOST = 255;
const short = (id: string) => id.replace(/^minecraft:/, "");

/** 已套用的附魔，ID 一律去掉 `minecraft:`。 */
const applied = ({ item }: Draft) => Object.entries(item.enchantments ?? {}).map(([id, level]) => ({ id: short(id), level }));

const find = (draft: Draft, id: string): Enchantment =>
  draft.catalog.enchantments.find((e) => e.id === id) ?? { id, name: id, max_level: MOST, curse: false, exclusive: [] };

/** 和已套用的哪些附魔互斥。 */
const conflicts = (draft: Draft, enchantment: Enchantment): string[] => applied(draft)
  .map(({ id }) => find(draft, id))
  .filter((other) => other.id !== enchantment.id && (enchantment.exclusive.includes(other.id) || other.exclusive.includes(enchantment.id)))
  .map((other) => `「${other.name}」`);

/** 仍然可以套用的提醒。 */
function reminders(draft: Draft, enchantment: Enchantment, level?: number): string[] {
  const against = conflicts(draft, enchantment);
  return [
    ...(against.length > 0 ? [`原版不能和${against.join("、")}並存，但用指令仍可套用。`] : []),
    ...(level !== undefined && level > enchantment.max_level && level <= MOST
      ? [`原版最高 ${levelText(enchantment.max_level)}，超過的部分只有用指令才拿得到。`] : []),
  ];
}

/** 不能用「一鍵最高附魔」的原因；可以用時是 `null`。 */
function noBest({ item, native, catalog }: Draft): string | null {
  if (short(item.id) === "enchanted_book") return "附魔書不能一鍵加滿：生存模式做不出放了全部附魔的書。";
  const curses = new Set(catalog.enchantments.filter((e) => e.curse).map((e) => e.id));
  return native?.enchantments.some((e) => !curses.has(e.id)) ? null : "這個物品在原版沒有可以用的附魔。";
}

export interface EnchantmentPanel {
  node: HTMLElement;
  draw(): void;
  /** 拖到物品上：直接加上原生最高等級；已經有的就改等級。 */
  drop(id: string): void;
}

/** `replace` 一次換掉全部的附魔。 */
export function enchantmentPanel(
  read: () => Draft, set: (id: string, level: number | null) => void, replace: (all: Record<string, number>) => void,
): EnchantmentPanel {
  const list = kit.scrollArea("附魔清單");
  const best = kit.button("一鍵最高附魔", () => applyBest().catch((error) => kit.toast("不能加上附魔", reasonOf(error), 10)));
  best.title = "加上原版最高等級的附魔。不能並存的，照「設定」裡的優先順序選。";
  const reason = kit.el("div");
  let drawn: unknown[] = [];

  const row = (enchantment: Enchantment) => {
    const draft = read();
    const level = applied(draft).find(({ id }) => id === enchantment.id)?.level;
    const node = kit.enchantRow({
      name: enchantment.name, level: level === undefined ? undefined : levelText(level),
      warning: reminders(draft, enchantment, level).join("\n") || undefined,
      onClick: () => edit(enchantment, level), drag: enchantment.id,
    });
    node.dataset.id = enchantment.id;
    return node;
  };
  const draw = () => {
    const draft = read();
    // 只有這幾項會影響清單；打名稱時不必重畫。換物品或版本後，清單和原版數值要等一下才到。
    const parts = [draft.item.id, draft.item.enchantments, draft.catalog, draft.native];
    if (parts.every((part, i) => part === drawn[i])) return;
    drawn = parts;
    const native = new Set(draft.native?.enchantments.map((e) => e.id));
    const known = new Set(draft.catalog.enchantments.map((e) => e.id));
    // 匯入的指令可能有其他版本或資料包的附魔，要看得到才能移除。
    const foreign = applied(draft).filter(({ id }) => !known.has(id)).map(({ id }) => find(draft, id));
    const usable = draft.catalog.enchantments.filter((e) => native.has(e.id));
    const others = draft.catalog.enchantments.filter((e) => !native.has(e.id));
    const why = noBest(draft);
    best.disabled = why !== null;
    reason.replaceChildren(...(why ? [kit.text(why, "muted", { wrap: true })] : []));
    const { scrollTop } = list;
    const focused = (document.activeElement as HTMLElement | null)?.closest<HTMLElement>(".kit-enchant")?.dataset.id;
    list.replaceChildren(
      ...[...foreign, ...usable].map(row),
      ...(others.length > 0 && usable.length > 0 ? [kit.text("其他附魔", "ink")] : []),
      ...others.map(row));
    list.scrollTop = scrollTop;
    if (focused) list.querySelector<HTMLElement>(`[data-id="${CSS.escape(focused)}"]`)?.focus({ preventScroll: true });
  };

  /** 現在的附魔會被換掉時先問；只是再加上別的就不用。 */
  const applyBest = async () => {
    const { item: { id }, version } = read();
    const next = await bestEnchantments(id, version);
    // 等的時候換了物品或版本。
    if (read().item.id !== id || read().version !== version) return;
    const now = applied(read());
    const named = (known: string, level: number) => `${find(read(), known).name} ${levelText(level)}`;
    const removed = now.filter((e) => next[e.id] === undefined).map((e) => named(e.id, e.level));
    const changed = now.filter((e) => next[e.id] !== undefined && next[e.id] !== e.level).map((e) => `${named(e.id, e.level)} → ${levelText(next[e.id])}`);
    if (removed.length + changed.length === 0) {
      if (now.length === Object.keys(next).length) return kit.toast("已經是最高附魔");
      return replace(next);
    }
    const detail = [...(removed.length > 0 ? [`移除：${removed.join("、")}`] : []), ...(changed.length > 0 ? [`改等級：${changed.join("、")}`] : [])];
    confirmDialog("換成最高附魔？", detail.join("\n"), "換成最高附魔", () => replace(next));
  };

  const edit = (enchantment: Enchantment, current?: number) => {
    let level: number | undefined = current ?? enchantment.max_level;
    const problem = () =>
      level === undefined ? "請填等級。"
        : !Number.isInteger(level) || level < 1 ? "等級要是 1 以上的整數。"
          : level > MOST ? `等級超過 ${MOST}，遊戲會拒絕這道指令。` : null;
    const input = kit.numberField(level, (next) => { level = next; check(); }, {
      min: 1, max: MOST, buttons: true, label: "等級",
      // 不擋下的話會套用上一個數字。
      onBroken: () => { level = NaN; check(); },
    });
    const said = kit.stack();
    const check = () => {
      const wrong = problem();
      input.setInvalid(wrong);
      apply.disabled = wrong !== null;
      said.replaceChildren(...(wrong ? [kit.message("error", wrong)] : []),
        ...reminders(read(), enchantment, level).map((line) => kit.message("warning", line)));
      said.hidden = said.childElementCount === 0;
    };
    const finish = (next: number | null) => {
      box.close();
      set(enchantment.id, next);
    };
    const apply = kit.button("套用", () => finish(level!), { tone: "primary" });
    input.input.addEventListener("keydown", (event) => {
      if (event.key !== "Enter" || event.isComposing) return;
      // 彈窗關閉後焦點會回到清單，不擋下的話，同一次 Enter 又會按下那一列。
      event.preventDefault();
      if (problem() === null) finish(level!);
    });
    const box: HTMLDialogElement = kit.dialog({
      title: enchantment.name, icon: kit.bookIcon(),
      body: [input, kit.text(`原生最高 ${levelText(enchantment.max_level)}，指令最高 ${MOST}。`, "muted"), said],
      actions: [
        ...(current === undefined ? [] : [kit.button("移除", () => finish(null))]),
        kit.button("取消", () => box.close()), apply],
      onClose: () => list.querySelector<HTMLElement>(`[data-id="${CSS.escape(enchantment.id)}"]`)?.focus({ preventScroll: true }),
    });
    input.input.select();
    check();
  };

  return {
    node: kit.panel("container", "附魔", best, reason, list),
    draw,
    drop(id) {
      const enchantment = find(read(), id);
      const level = applied(read()).find((e) => e.id === id)?.level;
      if (level === undefined) set(id, enchantment.max_level);
      else edit(enchantment, level);
    },
  };
}
