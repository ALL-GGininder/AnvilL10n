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

## P4-U5.0：遊戲怎麼讀模組的語言檔 —— 照預期

日期：2026-12-25。給[模組翻譯](plans/P4-U5-模組翻譯.md)用。

**做法**：不開遊戲，用 Java 直接呼叫遊戲的 `ClientLanguage` 和 `MultiPackResourceManager`，載入自編的模組與資源包，再查每個鍵顯示什麼。相容與否用遊戲的 `Pack.getCompatibility()`。程式都來自這台電腦已經安裝的遊戲，只讀不改：

| 版本 | 程式的來源 |
| :-- | :-- |
| 1.20.1 | Forge 47.4.6 改過的 `ClientLanguage` |
| 1.21.7、1.21.10 | Fabric 改名後的 jar |
| 26.1 | 原版 jar，名稱沒有混淆 |

**結果**（四個版本都相同）：

| 試了什麼 | 結果 |
| :-- | :-- |
| 模組附一半繁中，資源包放另一半 | 兩邊都在，沒翻的是英文 |
| 和另一個繁中資源包一起用，順序對調 | 沒有重複的鍵時，結果相同 |
| 資源包不變，增加或移除模組 | 新模組是英文，其他不變 |
| 兩個命名空間有同一個鍵（只試 1.20.1、26.1） | 只顯示其中一個，和資源包的順序無關 |
| 註解、`#`、BOM | 讀得到 |
| 結尾多逗號、空檔案 | 略過那一個檔案，其他照常 |
| 值不是文字 | 之前的鍵還在，之後的都讀不到 |
| `%d`、`%.2f` | 換成 `%s`，參數正確帶入 |
| 譯文要的參數比給的多 | 沒有例外；顯示原始的 `%2$s`，或前面加上 `Format error` |

`pack.mcmeta` 的寫法：

| 寫法 | 1.20.1、1.21.7 | 1.21.10、26.1 |
| :-- | :-- | :-- |
| 只有 `pack_format` | 相容 | 不相容（`UNKNOWN`） |
| `pack_format`＋`supported_formats` | 相容 | 不相容（`UNKNOWN`） |
| `pack_format`＋`min_format`＋`max_format` | 相容 | 相容 |
| 三種都寫 | 相容 | 不相容（`UNKNOWN`） |

**限制**：只執行讀取的程式，沒有看遊戲畫面，也沒有經過載入器排列資源包的那一步。沒試過 1.17～1.19、1.21.11、26.4.1、NeoForge 和 Quilt。

做好之後，真的成品用 `tools/check_pack.py` 在上面四個版本再試過一次：每個鍵顯示的文字都正確，遊戲也判定相容。

### 常用詞有沒有用 —— 有，但只在分成好幾次對話時

日期：2026-12-25，Claude Code 2.1.337，省額度的模型（haiku）。10 個形容詞乘 20 個名詞，共 200 個自編名稱，看同一個英文字是不是都翻成同一個中文。

| 怎麼翻 | 沒有常用詞，不一致的 | 有常用詞 |
| :-- | --: | --: |
| 同一個對話翻完（一批 100 筆） | 0／400 | 0／400 |
| 每批都是新的對話（一批 40 筆） | 77／400 | 0／400 |

同一個對話看得到自己前面翻的，所以差別要在分次翻的時候才會出現。模組多、要翻好幾次的，就是這種情況。名稱是自編的，而且只翻了一次，數字只能當參考。

## P4-U3.0：在 AnvilKit 裡啟動 Claude Code —— 可行

日期：2026-12-25，Claude Code 2.1.337，Windows 11。給[更新計畫 v4.2](plans/AnvilL10n-更新計畫-v4.2.md) 的 U3 用。

**做法**：用元件 1.1.4、自編地圖和獨立的 `ANVILKIT_HOME`。需要很多次的項目，讓真的 `claude.exe` 連到本機寫的假服務（`ANTHROPIC_BASE_URL`），不用帳號，也不送出文字；最後再用真的帳號各翻一次。

