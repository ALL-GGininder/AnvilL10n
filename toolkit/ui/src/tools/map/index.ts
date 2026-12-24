// 地圖翻譯的畫面（J1 負責）。
//
// | 檔案 | 內容 |
// |---|---|
// | `start.ts` | 選地圖、匯入 |
// | `work.ts`、`dialogs.ts` | 建立中文地圖、檢查、匯出、還原 |
// | `settings.ts` | 存放地圖的資料夾、遊戲資料夾、表格字型 |
//
// 譯文表格、名稱確認、存檔等和模組翻譯共用，在 `../shared/translate/`。
import { translateTab } from "../shared/translate/tab";
import { settingsDialog } from "./settings";
import { choosePage } from "./start";
import { mapFlavor } from "./work";

export const map = translateTab({ kind: "map", flavor: mapFlavor, choose: choosePage, settings: settingsDialog });
