// 物品產生器的畫面（T2 負責）。
//
// `draft.ts` 是編輯中的物品，其他每個檔案是畫面的一塊。指令語法與說明框的內容都由 Rust 決定。
import {
  type Catalog, type Preview, type Span, describeItem, itemCatalog, searchItems, versions,
} from "../../api";
import * as kit from "../../kit";
import { pickGame } from "../game";
import { confirmDialog, importDialog, notesDialog } from "./dialogs";
import { type Draft, isTouched, notes, previewer, written } from "./draft";
import { enchantmentPanel } from "./enchantments";
import { itemForm } from "./form";
import { itemModel } from "./model";
import { pictureUrl } from "./picture";

const FIRST_ITEM = "iron_sword";
const VERSION_KEY = "items-version";
/** 搜尋結果最多列幾個。 */
const LISTED = 40;

const reasonOf = (error: unknown): string => (typeof error === "string" ? error : (error as { message?: string } | null)?.message ?? String(error));
/** 圖示來自哪個遊戲版本；沒有譯名時用最新的正式版。 */
const pictures = ({ source }: Catalog): string => ("game" in source ? source.game.version : "latest");

export const items: kit.Tab = {
  id: "items",
  title: "物品產生器",
  mount(panel) {
    // 主程式沒有回應時也要說明原因，而不是一片空白。
    start(panel).catch((error) => panel.replaceChildren(kit.message("error", `物品產生器沒有載入：${reasonOf(error)}`)));
  },
};

