# 文件目錄

| 想做什麼 | 看這份 |
| :-- | :-- |
| 用 AnvilKit | [使用說明](usage.md)，每個功能的細節在 [guide/](guide/) |
| 看支援哪些版本、哪些還沒驗證 | [支援與限制](guide/支援與限制.md) |
| 用指令操作地圖翻譯 | [命令列用法](guide/命令列.md) |
| 改程式、打包、發佈 | [開發](dev/開發.md)、[toolkit/README.md](../toolkit/README.md) |
| 改主程式和元件之間的約定 | [介面規格](介面規格.md) |
| 幫版本、里程碑、分支或文件取名 | [命名規則](dev/命名規則.md) |
| 看兩位作者最近改了什麼、交接什麼 | [修改記錄與交接](changelog.md)，只讀前 100 行 |

## 資料夾

| 位置 | 內容 |
| :-- | :-- |
| `usage.md`、[guide/](guide/) | 給使用者的說明 |
| [dev/](dev/)、`介面規格.md`、`spikes.md` | 給開發者的說明；後兩份有程式連到，不能搬 |
| `changelog.md` | 兩位作者的交接 |
| [plans/](plans/) | 還在用的計畫 |
| [acceptance/](acceptance/) | 驗收與測試紀錄 |
| [archive/](archive/) | 不再使用的文件 |
| [images/](images/) | 說明用的圖 |

## 計畫

| 計畫 | 內容 | 狀態 |
| :-- | :-- | :-- |
| P6：[更新計畫 v6.1](plans/AnvilL10n-更新計畫-v6.1.md) | 伺服器管理：建立、設定、備份、玩家、多個世界、Fabric、Paper、資料包、同步資料夾的備份，在背景執行 | 程式已併進 `main`，還沒發佈；待人工驗收。`P6-U7`（直接上傳雲端）擱置 |
| P5：[更新計畫 v5.2](plans/AnvilL10n-更新計畫-v5.2.md) | 記憶體與檔案佔用最佳化計畫書 | 9 個問題在 3.0.1 修好；最佳化只做完 `P5-T5` |
| P4：[更新計畫 v4.2](plans/AnvilL10n-更新計畫-v4.2.md) | 存檔、一鍵附魔、在應用內翻譯、模組翻譯 | 部分待驗收 |
| P3：[更新計畫 v3.6](plans/AnvilL10n-更新計畫-v3.6.md) | 1.0.0 到 2.0.0 的架構與里程碑；第 0 節是還沒做完的項目 | 部分待驗收 |

細部設計：[P3-T4 村民商人與生怪磚](plans/P3-T4-村民商人與生怪磚.md)、[P4-U5 模組翻譯](plans/P4-U5-模組翻譯.md)。技術試驗的結論：[spikes.md](spikes.md)。

## 驗收與測試紀錄

- [acceptance/](acceptance/)：主程式每一版的測試紀錄，檔名是 `v<版本>.md`。
- [acceptance/P6/](acceptance/P6/)：伺服器管理每個里程碑的驗收，整合的結果在 [J1](acceptance/P6/J1.md)。
- [acceptance/P5/](acceptance/P5/)：3.0.0 的[功能、記憶體與檔案大小測試報告](acceptance/P5/T0-記憶體與大小.md)，和每個階段的記憶體記錄（CSV）。
- [acceptance/P3/](acceptance/P3/)：P3 每個里程碑的驗收，還有 1.0.0 的[端對端測試](acceptance/P3/E2E.md)與[執行進度](acceptance/P3/進度.md)。

## 封存

[archive/](archive/) 是已經被取代的計畫，只供查以前的決定，**不要照著做**。更新計畫 v3.0～v3.5 的內容都在 v3.6 裡；v4.0 的內容除了取消的自動更新，都在 v4.2 裡；v5.1 的內容都在 v5.2 裡；v5.0 的內容除了拿掉 `cryptography`，都在 v5.1 裡；v6.0 的內容除了備份存放的方式，都在 v6.1 裡。

`archive/changelog-<年>-<月>.md` 是比較舊的修改記錄，用搜尋的，不用讀完。

[archive/2026-12-22-測試/](archive/2026-12-22-測試/測試報告.md) 是 1.0.0 之前的測試報告和當時的腳本；還在用的測試已經移到 `tests/gaps/`、`tests/safety/`。

例外：計畫書 v2.0（P2）的第 3 節、4.4 和 5.4 仍然有效，範圍見[更新計畫 v3.6](plans/AnvilL10n-更新計畫-v3.6.md) 的 1.1。
