// 模組清單：勾選要翻的，下方說明共幾筆、AI 大約要幾批。
import * as kit from "../../kit";
import { type Chosen, type ModItem, reason } from "../shared/translate/component";
import type { Work } from "../shared/translate/screen";

/** 一次最多讀幾個（元件的上限）。 */
const PAGE = 500;
/** 連續勾選時，停下來多久才算一次。 */
const PAUSE_MS = 250;
const TOP = 20;

const loadMods = async ({ here }: Work): Promise<{ items: ModItem[]; include_same: boolean }> => {
  const items: ModItem[] = [];
  for (;;) {
    const part = await here("list_mods", { offset: items.length, limit: PAGE });
    items.push(...part.items);
    if (items.length >= part.total || part.items.length === 0) return { items, include_same: part.include_same };
  }
};

/** 名稱一樣的模組，或看名稱認不出來時，用檔名分辨。 */
const matches = (mod: ModItem, query: string) => [mod.name, mod.id, mod.jar].some((text) => text.toLowerCase().includes(query));

/** `onOnly` 是要只看這個模組的文字；`onChosen` 在換好勾選之後呼叫。 */
export async function modsDialog(work: Work, onOnly: (mod: ModItem) => void, onChosen: () => Promise<void>): Promise<void> {
  const { items, include_same } = await loadMods(work);
  if (work.isLeft()) return;
  // 大整合包要讀一下，這時使用者可能已經切到別的分頁。
  work.desk.later("選擇模組", () => show(work, items, include_same, onOnly, onChosen), { map: true });
}

function show(work: Work, items: ModItem[], include_same: boolean, onOnly: (mod: ModItem) => void, onChosen: () => Promise<void>): void {
  const { desk, here } = work;
  let same = include_same;
  /** 要翻幾筆；0 是不必翻。 */
  const wanting = (mod: ModItem) => mod.missing + (same ? mod.same : 0);
  const chosen = new Set(items.filter((mod) => mod.chosen).map((mod) => mod.id));
  const before = new Set(chosen);
  let shown = items;

  // ---------- 清單 ----------

  const row = (index: number): HTMLElement => {
    const mod = shown[index];
    const wanted = wanting(mod);
    const lines = [
      wanted > 0 ? `缺 ${wanted}／${mod.keys}` : "不缺繁體中文", ...(mod.translated ? [`已翻好 ${mod.translated}`] : []),
      ...(mod.same && !same ? [`${mod.same} 筆附了繁中但還是英文`] : []),
    ].join("．");
    const box = kit.checkbox(mod.name, chosen.has(mod.id), (on) => {
      if (on) chosen.add(mod.id);
      else chosen.delete(mod.id);
      if (picking) later.set(mod.id, on);
      else count();
    });
    // 已經勾選的才能取消；沒有缺的不必勾。
    box.input.disabled = wanted === 0 && !chosen.has(mod.id);
    const only = kit.button("看文字", () => { dialog.close(); onOnly(mod); });
    only.hidden = !before.has(mod.id);
    const node = kit.el("div", { className: "mods-row", role: "listitem" }, kit.el("div", {}, box, kit.text([mod.version, lines].filter(Boolean).join("．"), "muted", { wrap: true })), only);
    node.title = [mod.jar, ...mod.inside].join(" → ");
    return node;
  };
  const list = kit.virtualList({ label: "模組", count: shown.length, estimate: 28, render: row });
  const empty = kit.text("找不到這個模組。", "muted");
  empty.hidden = true;
  const search = kit.textField("", (typed) => {
    const query = typed.trim().toLowerCase();
    shown = items.filter((mod) => matches(mod, query));
    empty.hidden = shown.length > 0;
    list.hidden = shown.length === 0;
    list.refresh(shown.length);
    if (shown.length) list.reveal(0);
  }, { label: "搜尋模組", placeholder: "搜尋模組" });

  // ---------- 算出會有幾筆 ----------

  const said = kit.el("div", { role: "status" });
  let asked = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const ask = async (choice: { ids?: string[]; top?: number; all?: boolean }): Promise<Chosen | null> => {
    const mine = ++asked;
    clearTimeout(timer);
    said.replaceChildren(kit.message("info", "正在計算…"));
    try {
      const result = await here("choose_mods", { ...choice, include_same: same, preview: true });
      if (mine !== asked) return null;
      said.replaceChildren(result.chosen.length === 0 ? kit.message("info", "還沒有選模組。沒選的不會翻，也不會送給 AI。")
        : kit.message("info", `選了 ${result.chosen.length} 個模組，還要翻 ${result.missing} 筆${result.batches ? `，AI 大約要 ${result.batches} 批` : ""}。`));
      return result;
    } catch (error) {
      if (mine === asked) said.replaceChildren(kit.message("error", reason(error)));
      return null;
    }
  };
  /** 勾選改變了，停一下再算。 */
  const count = () => {
    clearTimeout(timer);
    timer = setTimeout(() => void ask({ ids: [...chosen] }), PAUSE_MS);
  };
  /** 正在等元件算「全部」這類的結果。這時不能按「確定」，否則存到的是按之前的勾選。 */
  let picking = 0;
  let turn = 0;
  /** 等的時候使用者又點了哪幾個，算好之後照樣套用。 */
  const later = new Map<string, boolean>();
  const waitFor = (mine: number) => {
    picking = mine;
    ok.disabled = mine > 0;
  };
  /** 要選哪幾個由元件決定，和實際翻的才會一致。 */
  const pick = async (choice: { top?: number; all?: boolean }) => {
    const mine = ++turn;
    waitFor(mine);
    later.clear();
    const result = await ask(choice);
    if (mine !== turn) return;
    waitFor(0);
    if (!result) return;
    chosen.clear();
    for (const id of result.chosen) chosen.add(id);
    for (const [id, on] of later) {
      if (on) chosen.add(id);
      else chosen.delete(id);
    }
    list.refresh();
    if (later.size > 0) count();
  };
  const none = () => {
    turn++;
    waitFor(0);
    chosen.clear();
    list.refresh();
    void ask({ ids: [] });
  };

  const spare = items.reduce((sum, mod) => sum + mod.same, 0);
  const again = kit.checkbox(`附了繁中、內容卻還是英文的也要翻（共 ${spare} 筆）`, same, (on) => {
    same = on;
    list.refresh();
    if (!picking) count();
  });
  const ok = kit.button("確定", () => save(), { tone: "primary" });
  const save = async () => {
    try {
      await here("choose_mods", { ids: [...chosen], include_same: same });
      dialog.close();
      await onChosen();
      await work.refresh();
    } catch (error) {
      said.replaceChildren(kit.message("error", reason(error)));
    }
  };
  const dialog: HTMLDialogElement = desk.boundDialog({
    title: "選擇要翻譯的模組", wide: true,
    body: [
      kit.row(search, kit.button(`缺最多的 ${TOP} 個`, () => pick({ top: TOP })), kit.button("全部", () => pick({ all: true })), kit.button("都不選", none)),
      list, empty, ...(spare > 0 ? [again] : []), said,
    ],
    actions: [kit.button("取消", () => dialog.close()), ok],
  });
  dialog.addEventListener("close", () => clearTimeout(timer));
  list.refresh();
  void ask({ ids: [...chosen] });
}
