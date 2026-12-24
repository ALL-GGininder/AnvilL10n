// 自己跳出來的彈窗：存檔的回答、背景工作的結果。
//
// 使用者正在打字時跳出來，會把打到一半的字截斷，後面的按鍵也會跑進彈窗。所以等手上這一筆改完才顯示，
// 而且這些彈窗的焦點都不放在按鈕上（`calm`），照平常的節奏按 Enter 才不會選到東西。
import { toast } from "../../../kit";

/** 還沒存檔的譯文。帶入原文後又改過時，`more` 是另外那一份。 */
export interface Unsaved { source: string; text: string; more?: string }

interface Waiting {
  title: string;
  show(): void;
  /** 只能用在目前這張地圖。 */
  map: boolean;
  unsaved?: Unsaved;
}
/** 最後一次按鍵之後多久，算是停下來了。 */
const PAUSE_MS = 1500;
let pressed = 0;
addEventListener("keydown", () => { pressed = Date.now(); }, true);

/** 看得到的分頁有沒有正在改的譯文；藏起來的分頁不算。 */
const editing = () => [...document.querySelectorAll(".kit-tr textarea")].some((area) => area.closest("[hidden]") === null);
/** 顯示進度的彈窗（`data-job`）不用操作，蓋在它上面沒關係。 */
const busy = () => editing() || document.querySelector("dialog[open]:not([data-job])") !== null
  || (Boolean(document.activeElement?.matches("input, textarea")) && Date.now() - pressed < PAUSE_MS);

/**
 * 每個分頁一份：一邊換專案，不會丟掉另一邊的說明；藏起來的分頁等切回去才顯示。
 * `tab` 是分頁的名稱，`what` 是那裡在處理的東西（地圖、專案）。
 */
export function createLater(panel: HTMLElement, tab: string, what: string) {
  let waiting: Waiting[] = [];
  let timer: ReturnType<typeof setInterval> | undefined;
  const hidden = () => panel.isConnected && panel.closest("[hidden]") !== null;

  function next(): void {
    if (!busy() && !hidden()) waiting.shift()?.show();
    if (waiting.length > 0) return;
    clearInterval(timer);
    timer = undefined;
  }

  /** 現在可以就馬上顯示，否則等一下。 */
  function later(title: string, show: () => void, { map = false, unsaved }: { map?: boolean; unsaved?: Unsaved } = {}): void {
    if (waiting.length === 0 && !busy() && !hidden()) return show();
    waiting.push({ title, show, map, unsaved });
    if (hidden()) toast(title, `切回「${tab}」後會顯示。`, 10);
    else if (editing()) toast(title, "改完這一筆後會顯示。");
    timer ??= setInterval(next, 200);
  }

  /** 換了地圖：還沒顯示、只能用在這張地圖的都不顯示了。回傳裡面還沒存檔的譯文。 */
  function dropWaiting(): Unsaved[] {
    const dropped = waiting.filter(({ map }) => map);
    waiting = waiting.filter(({ map }) => !map);
    for (const { title, unsaved } of dropped) if (!unsaved) toast(title, `換了${what}，所以沒有顯示。`);
    return dropped.flatMap(({ unsaved }) => unsaved ?? []);
  }

  const waitingUnsaved = (): boolean => waiting.some(({ unsaved }) => unsaved !== undefined);

  return { later, dropWaiting, waitingUnsaved };
}
