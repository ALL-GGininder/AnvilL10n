// 物品產生器：物品、村民商人、生怪磚三個畫面，共用同一個版本。
import { versions } from "../../api";
import * as kit from "../../kit";
import { itemPage } from "./item/item";
import { type Kind, type Page, type Shell, reasonOf } from "./shared/shell";
import { spawnerPage } from "./entities/spawner";
import { villagerPage } from "./entities/villager";

const VERSION_KEY = "items-version";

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

  const reload = () => pages.forEach((page) => page.reload());
  const show = (kind: Kind) => {
    // 第一次切過去才準備。
    if (!pages.has(kind)) {
      const page = kind === "villager" ? villagerPage(shell) : spawnerPage(shell);
      pages.set(kind, page);
      panel.append(page.node);
    }
    now = kind;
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
}
