// 連按時，不讓下一下按到剛換上來的東西。
//
// 很多人習慣按兩下，等的時候也會一直點。第一下之後畫面換了（彈窗打開、「啟動」變成「停止」、下一列往上補），
// 同一個位置的下一下就會按到別的按鈕，例如彈窗的確定。只擋滑鼠和觸控：鍵盤是看著焦點按的，照常收。

/** 間隔不到這麼久（毫秒）、離得不到這麼遠（CSS 像素）的，是同一串連按。剛出現的東西也是過了這麼久才收。 */
const [AGAIN_MS, NEAR] = [500, 12];

/** 最近一下。`on` 和 `since` 是這一串的第一下按在什麼上面、什麼時候。 */
let last: { on: Element | null; since: number; at: number; x: number; y: number } | null = null;
/** 最近一下和前一下在同一個位置；是接著連按的；按到的和第一下的不是同一個。 */
let [still, again, swapped] = [false, false, false];
const areas = new WeakSet<EventTarget>();
const shown = new WeakMap<EventTarget, number>();

/** 在 `area` 裡連按時，中途換上來的都不算，停手半秒之後才收。 */
export const steady = (area: HTMLElement): void => void areas.add(area);

/** `node` 剛換上來、剛打開，或按下去的意思變了：半秒之內在同一個位置的點擊，和從之前一直連按的，都不算。移到別的位置才按的照常。 */
export const fresh = (node: HTMLElement): void => void shown.set(node, performance.now());

addEventListener("pointerdown", ({ target, timeStamp: at, clientX: x, clientY: y }) => {
  // 停用的按鈕也算，等的時候按的就是它。
  const on = (target as Partial<Element> | null)?.closest?.("button, input, textarea, label, [role=option]") ?? null;
  still = last !== null && Math.hypot(x - last.x, y - last.y) < NEAR;
  const before = still && at - last!.at < AGAIN_MS ? last : null;
  [again, swapped] = [before !== null, before !== null && before.on !== on];
  last = { on: before ? before.on : on, since: before ? before.since : at, at, x, y };
}, true);

addEventListener("click", (event) => {
  // 鍵盤、螢幕閱讀器和程式按的是 0。
  if (event.detail === 0) return;
  const hasty = event.composedPath().some((node) => {
    const since = shown.get(node) ?? -Infinity;
    return (swapped && areas.has(node)) || (still && event.timeStamp - since < AGAIN_MS) || (again && since > last!.since);
  });
  if (!hasty) return;
  event.preventDefault();
  event.stopImmediatePropagation();
}, true);
