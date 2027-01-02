// 只有地圖翻譯才有的彈窗：建立、檢查、匯出。
import { showInFolder } from "../../api";
import * as kit from "../../kit";
import { hostMap } from "../servers/host";
import type { Built, Checked, Counts, Exported, Leftover, Problems } from "../shared/translate/component";
import type { Desk } from "../shared/translate/dialogs";

/** 一次最多列幾項，其餘只說數量。 */
const LISTED = 200;

const BATCHES = ["語言檔與說明", "資料包文字", "世界存檔", "指令方塊與機關名稱"];

/** 會留在地圖裡的英文有幾筆；都翻好時是空的。 */
function remaining(counts: Counts | undefined): HTMLElement[] {
  if (!counts) return [];
  const [waiting, hidden] = [counts.total - counts.translated, counts.hidden ?? 0];
  return [
    ...(waiting > 0 ? [kit.message("warning", `還有 ${waiting} 筆沒翻好，在遊戲裡會是英文。`)] : []),
    ...(hidden > 0 ? [kit.message("warning", `${hidden} 筆含有玩家名稱，沒有送給 AI，在遊戲裡會是英文。要翻的話，按左邊的「有玩家名稱」自己填。`)] : []),
  ];
}

/**
 * `unfinished`：上次還原換好了譯文，但成品沒換上。這時預設用那份紀錄當時選的項目把它做完。
 * `onBuild` 收到 `undefined` 代表不指定，由元件決定：還原沒做完時用當時的，否則是全部。`partial` 是只選了一部分。
 */
export function buildDialog(desk: Desk, counts: Counts | undefined, unfinished: boolean, onBuild: (batches: number[] | undefined, partial: boolean) => void): void {
  const chosen = new Set(BATCHES.map((_, i) => i + 1));
  let finishing = unfinished;
  const ok = kit.button("建立", () => {
    box.close();
    const all = chosen.size === BATCHES.length;
    onBuild(finishing || (all && !unfinished) ? undefined : [...chosen].sort(), !finishing && !all);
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
  const box: HTMLDialogElement = desk.boundDialog({
    title: "建立中文地圖",
    body: [
      kit.text("每次都從原圖重新建立，原圖不會被修改。第一次可以先只選一項，進遊戲看過沒問題再加。", "soft", { wrap: true }),
      ...(unfinished ? [kit.message("warning", "上次的還原還沒做完。"), kit.checkbox("用當時選的項目做完還原", true, (on) => { finishing = on; draw(); })] : []),
      ...choices,
      ...(counts?.translated === 0 ? [kit.message("warning", "還沒有任何譯文，現在建立的話，文字會和原圖一樣是英文。建議先翻譯。")] : remaining(counts)),
    ],
    actions: [kit.button("取消", () => box.close()), ok],
  });
}

/** 檢查結果：先說各有幾項，再逐項列出。沒有問題時是空的。 */
function findings({ errors, warnings }: Problems, leftovers: Leftover[], kept: Built["kept_english"] = []): HTMLElement[] {
  const details = [
    ...errors.map((line) => kit.message("error", line)), ...warnings.map((line) => kit.message("warning", line)),
    ...kept.map(({ name, reason }) => kit.message("warning", `「${name}」保留英文：${reason}`)),
    ...leftovers.map(({ file, where, text, reason }) => kit.message("info",
      // 遮住的文字只會說「含有玩家名稱」，和原因重複。
      `殘留英文${text.includes("含有玩家名稱") ? "" : `「${text}」`}：${file} ${where}${reason ? `（${reason}）` : ""}`)),
  ];
  if (details.length === 0) return [];
  const parts = ([[errors, "個錯誤"], [warnings, "個提醒"], [kept, "個名稱保留英文"], [leftovers, "處殘留英文"]] as const)
    .flatMap(([list, unit]) => (list.length ? [`${list.length} ${unit}`] : []));
  return [kit.text(parts.join("、"), "soft", { wrap: true }),
    kit.scrollArea("檢查結果", ...details.slice(0, LISTED), ...(details.length > LISTED ? [kit.text(`還有 ${details.length - LISTED} 項。`, "muted")] : []))];
}

export const checkedDialog = (desk: Desk, result: Checked): void => desk.later("檢查中文地圖", () => showChecked(result));

function showChecked(result: Checked): void {
  const found = findings(result, result.leftovers);
  const box: HTMLDialogElement = kit.dialog({
    title: "檢查中文地圖", wide: found.length > 0, calm: true,
    body: [result.errors.length ? kit.message("error", "有問題要處理。請修改相關的譯文，再建立一次。") : kit.message("done", "沒有發現錯誤。"), ...found],
    actions: [kit.button("關閉", () => box.close())],
  });
}

/** `leftovers` 是殘留的英文；查不到時是 `null`。`counts` 是這份地圖用的筆數，查不到時不提。`partial` 是只選了一部分的項目。 */
interface Outcome {
  result: Built;
  leftovers: Leftover[] | null;
  counts: Counts | undefined;
  partial: boolean;
}

export const builtDialog = (desk: Desk, title: string, outcome: Outcome, onExport: () => void): void =>
  desk.later(title, () => showBuilt(desk, title, outcome, onExport), { map: true });

function showBuilt(desk: Desk, title: string, { result, leftovers, counts, partial }: Outcome, onExport: () => void): void {
  const found = findings(result.report, leftovers ?? [], result.kept_english);
  // 只選一部分項目，或還原到還沒翻的時候，寫入 0 筆是正常的，但不能看起來像翻好了。
  const empty = result.written === 0 && result.report.errors.length === 0;
  const box: HTMLDialogElement = desk.boundDialog({
    title, wide: found.length > 0, calm: true,
    body: [
      empty ? kit.message("warning", partial ? "選的項目裡沒有譯文，地圖裡的文字和原圖一樣。" : "沒有寫入任何譯文，地圖裡的文字和原圖一樣。")
        : kit.message(result.report.errors.length ? "error" : "done", `寫入 ${result.written} 筆，改了 ${result.changed_files} 個檔案，花了 ${result.seconds.toFixed(1)} 秒。`),
      ...(partial ? [kit.message("warning", "這次只選了一部分的項目，沒有選的仍是英文。")] : []),
      ...remaining(counts),
      ...found,
    ],
    actions: [kit.button("關閉", () => box.close()), kit.button("匯出地圖", () => { box.close(); onExport(); }, { tone: "primary" })],
  });
}

export const exportedDialog = (desk: Desk, result: Exported): void => desk.later("已匯出", () => showExported(desk, result));

function showExported(desk: Desk, { path, not_built }: Exported): void {
  const box: HTMLDialogElement = kit.dialog({
    title: "已匯出", calm: true,
    body: [
      kit.message("done", path),
      ...(not_built > 0 ? [kit.message("warning", `建立之後又有 ${not_built} 筆譯文改變，不在這一份裡。需要時請重新建立再匯出。`)] : []),
      kit.text("按「開伺服器」，可以用這張地圖建立伺服器，和朋友一起玩。", "soft", { wrap: true }),
    ],
    actions: [kit.button("開伺服器", () => { box.close(); hostMap(path); }), kit.button("在資料夾中顯示", () => void showInFolder(path).catch((error) => desk.failed("不能顯示", error))), kit.button("關閉", () => box.close())],
  });
}
