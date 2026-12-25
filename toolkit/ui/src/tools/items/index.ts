// 物品產生器：物品、村民商人、生怪磚三個畫面，共用同一個版本。
import { itemCatalog, versions } from "../../api";
import * as kit from "../../kit";
import { itemPage } from "./item/item";
import { type Kind, type Page, type Shell, pictures, reasonOf } from "./shared/shell";
import { spawnerPage } from "./entities/spawner";
import { villagerPage } from "./entities/villager";

const VERSION_KEY = "items-version";
/** Windows 預設的連點間隔。 */
const DOUBLE_CLICK_MS = 500;

export const items: kit.Tab = {
  id: "items",
  title: "物品產生器",
  mount(panel) {
    // 主程式沒有回應時也要說明原因，而不是一片空白。
    start(panel).catch((error) => panel.replaceChildren(kit.message("error", `物品產生器沒有載入：${reasonOf(error)}`)));
  },
};

async function start(panel: HTMLElement): Promise<void> {
  const list = (await versions()).toReversed();
  const saved = localStorage.getItem(VERSION_KEY);
  let version = list.find((v) => v.version === saved)?.version ?? list[0].version;
  const pages = new Map<Kind, Page>();
  let now: Kind = "item";

  // 連點兩下換畫面時，第二下會落在新畫面同一個位置的按鈕上，要擋下。
  let [switched, x, y, blocked] = [-Infinity, NaN, NaN, false];
  panel.addEventListener("pointerdown", (event) => {
    blocked = event.timeStamp - switched < DOUBLE_CLICK_MS && Math.hypot(event.clientX - x, event.clientY - y) < 4;
    [x, y] = [event.clientX, event.clientY];
    if (blocked) event.stopPropagation();
  }, true);
  panel.addEventListener("click", (event) => {
    // `detail` 是 0 的是用鍵盤按的。
    if (blocked && event.detail > 0) event.stopPropagation();
    blocked = false;
  }, true);

  const reload = () => pages.forEach((page) => page.reload());
  /** 使用者可能剛在啟動器裝好這個版本，切回來時看一次；譯名已經是這個版本的，就不會有更合適的。 */
  const look = async () => {
    const [wanted, before] = [version, first.source()];
    if (!panel.isConnected || before === wanted) return;
    const found = await itemCatalog(wanted).then(pictures, () => before);
    if (found !== before && wanted === version && first.source() === before) dispatchEvent(new Event("gamechange"));
  };
  const show = (kind: Kind) => {
    // 第一次切過去才準備。
    if (!pages.has(kind)) {
      const page = kind === "villager" ? villagerPage(shell) : spawnerPage(shell);
      pages.set(kind, page);
      panel.append(page.node);
    }
    now = kind;
    switched = performance.now();
    pages.forEach((page, other) => { page.node.hidden = other !== kind; });
    // 原來的按鈕已經看不到了，焦點要跟過去，才能繼續用鍵盤操作。
    pages.get(kind)!.focus();
  };
  const shell: Shell = {
    versions: list,
    get version() { return version; },
    setVersion(next) {
      version = next;
      localStorage.setItem(VERSION_KEY, next);
      reload();
    },
    show,
    edit(item, title, done) {
      const from = now;
      show("item");
      // 借用之後才會有「完成」，所以再放一次焦點。
      first.lend(item, title, (result) => {
        show(from);
        if (result) done(result);
      });
      first.focus();
    },
  };
  const first = await itemPage(shell);
  pages.set("item", first);
  panel.append(first.node);
  addEventListener("gamechange", reload);
  addEventListener("focus", () => void look());
}
