// 翻譯分頁的骨架：依目前的狀態決定顯示安裝、選專案，或主要畫面。地圖和模組共用。
import { type Kind, componentStatus } from "../../../api";
import { type Tab, type TabHandle, button, message, page } from "../../../kit";
import { type Workspace, isDown, plainName, reason } from "./component";
import { type Desk, WORDS, createDesk } from "./dialogs";
import { loadFont } from "./font";
import { installPage } from "./install";
import { type Flavor, type Page, workPage } from "./screen";

/** 等多久才說「正在啟動」；元件已經在執行時很快就好，不必閃一下。 */
const SLOW_MS = 300;

export interface TabOptions {
  kind: Kind;
  flavor: Flavor;
  /** 選專案，或匯入新的；`onOpen` 在換好之後呼叫。 */
  choose(desk: Desk, workspaces: Workspace[], onOpen: () => void): Page;
  /** 從其他分頁帶東西過來：有等著的就先到選專案的一頁，由它拿走。 */
  arrivals?: { pending(): boolean; onArrive(listener: () => void): void };
  /** 打不開時可以改的設定。 */
  settings?(desk: Desk, onChange: () => void): void;
}

export const translateTab = ({ kind, flavor, choose: chooser, arrivals, settings }: TabOptions): Tab => ({
  id: kind,
  title: WORDS[kind].tab,
  mount(panel: HTMLElement, tools: HTMLElement, tab: TabHandle) {
    const title = WORDS[kind].tab;
    const desk = createDesk(kind, panel, tab.setProgress);
    let leave = () => {};
    const go = (next: Page) => {
      leave();
      tools.replaceChildren();
      leave = next(panel, tools, tab);
    };
    const install = async (problem?: string) => go(installPage(kind, await componentStatus(), () => void start(), problem));
    const choose = async () => go(chooser(desk, await workspaces(), () => void start()));
    const workspaces = async (): Promise<Workspace[]> => (await desk.call("list_workspaces", {})).workspaces.map(plainName);

    const start = async () => {
      // 第一次呼叫要等元件啟動，約 2 秒。
      const slow = setTimeout(() => go(() => {
        panel.replaceChildren(page(message("info", `正在啟動${title}，通常幾秒就好…`)));
        return () => {};
      }), SLOW_MS);
      await guard(enter, () => clearTimeout(slow));
    };
    const enter = async () => {
      if ((await componentStatus()).state !== "ready") return install();
      const all = await workspaces();
      const open = all.find((w) => w.selected && !w.problem);
      await loadFont();
      if (!open || arrivals?.pending()) return go(chooser(desk, all, () => void start()));
      go(workPage(desk, open, flavor, { onChoose: () => void guard(choose), onRestart: () => void start(), onInstall: (problem) => void guard(() => install(problem)) }));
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
      panel.replaceChildren(page(message("error", reason(error)), button("再試一次", () => void start()),
        ...(settings ? [button("設定", () => settings(desk, () => void start()))] : [])));
      return () => {};
    });
    panel.replaceChildren(page(message("info", `正在開啟${title}…`)));
    void start();
    arrivals?.onArrive(() => void start());
  },
});
