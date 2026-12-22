// 物品產生器的畫面（T2 負責）。
import { message, type Tab } from "../../kit";

export const items: Tab = {
  id: "items",
  title: "物品產生器",
  mount(panel) {
    panel.append(message("info", "還沒完成。"));
  },
};
