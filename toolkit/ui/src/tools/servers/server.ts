// 一個伺服器的畫面：上面是狀態和啟動、停止，左邊選要看什麼。
import { type ServerCard, checkServer, serverList, startServer } from "../../api";
import * as kit from "../../kit";
import { isAway } from "../shared/away";
import { addonWord, addonsSection } from "./addons";
import { backupsSection } from "./backups";
import { consoleSection } from "./console";
import { deathsSection } from "./deaths";
import { confirm, failed } from "./desk";
import { type Live, live as connect } from "./live";
import { overviewSection } from "./overview";
import { packsSection } from "./packs";
import { playersSection } from "./players";
import { settingsSection } from "./settings";
import { CORES, problemText, stateOf } from "./words";
import { worldsSection } from "./worlds";

/** 多久看一次有沒有在別的地方啟動或停止（毫秒）。 */
const POLL_MS = 2000;

export interface Section {
  node: HTMLElement;
  /** 切到這一頁時呼叫。 */
  shown?(): void;
  /** 要離開這一頁。傳回 `true` 是還有沒存的東西，問過之後由它決定要不要呼叫 `go`。 */
  leaving?(go: () => void): boolean;
  /** 改過、還沒存檔。 */
  dirty?(): boolean;
  /** 離開這個伺服器時呼叫。 */
  closed?(): void;
}

export interface Context {
  id: string;
  live: Live;
  /** 最近一次看到的狀態。 */
  card(): ServerCard;
  /** 馬上再看一次狀態。 */
  refresh(): void;
  /** 狀態改變時呼叫。 */
  onChange(listener: () => void): void;
  /** 回到伺服器清單。 */
  leave(): void;
  /** 已經離開這個伺服器。等了一陣子才要開的彈窗要先看，否則會出現在別的伺服器上。 */
  left(): boolean;
}

/** 分頁裡的一個畫面。 */
export interface Screen {
  close(): void;
  /** 要換成別的畫面，和 `Section.leaving` 相同。 */
  leaving?(go: () => void): boolean;
}

const SECTIONS: { id: string; title: string; make(context: Context): Section }[] = [
  { id: "overview", title: "總覽", make: overviewSection },
  { id: "console", title: "主控台", make: consoleSection },
  { id: "settings", title: "設定", make: settingsSection },
  { id: "players", title: "玩家", make: playersSection },
  { id: "backups", title: "備份", make: backupsSection },
  { id: "worlds", title: "世界", make: worldsSection },
  { id: "packs", title: "資料包與資源包", make: packsSection },
  // 原版沒有這一頁；標題照種類換。
  { id: "addons", title: "模組", make: addonsSection },
  { id: "deaths", title: "死亡紀錄", make: deathsSection },
];

