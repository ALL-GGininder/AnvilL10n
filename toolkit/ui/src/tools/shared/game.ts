// 換遊戲資料夾：兩個工具的介面都用得到。
import { changeSettings, pickPath } from "../../api";
import * as kit from "../../kit";

/** 換成 `folder`（`null` 是自動尋找），並重新讀取材質與譯名。不能用時丟出原因，設定不變。 */
export async function useGame(folder: string | null): Promise<void> {
  await changeSettings({ game_folder: folder });
  await kit.loadTheme();
  dispatchEvent(new Event("gamechange"));
}

/** 讓使用者選遊戲資料夾。取消時回傳 `false`。 */
export async function pickGame(): Promise<boolean> {
  const folder = await pickPath({ kind: "folder", title: "選擇 .minecraft 資料夾" });
  if (folder === null) return false;
  await useGame(folder);
  return true;
}
