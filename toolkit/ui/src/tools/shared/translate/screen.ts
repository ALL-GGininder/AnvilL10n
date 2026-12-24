// 主要畫面：進度、譯文表格、確認名稱、建立與匯出。每秒檢查一次，Agent 交回的譯文會自己出現。
import { pickPath, testConnection } from "../../../api";
import * as kit from "../../../kit";
import { agentDialog } from "../agent";
import { claudeRow } from "./claude";
import { keep as keepUnsaved } from "../unsaved";
import {
  type Action, type Edited, type Filter, type Leftover, type NameItem, type Progress, type TextItem, type Workspace, call, codeOf, isDown, isWrite, reason, worded,
} from "./component";
import {
  type Saved, ask, buildDialog, builtDialog, checkedDialog, closeDialogs, conflictDialog, dialogsUnsaved, exportTable, exportedDialog, failed, importTable, movedDialog, notice,
  rejectedDialog, runJob, runningJob, snapshotsDialog,
} from "./dialogs";
import type { Unsaved } from "./later";
import { settingsDialog, tableFont } from "../../map/settings";
import type { Page } from "../../map/start";

/** 每隔多久看一次有沒有變（計畫 4.2）。 */
const POLL_MS = 1000;
/** 元件一次最多給 500 筆。 */
const PAGE = 500;
/** 清單多久還沒更新好，就先在那一列說明。 */
const SLOW_MS = 300;
/** 關閉視窗前，最多等存檔多久。 */
const SAVE_MS = 10_000;

type View = "names" | Filter;
const VIEWS: { value: View; label: string }[] = [
  { value: "names", label: "名稱" }, { value: "all", label: "全部" }, { value: "pending", label: "待翻" },
  { value: "person", label: "待你確認" }, { value: "failed", label: "不合格" }, { value: "skipped", label: "不翻譯" },
];

/** 名稱才有 `name`：沒有標記的原文、用在幾處，是不是同名但單獨翻譯的例外。 */
type Row = kit.TableRow & { name?: { source: string; places: number; separate: boolean } };
const SEPARATE = "同名但單獨翻譯";

const nameRow = (item: NameItem): Row => ({
  name: item, id: item.id, where: `用在 ${item.places} 處${item.separate ? `，${SEPARATE}` : ""}`, version: item.version,
  // 有好幾種樣式時，編輯的是帶標記的寫法，才不會弄丟調整過的樣式。
  text: item.markup ?? item.source, translation: item.marked ?? item.target ?? "",
  shown: { text: item.text_spans ?? item.source, translation: item.translation_spans ?? item.target ?? "" },
  note: item.confirmed ? { kind: "done", text: "已確認" } : item.target ? { kind: "warning", text: "等你確認" } : undefined,
});
const NOTES: Partial<Record<TextItem["status"], "warning" | "error" | "info">> = { person: "warning", failed: "error", skip: "info", unsupported: "info" };
const textRow = (item: TextItem): Row => ({
  ...(item.kind === "name" ? { name: { source: item.text, places: 1, separate: item.separate } } : {}),
  id: item.id, where: item.kind === "name" && item.separate ? `${item.where}（${SEPARATE}）` : item.where, text: item.text, translation: item.translation ?? "", version: item.version,
  shown: { text: item.text_spans ?? undefined, translation: item.translation_spans ?? undefined },
  note: item.reason ? { kind: NOTES[item.status] ?? "info", text: worded(item.reason) } : undefined,
});

/**
 * 讀到一半有人改了就重讀一次；大地圖讀一次要好幾秒，Agent 一直交回時不能沒完沒了，第二次就接著讀完，
 * 下一秒會再更新（`progress` 的版本已經不同）。`onPart`：每多讀到一段就通知一次；回傳 `false` 就不再讀，
 * 結果是 `null`：元件一次只回答一個，不停下來的話，新的篩選要等舊的整份讀完。
 */
