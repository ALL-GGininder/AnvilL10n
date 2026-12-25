// 模組翻譯的畫面：把模組缺少的繁體中文翻好，做成一個資源包。
//
// | 檔案 | 內容 |
// |---|---|
// | `start.ts` | 選模組、確認遊戲版本、匯入 |
// | `arrive.ts` | 從伺服器分頁帶模組過來 |
// | `mods.ts` | 模組清單與勾選 |
// | `reload.ts` | 模組增加、更新或移除之後重新讀取 |
// | `work.ts` | 主要畫面裡專用的部分：步驟說明、只看一個模組、建立資源包 |
//
// 譯文表格、常用詞確認、存檔等和地圖翻譯共用，在 `../shared/translate/`。
import { translateTab } from "../shared/translate/tab";
import { arrivals } from "./arrive";
import { choosePage } from "./start";
import { modsFlavor } from "./work";

export const mods = translateTab({ kind: "mods", flavor: modsFlavor, choose: choosePage, arrivals });
