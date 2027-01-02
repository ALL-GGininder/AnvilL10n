// 翻譯的主要畫面：進度、譯文表格、確認名稱。每秒檢查一次，Agent 交回的譯文會自己出現。
//
// 地圖和模組共用；不同的地方（用詞、成品、工具列）由 `Flavor` 提供，見 map/work.ts、mods/work.ts。
import { testConnection } from "../../../api";
import * as kit from "../../../kit";
import { agentDialog } from "../agent";
import { isAway } from "../away";
import { claudeRow } from "./claude";
import { keep as keepUnsaved } from "../unsaved";
import {
  type Action, type Call, type Edited, type Filter, type NameItem, type Progress, type TextItem, type Workspace, codeOf, isDown, isWrite, reason, worded,
} from "./component";
import type { Desk, Saved } from "./dialogs";
import { tableFont } from "./font";
import type { Unsaved } from "./later";

/** 一頁畫面。回傳離開時要做的事。 */
export type Page = (panel: HTMLElement, tools: HTMLElement, tab: kit.TabHandle) => () => void;

/** 每隔多久看一次有沒有變（計畫 4.2）。 */
const POLL_MS = 1000;
/** 元件一次最多給 500 筆。 */
const PAGE = 500;
/** 清單多久還沒更新好，就先在那一列說明。 */
const SLOW_MS = 300;
/** 關閉視窗前，最多等存檔多久。 */
const SAVE_MS = 10_000;
const HIDDEN_AGAIN = "裡面有玩家名稱，所以只清掉譯文、遮起來。要重新填，或確定要交給 Agent，按左邊的「有玩家名稱」。";

export type View = "names" | Filter;
const viewsOf = (names: string, isMods: boolean): { value: View; label: string }[] => [
  { value: "names", label: names }, { value: "all", label: "全部" }, { value: "pending", label: "待翻" },
  { value: "person", label: "待你確認" }, { value: "failed", label: "不合格" }, { value: "skipped", label: "不翻譯" },
  ...(isMods ? [] : [{ value: "hidden" as const, label: "有玩家名稱" }]),
];

/** 名稱才有 `name`：沒有標記的原文、用在幾處，是不是同名但單獨翻譯的例外。 */
type Row = kit.TableRow & { name?: { source: string; places: number; separate: boolean }; };
const SEPARATE = "同名但單獨翻譯";

const nameRow = (item: NameItem): Row => ({
  name: item, id: item.id, where: `用在 ${item.places} 處${item.separate ? `，${SEPARATE}` : ""}`, version: item.version,
  // 有好幾種樣式時，編輯的是帶標記的寫法，才不會弄丟調整過的樣式。
  text: item.markup ?? item.source, translation: item.marked ?? item.target ?? "",
  shown: { text: item.text_spans ?? item.source, translation: item.translation_spans ?? item.target ?? "" },
  note: item.confirmed ? { kind: "done", text: "已確認" } : item.target ? { kind: "warning", text: "等你確認" } : undefined,
});
const NOTES: Partial<Record<TextItem["status"], "warning" | "error" | "info">> = { person: "warning", failed: "error", skip: "info", hidden: "info", unsupported: "info" };
const textRow = (item: TextItem): Row => ({
  // 模組的名稱沒有名稱表，但一樣可以單獨翻譯。
  ...(item.kind === "name" || item.type === "mod_name" ? { name: { source: item.text, places: 1, separate: item.separate } } : {}),
  id: item.id, where: item.separate ? `${item.where}（${SEPARATE}）` : item.where, text: item.text, translation: item.translation ?? "", version: item.version,
  shown: { text: item.text_spans ?? undefined, translation: item.translation_spans ?? undefined },
  note: item.reason ? { kind: NOTES[item.status] ?? "info", text: worded(item.reason) } : undefined,
});

/**
 * 讀到一半有人改了就重讀一次；大地圖讀一次要好幾秒，Agent 一直交回時不能沒完沒了，第二次就接著讀完，
 * 下一秒會再更新（`progress` 的版本已經不同）。`onPart`：每多讀到一段就通知一次；回傳 `false` 就不再讀，
 * 結果是 `null`：元件一次只回答一個，不停下來的話，新的篩選要等舊的整份讀完。
 */
