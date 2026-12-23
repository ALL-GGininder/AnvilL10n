// 外殼：頁籤、遊戲狀態、非官方聲明。
import { DISCLAIMER, aboutDialog } from "./about";
import { appInfo, getSettings } from "./api";
import { el, message, setScale, tabs, toast } from "./kit";
import { sizeDialog } from "./size";
import { remindMoved } from "./tools/agent";
import { items } from "./tools/items";
import { map } from "./tools/map";

export async function start(root: HTMLElement): Promise<void> {
  // 介面大小以設定檔為準；讀不到就用網頁自己記得的。
  await getSettings().then(({ scale }) => setScale(scale)).catch(() => {});
  const status = el("div");
  const about = el("button", { type: "button", className: "shell-about", onclick: () => {
    void appInfo().then(aboutDialog, (error) => toast("不能開啟", String(error)));
  } }, "關於");
  const size = el("button", { type: "button", className: "shell-size", onclick: () => sizeDialog() }, "介面大小");
  root.replaceChildren(tabs([items, map]), el("footer", { className: "shell-footer" }, el("div", { className: "shell-status" }, status, size), el("div", { className: "shell-notice" }, el("small", {}, DISCLAIMER), about)));
  const show = async () => {
    try {
      const { version, game } = await appInfo();
      status.replaceChildren("found" in game
        ? message("done", `AnvilKit ${version}．使用遊戲 ${game.found.version} 的圖示與譯名`)
        : message("warning", `AnvilKit ${version}．${game.missing.reason}`));
    } catch (error) {
      status.replaceChildren(message("error", `讀不到程式狀態：${String(error)}`));
    }
  };
  // 工具換了遊戲資料夾之後送出這個事件。
  addEventListener("gamechange", () => void show());
  await show();
  // 讀不到就算了，不影響使用。
  void remindMoved().catch(() => {});
}
