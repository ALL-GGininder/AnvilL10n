// 存檔：存起來、重新開啟、改名、刪除，以及把存好的物品放進交易和裝備格（P4-U1）。
import {
  type Item, type LibraryError, type Places, type SaveKind, type Saved, type SavedRow,
  deleteSave, listSaves, loadSave, renameSave, showInFolder, storeSave,
} from "../../../api";
import * as kit from "../../../kit";
import { confirmDialog, notesDialog } from "./dialogs";
import type { Note } from "./draft";

const reasonOf = (error: unknown): string =>
  (typeof error === "string" ? error : (error as { message?: string } | null)?.message ?? "發生沒有預期的錯誤，請再試一次。");
const isTaken = (error: unknown): error is LibraryError & { kind: "exists" } => (error as Partial<LibraryError> | null)?.kind === "exists";
const failed = (title: string, error: unknown): void => notesDialog(title, [{ kind: "error", field: "", text: reasonOf(error) }]);
const when = (time: string): string => {
  const date = new Date(time);
  return Number.isNaN(date.getTime()) ? "" : date.toLocaleString("zh-TW", { dateStyle: "medium", timeStyle: "short" });
};

/** 一個畫面要存什麼、怎麼放回去。 */
export interface Storable<T> {
  kind: SaveKind;
  /** 畫面上的稱呼，例如「村民商人」。 */
  title: string;
  read(): { value: T; places: Places; form: string; version: string; /** 還沒取過名稱時的建議。 */ name: string };
  /** 打到一半的欄位；有的話不能存，否則存到的是舊的數字。 */
  problems(): Note[];
  /** 目前的內容改過，開啟別的會不見。 */
  touched(): boolean;
  restore(saved: Saved<T>): void | Promise<void>;
}

export interface Library {
  save(): void;
  open(): void;
  /** 內容換成別的了，不再沿用剛才的名稱。 */
  forget(): void;
  /** 畫面暫時借給別的內容；回傳還回來時要呼叫的函式。 */
  lend(): () => void;
}

export function library<T>(page: Storable<T>): Library {
  /** 目前的內容是哪一個存檔；再存一次時先填好。 */
  let last = "";
  const save = () => {
    const problems = page.problems();
    if (problems.length > 0) return notesDialog("還不能存檔，請先改好這些欄位", problems);
    const { name: suggested, ...content } = page.read();
    nameDialog("存檔", last || suggested, "存檔", async (name, replace) => {
      await storeSave(page.kind, { name, ...content }, replace);
      last = name.trim();
      kit.toast("已存檔", last);
    });
  };
  const open = () => listDialog<T>(page.kind, `開啟${page.title}`, "開啟", "", true, (saved) => {
    const go = async () => {
      await page.restore(saved);
      last = saved.name;
      const { version } = page.read();
      kit.toast(`已開啟「${saved.name}」`, saved.version === version ? "" : `存檔時的版本是 ${saved.version}，現在用 ${version} 輸出。不能用的設定會列在下面。`, 8);
    };
    if (!page.touched()) return void go();
    confirmDialog("開啟存檔？", `目前的${page.title}還沒存檔的修改會不見。`, "開啟", () => void go());
  });
  return {
    save, open,
    forget() { last = ""; },
    lend() {
      const mine = last;
      last = "";
      return () => { last = mine; };
    },
  };
}

/** 選一個存好的物品。交出去的是複本，之後改存檔不會影響它。 */
export const pickItem = (onPick: (item: Item) => void): void =>
  listDialog<Item>("item", "從存檔選", "放進去", "放進去的是複本，之後改存檔不會影響這裡。", false, ({ value }) => onPick(structuredClone(value)));