async function loadRows(view: View, query: string, onPart: (rows: Row[]) => boolean): Promise<Row[] | null> {
  for (let again = true; ; again = false) {
    const rows: Row[] = [];
    const seen = new Set<string>();
    let offset = 0;
    let revision: number | undefined;
    for (;;) {
      const range = { query, offset, limit: PAGE };
      const { total, items, revision: now } = view === "names"
        ? await call("list_names", range).then((answer) => ({ ...answer, revision: undefined, items: answer.items.map(nameRow) }))
        : await call("list_texts", { ...range, filter: view }).then((answer) => ({ ...answer, items: answer.items.map(textRow) }));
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
const fileName = (name: string): string => name.replace(/[<>:"/\\|?*\u0000-\u001f]/g, "_").replace(/^[. ]+|[. ]+$/g, "") || "地圖";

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

export const mapPage = (map: Workspace, actions: ScreenActions): Page => (panel, tools) => {
  let rows: Row[] = [];
  let progress: Progress | null = null;
  /** 最近一次問到的；和其他進度分開記，因為它變的時候版本不一定會變。 */
  let restoring: Progress["unfinished_restore"] = null;
  let view: View = "all";
  let query = "";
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
  const here: typeof call = async (tool, args) => {
    const moved = () => new Moved(`已經換成別張地圖，沒有對「${map.map_name}」做任何改變。請換回來再試一次。`);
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
    const [wanted, words] = [view, query];
    /** 開始讀之前就存好的，讀到的一定已經包含。 */
    const included = new Map(saved);
    // 平常全部讀完才換掉畫面，捲動時才不會看到空白；還沒有東西可看時，大地圖要讀好幾秒，讀到多少先顯示多少。
    const blank = rows.length === 0;
    const next = await loadRows(wanted, words, (part) => {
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
    if (wanted === "all" && words === "") filters.setCount("all", rows.length);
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
      restoring = now.unfinished_restore;
      drawRestoring();
      drawColors(now.styles === "missing");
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
    kit.toast("換了地圖", "另一個視窗換成了別張地圖，這裡也跟著換。");
  };
  /** 還原沒做完時提醒，關掉主程式再開也看得到。 */
  const reminder = kit.el("div");
  let reminded = "null";
  const drawRestoring = () => {
    // 還原正在執行時也會有這個值，這時不是沒做完。
    const shown = runningJob() ? null : restoring;
    if (JSON.stringify(shown) === reminded) return;
    reminded = JSON.stringify(shown);
    reminder.replaceChildren(...(shown === null ? [] : [kit.row(...(shown.batches
      ? [kit.message("warning", "上次的還原還沒做完：譯文換回去了，中文地圖還是舊的。"), kit.spacer(), kit.button("做完還原", () => built("還原", () => here("build", {})))]
      : [kit.message("warning", "上次的還原沒有做完，用的那份紀錄也損壞了。請另選一份還原。"), kit.spacer(), kit.button("選一份還原", restore)]))]));
  };
  /** 舊的地圖沒有顏色資料，按一下就能補上。 */
  const colors = kit.el("div");
  const drawColors = (isMissing: boolean) => {
    if (!isMissing || runningJob()) return colors.replaceChildren();
    if (colors.childElementCount > 0) return;
    colors.replaceChildren(kit.row(kit.message("info", "這張地圖還沒有顏色資料。補上之後才看得到顏色，名稱的樣式也分配得比較準。"), kit.spacer(), kit.button("補上顏色", addColors)));
  };
  const addColors = async () => {
    try {
      await runJob("補上顏色", () => here("add_styles", {}), "譯文沒有改變。");
      // 已經換到別張地圖時，要說清楚是哪一張。
      if (left) kit.toast("顏色已補上", `「${map.map_name}」的譯文沒有改變。`, 10);
      else kit.toast("顏色已補上", "譯文沒有改變。");
    } catch (error) {
      failed(left ? `「${map.map_name}」沒有補上顏色` : "沒有補上顏色", error);
    }
    await refresh();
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
  const poll = async () => {
    // 切到別的頁籤時不必一直問。元件有問題時也停下來，等使用者按「再試一次」。
    if (panel.isConnected && !panel.hidden && trouble.childElementCount === 0) await (queue = queue.then(() => update(false)));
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
  const filters = kit.filters<View>("篩選", VIEWS, view, (chosen) => show(chosen));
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
    reload();
  };
  const confirmAll = () => act("名稱沒有確認", async () => {
    const { confirmed, stage } = await here("confirm_names", { all: true });
    // 等人處理時 Agent 已經不會再翻，不能叫使用者等它。
    const rest = { names: "其餘的還沒有譯名，請自己填，或等 Agent 翻完。", waiting_for_person: "其餘的 Agent 翻不好，請在「名稱」裡自己填譯名。" }[stage as string];
    if (rest) notice("還有名稱沒確認", kit.message("warning", `確認了 ${confirmed} 個。${rest}`));
    else kit.toast("名稱已確認", "Agent 可以繼續翻其他文字了。");
  });
  const claude = claudeRow({ workspace: map.name, onChange: () => void refresh() });
  const drawProgress = ({ stage, counts, person, names }: Progress) => {
    claude.setStage(stage);
    kit.setText(done, `已翻好 ${counts.translated}／${counts.total}`);
    bar.value = counts.total ? (counts.translated / counts.total) * 100 : 0;
    const waiting = person + counts.failed;
    const step = {
      names: [kit.message("info", `先翻名稱（還差 ${names.total - names.confirmed} 個確認）。可以交給 Agent，也可以自己填。`)],
      waiting_for_person: [kit.message("warning", person > 0 ? "有些名稱 Agent 翻不好，請自己填譯名。全部確認之後才會翻其他文字。" : "名稱都翻好了。確認之後，Agent 才會翻其他文字。"),
        ...(view === "names" ? [] : [kit.button("看名稱", () => { show("names"); drawProgress(progress!); })]), kit.button("全部確認", confirmAll, { tone: "primary" })],
      text: [kit.message("info", `正在翻其他文字，還有 ${counts.pending} 筆。`)],
      done: [waiting > 0 ? kit.message("warning", `Agent 能翻的都翻好了，還有 ${waiting} 筆要由你決定。`) : kit.message("done", "都翻好了，可以建立中文地圖。")],
    }[stage];
    next.replaceChildren(kit.row(...step));
    filters.setCount("names", `${names.confirmed}/${names.total}`);
    filters.setCount("pending", counts.pending);
    filters.setCount("person", person);
    filters.setCount("failed", counts.failed);
    filters.setCount("skipped", counts.skipped);
  };

  // ---------- 下方：選取的這一筆 ----------

  const selected = () => rows[table.selected]?.id;
  const status = async (action: Action) => {
    const id = selected();
    if (id === undefined) return;
    let done = false;
    await act("沒有改變", async () => {
      if (listed === "names" && action === "confirm") await here("confirm_names", { ids: [id] });
      else if ((await here("set_status", { ids: [id], action })).changed === 0) return kit.toast("沒有改變", "這一筆已經是這個狀態，或不能翻譯。");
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
    const asked = [view, query].join();
    await refresh();
    if (left || !ready || stale || rows.length === 0 || [view, query].join() !== asked) return;
    const ids = rows.map((row) => row.id);
    ask("全部交還給 Agent？", `這 ${ids.length} 筆會回到待翻，重新計算次數。目前的譯文會清掉。`, "退回重翻",
      () => void act("沒有退回", () => here("set_status", { ids, action: "release" })));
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
    apart.hidden = !name;
    kit.setText(apart.querySelector<HTMLElement>(".t")!, name?.separate ? "併回同名" : "單獨翻譯");
    // 換了篩選還沒讀完時，`rows` 是別的篩選的，不能整份退回。
    everything.hidden = !["person", "failed"].includes(view) || !ready || rows.length === 0;
  };

  // ---------- 建立、匯出、還原 ----------

  const exportMap = async () => {
    try {
      const zip = map.form !== "folder";
      const path = await pickPath({ kind: "save", title: "匯出中文地圖", name: `${file}-中文${zip ? ".zip" : ""}`, ...(zip ? { extensions: ["zip"] } : {}) });
      if (path === null) return;
      // 選到已有的檔案時，Windows 的視窗已經問過要不要取代。
      exportedDialog(await runJob("匯出地圖", () => here("export", zip ? { path, replace: true } : { path })));
    } catch (error) {
      failed("地圖沒有匯出", error);
    }
  };
  const built = async (title: string, start: () => ReturnType<typeof call<"build">>): Promise<void> => {
    try {
      let leftovers: Leftover[] | null = null;
      // 大地圖要找好幾秒，所以進度留在畫面上。找不到清單不影響已經做好的成品。
      const list = async () => { leftovers = left ? null : await here("check", {}).then((found) => found.leftovers).catch(() => null); };
      const result = await runJob(title, start, "原來的中文地圖沒有改變。", { step: "整理殘留英文清單", run: list });
      // 已經換到別張地圖：匯出會變成那一張，所以只通知。
      if (left) kit.toast(`${title}：完成`, `「${map.map_name}」已經做好，換回這張地圖就可以匯出。`, 10);
      else builtDialog(`${title}：完成`, result, leftovers, () => void exportMap());
    } catch (error) {
      failed(left ? `「${map.map_name}」${title}：沒有完成` : `${title}：沒有完成`, error);
    }
    await refresh();
  };
  const build = () => buildDialog(progress ? progress.counts.total - progress.counts.translated : 0, Boolean(restoring?.batches),
    (batches) => void built("建立中文地圖", () => here("build", batches ? { batches } : {})));
  /** 大地圖要檢查好幾秒，按鈕上要看得出正在做。 */
  const checker = kit.button("檢查", async () => {
    const say = (label: string) => kit.setText(checker.querySelector<HTMLElement>(".t")!, label);
    say("檢查中…");
    await act("沒有檢查", async () => {
      const result = await here("check", {});
      if (!left) checkedDialog(result);
    });
    say("檢查");
  });
  const test = async () => {
    kit.toast("正在測試連線", "通常幾秒就好，最多 45 秒。");
    const { ok, message } = await testConnection("map").catch((error) => ({ ok: false, message: reason(error) }));
    if (ok) kit.toast("Agent 可以連線", message);
    else notice("Agent 不能連線", kit.message("error", message));
  };
  const restore = () => act("不能還原", async () => {
    const { snapshots } = await here("list_snapshots", {});
    if (left) return;
    snapshotsDialog(snapshots, ({ id }) => void built("還原", () => here("restore", { id })));
  });

  const sources = async () => new Map((await loadRows("all", "", () => true))!.map(({ id, text }) => [id, text]));

  // ---------- 版面 ----------

  const search = kit.textField("", (typed) => {
    query = typed.trim();
    reload();
  }, { label: "搜尋", placeholder: "搜尋" });
  /** 正在翻譯時換地圖會停下來，先問。 */
  const choose = () => {
    if (!claude.busy) return actions.onChoose();
    ask("停止翻譯，換地圖？", "Claude 正在翻這張地圖，換地圖會讓它停下來。已經交回的譯文都會留著。", "停止並換地圖", actions.onChoose);
  };
  tools.replaceChildren(
    kit.button("換地圖", choose), kit.button("匯出地圖", () => exportMap()),
    kit.button("設定", () => settingsDialog(actions.onRestart, table.setFont)));
  panel.replaceChildren(kit.screen({
    header: kit.stack(kit.row(map.map_name, kit.stack(done, bar)), next, claude, reminder, colors, trouble),
    left: kit.panel("menu", search, filters, everything, kit.spacer(),
      kit.button("匯出表格", () => act("表格沒有匯出", () => exportTable(file, here))),
      kit.button("匯入表格", () => act("表格沒有匯入", () => importTable(here, sources, () => left, () => void refresh()))),
      checker, kit.button("還原", restore)),
    leftWidth: 122, main: table,
    footer: kit.row(kit.button("連接其他 Agent", () => agentDialog("map")), kit.button("測試連線", () => test()), kit.spacer(), apart, skip, confirm, release,
      kit.button("建立中文地圖", build, { tone: "primary" })),
  }));
  drawButtons();
  const forget = keepUnsaved({
    unsaved: () => table.changed || saving.size > 0 || dialogsUnsaved(),
    save: async () => {
      table.commit();
      await Promise.race([Promise.all([...saving.values()].map(({ done }) => done)), new Promise((late) => setTimeout(late, SAVE_MS))]);
      // 等存檔的結果處理完：清掉 `saving`，該開的彈窗也開了。
      await new Promise((settled) => setTimeout(settled));
    },
  });
  void poll();
  return leave;
};
