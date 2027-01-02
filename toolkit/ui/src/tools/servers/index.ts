// 伺服器管理（P6）：建立、啟動和管理 Minecraft 伺服器。視窗關掉後，伺服器照樣在背景執行。
//
// | 檔案 | 內容 |
// |---|---|
// | `create.ts` | 建立、匯入 |
// | `server.ts` | 一個伺服器的外框：狀態、啟動與停止、左邊的選單 |
// | `overview.ts`、`console.ts` 等 | 左邊選單的每一頁 |
// | `cores.ts` | 種類：建立時的選擇、換種類、更新 Paper |
// | `live.ts` | 和背景程序的連線 |
// | `host.ts`、`send.ts` | 從其他分頁來的：用地圖開伺服器、送出物品 |
// | `closing.ts` | 關閉視窗前的說明 |
// | `words.ts`、`desk.ts` | 句子、共用的彈窗 |
import { type ServerCard, serverList } from "../../api";
import * as kit from "../../kit";
import { isAway } from "../shared/away";
import { adopt, adoptFailed, createPage } from "./create";
import { takeMap } from "./host";
import { type Screen, serverPage } from "./server";
import { CORES, reasonOf, stateOf } from "./words";

const POLL_MS = 3000;

export const servers: kit.Tab = {
  id: "servers",
  title: "伺服器",
  mount(panel) {
    // 清單、按鈕常常在按下之後換掉，連按時不能按到換上來的那一個。
    kit.steady(panel);
    let screen: Screen = { close: () => {} };
    /** 換一個畫面之前，先收掉原本的。 */
    const go = (show: () => Screen) => {
      screen.close();
      screen = show();
    };
    const open = (card: ServerCard) => go(() => serverPage(panel, card, list));
    const openNew = async (id: string) => {
      const from = screen;
      const card = (await serverList()).find((card) => card.id === id);
      // 等的時候已經換到別的畫面。
      if (screen !== from) return;
      if (card) open(card);
      else list();
    };
    const create = (map?: string) => go(() => createPage(panel, { map, onDone: (id) => void openNew(id), onBack: list }));
    const list = () => go(() => listPage(panel, open, () => create(), (id) => void openNew(id)));
    list();
    // 地圖翻譯匯出之後按了「用這張地圖開伺服器」。
    takeMap((map) => { if (!screen.leaving?.(() => create(map))) create(map); });
  },
};

function listPage(panel: HTMLElement, onOpen: (card: ServerCard) => void, onCreate: () => void, onAdopted: (id: string) => void): Screen {
  let left = false;
  let drawn = "";
  const found = kit.stack();
  panel.replaceChildren(kit.page(
    kit.text("Minecraft 伺服器"),
    kit.text("在這台電腦開自己的伺服器，不用打指令。關掉 AnvilKit 之後，伺服器會繼續在背景執行。支援 1.20.5 到 26.4.1 的原版、Fabric 和 Paper。", "soft", { wrap: true }),
    kit.button("建立伺服器", onCreate, { tone: "primary" }),
    kit.button("匯入現有的伺服器", () => adopt((id) => { if (!left) onAdopted(id); }).catch(adoptFailed)),
    found));
  const look = async () => {
    try {
      const cards = await serverList();
      // 內容沒變就不重畫，正在用鍵盤選的那一顆才不會不見。
      const next = JSON.stringify(cards);
      if (left || next === drawn) return;
      drawn = next;
      const at = [...found.querySelectorAll("button")].indexOf(document.activeElement as HTMLButtonElement);
      found.replaceChildren(...(cards.length ? [kit.text("你的伺服器"), ...cards.map((card) => {
        const players = card.status?.players.length;
        return kit.entry(card.name, stateOf(card).label + (players ? `．${players} 人在線上` : ""), `${card.core ? CORES[card.core] : ""} ${card.version}${card.port ? `．連接埠 ${card.port}` : ""}`.trim(), () => onOpen(card));
      })] : []));
      found.querySelectorAll("button")[at]?.focus();
    } catch (error) {
      // 下次讀到的就算和上次一樣，也要把錯誤換掉。
      drawn = "";
      if (!left) found.replaceChildren(kit.message("error", `讀不到伺服器的清單：${reasonOf(error)}`));
    }
  };
  void look();
  const timer = setInterval(() => { if (panel.isConnected && !isAway(panel)) void look(); }, POLL_MS);
  return {
    close() {
      left = true;
      clearInterval(timer);
    },
  };
}
