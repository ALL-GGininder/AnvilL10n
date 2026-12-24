// 編輯中的物品。畫面上的每一塊都從這裡讀、往這裡寫。
import { type Built, type Catalog, type Description, type FieldError, type Item, type Notice, type Preview, type Text, previewItem } from "../../../api";

/** 指令的三種寫法：完整指令、只有物品參數、實體裡的寫法（計畫 G3）。 */
export type Form = "command" | "argument" | "stack_snbt";

export interface Draft {
  item: Item;
  version: string;
  selector: string;
  form: Form;
  /** 目標版本的附魔、屬性清單。 */
  catalog: Catalog;
  /** 目前物品的原版數值；這個版本沒有這個物品時是 `null`。 */
  native: Description | null;
}

/** 一段時間內的多次修改只算最後一次，而且一定照順序顯示。`ask` 每次都要讀最新的內容。 */
export function latest<T>(ask: () => Promise<T>, show: (answer: T) => void, fail: (reason: string) => void) {
  let running: Promise<void> | null = null;
  let again = false;
  const run = async () => {
    do {
      again = false;
      try {
        const answer = await ask();
        if (!again) show(answer);
      } catch (error) {
        if (!again) fail(String(error));
      }
    } while (again);
    running = null;
  };
  return {
    refresh() {
      again = true;
      running ??= run();
    },
    /** 等畫面追上最後一次修改。 */
    settled: () => running ?? Promise.resolve(),
  };
}

export const previewer = (read: () => Draft, show: (preview: Preview) => void, fail: (reason: string) => void) => latest(() => {
  const { item, version, selector } = read();
  return previewItem(clean(item), version, selector);
}, show, fail);

const isEmpty = (value: unknown): boolean =>
  value === undefined || value === false || (typeof value === "object" && value !== null && Object.values(value).every((v) => v === undefined));

/** 去掉沒有填的欄位，代表照原版。 */
export function clean(item: Item): Item {
  const lore = [...(item.lore ?? [])];
  while (lore.length > 0 && plainText(lore.at(-1)!) === "") lore.pop();
  const all: Item = { ...item, lore, custom_name: item.custom_name && plainText(item.custom_name) !== "" ? item.custom_name : undefined };
  // `glint` 的 false 有意義：不要發光。
  const entries = Object.entries(all).filter(([key, value]) => key === "id" || (key === "glint" ? value !== undefined : !isEmpty(value)));
  return Object.fromEntries(entries) as unknown as Item;
}

/** 送出時會省略的空白內容；匯入時要告訴使用者。 */
export const blanks = (item: Item): Note[] => [
  ...(item.custom_name && plainText(item.custom_name) === "" ? [{ field: "custom_name", what: "空白的名稱", instead: "要讓名稱看起來是空的，請在「名稱」填一個空格。" }] : []),
  ...((item.lore ?? []).length > 0 && plainText(item.lore!.at(-1)!) === "" ? [{ field: "lore", what: "敘述結尾的空白行", instead: "需要的話，請在那一行填一個空格。" }] : []),
].map(({ field, what, instead }) => ({ kind: "warning", field, text: `${what}沒有保留。${instead}` }));

/** 有沒有改過任何設定。 */
export const isTouched = (item: Item): boolean => Object.keys(clean(item)).some((key) => key !== "id" && !(key === "count" && item.count === 1));

/** 全部的字，不管分成幾段。 */
export const plainText = (value: Text): string => value.text + (value.extra ?? []).map(plainText).join("");

/** 畫面底部的一則訊息。 */
export interface Note { kind: "error" | "warning"; field: string; text: string; /** 提醒的種類，見 Rust 的 `Notice`。 */ code?: string }

const FIELDS: Record<string, string> = {
  id: "物品", count: "數量", custom_name: "名稱", lore: "敘述", enchantments: "附魔", attributes: "屬性加成", max_damage: "耐久上限",
  damage: "損耗", max_stack_size: "堆疊上限", custom_model_data: "自訂模型資料", hidden: "隱藏說明", extra: "其他元件", selector: "給誰",
  "base_stats.attack_damage": "攻擊傷害", "base_stats.attack_speed": "攻擊速度", version: "指令版本",
};

/** 底部只顯示第一則，所以會讓結果和預期不同的提醒要排在前面：一定要換地方貼、有設定被省略。 */
const URGENT = ["use_command_block", "unsupported"];

/** 物品的欄位在畫面上叫什麼。 */
export function itemLabel(field: string, catalog: Catalog): string | undefined {
  const [first, second] = field.split(".");
  if (first === "enchantments") return catalog.enchantments.find((e) => `enchantments.${e.id}` === field.replace("minecraft:", ""))?.name ?? second;
  if (first === "extra") return second;
  if (first === "lore" && second !== undefined) return `敘述第 ${Number(second) + 1} 行`;
  if (first === "attributes") return `第 ${Number(second) + 1} 條屬性加成`;
  return FIELDS[field] ?? FIELDS[first];
}

/** Rust 的訊息用 ID，畫面上其他地方都是譯名。 */
const named = (catalog: Catalog) => ({ field, message }: FieldError) => (field.includes("enchantments.")
  ? catalog.enchantments.reduce((text, { id, name }) => text.replaceAll(`「${id}」`, `「${name}」`), message) : message);

/** 錯誤在前，接著是 `urgent` 的提醒，最後是其他提醒。`label` 是欄位的名稱。 */
export function lines(errors: FieldError[], warnings: Notice[], catalog: Catalog, label: (field: string) => string | undefined, urgent = URGENT): Note[] {
  const line = (kind: Note["kind"]) => (at: FieldError | Notice): Note => {
    const name = at.field === "" ? undefined : label(at.field);
    const message = named(catalog)(at);
    return { kind, field: at.field, text: name === undefined || message.includes(`「${name}」`) ? message : `${name}：${message}`, code: "code" in at ? at.code : undefined };
  };
  const order = ({ code }: Notice) => (urgent.includes(code) ? urgent.indexOf(code) : urgent.length);
  return [...errors.map(line("error")), ...[...warnings].sort((a, b) => order(a) - order(b)).map(line("warning"))];
}

export const notes = (preview: Preview, catalog: Catalog): Note[] =>
  lines(preview.errors, preview.built?.warnings ?? [], catalog, (field) => itemLabel(field, catalog));

export const written = (built: Built | null, form: Form): string => built?.[form] ?? "";
