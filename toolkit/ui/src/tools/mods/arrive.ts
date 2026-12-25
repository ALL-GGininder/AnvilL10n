// 其他分頁帶模組過來翻譯，例如伺服器的模組頁。
import type { Work } from "../shared/translate/screen";

let show = () => {};
let waiting: string | null = null;
let arrived: (() => void) | null = null;
let working: Work | null = null;

/** 外殼啟動時呼叫；`open` 切到模組翻譯分頁。 */
export const enableMods = (open: () => void): void => { show = open; };
/** 目前打開的專案；離開之前要先確認。 */
export const nowWorking = (work: Work): void => { working = work; };

/** 翻譯這個資料夾裡的模組。 */
export function translateMods(folder: string): void {
  waiting = folder;
  // 第一次切過去時才會準備分頁，它自己會來拿；已經準備好的要叫它。
  const ready = arrived;
  show();
  if (!ready) return;
  if (working && !working.isLeft()) working.leaving(ready);
  else ready();
}

export const arrivals = {
  pending: () => waiting !== null,
  onArrive: (listener: () => void) => { arrived = listener; },
};
export function takeArrived(): string | null {
  const folder = waiting;
  waiting = null;
  return folder;
}
