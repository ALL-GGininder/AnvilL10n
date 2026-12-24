// 地圖翻譯的彈窗。
import { pickPath, showInFolder } from "../../../api";
import * as kit from "../../../kit";
import {
  Interrupted, type Built, type Checked, type Exported, type Job, type Leftover, type Problems, type Snapshot, type TextItem,
  call, finish, hasMarks, isSimplified, reason, worded,
} from "./component";
import { type Unsaved, dropWaiting, later, waitingUnsaved } from "./later";

/** 一次最多列幾項，其餘只說數量。 */
const LISTED = 200;

function tell(title: string, body: kit.Child[], calm: boolean): void {
  const box: HTMLDialogElement = kit.dialog({ title, body, calm, actions: [kit.button("關閉", () => box.close())] });
}
/** 說明一件事，只有「關閉」。 */
export const notice = (title: string, ...body: kit.Child[]): void => tell(title, body, false);

export const failed = (title: string, error: unknown): void => later(title, () => tell(title, [kit.message("error", reason(error))], true));

/** 只能用在目前這張地圖的彈窗，和裡面還沒存檔的譯文。 */
const bound = new Map<HTMLDialogElement, () => Unsaved | null>();

function mapDialog(options: kit.DialogOptions, unsaved: () => Unsaved | null = () => null): HTMLDialogElement {
  const box: HTMLDialogElement = kit.dialog({ ...options, onClose: () => bound.delete(box) });
  bound.set(box, unsaved);
  return box;
}

/** 離開這張地圖時呼叫：留著的話，裡面的按鈕會改到別張地圖。回傳還沒存檔的譯文。 */
export function closeDialogs(): Unsaved[] {
  const open = [...bound].filter(([box]) => box.open);
  bound.clear();
  return [...open.flatMap(([box, unsaved]) => {
    const text = unsaved();
    box.close();
    return text ? [text] : [];
  }), ...dropWaiting()];
}

/** 彈窗裡，或還沒顯示的彈窗裡，有沒有還沒存檔的譯文。 */
export const dialogsUnsaved = (): boolean => waitingUnsaved() ||
  // 剛關閉的彈窗還沒收到 `close` 事件，仍在 `bound` 裡。
  [...bound].some(([box, unsaved]) => box.open && unsaved() !== null);

/** 離開了這張地圖，這一筆不能存。把打好的字留給使用者複製。 */
export function movedDialog(map: string, { source, text, more }: Unsaved): void {
  const copyable = (label: string, value: string) => kit.scrollArea(label, kit.textArea(value, () => {}, { label, font: "system", readOnly: true, rows: 3 }));
  tell("這一筆還沒有存檔", [kit.message("warning", `地圖換成了別張，或剛才重新載入，所以沒有寫入。請先複製，回到「${map}」後再貼上。`),
    kit.text(`原文：${source}`, "soft", { wrap: true }),
    copyable("你的譯文", text), ...(more === undefined ? [] : [copyable("從原文改的譯文", more)])], true);
}

export function ask(title: string, detail: string, action: string, onYes: () => void): void {
  const box: HTMLDialogElement = mapDialog({
    title, body: [kit.text(detail, "soft", { wrap: true })],
    actions: [kit.button("取消", () => box.close()), kit.button(action, () => { box.close(); onYes(); }, { tone: "primary" })],
  });
}

const listed = (label: string, lines: string[], tone: kit.Tone = "soft"): HTMLElement =>
  kit.scrollArea(label, ...lines.slice(0, LISTED).map((line) => kit.text(line, tone, { wrap: true })),
    ...(lines.length > LISTED ? [kit.text(`還有 ${lines.length - LISTED} 項。`, "muted")] : []));

/** 做了幾秒才開始顯示時間；很快做完的不必。 */
const SHOW_SECONDS = 3;

let working: string | null = null;
let showJob: (label: string | null, percent?: number) => void = () => {};
/** 背景工作的進度也顯示在頁籤上，彈窗關掉或切到別的工具時還看得到。`null` 是做完了。 */
export const watchJobs = (show: typeof showJob): void => { showJob = show; };
/** 正在做的背景工作，例如「建立中文地圖」。 */
export const runningJob = (): string | null => working;

/**
 * 等背景工作做完，期間顯示進度。關掉視窗不會停止工作。`kept` 說明中途停止時，原來的東西怎麼樣了。
 * `after` 是做完之後、顯示結果之前還要等的事，也算在進度裡。
 */
