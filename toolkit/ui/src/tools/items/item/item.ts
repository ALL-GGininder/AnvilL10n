// 物品的畫面（T2 負責）。
//
// `../shared/draft.ts` 是編輯中的物品，這個資料夾的其他檔案各是畫面的一塊。指令語法與說明框的內容都由 Rust 決定。
// 村民商人和生怪磚也用這個畫面設定物品，見 `lend`。
import { type Item, type Preview, type Span, describeItem, itemCatalog, parseItem } from "../../../api";
import * as kit from "../../../kit";
import { pickGame } from "../../shared/game";
import { confirmDialog, importDialog, notesDialog } from "../shared/dialogs";
import { type Draft, type Form, blanks, clean, isTouched, itemLabel, lines, notes, plainText, previewer, written } from "../shared/draft";
import { enchantmentPanel } from "./enchantments";
import { itemForm } from "./form";
import { itemModel } from "./model";
import { library } from "../shared/library";
import { type Page, type Shell, itemSearch, kindMenu, output, pageMenu, pictures, reasonOf } from "../shared/shell";

const FIRST_ITEM = "iron_sword";
const FORMS: Form[] = ["command", "argument", "stack_snbt"];

export interface ItemPage extends Page {
  /** 譯名和圖示來自哪個遊戲版本。 */
  source(): string;
  /** 借給其他畫面設定一個物品。`done` 收到設定好的物品，取消時是 `null`；之後恢復原來編輯的內容。 */
  lend(item: Item, title: string, done: (item: Item | null) => void): void;
}

