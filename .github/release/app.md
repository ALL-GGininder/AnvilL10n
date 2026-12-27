# AnvilKit {{version}}

（待填：一兩句說明這一版，以及誰需要更新）

## 改了什麼

（待填：照使用者看得到的功能分類，每項一行）

全部的項目和測試結果在 [v{{version}}.md](https://github.com/ALL-GGininder/AnvilL10n/blob/v{{version}}/docs/acceptance/v{{version}}.md)。

## 怎麼開始

1. 在下面的 Assets 下載 `AnvilKit-{{version}}-windows-x64.zip`，**先解壓縮**。
2. 開啟 `anvilkit.exe`。不用安裝，也不需要系統管理員權限。
3. 要翻譯地圖或模組時，按「地圖翻譯」或「模組翻譯」→「安裝」，程式會下載元件（約 25 MB），裝一次兩邊都能用。不能下載時，到[元件的發佈頁](https://github.com/ALL-GGininder/AnvilL10n/releases/tag/component-v{{component}})自己下載 `anvill10n-component-{{component}}.zip`，再按「從本機壓縮檔安裝」。

一步步的做法在[使用說明](https://github.com/ALL-GGininder/AnvilL10n/blob/v{{version}}/docs/usage.md)。

需要 Windows 11（64 位元），並用官方啟動器安裝、啟動過一次 Minecraft Java 版。

### 從舊版更新

1. 關閉 AnvilKit 和正在使用它的 AI 助理。
2. 把新版解壓縮，取代舊的資料夾。地圖、譯文、存檔和設定放在別的地方，會保留下來。
3. （待填：元件有沒有換。有換：用過「地圖翻譯」或「模組翻譯」的，要再按一次「更新」，換成元件 {{component}}；沒換就刪掉這一項）
4. 換了資料夾位置時，要重新複製一次 Agent 的設定，程式會提醒。

**這個程式沒有程式碼簽章**，SmartScreen 或防毒軟體可能會提醒或擋下。請核對下面的 SHA-256；不放心就不要執行，也不要為了它關掉防毒軟體。說「存取被拒」時，不要用 PowerShell 解壓縮或啟動，做法見[常見問題](https://github.com/ALL-GGininder/AnvilL10n/blob/v{{version}}/docs/usage.md#說存取被拒access-is-denied)。

**把翻譯過的地圖或模組資源包給別人之前，要先取得原作者的同意；模組要看它的授權。**

## 還沒有驗證

（待填：照測試紀錄的「沒有驗證」寫，人工驗收沒做的也要列出來）

測試結果在 [v{{version}}.md](https://github.com/ALL-GGininder/AnvilL10n/blob/v{{version}}/docs/acceptance/v{{version}}.md)。

## 隱私

AnvilKit 不會上傳你的地圖或模組，也沒有帳號。什麼時候會連到哪些網站，寫在[使用說明的「隱私」](https://github.com/ALL-GGininder/AnvilL10n/blob/v{{version}}/docs/usage.md#隱私)。用 AI 助理翻譯時，地圖或模組裡的文字會送到它的服務（找得到的玩家名稱會先遮起來；模組只送出你勾選的）。不想外流時，請自己翻或用表格。

## 檔案

| 檔案 | 用途 | 大小（位元組） | SHA-256 |
| :-- | :-- | :-- | :-- |
| `{{file}}` | 主程式，一般只要下載這個 | {{size}} | `{{sha256}}` |

翻譯元件有[自己的發佈頁](https://github.com/ALL-GGininder/AnvilL10n/releases/tag/component-v{{component}})，程式會自己下載。GitHub 自動附上的「Source code」是這一版的原始碼，一般使用不需要。

## 授權與聲明

Copyright (C) 2026 DreamOver9183、elvischen0226-sudo

以 [GNU AGPL v3](https://github.com/ALL-GGininder/AnvilL10n/blob/v{{version}}/LICENSE)（`AGPL-3.0-only`）授權，不提供任何擔保。原始碼就是這一頁的 `v{{version}}`。第三方程式與字型各有自己的授權，全文在各壓縮檔的 `licenses` 資料夾。

這個程式可以啟動你自己安裝的 Claude Code，但不是 Anthropic 的產品，也沒有經過它認可。

問題請回報到 [GitHub Issues](https://github.com/ALL-GGininder/AnvilL10n/issues)。那裡是公開的，請不要貼出未經同意的地圖或模組內容。

NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.

這不是 Minecraft 的官方產品，沒有經過 Mojang 或 Microsoft 認可，也和它們沒有關係。