export async function runJob<Result>(title: string, start: () => Promise<Job<Result>>, kept = "", after?: { step: string; run: () => Promise<void> }): Promise<Result> {
  const said = kit.text("準備中", "soft", { wrap: true });
  const bar = kit.progress(title, 0);
  const box: HTMLDialogElement = mapDialog({ title, body: [said, bar], actions: [kit.button("在背景繼續", () => box.close())] });
  box.dataset.job = "";
  // 元件一次只做一件；已經有別的在做時，這次會被拒絕，不能把它的記號清掉。
  let mine = working === null;
  working ??= title;
  const from = performance.now();
  let step = "準備中";
  // 一個步驟可能要幾十秒，時間會動才看得出沒有當掉。
  const draw = () => {
    const seconds = Math.floor((performance.now() - from) / 1000);
    kit.setText(said, seconds < SHOW_SECONDS ? step : `${step}（已經 ${seconds} 秒）`);
  };
  const ticking = setInterval(draw, 1000);
  try {
    const job = await start();
    mine = true;
    working = title;
    const show = (message: string, percent: number) => {
      step = message;
      draw();
      bar.value = percent;
      showJob(title, percent);
    };
    const result = await finish(job, show);
    if (after) {
      show(after.step, 99);
      await after.run();
    }
    return result;
  } catch (error) {
    if (error instanceof Interrupted) throw new Error(`地圖翻譯做到一半停止了，這次沒有完成。${kept}請再做一次「${title}」。`);
    throw error;
  } finally {
    clearInterval(ticking);
    if (mine) {
      working = null;
      showJob(null);
    }
    box.close();
  }
}

/** 人和 Agent 改到同一筆：兩份都顯示，由人選。關閉視窗等於保留對方的。 */
export function conflictDialog(mine: string, theirs: string | null, item: TextItem, onMine: () => void): void {
  later("這一筆剛才也被改過", () => showConflict(mine, theirs, item, onMine), { map: true, unsaved: { source: item.text, text: mine } });
}

function showConflict(mine: string, theirs: string | null, item: TextItem, onMine: () => void): void {
  const side = (title: string, value: string) =>
    kit.stack(kit.text(title, "muted"), kit.scrollArea(title, kit.text(value || "（還沒翻）", "normal", { wrap: true })));
  const box: HTMLDialogElement = mapDialog({
    title: "這一筆剛才也被改過", wide: true, calm: true,
    body: [
      kit.message("warning", "你編輯的時候，Agent 或另一個視窗交了新的譯文。你的還沒存檔，請選一份。"),
      kit.text(`原文：${item.text}`, "soft", { wrap: true }),
      kit.columns(side("你的譯文", mine), side("對方的譯文", theirs ?? "")),
    ],
    actions: [kit.button("用對方的", () => box.close()), kit.button("用我的", () => { box.close(); onMine(); }, { tone: "primary" })],
  }, () => ({ source: item.text, text: mine }));
}

/** 存檔的結果。`why` 是被退回的原因；否則不必再改，`next` 是接著要做的事，例如開另一個彈窗；`kept` 是彈窗裡全部還沒存檔的字。 */
export type Saved = { why: string } | { next?: (kept?: Unsaved) => void };

/**
 * 沒有存檔時留著使用者打的字，改好再存；再被退回時彈窗留著，只換掉原因。
 * 因為簡體字被退回時，可以確認用字正確，照樣存檔（`keep`）。
 */
export function rejectedDialog(why: string, source: string, text: string, onSave: (text: string, keep: boolean) => Promise<Saved>,
  spare = { other: source, isSource: false }): void {
  later("譯文還沒有存檔", () => showRejected(why, source, text, onSave, spare), { map: true, unsaved: both(source, text, spare) });
}

/** 彈窗裡兩份還沒存檔的字：使用者打的，和從原文改的（沒改過就不算）。 */
function both(source: string, typed: string, { other, isSource }: { other: string; isSource: boolean }): Unsaved {
  const [mine, changed] = isSource ? [other, typed] : [typed, other];
  return { source, text: mine, ...(changed === source ? {} : { more: changed }) };
}

