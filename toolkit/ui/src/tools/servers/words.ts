// 伺服器管理的句子：狀態、啟動前的問題、事件。後端只給代碼和數字，說明都寫在這裡。
import type { ServerCard, ServerCore, ServerEvent, ServerProblem, ServerState, ServerTrouble } from "../../api";
import type { Tone } from "../../kit";

export const CORES: Record<ServerCore, string> = { vanilla: "原版", fabric: "Fabric", paper: "Paper" };
const STATES: Record<ServerState, string> = { starting: "啟動中", running: "執行中", stopping: "關閉中", waiting: "等待重開", unknown: "執行中" };

/** 一個伺服器現在的狀態，以及用什麼語氣顯示。 */
export function stateOf(card: ServerCard): { label: string; tone: Tone } {
  switch (card.condition) {
    // 問不到狀態時，是停止時的備份、還原正在用它，或背景程序還沒準備好。
    case "kept": return { label: card.status ? STATES[card.status.state] : "忙碌中", tone: card.status?.state === "running" ? "done" : "warning" };
    case "lost": return { label: "失去控制", tone: "error" };
    case "outside": return { label: "在外面開啟", tone: "warning" };
    case "unusable": return { label: "不能使用", tone: "error" };
    default: return { label: "停止", tone: "muted" };
  }
}

const gigabytes = (bytes: number) => (bytes / 2 ** 30).toFixed(1);

/** 啟動前的問題：說明原因和下一步。 */
export function problemText(problem: ServerProblem): string {
  switch (problem.what) {
    case "folder": return `找不到伺服器的資料夾「${problem.path}」。放在隨身碟或外接硬碟時，請先接上；資料夾移走了，請放回原來的位置。磁碟代號變了，可以在 Windows 的「磁碟管理」改回來。`;
    case "eula": return "還沒有同意 Minecraft 的 EULA。";
    case "jar": return `伺服器自己的檔案不能用：${problem.reason}。可能被防毒或清理軟體刪掉了。按「重新下載」會從官方拿同一個版本；世界、設定和模組都不會動。`;
    case "no_java": return `找不到 Java ${problem.needs}。可以從 Mojang 下載，或在「設定」選自己安裝的 java.exe。`;
    case "old_java": return `指定的 Java 是第 ${problem.found} 版，這個伺服器需要第 ${problem.needs} 版以上。`;
    case "missing_java": return "指定的 Java 已經不在那個位置。請到「設定」改成自動選擇，或選別的 java.exe。";
    case "place": return problem.reason;
    case "port": return `連接埠 ${problem.port} 已經有別的程式在用。請關掉那個程式，或在設定裡換一個連接埠。`;
    case "world_used": return "世界正被別的程式使用。請先關閉開著這個世界的遊戲或伺服器。";
    case "world_newer": return `世界是 ${problem.world} 存的，比伺服器的 ${problem.server} 新。請用相同或更新的版本開啟，否則世界會壞掉。`;
    case "world_broken": return `讀不到世界的 level.dat（${problem.reason}）。可以從備份還原。`;
    case "world_missing": return `找不到世界「${problem.world}」，可能被搬走、改名或刪掉了。現在啟動的話，遊戲會產生全新的世界。要救回來的話，請把它放回原來的位置，或到「備份」頁還原。`;
    case "player_file": return `${problem.file} 的內容壞了（${problem.reason}）。伺服器可能會把它當成空的，讓不該進來的人進來。`;
    case "disk": return `磁碟只剩 ${gigabytes(problem.free)} GB，至少要有 2 GB。`;
    case "memory": return `設定要用 ${problem.asked_mb} MB 記憶體，這台電腦總共只有 ${problem.total_mb} MB。請調低，留 2 GB 給 Windows。`;
  }
}