| 項目 | 結果 |
| :-- | :-- |
| 計畫的背景參數，提示從 stdin 送 | 5 個工具都能呼叫，沒有詢問權限。工具的回答在 `user` 事件的 `tool_result`，`content` 是 JSON 文字，另有 `tool_use_result.structuredContent` |
| `--max-turns 1` | `subtype` 是 `error_max_turns`，原因在 `errors`，結束代碼 1 |
| 不認得的參數 | 沒有 `result`，`stderr` 是 `error: unknown option '…'`，結束代碼 1 |
| 服務回 429 | 一直送 `system/api_retry`，最多 10 次，間隔越來越長 |
| 使用者設定裡的 hook 和 MCP | 沒有執行、沒有載入；拿掉 `--setting-sources`、`--strict-mcp-config` 對照時都有 |
| 使用者的 `CLAUDE.md` | **`--setting-sources project` 擋不住**，要設 `CLAUDE_CODE_DISABLE_CLAUDE_MDS=1`。`--safe-mode` 會連工具一起關掉，不能用 |
| `claude.exe`、`claude.cmd`，路徑有中文和空白 | 都能啟動，中文不變 |
| `claude auth status --json` | `authMethod` 分得出 `none`、`claude.ai`、`api_key`。**登入已經過期時仍可能說有登入**，要等真的執行才知道，所以執行時的「登入過期」也要處理 |
| 終端機（ConPTY＋`portable-pty`） | 能啟動、改變大小、結束，中文往返不變。Windows 會先問游標在哪裡（`ESC[6n`），沒有回答就一直等；xterm.js 會自動回答 |
| 終端機裡的工具限制 | 有效，只有那 5 個工具，也沒有詢問權限 |
| 信任資料夾的詢問 | 每個新的資料夾第一次會問，**預設停在「No, exit」** |
| `xterm.js` 6.0.0 在 WebView2 | 沒有 CSP 錯誤，中文剛好佔兩格 |
| 使用條款（2026-12-25 查 [Legal and compliance](https://code.claude.com/docs/en/legal-and-compliance)） | 使用者可以用自己的訂閱登入**沒有修改過的** Claude Code，登入要走 Anthropic 自己的流程。不允許第三方在自己的程式裡提供 Claude.ai 登入、替使用者轉送訂閱的請求、保存登入資料，產品名稱也不能用 Claude Code。**沒有直接寫到「由桌面程式啟動使用者自己安裝的 Claude Code」可不可以** |
| 以後可能改變（[Headless](https://code.claude.com/docs/en/headless)） | `--bare` 以後會變成 `-p` 的預設值，而它不使用訂閱登入。改了之後，背景翻譯會說沒有登入，要跟著改參數 |
| 大小 | `anvilkit.exe`＋`WebView2Loader.dll` 是 5,789,296 位元組（含 U1、U2），上限 6,000,000 |
| 真的帳號，自編地圖 | 名稱 16 筆、其他 43 筆，全部合格；其他文字在 AnvilKit 裡 33 秒翻完 |

## P6-T0、P6-T2：在背景管理伺服器 —— 做得到

日期：2026-12-25，Windows 11。給[更新計畫 v6.1](plans/AnvilL10n-更新計畫-v6.1.md) 用。

先用假伺服器（`toolkit/crates/server/tests/bin/fake_server.rs`）試，2026-12-26 再用真的伺服器（`accept -- server`，使用者 2026-12-22 自己同意過 EULA）。之前寫「這台電腦沒有人同意過 EULA」是錯的。

### P6-T0

| # | 項目 | 結果 |
| --: | :-- | :-- |
| 1 | 關掉視窗後繼續執行 | 可以。視窗放在「一起結束」的 Job 裡，Job 關掉後伺服器還在，指令有回應。從檔案總管、終端機、捷徑各開一次還沒試 |
| 2 | 強制結束保管程序 | Java 不會跟著結束，認得出「失去控制」。1.20.6、1.21.11、26.4.1 的 CPU 是 0.1～0.8%，強制結束後可以再啟動，世界沒有壞 |
| 3 | 登出和關機 | 顯示「正在存檔」並請 Windows 等待**不夠**：Java 不到 1 秒就被結束。要讓保管程序最先收到通知，按了「仍要關機」大約還有 4～5 秒，沒有按就會一直等。真的電腦登出和關機各 3 次，1.1 GB 的世界都存完，見 [P6-J1 的「關機」](acceptance/P6/J1.md#關機) |
| 4 | 線上備份 | 可以。三個版本各備份 20 次，途中一直改變世界，20 份都還原得回來 |
| 5、6 | 死亡座標、`expires` | **還沒試**，要有玩家進去 |
| 7 | 中文 | Java 21 和 25 往返都正確；世界和備份的資料夾用了中文和空白 |
| 8 | 管道的權限 | 權限清單只有目前的使用者，拒絕遠端連線，同名的第二個建立不起來。用另一個帳號連線還沒試 |
| 9 | 大小 | 管道、圖示和保管程序讓執行檔多 162,816 位元組（用 `tauri build` 量）；還不含備份 |

另外發現：

- **不能用標準函式庫啟動保管程序**：它會讓新的程序繼承視窗開著的檔案和管道，視窗關掉後還占著。改成直接呼叫 `CreateProcessW`，不繼承。
- 保管程序閒置時的私人工作集 1.7 MB，CPU 是 0（發佈版，上限 15 MB）。
- 視窗送出要求後馬上關掉，保管程序送訊息會失敗，但還是要把收到的要求做完，否則「停止」會不見。

### P6-T2

| # | 項目 | 結果 |
| --: | :-- | :-- |
| 6 | Fabric：1.20.6、1.21.11、26.4.1，Loader 0.20.1 | 7～8 個檔案的 SHA-256 都相符；`--initSettings` 可以用；沒有同意 EULA 時自己結束。啟動到 `Done` 還沒試 |
| 7 | Paper：1.20.6（第 151 版）、1.21.11（第 133 版）、26.4.1（第 90 版，測試版） | SHA-256 都相符；沒有同意 EULA 時自己結束，結束碼是 0。啟動到 `Done` 還沒試 |
| 1 | 長指令 | 256、32,500、100,000 個字元都送得到，內容完整（三個版本，用 `data merge storage`；`/give` 要有玩家） |
| 3 | 資料包 | 放進去之後要先 `datapack list`，伺服器才認得；停止時放進去的，啟動時自己啟用。停止時從 `level.dat` 看得到 |
| 8 | 大小 | `anvilkit.exe`＋`WebView2Loader.dll` 是 7,076,976 位元組，比 3.0.2 多 1,251,328 |
| 2、4、5 | 送給玩家、資源包的上限、睡眠 | **還沒試**，要有玩家或由人操作 |

Fabric 要注意的：

- 清單裡 `fabric-loader` 和 `intermediary` **沒有雜湊**，要另外向 Fabric 的 Maven 拿同名的 `.sha256`。
- 要加 `-Dfabric.gameJarPath=server.jar`，否則說找不到遊戲。
- **一定要加 `-Djava.awt.headless=true`**：出錯時它會開一個視窗等人按，在背景執行就永遠不會結束。
- 第一次啟動要 25～30 秒整理檔案。
- 錯誤訊息會跟著 Windows 的語言翻譯，要固定用英文才認得出原因。

Paper 要注意的：

- 主控台是 `[時間 等級]: 內容`，但剛開始的幾行沒有時間。
- 原版的檔案先放在 `cache/mojang_<版本>.jar`，它就不會再下載一次。
- 26.4.1 的警告帶有色碼，要加 `-Dterminal.ansi=false`。
- 第一次啟動要 26～42 秒整理檔案。
- **難度記在每個世界裡**，已經有的世界不看 `server.properties`，要用 `/difficulty` 改，而且三個維度各自一份。
- 匿名統計看 `plugins/bStats/config.yml` 的 `enabled`（從三個版本的程式確認名稱，還沒有看過實際的連線）。

Java：微軟商店版的啟動器把 Java 放在 `%LOCALAPPDATA%\Packages\Microsoft.4297127D64EC6_8wekyb3d8bbwe\LocalCache\Local\runtime`，不在 `.minecraft`，兩個地方都要找。
