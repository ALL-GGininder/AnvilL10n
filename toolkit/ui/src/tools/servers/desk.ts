// 伺服器分頁共用的彈窗。
import * as kit from "../../kit";
import { reasonOf } from "./words";

/** 說明為什麼沒做到。 */
export function failed(title: string, error: unknown): void {
  const box = kit.dialog({ title, body: [kit.message("error", reasonOf(error))], actions: [kit.button("知道了", () => box.close())] });
}

/** 會影響別人或回不去的動作，先說清楚再問。`lines` 要列出會影響什麼。 */
export function confirm(title: string, lines: string[], action: string, onYes: () => unknown): void {
  const box = kit.dialog({
    title, icon: kit.icon("warning-ink"),
    body: lines.map((line) => kit.text(line, "normal", { wrap: true })),
    // 預設停在「取消」，按 Enter 不會做下去。
    actions: [kit.button("取消", () => box.close()), kit.button(action, () => { box.close(); onYes(); })],
  });
}
