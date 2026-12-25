// 伺服器分頁共用的彈窗。
import { Channel } from "@tauri-apps/api/core";
import { type ServerDoing, type ServerRefusal, cancelServer } from "../../api";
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

export const size = (bytes: number) => (bytes >= 1e9 ? `${(bytes / 1e9).toFixed(1)} GB` : `${Math.max(0.1, bytes / 1e6).toFixed(1)} MB`);

function doingText(doing: ServerDoing): [string, number] {
  const percent = "total" in doing ? 100 * (doing.done / (doing.total || 1)) : 0;
  switch (doing.step) {
    case "backup": return [`正在備份（${size(doing.done)}／${size(doing.total)}）`, percent];
    case "restore": return [`正在還原（${size(doing.done)}／${size(doing.total)}）`, percent];
    case "download": return [`正在從 Google 下載（${size(doing.done)}／${size(doing.total)}）`, percent];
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
    if ((error as ServerRefusal).kind !== "cancelled") setTimeout(() => failed(`沒有做完：${title}`, error));
    return false;
  } finally {
    done = true;
    box.close();
  }
}
