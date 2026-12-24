// 安裝翻譯元件的一頁。地圖翻譯和模組翻譯用同一個元件，裝一次兩邊都能用。
import { type ComponentStatus, type Kind, componentStatus, installComponent, pickPath } from "../../../api";
import * as kit from "../../../kit";
import { agentDialog } from "../agent";
import { reason } from "./component";
import { WORDS } from "./dialogs";
import type { Page } from "./screen";

type Source = ComponentStatus["sources"][number];
const ABOUT: Record<Kind, string> = { map: "把英文地圖翻成繁體中文", mods: "把模組缺少的繁體中文翻好，做成資源包" };

const megabytes = (bytes: number) => `${Math.ceil(bytes / (1 << 20))} MB`;

/** `problem` 是剛才發生的問題，例如元件啟動失敗。 */
export const installPage = (kind: Kind, status: ComponentStatus, onReady: () => void, problem?: string): Page => (panel, _tools, tab) => {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let left = false;
  const again = !["missing", "installing"].includes(status.state);
  const said = kit.el("div");
  const bar = kit.progress("安裝進度", 0);
  bar.hidden = true;
  const say = (kind: kit.MessageKind, text?: string) => said.replaceChildren(...(text ? [kit.message(kind, text)] : []));

  /** 是這一頁按下的安裝。重新整理畫面後，要靠查詢才知道有沒有裝完。 */
  let own = false;
  const follow = async () => {
    const now = await componentStatus().catch(() => null);
    // 等的時候已經裝完了。
    if (left || bar.hidden) return;
    if (now?.state === "installing") {
      say("info", now.message);
      bar.value = now.percent ?? 0;
      tab.setProgress(now.message ?? "正在安裝", now.percent);
    } else if (now && !own) {
      working(false);
      if (now.state === "ready") return onReady();
      return say("error", now.message ?? "安裝沒有完成。請再按一次安裝。");
    }
    timer = setTimeout(() => void follow(), 300);
  };
  const working = (on: boolean) => {
    clearTimeout(timer);
    bar.hidden = !on;
    for (const button of buttons) button.disabled = on;
    if (on) void follow();
    else tab.setProgress(null);
  };
  const install = async (source: Source) => {
    try {
      const path = source === "zip" ? await pickPath({ kind: "open", title: "選擇元件壓縮檔", extensions: ["zip"] })
        : source === "folder" ? await pickPath({ kind: "folder", title: "選擇元件資料夾（裡面有 component.json）" }) : null;
      if (source !== "download" && path === null) return;
      say("info", "準備中");
      own = true;
      working(true);
      await installComponent(path);
      working(false);
      if (!left) onReady();
    } catch (error) {
      working(false);
      say("error", reason(error));
    } finally {
      own = false;
    }
  };
  const update = !again && status.previous;
  const verb = again ? "重新安裝" : update ? "更新" : "安裝";
  const label: Record<Source, string> = { download: verb, zip: `從本機壓縮檔${verb}`, folder: `從本機資料夾${verb}` };
  const buttons = status.sources.map((source) => kit.button(label[source], () => install(source), { tone: source === status.sources[0] ? "primary" : "normal" }));
  if (again) buttons.push(kit.button("再試一次", onReady));

  if (status.state === "installing") working(true);
  else if (problem ?? status.message) say("error", problem ?? status.message);
  const size = status.size > 0 ? `，要下載 ${megabytes(status.size)}` : "";
  panel.replaceChildren(kit.page(
    kit.text(again ? "翻譯元件需要重新安裝" : `${verb}${WORDS[kind].tab}`),
    kit.text(update ? `這一版要用新的翻譯元件 ${status.version}，目前裝的是 ${status.previous}${size}。已經匯入的地圖、模組和譯文都會留著。`
      : `${ABOUT[kind]}，可以自己翻，也可以交給 AI。這個功能要另外安裝${size}，地圖翻譯和模組翻譯共用，裝一次就好。`, "soft", { wrap: true }),
    kit.text(`${verb}時可以先用物品產生器，它不受影響。`, "muted", { wrap: true }),
    ...(status.file ? [kit.text(`不能下載時，也可以從 ${status.page} 下載「${status.file}」，再從本機壓縮檔安裝。`, "muted", { wrap: true })] : []),
    said, bar, ...buttons, kit.button("連接其他 Agent", () => agentDialog(kind))));
  // 兩個分頁共用一個元件：在另一邊裝好，或正在裝時，切回來就要看得到。
  const shown = new MutationObserver(async () => {
    if (panel.hidden || !bar.hidden) return;
    const now = await componentStatus().catch(() => null);
    if (left || !bar.hidden) return;
    if (now?.state === "ready") onReady();
    else if (now?.state === "installing") working(true);
  });
  shown.observe(panel, { attributeFilter: ["hidden"] });
  return () => {
    shown.disconnect();
    left = true;
    working(false);
  };
};
