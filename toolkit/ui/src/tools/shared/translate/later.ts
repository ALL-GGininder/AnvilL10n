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
let waiting: Waiting[] = [];
let timer: ReturnType<typeof setInterval> | undefined;

/** 最後一次按鍵之後多久，算是停下來了。 */
const PAUSE_MS = 1500;
let pressed = 0;
addEventListener("keydown", () => { pressed = Date.now(); }, true);

const editing = () => document.querySelector(".kit-tr textarea") !== null;
/** 顯示進度的彈窗（`data-job`）不用操作，蓋在它上面沒關係。 */
const busy = () => editing() || document.querySelector("dialog[open]:not([data-job])") !== null
  || (Boolean(document.activeElement?.matches("input, textarea")) && Date.now() - pressed < PAUSE_MS);

function next(): void {
  if (!busy()) waiting.shift()?.show();
  if (waiting.length > 0) return;
  clearInterval(timer);
  timer = undefined;
}

/** 現在可以就馬上顯示，否則等一下。 */
export function later(title: string, show: () => void, { map = false, unsaved }: { map?: boolean; unsaved?: Unsaved } = {}): void {
  if (waiting.length === 0 && !busy()) return show();
  waiting.push({ title, show, map, unsaved });
  if (editing()) toast(title, "改完這一筆後會顯示。");
  timer ??= setInterval(next, 200);
}

/** 換了地圖：還沒顯示、只能用在這張地圖的都不顯示了。回傳裡面還沒存檔的譯文。 */
export function dropWaiting(): Unsaved[] {
  const dropped = waiting.filter(({ map }) => map);
  waiting = waiting.filter(({ map }) => !map);
  for (const { title, unsaved } of dropped) if (!unsaved) toast(title, "換了地圖，所以沒有顯示。");
  return dropped.flatMap(({ unsaved }) => unsaved ?? []);
}

export const waitingUnsaved = (): boolean => waiting.some(({ unsaved }) => unsaved !== undefined);
