// Java 用了多少 CPU 和記憶體。每 2 秒查一次，只有看得到的時候才查。
import { type ServerUsage, serverUsage } from "../../api";
import * as kit from "../../kit";
import { isAway } from "../shared/away";

const LOOK_MS = 2000;

/** `shown` 回答現在該不該查。傳回畫面上的一行，和停止的函式。 */
export function usageLine(id: string, shown: () => boolean): { node: HTMLElement; stop(): void } {
  const line = kit.text("", "soft", { wrap: true });
  const node = kit.stack(line, kit.text("和工作管理員相同，是整個 Java 程序的用量，不是遊戲內部的。", "muted", { wrap: true }));
  node.hidden = true;
  let last: { usage: ServerUsage; at: number } | null = null;
  let busy = false;
  const look = async () => {
    // 分頁藏著或視窗縮小時不查。
    // 還沒有數字時這一行自己是藏著的，所以看外面那一層。
    if (busy || !shown() || !node.isConnected || isAway(node.parentElement)) return;
    busy = true;
    try {
      const usage = await serverUsage(id);
      const at = performance.now();
      node.hidden = usage === null;
      if (usage && last && usage.cpu_ms >= last.usage.cpu_ms) {
        const percent = (100 * (usage.cpu_ms - last.usage.cpu_ms)) / Math.max(1, at - last.at) / usage.cores;
        kit.setText(line, `CPU ${percent.toFixed(percent < 10 ? 1 : 0)}%　記憶體 ${(usage.memory / 2 ** 20).toFixed(0)} MB`);
      } else if (usage) kit.setText(line, `記憶體 ${(usage.memory / 2 ** 20).toFixed(0)} MB`);
      last = usage && { usage, at };
    } catch { node.hidden = true; } finally { busy = false; }
  };
  // 剛做好時還沒放進畫面，等一下再查第一次。
  setTimeout(() => void look());
  const timer = setInterval(() => void look(), LOOK_MS);
  return { node, stop: () => clearInterval(timer) };
}
