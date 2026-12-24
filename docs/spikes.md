# M0 技術試驗結論

重跑方式（Windows PowerShell，於 repo 根目錄）：

```powershell
.venv\Scripts\python.exe -m pytest -q -rs tests/test_spikes.py
```

測試環境：Windows 11、Python 3.14、mecha 0.107.0、beet 0.122.0。

## S1：用 mecha 定位文字元件 —— 成功，採用

**問題**：回填時只想替換文字元件那一小段，其他位元組不動，所以需要知道它在原始碼中的精確位置。

**結果**：`node.location.pos` 到 `node.end_location.pos` 正好切出原始片段。以下情況都正確：

- `tellraw`、`title`、`bossbar`、`scoreboard objectives add`、`team modify`，以及包在 `execute … run` 裡面的指令
- JSON 寫法與 SNBT 寫法、跳脫字元、表情符號、行尾 `\` 續行
- LF 與 CRLF 換行
- 1.19.3、1.21.4、1.21.8

**限制與後續做法**：

| 發現 | 做法 |
| :-- | :-- |
| 檔案中有一行解析失敗，整個檔案都不會有結果 | M3 逐行解析（續行合併成一行），失敗的行標 `unparsed`，其他行照常處理 |
| 檔案開頭有 BOM 時，第一行解析失敗 | M3 先移除 BOM 再解析，並記錄位移 |
| `$` 巨集行只分成文字與變數，沒有元件結構 | 維持原計畫，M3 標 `manual` |
| 位置以字元計算，不是位元組 | 讀檔時不得轉換換行符號；切換也在字串上進行 |
| 1.21.4 以前的物品名稱是「NBT 字串裡的 JSON」，mecha 只給外層字串的位置 | M8 處理時，內層需另外解析並重新跳脫 |
| 1.21.8 的元件是 `AstNbt*` 節點，1.21.4 以前是 `AstJson*` | M2 的兩種編解碼器分別對應 |
| 不支援 1.21.5 起新增的 `\x41`、`\U0001F600`、`\N{Snowman}` 跳脫字元，以及 `bool(…)`、`uuid(…)`（M2 時發現） | 元件本身由 `textcomp` 解析，都支援；但整行指令仍要靠 mecha，所以 M3 遇到時會標 `unparsed` |

不需要自寫詞法器。

## S2：用 client jar 啟動專用伺服器 —— 成功，採用

**問題**：本機只有遊戲啟動器下載的 client jar，沒有官方 `server.jar`。

**結果**：client jar 內含 `net.minecraft.server.Main`，搭配版本描述檔列出的函式庫與啟動器附的 Java，可以啟動。1.17.1、1.19.3、1.21.4、1.21.8 都執行到 EULA 提示後正常結束（exit 0），遊戲資料夾沒有被修改。不需要另外下載 `server.jar`。

指令由 `src/anvill10n/server/process.py` 的 `server_command()` 組出。

**限制**：

- 這項試驗只驗證到 EULA 提示為止。使用者同意 EULA 後，已在 M7 確認可以載入世界、執行 `reload` 與指令。
- 1.18.1 之前附的 log4j 有 CVE-2021-44228（Log4Shell）：寫進記錄檔的 `${…}` 會被執行，地圖只要用 `say` 就能觸發。啟動參數加上 `-Dlog4j2.formatMsgNoLookups=true` 關閉，已用 1.17.1 實際確認有效。
- 第一次啟動會印出找不到 `server.properties` 的 ERROR，這是正常現象；測試伺服器會先寫好這個檔案。
- 1.21.4 召喚 `text_display` 時沒有寫 `alignment`，會印出 `Display entityNot a string`，與漢化無關（M10 時發現）。
- 其他電腦的安裝位置不同時，用環境變數 `ANVILL10N_MINECRAFT`（遊戲資料夾）與 `ANVILL10N_JAVA`（Java 執行檔）指定。