function showRejected(first: string, source: string, text: string, onSave: (text: string, keep: boolean) => Promise<Saved>,
  spare: { other: string; isSource: boolean }): void {
  let typed = text;
  /** 原文和使用者打的字輪流顯示，兩份都留著，按錯了可以換回來。`other` 是沒有顯示的那一份。 */
  let { other, isSource } = spare;
  const kept = () => both(source, typed, { other, isSource });
  let saving = false;
  const problem = kit.el("div", { role: "alert" });
  const area = kit.textArea(text, (next) => { typed = next; }, { label: "譯文", font: "system", rows: 3 });
  const save = async (keep: boolean) => {
    saving = true;
    lock();
    const result = await onSave(typed, keep).catch((error): Saved => ({ why: reason(error) }));
    saving = false;
    if (!("why" in result)) {
      box.close();
      result.next?.(kept());
      return;
    }
    // 存檔中按了 Esc：重新開啟，打好的字才不會不見。
    if (!box.open) return rejectedDialog(result.why, source, typed, onSave, { other, isSource });
    show(result.why);
    lock();
    area.input.focus();
  };
  const cancel = kit.button("放棄修改", () => box.close());
  const keep = kit.button("用字沒錯，照樣存檔", () => save(true));
  const ok = kit.button("存檔", () => save(false), { tone: "primary" });
  const copyLabel = () => (isSource ? "換回我打的字" : "帶入原文");
  const copy = kit.button(copyLabel(), () => {
    [typed, other] = [other, typed];
    isSource = !isSource;
    kit.setText(copy.querySelector<HTMLElement>(".t")!, copyLabel());
    area.setValue(typed);
    area.input.focus();
  });
  const lock = () => {
    for (const button of [cancel, keep, ok, copy]) button.disabled = saving;
    area.input.readOnly = saving;
  };
  const actionsFor = (why: string) => [cancel, ...(isSimplified(why) ? [keep] : []), ok];
  const show = (why: string) => {
    problem.replaceChildren(kit.message("error", why));
    kit.setActions(box, actionsFor(why));
  };
  const box: HTMLDialogElement = mapDialog({
    title: "譯文還沒有存檔", wide: true, calm: true,
    body: [problem, kit.text(`原文：${source}`, "soft", { wrap: true }), kit.scrollArea("譯文", area),
      ...(hasMarks(source) ? [kit.row(kit.text("<1>…</1> 裡是另一種樣式的字，<2/> 是圖示等不能翻的內容，每個都要保留。", "muted", { wrap: true }), kit.spacer(), copy)] : [])],
    actions: [],
    // 存檔中換了地圖時，由存檔的結果說明，才不會說兩次。
  }, () => (saving ? null : kept()));
  show(first);
}

// ---------- 建立、匯出、還原 ----------

const BATCHES = ["語言檔與說明", "資料包文字", "世界存檔", "指令方塊與機關名稱"];

/**
 * `unfinished`：上次還原換好了譯文，但成品沒換上。這時預設用那份紀錄當時選的項目把它做完。
 * `onBuild` 收到 `undefined` 代表不指定，由元件決定：還原沒做完時用當時的，否則是全部。
 */
export function buildDialog(waiting: number, unfinished: boolean, onBuild: (batches?: number[]) => void): void {
  const chosen = new Set(BATCHES.map((_, i) => i + 1));
  let finishing = unfinished;
  const ok = kit.button("建立", () => {
    box.close();
    const all = chosen.size === BATCHES.length;
    onBuild(finishing || (all && !unfinished) ? undefined : [...chosen].sort());
  }, { tone: "primary" });
  const choices = BATCHES.map((name, i) => kit.checkbox(name, true, (on) => {
    if (on) chosen.add(i + 1);
    else chosen.delete(i + 1);
    draw();
  }));
  const draw = () => {
    for (const choice of choices) choice.hidden = finishing;
    ok.disabled = !finishing && chosen.size === 0;
  };
  draw();
  const box: HTMLDialogElement = mapDialog({
    title: "建立中文地圖",
    body: [
      kit.text("每次都從原圖重新建立，原圖不會被修改。第一次可以先只選一項，進遊戲看過沒問題再加。", "soft", { wrap: true }),
      ...(unfinished ? [kit.message("warning", "上次的還原還沒做完。"), kit.checkbox("用當時選的項目做完還原", true, (on) => { finishing = on; draw(); })] : []),
      ...choices,
      ...(waiting > 0 ? [kit.message("warning", `還有 ${waiting} 筆沒翻好，會保留英文。`)] : []),
    ],
    actions: [kit.button("取消", () => box.close()), ok],
  });
}