async function loadRows(call: Call, view: View, query: string, mod: string | null, onPart: (rows: Row[]) => boolean): Promise<Row[] | null> {
  for (let again = true; ; again = false) {
    const rows: Row[] = [];
    const seen = new Set<string>();
    let offset = 0;
    let revision: number | undefined;
    for (;;) {
      const range = { query, offset, limit: PAGE };
      const { total, items, revision: now } = view === "names"
        ? await call("list_names", range).then((answer) => ({ ...answer, revision: undefined, items: answer.items.map(nameRow) }))
        : await call("list_texts", { ...range, filter: view, ...(mod === null ? {} : { mod }) }).then((answer) => ({ ...answer, items: answer.items.map(textRow) }));
      if (again && revision !== undefined && now !== revision) break;
      revision = now;
      offset += items.length;
      // 接著讀時，前面的列可能往後移，同一筆會再出現一次。
      rows.push(...items.filter(({ id }) => !seen.has(id) && seen.add(id)));
      if (offset >= total || items.length === 0) return rows;
      if (!onPart(rows)) return null;
    }
  }
}

/** 地圖名稱可以有檔名不能用的字元，例如「:」和「?」。 */
const fileName = (name: string): string => name.replace(/[<>:"/\\|?*\u0000-\u001f]/g, "_").replace(/^[. ]+|[. ]+$/g, "") || "譯文";

/** 另一個視窗換了地圖。 */
class Moved extends Error {}

export interface ScreenActions {
  /** 換地圖。 */
  onChoose(): void;
  /** 工作區不見了或換了資料夾，從頭判斷要顯示什麼。 */
  onRestart(): void;
  /** 使用者要重新安裝元件。 */
  onInstall(problem: string): void;
}

/** 給地圖、模組各自的部分使用。 */
export interface Work {
  readonly desk: Desk;
  readonly project: Workspace;
  /** 可以當檔名的名稱。 */
  readonly file: string;
  /** 每次都先確認還是這一個專案。 */
  readonly here: Call;
  /** 已經離開這個專案了。 */
  isLeft(): boolean;
  /** 分頁藏著或視窗縮小了。這時不要呼叫元件，等 `notes` 的 `draw` 下一次被呼叫再做。 */
  isAway(): boolean;
  progress(): Progress | null;
  view(): View;
  /** 換篩選；`mod` 只列這個模組的，`null` 是全部。省略時維持原來的。 */
  show(view: View, mod?: string | null): void;
  /** 做一件會改變資料的事，失敗時說明，再更新畫面。 */
  act(title: string, action: () => Promise<unknown>): Promise<void>;
  /** 使用者自己改了東西，馬上更新，不必通知。 */
  refresh(): Promise<void>;
  /** 等正在存的譯文存好；沒有存成、要先處理時是 `false`。 */
  saved(): Promise<boolean>;
  confirmAll(): void;
  /** 換表格的字型。 */
  setFont(font: "system" | "game"): void;
  /** 先確認可以離開（Claude 正在翻時會停下來）再做。 */
  leaving(action: () => void): void;
}

/** 地圖和模組不同的部分。 */
export interface Flavor {
  /** 上方工具列。 */
  tools(work: Work, actions: ScreenActions): HTMLElement[];
  /** 目前這一步的說明與按鈕。 */
  step(work: Work, now: Progress): HTMLElement[];
  /** 進度下面的提示；每次問到進度就呼叫 `draw`。 */
  notes(work: Work): { nodes: HTMLElement[]; draw(now: Progress): void };
  /** 左下角的按鈕，排在表格的後面。 */
  side(work: Work): HTMLElement[];
  /** 右下角最主要的按鈕；有譯文之後才用主要按鈕的樣子。 */
  main(work: Work): HTMLElement;
}

export const workPage = (desk: Desk, map: Workspace, flavor: Flavor, actions: ScreenActions): Page => (panel, tools) => {
  const { call, words, ask, closeDialogs, conflictDialog, dialogsUnsaved, exportTable, failed, importTable, movedDialog, notice, rejectedDialog } = desk;
  let rows: Row[] = [];
  let progress: Progress | null = null;
  let view: View = "all";
  let query = "";
  let mod: string | null = null;
  /** `rows` 是哪個篩選的；換了篩選，大地圖要讀好幾秒，這段時間還是舊的。 */
  let listed: View = view;
  /** `rows` 就是目前的篩選和搜尋，而且讀完了。 */
  let ready = false;
  /** 上一次沒有讀完，版本沒變也要重讀。 */
  let stale = false;
  let left = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const file = fileName(map.map_name);

  /**
   * 工具一律作用在目前選取的地圖，另一個視窗也可以換掉它，所以每次都要確認還是這一張。
   * 寫入時由元件核對，才不會在確認之後、寫入之前被換掉；只是讀取的先問一次就好。
   */
  const here: Call = async (tool, args) => {
    const moved = () => new Moved(`已經換成別的${words.what}，沒有對「${map.map_name}」做任何改變。請換回來再試一次。`);
    if (left) throw moved();
    if (isWrite(tool)) {
      return call(tool, { ...args, workspace: map.name }).catch((error) => { throw codeOf(error) === "workspace_changed" ? moved() : error; });
    }
    if ((await call("progress", {})).workspace !== map.name) throw moved();
    return call(tool, args);
  };

  // ---------- 表格 ----------

  /** 正在存的譯文：存好之前先顯示打好的字。同一筆又改一次時，排在前一次後面。 */
  const saving = new Map<string, { text: string; done: Promise<Saved> }>();
  /** 自己存好的：大地圖要好幾秒才重讀完，在那之前先用它更新那一列。 */
  const saved = new Map<string, { from: string; item: TextItem }>();
  // 第一次讀完之前只有一列「讀取中」。
  const table = kit.translationTable({
    label: "譯文對照", count: 1, font: tableFont(), empty: () => (ready ? "這裡沒有文字。" : "讀取中…"),
    row: (index) => {
      const row = rows[index];
      const typed = row && saving.get(row.id);
      // 顏色是上一份譯文的，存好才有新的。
      return typed ? { ...row, translation: typed.text, shown: { ...row.shown, translation: undefined } } : row;
    },
    onEdit: (id, translation, version) => void save(id, translation, String(version)),
    onSelect: () => {
      // 讀取時使用者已經選了別筆，就不要再捲走。
      jump = null;
      drawButtons();
    },
  });
  const sourceOf = (id: string) => rows.find((row) => row.id === id)?.text ?? "";
  /** 存一次並回傳結果；同一筆還在存時排在後面。畫面另外更新，不必等它。表格和彈窗都從這裡存，關閉視窗前才等得到。 */
  const attempt = async (id: string, text: string, version: string, keep: boolean, source: string): Promise<Saved> => {
    const before = saving.get(id)?.done;
    const mine = { text, done: (before ?? Promise.resolve()).then(() => store(id, text, version, keep, source)) };
    saving.set(id, mine);
    const result = await mine.done;
    if (saving.get(id) === mine) saving.delete(id);
    if (!left) {
      table.refresh();
      void refresh();
    }
    return result;
  };
  const store = async (id: string, text: string, version: string, keep: boolean, source: string): Promise<Saved> => {
    const moved = { next: (kept: Unsaved = { source, text }) => movedDialog(map.map_name, kept) };
    // 編輯時看到的是上一次存檔之前的版本：那是自己改的，不算別人改過。
    const own = saved.get(id);
    const base = own?.from === version ? own.item.version : version;
    let answer: Edited;
    try {
      answer = await here("edit_text", { id, translation: text, base_version: base, ...(keep ? { keep_simplified: true } : {}) });
    } catch (error) {
      if (left || error instanceof Moved) return moved;
      return { why: reason(error) };
    }
    if ("conflict" in answer) {
      const { mine, theirs, item } = answer;
      return left ? moved : { next: () => conflictDialog(mine, theirs, item, () => void save(id, mine, item.version, keep, source)) };
    }
    const { item, restyled } = answer;
    saved.set(id, { from: version, item });
    rows = rows.map((row) => (row.id === id ? edited(row, item) : row));
    if (restyled && !left) kit.toast("樣式已自動分配", "顏色照原文各段的長短分配。要調整時再點一次譯文，移動裡面的標記。");
    return {};
  };
  const save = async (id: string, text: string, version: string, keep = false, source = sourceOf(id)): Promise<void> => {
    const result = await attempt(id, text, version, keep, source);
    if ("why" in result) rejectedDialog(result.why, source, text, (next, keep) => attempt(id, next, version, keep, source));
    else result.next?.();
  };
  const edited = (row: Row, item: TextItem): Row => ({
    ...row, translation: item.translation ?? "", shown: { ...row.shown, translation: item.translation_spans ?? undefined }, version: item.version,
    note: listed === "names" ? { kind: "done", text: "已確認" } : textRow(item).note,
  });

  let turn = 0;
  /** 換了篩選或搜尋，讀完後要捲到這一筆；它不在裡面時回到最上面。`null` 是不用捲。 */
  let jump: string | null = null;
  const load = async () => {
    const mine = ++turn;
    const [wanted, asked, only] = [view, query, mod];
    /** 開始讀之前就存好的，讀到的一定已經包含。 */
    const included = new Map(saved);
    // 平常全部讀完才換掉畫面，捲動時才不會看到空白；還沒有東西可看時，大地圖要讀好幾秒，讀到多少先顯示多少。
    const blank = rows.length === 0;
    const next = await loadRows(call, wanted, asked, only, (part) => {
      if (mine !== turn || left) return false;
      if (!blank) return true;
      rows = [...part];
      listed = wanted;
      table.refresh(rows.length);
      return true;
    }).catch((error) => {
      if (mine === turn) stale = true;
      throw error;
    });
    if (next === null || mine !== turn || left) return;
    [listed, ready, stale] = [wanted, true, false];
    rows = next.map((row) => {
      const own = saved.get(row.id);
      return own && included.get(row.id) !== own ? edited(row, own.item) : row;
    });
    if (!table.editing) for (const [id, own] of included) if (saved.get(id) === own) saved.delete(id);
    // 重新整理時選取的那一筆可能不見，會改選別筆；這不是使用者選的。
    const wantedRow = jump;
    table.refresh(rows.length);
    // 停在原來的位置會看不到選取的列，下面的按鈕卻是對它做。已經開始打字的就不要動。
    if (wantedRow !== null && !table.editing) table.select(Math.max(0, rows.findIndex(({ id }) => id === wantedRow)));
    jump = null;
    // 進度的總數不含不能翻譯的文字，和清單對不起來，所以用清單自己的筆數。
    if (wanted === "all" && asked === "" && only === null) filters.setCount("all", rows.length);
    drawButtons();
  };

  // ---------- 每秒更新 ----------

  const trouble = kit.el("div");
  /** `quiet`：這次的改變是使用者自己做的，不必通知。 */
  const update = async (quiet: boolean) => {
    try {
      const now = await call("progress", {});
      if (left) return;
      trouble.replaceChildren();
      // Agent 之外，另一個視窗也可能換了地圖。
      if (now.workspace !== map.name) return moved();
      notes.draw(now);
      const before = progress;
      // 補上顏色不會改變版本，但文字要重讀才看得到。
      if (before?.revision === now.revision && before.styles === now.styles && !stale) {
        // 存檔被退回，或和原來相同時版本不變，但那一列還顯示著剛才打的字。
        if (quiet) table.refresh(rows.length);
        return;
      }
      // 先讀文字再換上方的數字，兩邊才會一致；第一次沒有舊的數字，先顯示。讀取失敗時不記下，下次會再讀。
      if (!before) drawProgress(now);
      await load();
      if (left) return;
      progress = now;
      drawProgress(now);
      if (before && !quiet) announce(before, now);
    } catch (error) {
      if (!left) report(error);
    }
  };
  const moved = () => {
    leave();
    actions.onRestart();
    kit.toast(`換了${words.what}`, `另一個視窗換成了別的${words.what}，這裡也跟著換。`);
  };
  const announce = (before: Progress, now: Progress) => {
    const good = now.counts.translated - before.counts.translated;
    const bad = now.counts.failed - before.counts.failed;
    if (good > 0 || bad > 0) kit.toast("Agent 交回譯文", [...(good > 0 ? [`${good} 筆合格`] : []), ...(bad > 0 ? [`${bad} 筆不合格`] : [])].join("，"));
  };
  /** 不管為什麼離開，還沒存檔的字都留給使用者複製。 */
  const leave = () => {
    if (left) return;
    left = true;
    clearTimeout(timer);
    claude.leave();
    // 正在打的字先交出來，才不會跟著表格消失；`left` 已經是真的，不會寫進去。
    table.commit();
    forget();
    for (const one of closeDialogs()) movedDialog(map.map_name, one);
  };
  const report = (error: unknown) => {
    if (!isDown(error)) return actions.onRestart();
    // 同一個原因不重畫，否則每秒都會把焦點搶走。
    if (trouble.textContent?.includes(reason(error))) return;
    trouble.replaceChildren(kit.row(kit.message("error", reason(error)), kit.spacer(),
      kit.button("再試一次", () => { trouble.replaceChildren(); void refresh(); }), kit.button("重新安裝", () => actions.onInstall(reason(error)))));
  };
  // 一次只做一件，回答才不會前後顛倒。
  let queue: Promise<void> = Promise.resolve();
  const refresh = () => (queue = queue.then(() => update(true)));
  /** 看不到這一頁：畫面拿掉了、分頁藏著，或視窗縮小。 */
  const unseen = () => !panel.isConnected || isAway(panel);
  /** 看不到的時候，Claude 交回過譯文。 */
  let behind = false;
  /** Claude 每交回一批就呼叫。大地圖重讀一次要好幾秒，看不到時先記下來，回來再讀一次。 */
  const onAccepted = () => {
    if (unseen()) behind = true;
    else void refresh();
  };
  const poll = async () => {
    // 看不到的時候不必一直問。元件有問題時也停下來，等使用者按「再試一次」。
    if (!unseen() && trouble.childElementCount === 0) {
      const quiet = behind;
      behind = false;
      await (queue = queue.then(() => update(quiet)));
    }
    if (!left) timer = setTimeout(() => void poll(), POLL_MS);
  };

  /** 做一件會改變資料的事，再更新畫面。 */
  const act = async (title: string, action: () => Promise<unknown>) => {
    try {
      await action();
    } catch (error) {
      failed(title, error);
    }
    // 不等清單重讀：大地圖要好幾秒，等的話按鈕這段時間都沒有反應。
    void refresh();
  };

  // ---------- 上方：進度與下一步 ----------

  const done = kit.text("", "done");
  const bar = kit.progress("翻譯進度", 0);
  const next = kit.el("div");
  const filters = kit.filters<View>("篩選", viewsOf(words.names, desk.kind === "mods"), view, (chosen) => show(chosen));
  const reload = () => {
    jump = selected() ?? "";
    ready = false;
    if (rows.length === 0) table.refresh();
    drawButtons();
    void load().catch(report);
  };
  const show = (chosen: View) => {
    view = chosen;
    filters.setValue(chosen);
    drawHidden();
    reload();
  };
  /** 大部分的地圖沒有，所以有的時候才顯示。正在看的時候填完了也先留著，才知道自己在哪裡。 */
  const drawHidden = (count = progress?.counts.hidden ?? 0) => {
    if (desk.kind === "mods") return;
    filters.setCount("hidden", count);
    filters.setShown("hidden", view === "hidden" || count > 0);
  };
  drawHidden();
  const confirmAll = () => act(`${words.names}沒有確認`, async () => {
    const { confirmed, stage } = await here("confirm_names", { all: true });
    // 等人處理時 Agent 已經不會再翻，不能叫使用者等它。
    const rest = { names: "其餘的還沒有譯名，請自己填，或等 Agent 翻完。", waiting_for_person: `其餘的 Agent 翻不好，請在「${words.names}」裡自己填譯名。` }[stage as string];
    if (rest) notice(`還有${words.names}沒確認`, kit.message("warning", `確認了 ${confirmed} 個。${rest}`));
    else if (stage === "done") kit.toast(`${words.names}已確認`, "沒有其他要翻的文字了，接下來看上方的說明。", 10);
    else kit.toast(`${words.names}已確認`, "接著按「翻譯其他文字」，或對你的 Agent 說「我確認好了，請繼續」。", 10);
  });
  // 翻譯中、等人確認和翻完時，上面那一排沒有這個按鈕。
  const connect = kit.button("連接其他 Agent", () => agentDialog(desk.kind));
  const claude = claudeRow({ kind: desk.kind, workspace: map.name, onChange: onAccepted, say: notice, onConnect: (shown) => { connect.hidden = shown; } });
  const drawProgress = (now: Progress) => {
    const { stage, counts, person, names } = now;
    claude.setStage(stage);
    kit.setText(done, `已翻好 ${counts.translated}／${counts.total}`);
    // 一筆都還沒翻時，下一步是翻譯，不是建立。
    main.classList.toggle("kit-primary", counts.translated > 0);
    bar.value = counts.total ? (counts.translated / counts.total) * 100 : 0;
    next.replaceChildren(kit.row(...flavor.step(work, now)));
    filters.setCount("names", `${names.confirmed}/${names.total}`);
    filters.setCount("pending", counts.pending);
    filters.setCount("person", person);
    filters.setCount("failed", counts.failed);
    filters.setCount("skipped", counts.skipped);
    drawHidden(counts.hidden ?? 0);
  };

  // ---------- 下方：選取的這一筆 ----------

  const selected = () => rows[table.selected]?.id;
  /** `id` 是按下的那一筆：確認的彈窗開著時，清單可能重讀，選取的會變成別筆。 */
  const status = async (action: Action, id = selected(), allowed = false): Promise<void> => {
    if (id === undefined) return;
    let done = false;
    await act("沒有改變", async () => {
      if (listed === "names" && action === "confirm") await here("confirm_names", { ids: [id] });
      else {
        const { changed, hidden = 0, names = 0 } = await here("set_status", { ids: [id], action, ...(allowed ? { allow_names: true } : {}) });
        if (left) return;
        // 平常的退回只是重翻，這裡卻會把名稱送出去，不能按錯。由元件判斷，畫面上的可能還沒更新。
        if (names > 0) {
          return ask("交給 Agent 翻？", "這段文字會連同裡面的名稱一起送給 AI，內容相同的也會。確定那不是玩家的名稱再交出去；不確定時，可以自己填譯文。", "交給 Agent", () => void status(action, id, true));
        }
        if (hidden > 0) kit.toast("已經遮回去了", HIDDEN_AGAIN, 10);
        else if (changed === 0) return kit.toast("沒有改變", "這一筆已經是這個狀態，或不能翻譯。");
      }
      done = true;
    });
    if (!done) return;
    // 大地圖要好幾秒才重讀完，先說已經改了，才不會以為沒有按到。
    const slow = setTimeout(() => {
      rows = rows.map((row) => (row.id === id ? { ...row, note: { kind: "info", text: "已經改了，正在更新清單…" } } : row));
      table.refresh();
    }, SLOW_MS);
    void queue.then(() => clearTimeout(slow));
  };
  /** 同名但意思不同的地方單獨翻譯，或併回去。 */
  const separate = async (): Promise<void> => {
    const row = rows[table.selected];
    if (!row?.name) return;
    if (row.name.separate) return status("join");
    if (row.name.places === 1) return status("separate");
    // 名稱清單把同名的併成一列，要單獨翻譯哪一處得從全部文字裡選。
    search.input.value = query = row.name.source;
    show("all");
    kit.toast("選要單獨翻譯的那一處", "這個名稱用在好幾個地方。選好之後再按一次「單獨翻譯」。", 10);
  };
  const releaseAll = async () => {
    // 清單可能還是改變之前的；退回重翻會清掉譯文，所以先更新到最新。等的時候換了篩選或搜尋就不做。
    const asked = [view, query, mod].join();
    await refresh();
    if (left || !ready || stale || rows.length === 0 || [view, query, mod].join() !== asked) return;
    const ids = rows.map((row) => row.id);
    ask("全部交還給 Agent？", `這 ${ids.length} 筆會回到待翻，重新計算次數。目前的譯文會清掉。`, "退回重翻",
      () => void act("沒有退回", async () => {
        const { hidden = 0 } = await here("set_status", { ids, action: "release" });
        if (hidden > 0) kit.toast(`${hidden} 筆沒有交給 Agent`, HIDDEN_AGAIN, 10);
      }));
  };
  const skip = kit.button("不翻譯", () => status(listed === "skipped" ? "unskip" : "skip"));
  const confirm = kit.button("確認這筆", () => status("confirm"));
  const release = kit.button("退回重翻", () => status("release"));
  const apart = kit.button("單獨翻譯", separate);
  const everything = kit.button("全部退回重翻", releaseAll);
  const drawButtons = () => {
    kit.setText(skip.querySelector<HTMLElement>(".t")!, listed === "skipped" ? "恢復翻譯" : "不翻譯");
    for (const button of [skip, confirm, release]) button.disabled = rows.length === 0;
    const name = rows[table.selected]?.name;
    apart.hidden = !name || (desk.kind === "mods" && listed === "names");
    kit.setText(apart.querySelector<HTMLElement>(".t")!, name?.separate ? "併回同名" : "單獨翻譯");
    // 換了篩選還沒讀完時，`rows` 是別的篩選的，不能整份退回。
    everything.hidden = !["person", "failed"].includes(view) || !ready || rows.length === 0;
  };

  const test = async () => {
    kit.toast("正在測試連線", "通常幾秒就好，最多 45 秒。");
    const { ok, message } = await testConnection(desk.kind).catch((error) => ({ ok: false, message: reason(error) }));
    if (ok) kit.toast("AnvilKit 這邊正常", message, 10);
    else notice("AnvilKit 沒有回應", kit.message("error", message));
  };
  const sources = async () => new Map((await loadRows(call, "all", "", null, () => true))!.map(({ id, text }) => [id, text]));

  // ---------- 版面 ----------

  const search = kit.textField("", (typed) => {
    query = typed.trim();
    reload();
  }, { label: "搜尋", placeholder: "搜尋" });
  /** 正在翻譯時換掉會停下來，先問。 */
  const leaving = (action: () => void) => {
    if (!claude.busy) return action();
    ask(`停止翻譯，換${words.what}？`, `Claude 正在翻${words.one}，換掉會讓它停下來。已經交回的譯文都會留著。`, `停止並換${words.what}`, action);
  };
  const work: Work = {
    desk, project: map, file, here, isLeft: () => left, isAway: unseen, progress: () => progress, view: () => view, act, refresh,
    saved: async () => {
      await settle();
      return !dialogsUnsaved();
    },
    confirmAll: () => void confirmAll(), setFont: table.setFont, leaving,
    show(chosen, only = mod) {
      mod = only;
      show(chosen);
      if (progress) drawProgress(progress);
    },
  };
  const notes = flavor.notes(work);
  const main = flavor.main(work);
  tools.replaceChildren(...flavor.tools(work, actions));
  panel.replaceChildren(kit.screen({
    header: kit.stack(kit.row(map.map_name, kit.stack(done, bar)), next, claude, ...notes.nodes, trouble),
    left: kit.panel("menu", search, filters, everything, kit.spacer(),
      kit.button("匯出表格", () => act("表格沒有匯出", () => exportTable(file, here))),
      kit.button("匯入表格", () => act("表格沒有匯入", () => importTable(here, sources, () => left, () => void refresh()))),
      ...flavor.side(work)),
    leftWidth: 122, main: table,
    footer: kit.row(connect, kit.button("測試連線", () => test()), kit.spacer(), apart, skip, confirm, release,
      main),
  }));
  drawButtons();
  const settle = async () => {
    table.commit();
    await Promise.race([Promise.all([...saving.values()].map(({ done }) => done)), new Promise((late) => setTimeout(late, SAVE_MS))]);
    // 等存檔的結果處理完：清掉 `saving`，該開的彈窗也開了。
    await new Promise((settled) => setTimeout(settled));
  };
  const forget = keepUnsaved({
    // 已經拿掉的畫面沒有東西可以存。
    unsaved: () => panel.isConnected && (table.changed || saving.size > 0 || dialogsUnsaved()),
    save: settle,
  });
  void poll();
  return leave;
};
