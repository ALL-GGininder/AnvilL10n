// 「關於」：非官方聲明（計畫附錄 A.10）、材質來源、隱私與資料的位置。
import { type AppInfo, showInFolder } from "../api";
import * as kit from "../kit";
import { PRIVACY } from "../tools/shared/privacy";

/** 使用規範建議的聲明。 */
export const DISCLAIMER =
  "NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.";

export function aboutDialog({ version, home }: AppInfo): void {
  const line = (text: string) => kit.text(text, "soft", { wrap: true });
  const said = kit.el("div");
  const box: HTMLDialogElement = kit.dialog({
    title: `關於 AnvilKit ${version}`, wide: true,
    body: [
      kit.text(DISCLAIMER, "normal", { wrap: true }),
      kit.scrollArea("關於", kit.stack(
        line("這不是 Minecraft 的官方產品，沒有經過 Mojang 或 Microsoft 認可，也和它們沒有關係。"),
        line("遊戲的材質、字型和譯名在執行時從你電腦上的遊戲讀取，沒有放進這個程式。找不到遊戲時使用自製的材質。"),
        line("AnvilKit 以 GNU AGPL 第 3 版授權，不提供任何擔保。你可以依授權條款使用、修改和散布。原始碼在 https://github.com/ALL-GGininder/AnvilL10n，授權全文是 licenses 資料夾的 AnvilKit.txt。"),
        line("這個程式使用 Tauri、Unifont 字型等第三方的程式和字型。完整的清單、原始碼的網址和授權全文在程式旁邊的 licenses 資料夾；地圖翻譯元件的在元件自己的 licenses 資料夾。"),
        kit.text("隱私", "muted"), ...PRIVACY.map(line),
        kit.text("設定、元件、記錄檔，以及地圖和譯文放在", "muted"), line(home),
        line("在地圖翻譯的「設定」另外選過地圖的資料夾時，地圖和譯文在那個資料夾。"),
        line("移除 AnvilKit：先把還要的地圖匯出，再刪掉程式的資料夾和上面這個資料夾。刪掉後，地圖和譯文都救不回來。"), said)),
    ],
    actions: [
      kit.button("開啟資料夾", () => void showInFolder(home).catch((error) => said.replaceChildren(kit.message("error", String(error))))),
      kit.button("關閉", () => box.close()),
    ],
  });
}
