// 地圖翻譯的畫面（J1 負責）。
//
// | 檔案 | 內容 |
// |---|---|
// | `component.ts` | 元件工具的型別與呼叫 |
// | `start.ts` | 安裝元件、選地圖 |
// | `screen.ts` | 譯文表格與每秒更新 |
// | `dialogs.ts`、`settings.ts` | 彈窗 |
import { componentStatus } from "../../api";
import { type Tab, button, message, page } from "../../kit";
import { type Workspace, call, isDown, plainName, reason } from "../shared/translate/component";
import { mapPage } from "../shared/translate/screen";
import { watchJobs } from "../shared/translate/dialogs";
import { loadFont, settingsDialog } from "./settings";
import { type Page, choosePage, installPage } from "./start";

/** 等多久才說「正在啟動」；元件已經在執行時很快就好，不必閃一下。 */
const SLOW_MS = 300;

export const map: Tab = {
  id: "map",
  title: "地圖翻譯",
  mount(panel, tools, tab) {
    let leave = () => {};
    watchJobs(tab.setProgress);
    const go = (next: Page) => {
      leave();
      tools.replaceChildren();
      leave = next(panel, tools, tab);
    };
    const install = async (problem?: string) => go(installPage(await componentStatus(), () => void start(), problem));
    const choose = async () => go(choosePage(await workspaces(), () => void start()));
    const workspaces = async (): Promise<Workspace[]> => (await call("list_workspaces", {})).workspaces.map(plainName);

    /** 依目前的狀態決定顯示哪一頁。 */
    const start = async () => {
      // 第一次呼叫要等元件啟動，約 2 秒。
      const slow = setTimeout(() => go(() => {
        panel.replaceChildren(page(message("info", "正在啟動地圖翻譯，通常幾秒就好…")));
        return () => {};
      }), SLOW_MS);
      await guard(enter, () => clearTimeout(slow));
    };
    const enter = async () => {
      if ((await componentStatus()).state !== "ready") return install();
      const all = await workspaces();
      const open = all.find((w) => w.selected && !w.problem);
      await loadFont();
      if (!open) return go(choosePage(all, () => void start()));
      go(mapPage(open, { onChoose: () => void guard(choose), onRestart: () => void start(), onInstall: (problem) => void guard(() => install(problem)) }));
    };
    const guard = async (action: () => Promise<void>, settle = () => {}) => {
      try {
        await action();
        settle();
      } catch (error) {
        settle();
        if (isDown(error)) return install(reason(error)).catch(() => stuck(error));
        stuck(error);
      }
    };
    const stuck = (error: unknown) => go(() => {
      // 常見的是存放地圖的資料夾不見了，要能在這裡換一個。
      panel.replaceChildren(page(message("error", reason(error)), button("再試一次", () => void start()), button("設定", () => settingsDialog(() => void start()))));
      return () => {};
    });
    panel.replaceChildren(page(message("info", "正在開啟地圖翻譯…")));
    void start();
  },
};