/** 輸入名稱。`store` 遇到同名的存檔時先問要不要取代。 */
function nameDialog(title: string, start: string, action: string, store: (name: string, replace: boolean) => Promise<void>): void {
  let name = start;
  const said = kit.el("div", { role: "alert" });
  const run = async (replace: boolean): Promise<void> => {
    said.replaceChildren();
    try {
      await store(name, replace);
      box.close();
    } catch (error) {
      if (!isTaken(error)) return said.replaceChildren(kit.message("error", reasonOf(error)));
      confirmDialog(`已經有「${error.name}」了`, "取代之後，原來的內容就找不回來。想兩個都留著，請按取消，再換一個名稱。", "取代", () => void run(true));
    }
  };
  const field = kit.textField(name, (typed) => {
    name = typed;
    ok.disabled = typed.trim() === "";
  }, { label: "名稱" });
  const ok = kit.button(action, () => run(false), { tone: "primary", disabled: start.trim() === "" });
  field.input.addEventListener("keydown", (event) => {
    if (event.key !== "Enter" || event.isComposing || ok.disabled) return;
    event.preventDefault();
    ok.click();
  });
  const box: HTMLDialogElement = kit.dialog({ title, body: [kit.field("名稱", field), said], actions: [kit.button("取消", () => box.close()), ok] });
  field.input.select();
}

/** 存檔的清單。`manage` 時可以改名、刪除；`note` 是清單上方的說明。 */
function listDialog<T>(kind: SaveKind, title: string, action: string, note: string, manage: boolean, onOpen: (saved: Saved<T>) => void): void {
  let rows: SavedRow[] = [];
  let at = 0;
  const list = kit.scrollArea("存檔");
  const chosen = (): SavedRow | undefined => rows[at];
  const draw = () => {
    const focused = list.contains(document.activeElement) && document.activeElement !== list;
    list.replaceChildren(...(rows.length === 0 ? [kit.text("還沒有存檔。在箭頭選單按「存檔」，就會出現在這裡。", "soft", { wrap: true })]
      : rows.map((row, i) => {
        const node = kit.entry(row.name, row.version ?? "", row.problem ?? when(row.saved_at ?? ""), () => { at = i; draw(); }, { selected: i === at });
        node.addEventListener("dblclick", () => { if (!ok.disabled) ok.click(); });
        return node;
      })));
    const now = list.children[at] as HTMLElement | undefined;
    if (rows.length > 0) now?.scrollIntoView({ block: "nearest" });
    if (focused) now?.focus({ preventScroll: true });
    ok.disabled = !chosen() || chosen()!.problem !== null;
    rename.disabled = ok.disabled;
    remove.disabled = show.disabled = !chosen();
  };
  /** 重新讀取；`file` 是讀完要選取的那一個。 */
  const load = async (file?: string) => {
    try {
      rows = await listSaves(kind);
    } catch (error) {
      rows = [];
      box.close();
      return failed("讀不到存檔", error);
    }
    const found = rows.findIndex((row) => row.file === file);
    at = found >= 0 ? found : Math.max(0, Math.min(at, rows.length - 1));
    draw();
  };
  const ok = kit.button(action, async () => {
    try {
      const saved = await loadSave<T>(kind, chosen()!.file);
      box.close();
      onOpen(saved);
    } catch (error) {
      failed("不能開啟這個存檔", error);
      await load();
    }
  }, { tone: "primary", disabled: true });
  const rename = kit.button("改名", () => {
    const { file, name } = chosen()!;
    nameDialog("改名", name, "改名", async (next, replace) => load(await renameSave(kind, file, next, replace)));
  });
  const remove = kit.button("刪除", () => {
    const { file, name } = chosen()!;
    confirmDialog(`刪除「${name}」？`, "會移到資源回收筒，需要時可以從那裡還原。", "刪除", () => void deleteSave(kind, file).catch((error) => failed("沒有刪除", error)).then(() => load()));
  });
  const show = kit.button("在資料夾顯示", () => showInFolder(chosen()!.path).catch((error) => failed("不能開啟資料夾", error)));
  // 先畫一次：還不能用的按鈕要先關掉，彈窗才不會把焦點放在上面。
  draw();
  const box: HTMLDialogElement = kit.dialog({
    title, wide: true,
    body: [...(note ? [kit.text(note, "muted", { wrap: true })] : []), list, ...(manage ? [kit.columns(rename, remove, show)] : [])],
    actions: [kit.button("取消", () => box.close()), ok],
  });
  // 讀好之後焦點移到選取的那一個，可以直接用鍵盤操作；這時已經按了別的就不動。
  const start = document.activeElement;
  void load().then(() => { if (rows.length > 0 && document.activeElement === start) (list.children[at] as HTMLElement).focus({ preventScroll: true }); });
}