export async function itemPage(shell: Shell): Promise<ItemPage> {
  const { version } = shell;
  const draft: Draft = {
    item: { id: FIRST_ITEM }, version, selector: "@p", form: "command",
    catalog: await itemCatalog(version), native: await describeItem(FIRST_ITEM, version).catch(() => null),
  };
  const read = () => draft;

  // ---------- 中央 ----------

  const model = itemModel();
  const tip = kit.tooltipBox([]);
  const missing = kit.el("div");
  const drop = kit.dropTarget(model, { hint: "放開以加上附魔", onDrop: (id) => enchantments.drop(id) });

  const itemName = () => draft.native?.name ?? draft.item.id.replace(/^minecraft:/, "");
  const drawModel = () => void model.show(draft.native?.look ?? null, pictures(draft.catalog), itemName());

  // ---------- 底部 ----------

  const show = (answer: Preview) => {
    const problems = form.problems();
    // 欄位打到一半時，回答裡的指令用的是舊值，不能拿出來。
    const now = problems.length === 0 ? answer : { ...answer, built: null, errors: [...problems, ...answer.errors] };
    tip.setLines(now.tooltip.lines.map((line) => line.map(scrambled)));
    tip.hidden = now.tooltip.lines.length === 0;
    const words = tip.hidden ? "說明框已隱藏。" : now.tooltip.missing;
    missing.hidden = !words;
    missing.replaceChildren(kit.text(words ?? "", "muted", { wrap: true }));
    model.setGlint(now.tooltip.glint);
    // 只和其他輸出方式有關的提醒不用出現。借給別的畫面時，指令由那個畫面輸出，用的是實體寫法。
    const all = notes(now, draft.catalog).filter(({ code }) => (code === "use_command_block" ? !lent && draft.form === "command"
      : code !== "no_stack_form" || lent || draft.form === "stack_snbt"));
    bottom.show(written(now.built, draft.form), all);
    // 打到一半的欄位還是舊值，這時交回去，使用者會以為改好了。
    if (complete) complete.disabled = problems.length > 0;
    form.mark(now);
  };
  const preview = previewer(read, show, (reason) => bottom.fail(reason));

  // ---------- 左側與右側 ----------

  const refresh = () => {
    enchantments.draw();
    preview.refresh();
  };
  const change = (changes: Partial<Draft["item"]>) => {
    draft.item = { ...draft.item, ...changes };
    refresh();
  };
  const enchantments = enchantmentPanel(read, (id, level) => {
    const others = Object.entries(draft.item.enchantments ?? {}).filter(([other]) => other.replace(/^minecraft:/, "") !== id);
    change({ enchantments: Object.fromEntries(level === null ? others : [...others, [id, level]]) });
  }, (enchantments) => change({ enchantments }));
  const form = itemForm(read, change, (changes) => {
    Object.assign(draft, changes);
    preview.refresh();
  });

  const search = itemSearch(() => ({ version: draft.version, at: pictures(draft.catalog) }), (id) => {
    // 換物品時保留其他設定。
    draft.item = { ...draft.item, id };
    reload();
  });

  const notice = kit.el("div");
  const place = kit.el("div");
  let label = "";
  const drawSource = () => {
    const { source } = draft.catalog;
    const found = "game" in source;
    const now = found ? "物品" : "用英文 ID 搜尋";
    // 搜尋欄重新放進畫面會失去焦點，正在打的字就不見了，所以有變才換。
    if (label !== now) place.replaceChildren(kit.field(label = now, search));
    notice.hidden = found;
    if (found) return;
    notice.replaceChildren(kit.stack(
      kit.message("warning", source.missing.game ? "讀不到中文譯名" : "找不到 Minecraft"),
      kit.text("物品圖示和中文搜尋需要讀取你電腦上的遊戲。現在可以用英文 ID 搜尋，指令照常產生。", "soft", { wrap: true }),
      kit.text(source.missing.reason, "muted", { wrap: true }),
      kit.button("選擇遊戲資料夾", () => chooseGame(), { tone: "primary" })));
  };
  const chooseGame = async () => {
    try {
      await pickGame();
    } catch (error) {
      kit.toast("不能使用這個資料夾", reasonOf(error), 10);
    }
  };

  /** 物品、版本或遊戲換了：重新取得清單與原版數值，再重畫全部欄位。 */
  let turn = 0;
  let loading: Promise<void> | undefined;
  const reload = () => {
    menu.sync();
    draft.version = shell.version;
    return (loading = load().catch((error) => bottom.fail(reasonOf(error))));
  };
  const load = async () => {
    const mine = ++turn;
    const { version, item: { id } } = draft;
    const [catalog, native] = await Promise.all([itemCatalog(version), describeItem(id, version).catch(() => null)]);
    // 等的時候又換了一次。
    if (mine !== turn) return;
    Object.assign(draft, { catalog, native });
    draw();
  };
  const draw = () => {
    drawSource();
    search.setValue(itemName());
    form.draw();
    drawModel();
    refresh();
  };

  // ---------- 箭頭選單與重置 ----------

  const restore = (item: Draft["item"], selector = "@p") => {
    Object.assign(draft, { item, selector });
    return reload();
  };
  const saves = library<Item>({
    kind: "item", title: "物品",
    read: () => ({
      value: clean(draft.item), places: { selector: draft.selector }, form: draft.form, version: draft.version,
      name: (draft.item.custom_name ? plainText(draft.item.custom_name).trim() : "") || itemName(),
    }),
    problems: () => lines(form.problems(), [], draft.catalog, (field) => itemLabel(field, draft.catalog)),
    touched: () => isTouched(draft.item),
    restore({ value, places, form: saved }) {
      // 借給別的畫面時，給誰和輸出方式都不是這裡決定的。
      if (lent) return restore(value, draft.selector);
      draft.form = FORMS.find((known) => known === saved) ?? "command";
      return restore(value, places?.selector ?? "@p");
    },
  });
  const menu = pageMenu(shell, () => importDialog(draft.version, "貼上 /give 指令、物品參數，或 {id:…,count:…}", parseItem, async ({ item, selector, warnings }) => {
    saves.forget();
    await restore(item, selector);
    const said = [...blanks(item), ...notes({ built: { warnings } as Preview["built"], errors: [], tooltip: { lines: [], glint: false } }, draft.catalog)];
    if (said.length > 0) notesDialog("已匯入，請留意", said);
    else kit.toast("已匯入", itemName());
  }), saves);
  const clear = kit.button("重置", () => {
    const reset = () => {
      saves.forget();
      void restore({ id: draft.item.id });
    };
    if (!isTouched(draft.item)) return reset();
    confirmDialog("清除全部設定？", `名稱、附魔和其他設定都會清掉，只留下「${itemName()}」。`, "清除", reset);
  });
  const ready = async () => {
    // 剛換物品或版本時，畫面上還是上一道指令。
    for (let waiting; waiting !== loading;) await (waiting = loading);
    await preview.settled();
  };
  const bottom = output(shell, clear, ready, (value) => (draft.form === "command" && value.length > 256 ? "請貼到指令方塊執行。" : ""));

  // ---------- 借給其他畫面 ----------

  let lent = false;
  let complete: HTMLButtonElement | undefined;
  const kinds = kindMenu(shell, "item");
  const header = kit.el("div", { hidden: true });
  const lend: ItemPage["lend"] = (item, title, done) => {
    const mine = { item: draft.item, selector: draft.selector };
    const back = saves.lend();
    const lending = (on: boolean) => {
      lent = on;
      header.hidden = !on;
      kinds.hidden = on;
      // 借用時這裡的指令沒有用，只留訊息。
      bottom.nodes[1].hidden = on;
      form.setLent(on);
    };
    const finish = (result: Item | null) => {
      lending(false);
      back();
      void restore(mine.item, mine.selector);
      done(result);
    };
    complete = kit.button("完成", () => finish(clean(draft.item)), { tone: "primary" });
    header.replaceChildren(kit.row(kit.text(title, "warning"), kit.spacer(), kit.button("取消", () => finish(null)), complete));
    lending(true);
    void restore(item);
  };

  const node = kit.screen({
    header,
    left: kit.panel("menu", kinds, notice, place, ...form.nodes),
    main: [drop, tip, missing],
    right: enchantments.node,
    corner: menu.node,
    footer: bottom.nodes,
  });
  draw();
  return {
    node, lend, reload: () => void reload(), source: () => pictures(draft.catalog),
    focus: () => (lent ? search.input : kinds).focus({ preventScroll: true }),
  };
}

/** 「亂碼」樣式：遊戲會一直換字，這裡換成一次固定的。 */
function scrambled(span: Span): kit.TipText {
  if (!span.obfuscated) return span;
  const letters = "ABCDEFGHJKLMNOPQRSTUVWXYZ0123456789#$%&";
  return { ...span, text: [...span.text].map((c, i) => (c === " " ? c : letters[(c.codePointAt(0)! * 7 + i * 13) % letters.length])).join("") };
}
