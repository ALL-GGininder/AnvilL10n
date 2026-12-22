// 外殼：頁籤、遊戲狀態、非官方聲明。
import { appInfo } from "./api";
import { el, message, tabs } from "./kit";
import { items } from "./tools/items";
import { map } from "./tools/map";

/** 使用規範建議的聲明（計畫附錄 A.10）。 */
export const DISCLAIMER =
  "NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.";

export async function start(root: HTMLElement): Promise<void> {
  const status = el("div");
  root.replaceChildren(tabs([items, map]), el("footer", { className: "shell-footer" }, status, el("small", {}, DISCLAIMER)));
  try {
    const { version, game } = await appInfo();
    status.replaceChildren("found" in game
      ? message("done", `AnvilKit ${version}．使用遊戲 ${game.found.version} 的圖示與譯名`)
      : message("warning", `AnvilKit ${version}．${game.missing.reason}`));
  } catch (error) {
    status.replaceChildren(message("error", `讀不到程式狀態：${String(error)}`));
  }
}
