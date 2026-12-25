// 其他分頁要用到伺服器分頁的地方。沒有這個功能的發佈版裡，按鈕不會出現。
let show: (() => void) | null = null;
let waiting: string | null = null;
let take: ((map: string) => void) | null = null;

/** 外殼啟動時呼叫；`open` 切到伺服器分頁。 */
export const enableHosting = (open: () => void): void => { show = open; };
export const canHost = (): boolean => show !== null;

/** 用這張地圖（資料夾或 zip）開伺服器。 */
export function hostMap(path: string): void {
  waiting = path;
  // 第一次切過去時才會準備分頁，那時由 `takeMap` 拿走。
  show?.();
  hand();
}

/** 伺服器分頁準備好了。 */
export function takeMap(next: (map: string) => void): void {
  take = next;
  hand();
}

function hand(): void {
  if (waiting === null || !take) return;
  const map = waiting;
  waiting = null;
  take(map);
}
