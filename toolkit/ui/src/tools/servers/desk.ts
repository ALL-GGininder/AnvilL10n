// 伺服器分頁共用的彈窗。
import { Channel } from "@tauri-apps/api/core";
import { type ServerDoing, type ServerRefusal, type ServerStatus, cancelServer, serverEvents } from "../../api";
import * as kit from "../../kit";
import { working } from "../shared/unsaved";
import type { Context } from "./server";
import { reasonOf } from "./words";

/** 只是說明，不用選。 */
export function tell(title: string, words: string, kind: kit.MessageKind = "info"): void {
  // 斷線時還在等回答的可能有好幾個，同樣的話只說一次。
  if ([...document.querySelectorAll("dialog")].some((box) => box.textContent === `${title}${words}知道了`)) return;
  const box = kit.dialog({ title, body: [kit.message(kind, words)], actions: [kit.button("知道了", () => box.close())] });
}

/** 說明為什麼沒做到。 */
export const failed = (title: string, error: unknown): void => tell(title, reasonOf(error), "error");

/** 複製文字。剪貼簿被別的程式占住時要說，否則貼出去的是舊的。 */
export const copyText = (text: string, title: string, note: string): Promise<void> =>
  navigator.clipboard.writeText(text).then(() => kit.toast(title, note), () => kit.toast("沒有複製成功", "剪貼簿可能正被別的程式使用，請再按一次"));

/** 會影響別人或回不去的動作，先說清楚再問。`lines` 要列出會影響什麼。取消或按 Esc 時呼叫 `onNo`。 */
export function confirm(title: string, lines: string[], action: string, onYes: () => unknown, onNo: () => unknown = () => {}): void {
  let yes = false;
  const box = kit.dialog({
    title, icon: kit.icon("warning-ink"),
    body: lines.map((line) => kit.text(line, "normal", { wrap: true })),
    // 預設停在「取消」，按 Enter 不會做下去。
    actions: [kit.button("取消", () => box.close()), kit.button(action, () => { yes = true; box.close(); onYes(); })],
    onClose: () => { if (!yes) onNo(); },
  });
}

/** 換掉裡面的內容，相同的留著：一直重畫時，焦點和按到一半的按鈕才不會不見。 */
export function redraw(parent: HTMLElement, next: HTMLElement[]): void {
  const old = [...parent.children];
  next.forEach((node, at) => {
    if (!old[at]) parent.append(node);
    else if (!old[at].isEqualNode(node)) old[at].replaceWith(node);
  });
  old.slice(next.length).forEach((node) => node.remove());
}

/** 裡面改成只有這幾個。已經在裡面的不動：拿出來再放回去會失去焦點，打到一半的字也會被瀏覽器當成打完了。 */
export function arrange(parent: HTMLElement, next: HTMLElement[]): void {
  [...parent.children].forEach((node) => { if (!next.includes(node as HTMLElement)) node.remove(); });
  next.forEach((node, at) => { if (parent.children[at] !== node) parent.insertBefore(node, parent.children[at] ?? null); });
}

/** 備份之後要一直看得到的警告。總覽和備份頁都有。 */
export const backupWarnings = (status: ServerStatus | null): HTMLElement[] => [
  ...(status?.autosave_off ? [kit.message("error", "備份之後，沒有收到自動存檔已經恢復的確認。AnvilKit 會一直重試；停止伺服器時照樣會存檔。")] : []),
  ...(status?.held ? [kit.message("warning", "自動存檔現在是關著的，因為有人用過 save-off。這時當掉或停電，會少掉之後全部的改變。不需要關著的話，請在主控台輸入 save-on。")] : []),
  ...(status?.not_in_cloud ? [kit.message("warning", `有 ${status.not_in_cloud} 份還沒放到雲端，下次備份或啟動時再試。本機的都留著。`)] : []),
];

/** 多久看一次備份好了沒有（毫秒）；沒有在備份、也沒有結果時最多看幾次。 */
const LOOK_MS = 250;
const LOOKS = 40;

/** 請執行中的伺服器備份，等到有結果。沒有備份成功時丟出原因。 */
export async function backUpRunning({ id, live }: Context): Promise<void> {
  const newest = JSON.stringify((await serverEvents(id)).events[0]);
  await live.ask((ask) => ({ do: "backup", id: ask }));
  // 回答只代表開始了。結果寫在事件裡，只看這一次之後的。
  for (let quiet = 0; quiet < LOOKS; quiet++) {
    if (!live.connected) throw "和伺服器的連線中斷了，不知道有沒有備份好。請看總覽最近的事件。";
    if (live.status?.saving !== undefined) quiet = 0;
    else {
      const { events } = await serverEvents(id);
      const before = events.findIndex((event) => JSON.stringify(event) === newest);
      const result = events.slice(0, before < 0 ? undefined : before).find(({ what }) => what === "backed_up" || what === "backup_failed");
      if (result?.what === "backed_up") return;
      if (result) throw result.detail || "原因請看主控台。";
    }
    await new Promise((next) => setTimeout(next, LOOK_MS));
  }
  throw "沒有看到備份的結果。請看總覽最近的事件。";
}

export const size = (bytes: number) => (bytes >= 1e9 ? `${(bytes / 1e9).toFixed(1)} GB` : `${Math.max(0.1, bytes / 1e6).toFixed(1)} MB`);

function doingText(doing: ServerDoing): [string, number] {
  const percent = "total" in doing ? 100 * (doing.done / (doing.total || 1)) : 0;
  switch (doing.step) {
    // 壓縮好之後，和解開之前，都要整份讀一次來核對；大的世界要好幾分鐘，不說的話看起來像卡住了。
    case "backup": return [doing.done < doing.total ? `正在備份（${size(doing.done)}／${size(doing.total)}）` : `壓縮好了，正在核對（${size(doing.total)}）`, percent];
    case "restore": return [doing.done ? `正在還原（${size(doing.done)}／${size(doing.total)}）` : `正在核對備份的內容（${size(doing.total)}）`, percent];
    case "import": return [`正在複製（${size(doing.done)}／${size(doing.total)}）`, percent];
    case "jar": return ["正在下載伺服器", percent];
    case "java": return ["正在下載 Java", percent];
    case "core": return ["正在下載 Fabric", 90];
    default: return ["準備中", 0];
  }
}

/** 需要一段時間、可以取消的工作。做完傳回 `true`；取消或失敗是 `false`，失敗會說明。 */
export async function job(title: string, run: (progress: Channel<ServerDoing>) => Promise<unknown>): Promise<boolean> {
  const label = kit.text("準備中", "normal", { wrap: true });
  const bar = kit.progress(title, 0);
  let done = false;
  const cancel = kit.button("取消", () => { cancel.disabled = true; void cancelServer(); });
  const show = () => kit.dialog({ title, body: [label, bar], actions: [cancel], calm: true, onClose: () => { if (!done) { void cancelServer(); box = show(); cancel.disabled = true; } } });
  let box = show();
  const end = working(title, () => { cancel.disabled = true; void cancelServer(); });
  let bad = false;
  const progress = new Channel<ServerDoing>();
  progress.onmessage = (doing) => {
    const [words, percent] = doingText(doing);
    kit.setText(label, words);
    bar.value = percent;
  };
  try {
    await run(progress);
    return true;
  } catch (error) {
    bad = (error as ServerRefusal).kind !== "cancelled";
    if (bad) setTimeout(() => failed(`沒有做完：${title}`, error));
    return false;
  } finally {
    done = true;
    box.close();
    end(bad);
  }
}
