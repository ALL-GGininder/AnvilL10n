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
import { type Workspace, call, isDown, reason } from "./component";
import { mapPage } from "./screen";
import { loadFont } from "./settings";
import { type Page, choosePage, installPage } from "./start";

export const map: Tab = {
  id: "map",
  title: "地圖翻譯",
  mount(panel, tools, tab) {
    let leave = () => {};
    const go = (next: Page) => {
      leave();
      tools.replaceChildren();
      leave = next(panel, tools, tab);
    };
    const install = async (problem?: string) => go(installPage(await componentStatus(), () => void start(), problem));
    const choose = async () => go(choosePage(await workspaces(), () => void start()));
    const workspaces = async (): Promise<Workspace[]> => (await call("list_workspaces", {})).workspaces;

    /** 依目前的狀態決定顯示哪一頁。 */
    const start = () => guard(async () => {
      if ((await componentStatus()).state !== "ready") return install();
      const all = await workspaces();
      const open = all.find((w) => w.selected);
      await loadFont();
      if (!open) return go(choosePage(all, () => void start()));
      go(mapPage(open, { onChoose: () => void guard(choose), onRestart: () => void start(), onInstall: (problem) => void guard(() => install(problem)) }));
    });
    const guard = async (action: () => Promise<void>) => {
      try {
        await action();
      } catch (error) {
        if (isDown(error)) return install(reason(error)).catch(() => stuck(error));
        stuck(error);
      }
    };
    const stuck = (error: unknown) => go(() => {
      panel.replaceChildren(page(message("error", reason(error)), button("再試一次", () => void start())));
      return () => {};
    });
    panel.replaceChildren(page(message("info", "正在開啟地圖翻譯…")));
    void start();
  },
};
