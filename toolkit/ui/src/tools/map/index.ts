// 地圖翻譯的畫面（J1 負責）。
import { message, type Tab } from "../../kit";

export const map: Tab = {
  id: "map",
  title: "地圖翻譯",
  mount(panel) {
    panel.append(message("info", "還沒完成。"));
  },
};
