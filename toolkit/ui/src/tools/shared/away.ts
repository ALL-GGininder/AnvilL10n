// 使用者看不看得到：分頁藏著或視窗縮小時，不必一直問元件，回來再更新就好。
import { watchMinimized } from "../../api";

let minimized = false;

/** 留意視窗有沒有縮小；外殼啟動時呼叫一次。問不到就當成沒有縮小。 */
export const watchWindow = (): Promise<unknown> => watchMinimized((now) => { minimized = now; }).catch(() => {});

/** 現在看不到這個節點。還沒放進畫面的不算。 */
export const isAway = (node: Element | null): boolean => minimized || (node?.closest("[hidden]") ?? null) !== null;