/** 檢查結果：先說各有幾項，再逐項列出。沒有問題時是空的。 */
function findings({ errors, warnings }: Problems, leftovers: Leftover[], kept: Built["kept_english"] = []): HTMLElement[] {
  const details = [
    ...errors.map((line) => kit.message("error", line)), ...warnings.map((line) => kit.message("warning", line)),
    ...kept.map(({ name, reason }) => kit.message("warning", `「${name}」保留英文：${reason}`)),
    ...leftovers.map(({ file, where, text, reason }) => kit.message("info", `殘留英文「${text}」：${file} ${where}${reason ? `（${reason}）` : ""}`)),
  ];
  if (details.length === 0) return [];
  const parts = ([[errors, "個錯誤"], [warnings, "個提醒"], [kept, "個名稱保留英文"], [leftovers, "處殘留英文"]] as const)
    .flatMap(([list, unit]) => (list.length ? [`${list.length} ${unit}`] : []));
  return [kit.text(parts.join("、"), "soft", { wrap: true }),
    kit.scrollArea("檢查結果", ...details.slice(0, LISTED), ...(details.length > LISTED ? [kit.text(`還有 ${details.length - LISTED} 項。`, "muted")] : []))];
}

export const checkedDialog = (result: Checked): void => later("檢查中文地圖", () => showChecked(result));

function showChecked(result: Checked): void {
  const found = findings(result, result.leftovers);
  const box: HTMLDialogElement = kit.dialog({
    title: "檢查中文地圖", wide: found.length > 0, calm: true,
    body: [result.errors.length ? kit.message("error", "有問題要處理。請修改相關的譯文，再建立一次。") : kit.message("done", "沒有發現錯誤。"), ...found],
    actions: [kit.button("關閉", () => box.close())],
  });
}

/** `leftovers` 是殘留的英文；查不到時是 `null`。 */
export const builtDialog = (title: string, result: Built, leftovers: Leftover[] | null, onExport: () => void): void =>
  later(title, () => showBuilt(title, result, leftovers, onExport), { map: true });

function showBuilt(title: string, result: Built, leftovers: Leftover[] | null, onExport: () => void): void {
  const found = findings(result.report, leftovers ?? [], result.kept_english);
  const box: HTMLDialogElement = mapDialog({
    title, wide: found.length > 0, calm: true,
    body: [
      kit.message(result.report.errors.length ? "error" : "done", `寫入 ${result.written} 筆，改了 ${result.changed_files} 個檔案，花了 ${result.seconds.toFixed(1)} 秒。`),
      ...found,
    ],
    actions: [kit.button("關閉", () => box.close()), kit.button("匯出地圖", () => { box.close(); onExport(); }, { tone: "primary" })],
  });
}

export const exportedDialog = (result: Exported): void => later("已匯出", () => showExported(result));

function showExported({ path, not_built }: Exported): void {
  const box: HTMLDialogElement = kit.dialog({
    title: "已匯出", calm: true,
    body: [
      kit.message("done", path),
      ...(not_built > 0 ? [kit.message("warning", `建立之後又有 ${not_built} 筆譯文改變，不在這一份裡。需要時請重新建立再匯出。`)] : []),
    ],
    actions: [kit.button("在資料夾中顯示", () => void showInFolder(path).catch((error) => failed("不能顯示", error))), kit.button("關閉", () => box.close())],
  });
}

const time = (value: string): string => {
  const at = new Date(value);
  return Number.isNaN(at.getTime()) ? value : at.toLocaleString("zh-TW", { dateStyle: "medium", timeStyle: "short" });
};

export function snapshotsDialog(snapshots: Snapshot[], onRestore: (snapshot: Snapshot) => void, ...before: HTMLElement[]): void {
  if (snapshots.length === 0) return notice("還原", kit.text("還沒有可以還原的紀錄。每次建立中文地圖時會自動保存一份。", "soft", { wrap: true }));
  const box: HTMLDialogElement = mapDialog({
    title: "還原到之前的狀態", wide: true,
    body: [
      ...before,
      kit.text("譯文、名稱和圖片會換成當時的內容，再重新建立地圖。目前的狀態會先自動保存，所以可以反悔。", "soft", { wrap: true }),
      kit.scrollArea("紀錄", ...snapshots.map((snapshot) => kit.entry(snapshot.note, `已翻好 ${snapshot.translated}`, time(snapshot.time), () => {
        box.close();
        ask("確定要還原？", `會換成 ${time(snapshot.time)} 的狀態。Agent 手上還沒交的譯文會作廢，要重新取批。`, "還原", () => onRestore(snapshot));
      }))),
    ],
    actions: [kit.button("取消", () => box.close())],
  });
}

