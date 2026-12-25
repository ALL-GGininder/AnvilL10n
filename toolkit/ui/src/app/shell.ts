// 外殼：設定、頁籤，第一次啟動時的非官方聲明。
import { DISCLAIMER } from "./about";
import { getSettings } from "../api";
import { setScale, tabs, toast } from "../kit";
import { settingsButton } from "./settings";
import { remindMoved } from "../tools/shared/agent";
import { items } from "../tools/items";
import { map } from "../tools/map";
import { mods } from "../tools/mods";
import { enableMods } from "../tools/mods/arrive";
import { servers } from "../tools/servers";
import { askBeforeClosing } from "../tools/servers/closing";
import { enableHosting } from "../tools/servers/host";
import { watchWindow } from "../tools/shared/away";
import { beforeClosing, guardWindow } from "../tools/shared/unsaved";

const NOTICED = "shell-noticed";

export async function start(root: HTMLElement): Promise<void> {
  // 介面大小以設定檔為準；讀不到就用網頁自己記得的。
  await getSettings().then(({ scale }) => setScale(scale)).catch(() => {});
  guardWindow();
  void watchWindow();
  const settings = settingsButton();
  const all = tabs([items, map, mods, servers], settings);
  // 從別的分頁帶東西過去：模組去翻譯，地圖去開伺服器。
  enableMods(() => all.select("mods"));
  enableHosting(() => all.select("servers"));
  beforeClosing(askBeforeClosing);
  root.replaceChildren(all);
  // 工具換了遊戲資料夾之後送出這個事件。
  addEventListener("gamechange", () => void settings.refresh());
  const problem = await settings.refresh();
  if (problem) toast("請留意", problem, 15);
  // 使用規範要求看得到聲明（計畫附錄 A.10）：第一次啟動顯示一次，之後在「設定」裡。
  if (!localStorage.getItem(NOTICED)) {
    toast("這不是 Minecraft 的官方產品", DISCLAIMER, 10);
    localStorage.setItem(NOTICED, "1");
  }
  // 讀不到就算了，不影響使用。
  void remindMoved().catch(() => {});
}