/** 啟動失敗的下一步。 */
export const TROUBLES: Record<ServerTrouble, string> = {
  eula: "還沒有同意 Minecraft 的 EULA。",
  java: "Java 的版本太舊。請改用自動選擇的 Java。",
  port: "連接埠已經有別的程式在用。請關掉那個程式，或換一個連接埠。",
  address: "「設定」的「只在這個位址等連線」不是這台電腦的位址。請把那一欄清空再啟動；朋友要連的位址不用填在那裡。",
  memory: "這台電腦的記憶體不夠。請到「設定」把記憶體調低，或先關掉其他程式。",
  heap: "給伺服器的記憶體不夠。請到「設定」把記憶體調高。",
  world_used: "世界正被別的程式使用。請先關閉它再啟動。",
  world_broken: "世界的檔案讀不到。可以從備份還原。",
  world_newer: "世界是比較新的版本存的，不能用這個版本開啟。",
  mods: "模組或外掛不相容、缺少前置，或啟動時當掉。請到「模組」或「外掛」頁停用它，或補上缺少的。",
  pack: "有資料包的內容壞了，伺服器載入不了。請到「資料包與資源包」移除它再啟動，不用還原世界。看不出是哪一個時，先移除最近加入的。",
  hung: "伺服器卡住太久沒有反應，遊戲就自己結束了。可能是電腦太忙、給的記憶體不夠，或一次有太多生物、紅石或新的地形。常常發生的話，請先到「設定」把記憶體調高；有裝模組或外掛的，停用最近加的試試看。",
  unknown: "看不出原因。下面是主控台的最後幾行，可以複製去問別人。",
};

const EVENTS: Record<ServerEvent["what"], string> = {
  refused: "沒有啟動", started: "開始啟動", ready: "可以加入了", stopped: "停止了",
  cut_short: "沒有正常停止，最後的改變可能沒有存到",
  lost_ended: "失去控制的伺服器結束了，不確定有沒有存完",
  failed: "啟動失敗", crashed: "自己當掉了", killed: "由你強制結束",
  backed_up: "備份好了", backup_failed: "沒有備份成功", cloud_failed: "備份沒有放上雲端",
  restore_undone: "上次的還原沒有做完", records_reset: "備份的清單重新開始",
  act_failed: "玩家管理沒有做到", gave_up: "不再自動重開", unknown: "其他",
};
export const eventText = (event: ServerEvent) => EVENTS[event.what] + (event.detail && event.what !== "started" ? `：${event.detail}` : "");
export const eventTone = (event: ServerEvent): Tone =>
  ["failed", "crashed", "refused", "backup_failed", "act_failed", "gave_up"].includes(event.what) ? "error" : ["cut_short", "lost_ended", "killed", "cloud_failed", "restore_undone", "records_reset"].includes(event.what) ? "warning" : "soft";

/** 備份做到哪裡。壓縮好之後還要整份讀一次來核對，大的世界要好幾分鐘。 */
export const savingText = (percent: number) => (percent < 100 ? `${percent}%` : "壓縮好了，正在核對");

/** 不是今年的才寫年份。 */
export const timeText = (seconds: number) => new Date(seconds * 1000).toLocaleString("zh-TW", { ...(new Date(seconds * 1000).getFullYear() === new Date().getFullYear() ? {} : { year: "numeric" }), month: "numeric", day: "numeric", hour: "2-digit", minute: "2-digit", hour12: false });

/** 已經多久，例如「2 小時 5 分」。 */
export function howLong(seconds: number): string {
  const minutes = Math.floor(Math.max(0, seconds) / 60);
  const [days, hours] = [Math.floor(minutes / 1440), Math.floor(minutes / 60) % 24];
  if (days) return `${days} 天 ${hours} 小時`;
  return hours ? `${hours} 小時 ${minutes % 60} 分` : `${minutes} 分`;
}

/** 後端丟出的原因：文字、帶有 `message` 的物件，或 `SettingsRefusal`。 */
export function reasonOf(error: unknown): string {
  if (typeof error === "string") return error;
  const { kind, fields, message } = (error ?? {}) as { kind?: string; fields?: Record<string, string>; message?: string };
  if (fields) return `${Object.entries(fields).map(([key, reason]) => `${key}：${reason}`).join("；")}。`;
  if (kind === "changed") return "設定檔在外面被改過。請再試一次。";
  return message ?? String(error);
}