export function serverPage(panel: HTMLElement, first: ServerCard, onLeave: () => void): Screen {
  let card = first;
  let left = false;
  const listeners: (() => void)[] = [];
  const line = connect(first.id);
  // 名稱最多 60 個字，太長時換行，才不會把右邊的按鈕擠出畫面。
  const title = kit.text(first.name, "normal", { wrap: true });
  const state = kit.text("");
  const about = kit.text("", "muted");
  const start = kit.button("啟動", () => {
    if (![...made.values()].some((section) => section.dirty?.())) return void begin();
    confirm("設定還沒存檔", ["這次會用原來的設定啟動。要用新的，請先到「設定」按「存檔」。"], "照樣啟動", () => begin());
  }, { tone: "primary" });
  const stop = kit.button("停止", () => line.ask((id) => ({ do: "stop", id })).catch((error) => failed(`「${card.name}」沒有停止`, error)));
  let busy = false;
  /** 右上角那一顆現在做什麼；還沒畫過是空的。 */
  let does = "";

  /** `sure`：知道世界不見了，要讓遊戲產生全新的。 */
  const begin = async (sure = false) => {
    busy = true;
    update();
    try {
      const problems = (await checkServer(card.id)).filter(({ what }) => !sure || what !== "world_missing");
      const [first] = problems;
      if (first && left) kit.toast(`「${card.name}」還不能啟動`);
      else if (first?.what === "world_missing" && problems.length === 1) {
        confirm("產生全新的世界？", [problemText(first)], "產生新的世界", () => begin(true));
      } else if (first) {
        select("overview");
        kit.toast("還不能啟動", "請看總覽列出的問題");
      } else {
        await startServer(card.id);
        if (!left) select(now);
      }
    } catch (error) {
      failed(`「${card.name}」沒有啟動`, error);
    } finally {
      busy = false;
      await look();
    }
  };
  const update = () => {
    const status = line.status ?? card.status;
    const shown = stateOf({ ...card, status });
    kit.setText(title, card.name);
    // 第一次可能要複製 Java，磁碟慢時會等一下。
    kit.setText(state, busy && card.condition === "stopped" ? "準備啟動" : shown.label);
    state.className = `t kit-tone-${shown.tone}`;
    kit.setText(about, `${card.core ? CORES[card.core] : ""} ${card.version}`);
    const addons = links.find(({ id }) => id === "addons")!.node;
    addons.hidden = card.core !== "fabric" && card.core !== "paper";
    kit.setText(addons.querySelector<HTMLElement>(".t")!, addonWord(card.core));
    // 在另一個視窗換成了原版：沒有這一頁了。
    if (addons.hidden && now === "addons") select("overview");
    const kept = card.condition === "kept";
    // 只剩放上雲端時，再按一次就是不等了。
    const skips = kept && status?.state === "stopping" && !!status.sending;
    // 都在同一個位置：等的時候一直點，不能剛啟動就停止、剛停好又啟動，或不等雲端。
    const next = skips ? "skip" : kept ? "stop" : "start";
    if (does && does !== next) kit.fresh(kept ? stop : start);
    does = next;
    start.hidden = kept;
    start.disabled = busy || card.condition !== "stopped";
    stop.hidden = !kept;
    stop.disabled = !line.connected || (status?.state === "stopping" && !skips);
  };

  /** 一次只看一次；看的時候又有人要求，看完再看一次。 */
  let [looking, again] = [false, false];
  const look = async () => {
    if (looking) { again = true; return; }
    looking = true;
    try {
      const next = (await serverList()).find(({ id }) => id === card.id);
      if (left) return;
      if (!next) return leave();
      const changed = next.condition !== card.condition || next.name !== card.name || next.core !== card.core || next.version !== card.version;
      card = next;
      if (card.condition === "kept") await line.open();
      update();
      if (changed) listeners.forEach((listener) => listener());
    } catch {
      // 這次看不到就等下一次。
    } finally {
      looking = false;
      if (again) { again = false; void look(); }
    }
  };
  const leave = () => {
    // 移除要等一下，這時可能已經離開，正在看別的伺服器。
    if (left) return;
    close();
    onLeave();
  };
  const context: Context = {
    id: card.id, live: line, card: () => card, refresh: () => void look(),
    onChange: (listener) => void listeners.push(listener), leave, left: () => left,
  };

  const made = new Map<string, Section>();
  const main = kit.fill();
  let now = "";
  /** 啟動前有問題時會自己換到總覽，所以每一頁都要問。 */
  const leaving = (go: () => void) => [...made.values()].some((section) => section.leaving?.(go));
  const links = SECTIONS.map(({ id, title }) => {
    const node = kit.button(title, () => { if (id === now || !made.get(now)?.leaving?.(() => select(id))) select(id); });
    return { id, node };
  });
  const select = (id: string) => {
    if (!made.has(id)) made.set(id, SECTIONS.find((section) => section.id === id)!.make(context));
    now = id;
    links.forEach(({ id: other, node }) => {
      // 選到的那一頁用黃字，另外也告訴螢幕閱讀器。
      node.querySelector(".t")!.className = `t kit-tone-${other === id ? "warning" : "normal"}`;
      if (other === id) node.setAttribute("aria-current", "page");
      else node.removeAttribute("aria-current");
    });
    const section = made.get(id)!;
    // 同一頁只重讀：拿掉再放回去的話，正在打的字會不見，或被瀏覽器當成打完了存起來。
    if (section.node.parentElement !== main) main.replaceChildren(section.node);
    section.shown?.();
  };

  line.onStatus(() => {
    update();
    // 斷線時可能是停止了，也可能只是跟不上；看一次才知道。
    if (!line.connected) void look();
  });
  panel.replaceChildren(kit.screen({
    header: kit.row(kit.button("返回", () => { if (!leaving(leave)) leave(); }), title, about, state, kit.spacer(), start, stop),
    left: kit.panel("menu", ...links.map(({ node }) => node)),
    leftWidth: 100,
    main,
  }));
  select("overview");
  update();
  void look();
  const timer = setInterval(() => { if (panel.isConnected && !isAway(panel)) void look(); }, POLL_MS);
  const close = () => {
    left = true;
    clearInterval(timer);
    line.close();
    made.forEach((section) => section.closed?.());
  };
  return { close, leaving };
}