// ---------- 表格 ----------

/** 呼叫工具之前先確認還是同一張地圖，由畫面提供。 */
type Call = typeof call;

export async function exportTable(name: string, call: Call): Promise<void> {
  const path = await pickPath({ kind: "save", title: "匯出表格", name: `${name}.xlsx`, extensions: ["xlsx"] });
  if (path === null) return;
  const { rows, too_long, names_only } = await call("export_table", { path });
  notice("已匯出表格", kit.message("done", `${rows} 筆，存在 ${path}`),
    kit.text("改「譯文」那一欄就好，編號不要動。改完存檔並關閉 Excel，再按「匯入表格」。", "soft", { wrap: true }),
    ...(names_only ? [kit.message("info", "名稱還沒全部確認，所以這一份只有名稱。匯入並確認之後，再匯出其他文字。")] : []),
    ...(too_long.length ? [kit.message("warning", `有 ${too_long.length} 筆太長，Excel 放不下，請在這裡直接修改。`)] : []));
}

/** 每個編號的原文。 */
type Sources = () => Promise<Map<string, string>>;

/** 先預覽會改變哪些，確認後才套用。 */
export async function importTable(call: Call, sources: Sources, isLeft: () => boolean, onDone: () => void): Promise<void> {
  const path = await pickPath({ kind: "open", title: "匯入表格", extensions: ["xlsx"] });
  if (path !== null) await previewTable(path, [], call, sources, isLeft, onDone);
}

/** `keep`：使用者確認要保留簡體字寫法的編號。 */
async function previewTable(path: string, keep: string[], call: Call, sources: Sources, isLeft: () => boolean, onDone: () => void): Promise<void> {
  const more = keep.length > 0 ? { keep_simplified: keep } : {};
  const { changes, skipped, notices = [] } = await call("import_table", { path, apply: false, ...more });
  // 沒有原文看不出是哪一筆。查不到不影響匯入。
  const texts = changes.length ? await sources().catch(() => null) : null;
  if (isLeft()) return;
  const line = ({ id, before, after }: (typeof changes)[number]) => {
    const source = texts?.get(id);
    const from = source === undefined ? before ?? "（還沒翻）" : before === null ? source : `${source}：${before}`;
    return `${from} → ${after === "SKIP" ? "（不翻譯）" : after}`;
  };
  const apply = async () => {
    try {
      const done = await call("import_table", { path, apply: true, ...more });
      kit.toast("已匯入表格", `改了 ${done.changes.length} 筆`);
    } catch (error) {
      failed("表格沒有匯入", error);
    }
    onDone();
  };
  const after = (id: string) => changes.find((change) => change.id === id)?.after ?? id;
  const simplified = skipped.flatMap(({ id, reason }) => (id && isSimplified(reason) ? [id] : []));
  const again = kit.button(`保留 ${simplified.length} 筆簡體字`, () => {
    box.close();
    void previewTable(path, [...keep, ...simplified], call, sources, isLeft, onDone).catch((error) => failed("表格沒有匯入", error));
  });
  let box: HTMLDialogElement;
  later("匯入表格", () => { box = mapDialog({
    title: "匯入表格", wide: true, calm: true,
    body: [
      kit.text(changes.length ? `會改變 ${changes.length} 筆，視為你親自確認的譯文。` : "沒有要改變的譯文。", "soft", { wrap: true }),
      ...(changes.length ? [listed("會改變的譯文", changes.map(line))] : []),
      ...(notices.length ? [kit.message("warning", `有 ${notices.length} 個地方請看一下，套用後仍可修改：`),
        listed("請看一下", notices.map(({ id, reason }) => `「${after(id)}」：${reason}`))] : []),
      ...(skipped.length ? [kit.message("warning", `${skipped.length} 列不會套用：`),
        listed("不套用的列", skipped.map(({ sheet, row, reason }) => {
          // 元件的原因開頭就寫了是哪個工作表，不要再說一次。
          const place = sheet ? `「${sheet}」` : "";
          return `${place}第 ${row} 列：${worded(place && reason.startsWith(`${place}工作表：`) ? reason.slice(place.length + 4) : reason)}`;
        }))] : []),
    ],
    actions: [kit.button("取消", () => box.close()), ...(simplified.length > 0 ? [again] : []),
      kit.button("套用", () => { box.close(); void apply(); }, { tone: "primary", disabled: changes.length === 0 })],
  }); }, { map: true });
}
