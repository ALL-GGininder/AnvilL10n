![AnvilKit：給 Minecraft Java 版的 Windows 小工具，有地圖翻譯、模組翻譯和物品產生器](docs/images/cover.png)

# AnvilKit

給 Minecraft Java 版的 Windows 小工具：把英文地圖和模組翻成台灣繁體中文，用畫面做出想要的物品、村民商人和生怪磚。不用會寫程式，也不用背指令。

**[下載 v3.0.2](https://github.com/ALL-GGininder/AnvilL10n/releases/tag/v3.0.2)**｜[使用說明](docs/usage.md)｜[支援與限制](docs/guide/支援與限制.md)｜[回報問題](https://github.com/ALL-GGininder/AnvilL10n/issues)

## 地圖翻譯

找出地圖裡的告示牌、書、對話和任務文字，你自己翻，或交給你的 AI 助理翻，再做成一張新的中文地圖。原圖不會被修改。

![地圖翻譯的畫面：左邊是分類，中間是原文與譯文對照](docs/images/map-translate.png)

[怎麼翻譯地圖](docs/guide/翻譯地圖.md)

## 模組翻譯

把模組缺少的繁體中文翻好，做成一個資源包，放進遊戲就能用。模組不會被修改。

![模組翻譯的畫面：左邊是分類，中間是原文與譯文對照](docs/images/mods-translate.png)

[怎麼翻譯模組](docs/guide/翻譯模組.md)

## 物品產生器

設定名稱、附魔、交易和怪物，直接得到可以貼進遊戲的指令。做好的可以存檔，之後再拿來用。

![物品產生器的畫面：左邊是設定，右邊是附魔，最下面是指令](docs/images/item-generator.png)

| 村民商人 | 生怪磚 |
| :-: | :-: |
| ![村民商人的畫面：中間是交易清單](docs/images/villager.png) | ![生怪磚的畫面：中間是會生成的生物](docs/images/spawner.png) |

[怎麼產生物品](docs/guide/產生物品.md)

## 開始使用

1. 到[發佈頁](https://github.com/ALL-GGininder/AnvilL10n/releases/tag/v3.0.2)下載檔名是 `AnvilKit` 開頭的壓縮檔。
2. **先解壓縮**，再開啟 `anvilkit.exe`。不需要安裝，也不需要系統管理員權限。
3. 物品產生器馬上就能用。要翻譯時，在「地圖翻譯」或「模組翻譯」按「安裝」，下載大約 25 MB 的翻譯元件。

需要 Windows 11，以及用官方啟動器啟動過一次的 Minecraft Java 版。Windows 或防毒軟體跳出警告時，先看[怎麼核對檔案](docs/usage.md#windows-或防毒軟體擋下程式)，不要為了它關掉防毒軟體。

## 下一版：伺服器

4.0.0 會加上伺服器管理，**還沒發佈**：在自己的電腦開 Minecraft 伺服器，和同一個網路的朋友一起玩。[先看說明](docs/guide/管理伺服器.md)

## 使用前要知道的事

- 做好的地圖、資源包和指令，**還沒有在遊戲裡驗收過**。請先自己玩一遍，再給別人玩。[還沒驗證的項目](docs/guide/支援與限制.md#還沒有驗證的)
- **公開翻譯過的地圖或模組之前，一定要先取得原作者的同意**；模組要看它的授權。
- AnvilKit 不會上傳你的地圖或模組。**用 AI 助理翻譯時，裡面的文字會送到它的服務。**[隱私](docs/usage.md#隱私)

## 文件

| 想做什麼 | 看這份 |
| :-- | :-- |
| 一步一步學會用 | [使用說明](docs/usage.md) |
| 用指令操作 | [命令列用法](docs/guide/命令列.md) |
| 改程式 | [開發](docs/dev/開發.md) |
| 找計畫、測試紀錄和其他文件 | [文件目錄](docs/README.md) |

## 授權與聲明

Copyright (C) 2026 DreamOver9183、elvischen0226-sudo。以 [AGPL-3.0-only](LICENSE) 授權，不提供任何擔保。可以使用、修改和散布，商業用途也可以；散布原版或修改版，或把修改版放在網路上給別人用時，要用同一份授權提供完整的原始碼。這一段只是摘要，以 LICENSE 為準。

你翻譯的地圖和模組不受這份授權限制，權利仍然屬於原作者。第三方程式和字型的授權在下載檔案和翻譯元件的 `licenses` 資料夾。

NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.

這不是 Minecraft 的官方產品，沒有經過 Mojang 或 Microsoft 認可，也和它們沒有關係。這個專案不包含 Minecraft 的遊戲檔案、材質或字型。圖中是正式版 3.0.2 的畫面；地圖、模組、物品圖示和名稱都是自己做的示範內容。