async function start(panel: HTMLElement): Promise<void> {
  const list = (await versions()).toReversed();
  const saved = localStorage.getItem(VERSION_KEY);
  const version = list.find((v) => v.version === saved)?.version ?? list[0].version;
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

  const command = kit.textField("", () => {}, { label: "指令", readOnly: true });
  const said = kit.el("div");
  const copy = kit.button("複製指令", () => void copyCommand(), { tone: "primary" });
  const copyCommand = async () => {
    // 剛換物品或版本時，畫面上還是上一道指令。
    for (let waiting; waiting !== loading;) await (waiting = loading);
    await preview.settled();
    const { value } = command.input;
    if (value === "") return;
    try {
      await navigator.clipboard.writeText(value);
      kit.toast("已複製", draft.form === "command" && value.length > 256 ? "請貼到指令方塊執行。" : "");
    } catch {
      // 讓使用者自己按 Ctrl+C。
      command.input.focus();
      command.input.select();
      kit.toast("沒有複製成功", "指令已經選取，請按 Ctrl+C。");
    }
  };

  const drawSaid = (all: ReturnType<typeof notes>) => {
    const [first] = all;
    if (!first) return said.replaceChildren();
    const more = kit.button(`全部 ${all.length} 則`, () => notesDialog("錯誤與提醒", all));
    said.replaceChildren(all.length === 1 ? kit.message(first.kind, first.text)
      : kit.row(kit.message(first.kind, first.text), kit.spacer(), more));
  };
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
    const text = written(now.built, draft.form);
    command.setValue(text);
    copy.disabled = text === "";
    drawSaid(notes(now, draft.catalog));
    form.mark(now);
  };
  const failed = (reason: string) => {
    command.setValue("");
    copy.disabled = true;
    said.replaceChildren(kit.message("error", reason));
  };
  const preview = previewer(read, show, failed);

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
  });
  const form = itemForm(read, change, (changes) => {
    Object.assign(draft, changes);
    preview.refresh();
  });

  const search = kit.searchField("", {
    label: "物品", placeholder: "例如 iron_sword",
    async search(query) {
      const found = await searchItems(query, draft.version, LISTED);
      const at = pictures(draft.catalog);
      return {
        hits: await Promise.all(found.items.map(async ({ id, name, look }) =>
          ({ value: id, label: name ?? id, note: name ? id : undefined, icon: kit.itemIcon(await pictureUrl(look, at)) }))),
        message: found.total === 0 ? "沒有找到。請換一個比較短的字。" : found.approximate ? "沒有完全符合的，以上是相近的物品。"
          : found.total > found.items.length ? `共 ${found.total} 個，只列出前 ${found.items.length} 個。` : undefined,
      };
    },
    onPick: (id) => void pickItem(id),
  });
  /** 換物品時保留其他設定。 */
  const pickItem = async (id: string) => {
    draft.item = { ...draft.item, id };
    await reload();
  };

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
      kit.button("選擇遊戲資料夾", () => void chooseGame(), { tone: "primary" })));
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
  const reload = () => (loading = load().catch((error) => failed(reasonOf(error))));
  const load = async () => {
    const mine = ++turn;
    const { version, item: { id } } = draft;
    const [catalog, native] = await Promise.all([itemCatalog(version), describeItem(id, version).catch(() => null)]);
    // 等的時候又換了一次。
    if (mine !== turn) return;
    Object.assign(draft, { catalog, native });
    draw();
  };
  addEventListener("gamechange", () => void reload());
  const draw = () => {
    drawSource();
    search.setValue(itemName());
    form.draw();
    drawModel();
    refresh();
  };

  // ---------- 箭頭選單與重置 ----------

  // 大多數版本的狀態相同，所以寫在選單最下面，不必每個都標。
  const inferred = list.filter(({ support }) => support !== "verified").length;
  const some = inferred > 0 && inferred < list.length;
  const groups: kit.OptionGroup<string>[] = [];
  for (const { version, support } of list) {
    if (groups.at(-1)?.label !== major(version)) groups.push({ label: major(version), options: [] });
    groups.at(-1)!.options.push({ value: version, label: version, note: some && support !== "verified" ? "?" : undefined });
  }
  const restore = (item: Draft["item"], selector = "@p") => {
    Object.assign(draft, { item, selector });
    return reload();
  };
  const menu = kit.flyout("",
    kit.button("匯入指令", () => importDialog(draft.version, async ({ item, selector, warnings }) => {
      await restore(item, selector);
      if (warnings.length > 0) notesDialog("已匯入，請留意", notes({ built: { warnings } as Preview["built"], errors: [], tooltip: { lines: [], glint: false } }, draft.catalog));
      else kit.toast("已匯入", itemName());
    })),
    kit.sideMenu(groups, version, (next) => {
      draft.version = next;
      localStorage.setItem(VERSION_KEY, next);
      name();
      void reload();
    }, "指令版本：", some ? "有 ? 的是推定" : inferred ? "以上都是推定" : ""));
  /** 收起來時看不到版本，所以寫在箭頭的名稱裡。 */
  const name = () => menu.setLabel(`功能，指令版本 ${draft.version}`);
  name();
  const clear = kit.button("重置", () => {
    const reset = () => void restore({ id: draft.item.id });
    if (!isTouched(draft.item)) return reset();
    confirmDialog("清除全部設定？", `名稱、附魔和其他設定都會清掉，只留下「${itemName()}」。`, "清除", reset);
  });

  panel.append(kit.screen({
    left: kit.panel("menu", notice, place, ...form.nodes),
    main: [drop, tip, missing],
    right: enchantments.node,
    corner: menu,
    footer: [said, kit.row(clear, command, copy)],
  }));
  draw();
}

/** 大版本：`1.21.4` 是 `1.21`，`26.4.1` 是 `26`。 */
const major = (version: string) => /^(1\.\d+|\d+)/.exec(version)![0];

/** 「亂碼」樣式：遊戲會一直換字，這裡換成一次固定的。 */
function scrambled(span: Span): kit.TipText {
  if (!span.obfuscated) return span;
  const letters = "ABCDEFGHJKLMNOPQRSTUVWXYZ0123456789#$%&";
  return { ...span, text: [...span.text].map((c, i) => (c === " " ? c : letters[(c.codePointAt(0)! * 7 + i * 13) % letters.length])).join("") };
}
