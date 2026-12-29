# AnvilL10n 更新計畫 v4.0

日期：2026-12-24。主題是 v2.2.0 的四個新功能。**還沒有開工**：使用者決定先寫下計畫。

[更新計畫 v3.6](../plans/AnvilL10n-更新計畫-v3.6.md) 的架構、狀態與待辦仍然有效，這份只加上新功能。里程碑的完整代號是 `P4-U1`～`P4-U4`，本文省略 `P4-`，規則見[命名規則](../dev/命名規則.md)。

## 0. 狀態

| 里程碑 | 內容 | 狀態 |
| :-- | :-- | :-- |
| 兩個 bug（v2.1.3、元件 1.1.2） | 多種顏色的名稱存不進去；下拉選單的外框太短 | 完成，主程式還沒打包，見[測試紀錄](../acceptance/v2.1.3.md) |
| U1 | 物品、村民商人、生怪磚存檔 | 未開始 |
| U2 | 一鍵最高階附魔，可以排優先順序 | 未開始 |
| U3 | 在應用內翻譯 | 未開始；要先做 U3.0 的試驗 |
| U4 | 自動更新主程式與元件 | 未開始；要先決定[簽章](#69-開工前要使用者決定)，再做 U4.0 的試驗 |

## 1. 已經決定的事

使用者在 2026-12-24 決定：

| 項目 | 決定 |
| :-- | :-- |
| U3 的做法 | 背景執行和內嵌終端機**都做** |
| U3 支援的 Agent | 第一版只有 Claude Code；其他家保留「複製設定」 |
| 名稱確認之後 | 使用者**再按一次按鈕**，才翻其他文字 |
| U4 自動更新 | 從發佈頁取得新的主程式與元件；預設自動，可以在設定關閉 |
| 先後 | 先發佈修 bug 的 2.1.3，再做新功能 |

沒有特別寫的做法是 Claude 提出的預設，可以再改。

## 2. 順序

元件不變，仍是 1.1.2，除非開工前又有新的元件。每個里程碑一個分支，順序是 **U1 → U2 → U4 → U3**：

- U1、U2 不需要外部服務，先做。
- U4 排在 U2 後面，因為兩個都會改設定。它越早發佈，越多人能自動收到之後的版本。
- U3 風險最高，也要用到 Claude 額度，放最後。U3 拖太久時，可以先發佈另外三個，到時先問使用者。

開工前先 `git fetch`，並確認下面提到的檔案和函式還在。這份計畫是對照 2.1.1 的程式寫的。

## 3. U1 存檔

玩家做好的物品、村民商人、生怪磚存成本機的 JSON，可以重新開啟，也能把自訂的裝備放進商人的交易和怪物的裝備格。

`%LOCALAPPDATA%\AnvilKit\library\{items,villagers,spawners}\<名稱>.json`：

```json
{ "format": 1, "kind": "item", "name": "守夜人之劍", "version": "1.21.4", "saved_at": "2026-12-24T10:00:00Z", "places": { "selector": "@p" }, "form": "command", "value": { "id": "iron_sword" } }
```

`value` 就是現有的 `Item`／`Villager`／`Spawner`；`places` 是給誰與座標；`form` 是輸出方式。

### 3.1 Rust

新增 `crates/component/src/library.rs`（掛在 `Home`，`value` 是 `serde_json::Value`）與 `src-tauri/src/commands/library.rs`（登記在 `gui.rs`）。
- 讀寫都依 `kind` 用 core 的型別**驗證**，但存與回傳都用原本的 JSON；重新序列化會把生怪磚的 `light: {}`（不限）變成自訂。
- 檔名：禁用字元換成 `_` → 去掉開頭的空白，以及結尾全部的空白與點 → 截到 80 字，再去一次結尾 → 第一個點之前（去掉尾端空白後）是保留名稱（`CON`…）時前面加 `_`，超過 80 字就再截一次、再去結尾。空的拒絕。**規則重複套用，結果必須不變**；介面傳來的檔名必須等於自己套用規則後的結果，所以 `..`、含分隔符號的都會被拒絕，`a..b` 可以用。
- 存檔先寫暫存檔再換名。撞名（不分大小寫）回傳 `exists` 與對方的 `name`，由介面詢問。**改名也一樣**，因為 Windows 的 `rename` 會直接蓋掉。改名時先寫好暫存檔（含新的 `name`），換成新檔名，再移除舊檔。**只改大小寫，或新舊名稱對應同一個檔名時走另一條路**：用暫存檔取代原檔，再把檔名改成新的大小寫，絕不移除「舊檔」，因為它就是同一個檔案。中途失敗時至少留下一份完整的檔案。壞掉的檔案不能改名。
- 清單先看大小，超過 1 MB 不讀。壞掉、`format` 較新、類型不符的照樣列出並附原因。每一項附完整路徑，供現有的 `show_in_folder` 使用。
- 刪除先確認，再移到資源回收筒（`SHFileOperationW`，`Cargo.toml` 加 `Win32_UI_Shell`）。失敗時說明原因，不改成永久刪除。

### 3.2 介面（`ui/src/tools/items/`）

- `shared/shell.ts` 的 `pageMenu` 加「存檔」「開啟存檔」；`shared/library.ts`（新）放彈窗。欄位打到一半（`problems()` 不是空的）時不能存。
- 開啟時用現有的 `restore(…)`，另外還原 `form`；目前內容改過時先用 `confirmDialog` 問。**指令版本維持目前選的**，不同時通知。內容**不刪減**：這個版本沒有的物品或附魔，由現有的檢查列出錯誤或提醒。
- 「從存檔選」：交易格用 `villager.ts` 的 `pick()`，按鈕放在 `chosen` 判斷之外，空格也能用；裝備格放在 `editSlot`，先 `things.load` 才有譯名。放進去的是**複本**，畫面上寫明。
- 裝備數量一律為 1：在 `spawner.ts` 的 `wear()` 統一處理，借用物品畫面時開啟存檔也不會漏掉。交易格保留數量，超過 99 由現有的檢查提示。

### 3.3 驗收

| 驗收條件 | 證明方式 |
| :-- | :-- |
| 三種類型存檔 → 重開程式 → 開啟，指令與輸出方式都和存檔前相同 | `tests-pixel/items.test.ts`、`entities.test.ts` |
| 存→讀的 JSON 相同，含 `light: {}` | `library.rs` 測試 |
| `..\x`→`.._x`、`CON`→`_CON`、`a:b`→`a_b`、100 字→80 字、`...` 拒絕、`. .` 拒絕、`CON .a`、`CON.`＋76 字、`CON`＋77 個空白＋`x`→`_CON`，之後都能讀、改名、刪除；規則套用兩次結果相同（另用隨機字串測） | 同上 |
| 存檔與改名撞名時兩份都還在；`sword`→`Sword` 後檔案還在，內容與檔名的大小寫都更新 | 同上 |
| 壞檔、過大、較新格式、類型不符只影響自己那一列；刪除先確認，失敗時檔案還在並說明原因 | 同上＋`ui/tests/items.test.ts`（回收的動作由參數傳入，自動測試不碰真的資源回收筒） |
| 刪除後可以從資源回收筒還原 | 人工一次，寫進 `docs/acceptance/v2.2.0.md` |
| 覆寫、未儲存、版本不同、打到一半，各有提示 | `ui/tests/items.test.ts` |
| 放進賣出格與主手後指令含相同元件；改存檔不影響複本；數量 64 的存檔放進主手是 1（兩種路徑）；交易格 100 個有錯誤 | `ui/tests/entities.test.ts` |

要跑的指令：`cargo test --locked -p anvilkit-component -p anvilkit`、`npm test`、`npm run test:pixels`、`npm run test:app -- items`、`-- entities`。

## 4. U2 一鍵最高階附魔

按一下就加上生存模式拿得到的最高等級附魔；互斥時照使用者在設定裡排的順序選。

### 4.1 規則

新增 `crates/core/src/item/best.rs`（在 `item/mod.rs`、`lib.rs` 匯出）：
- `best_enchantments(item, version, order)`：取該物品可用、不是詛咒的附魔，等級用 `max_level`；依順序加入，和已加入的互斥就跳過（兩個方向都查）。
- `enchant_groups(version)`：依互斥關係分組，供設定彈窗使用。
- 使用者的順序去掉重複後，沒列出的附魔照**預設順序**接在後面，再來才是照 ID；空清單等於預設。

| 組 | 預設順序 |
| :-- | :-- |
| 攻擊 | 鋒利 → 緻密 → 破甲 → 不死剋星 → 節肢剋星 → 魚叉 |
| 防禦 | 保護 → 投射物保護 → 爆炸保護 → 火焰保護 |
| 弓、弩 | 修補 → 無限；貫穿 → 分裂箭矢 |
| 三叉戟 | 忠誠 → 引雷 → 波濤 |
| 靴子、工具 | 深海漫遊 → 冰霜行者；幸運 → 絲綢之觸 |

### 4.2 指令與介面

- Command：`best_enchantments(id, version)`（順序由 Rust 讀設定）、`enchant_groups()`（固定用最新的支援版本，才有全部的互斥組），放在 `commands/items.rs`，並登記 `gui.rs`、補 `api.ts`。
- `item/enchantments.ts` 加「一鍵最高附魔」，依物品目前的版本判斷互斥。`set(id, level)` 不變，另加 `replace(all)`，只重算一次。取代前列出會移除與**等級會改變**的附魔（含詛咒）再確認；完全相同時只通知。沒有可用附魔的物品與附魔書停用並說明原因（一本書放全部附魔，在生存模式做不出來）。
- 說明寫明：等級是原版上限，不計算鐵砧花費。
- `app/settings.ts` →「附魔優先順序」彈窗 `app/enchant-order.ts`：每組可以上移、下移（鍵盤可操作）、恢復預設。
- `settings.rs` 加 `enchant_order: Option<Vec<String>>`；`SettingsChange` 比照 `scale`：沒有這一欄是不改，`null` 是恢復預設。退回舊版時設定檔仍讀得到，但舊版一存設定就會丟掉這一欄，寫進說明。

### 4.3 驗收

| 驗收條件 | 證明方式 |
| :-- | :-- |
| 21 個版本 × 全部物品（附魔書除外）：沒有互斥、沒有詛咒、等級等於上限，再加任何可用的**非詛咒**附魔都會互斥 | `best.rs` 窮舉測試 |
| 預設：劍是鋒利、弓是修補、三叉戟是忠誠＋引雷；重錘 1.21 起是緻密，1.20.5～1.20.6 是緻密＋破甲＋不死剋星（那兩版不互斥） | 同上 |
| 改順序後結果改變，重開仍在；恢復預設有效；舊設定檔、空清單、重複、不認得的 ID 都能用 | `settings.rs`、`best.rs`、`tests-pixel/items.test.ts` |
| 停用原因、取代確認（取消不變、降級有列出）、相同時通知、鍵盤調整 | `ui/tests/items.test.ts` |

要跑的指令：`cargo test --locked -p anvilkit-core -p anvilkit-component -p anvilkit`、`npm test`、`npm run test:pixels`、`npm run test:app -- items`。

## 5. U3 在應用內翻譯

使用者只在 AnvilKit 裡操作就能完成翻譯，不必在 AnvilKit 和 Agent 之間切換。

### 5.1 U3.0 先試再做

結果寫進 `docs/spikes.md`。用自編地圖與獨立的 `ANVILKIT_HOME`，會用少量 Claude 額度，**開始前先告訴使用者**。現有的參數組合只用假 Agent 驗證過，所以每一項都要用真的 `claude` 試：

| 項目 | 通過標準 |
| :-- | :-- |
| 背景：U3.1 的完整參數，prompt 從 stdin 送 | 5 個工具都能呼叫、沒有詢問權限；`--max-turns 1` 得到 `error_max_turns`；看得到工具結果裡的 `stage`、`accepted` |
| 隔離：先在暫時的使用者設定放一個會寫檔的 hook 和一個 MCP | 檔案沒有出現；`system/init` 只列出 `anvilkit-map` |
| `claude.exe` 與 `claude.cmd`，路徑含中文與空白 | 都能啟動，中文往返不變；`.cmd` 不行時只支援 `.exe` 並說明 |
| `claude auth status --json` | 分得出未登入、訂閱、API key |
| 終端機：同樣的限制，但沒有 `-p` | ConPTY 能啟動與結束、沒有防毒警告；工具限制有效；記下信任資料夾的詢問何時出現 |
| `xterm.js` | WebView2 主控台沒有 CSP 錯誤，中文寬度正確 |
| 大小：`npm run pack` 後 `cargo run -p accept -- T0` | `anvilkit.exe`＋`WebView2Loader.dll` ≤ 6,000,000（v2.1.3 是 5,418,608） |

終端機、xterm 或大小不通過時，背景執行照做，終端機停下來問使用者。

### 5.2 U3.1 後端：新 crate `crates/agent`

**固定在一張地圖。** Agent 模式每次呼叫都重讀目前選的地圖，所以執行中換地圖，Agent 會接著翻**另一張**。元件已支援 `serve --workspace <名稱>`，讓 `anvilkit.exe mcp map` 接受 `--at <工作區完整路徑>` 並往下傳（`main.rs`、`mcp/src/lib.rs`、`map.rs`、`link.rs`、`component/src/lib.rs` 的 `command()`、假元件）。沒有這個參數時行為不變。

**固定在一個階段。** `next_batch` 一呼叫就記一次「已發出」並回傳文字，事後才看 `stage` 已經太晚。所以 `mcp map` 再加 `--task names|text`：轉送 `next_batch` 前先呼叫同一個元件的 `progress`，階段不符就不轉送；剛好在兩次呼叫之間改變時，拿到的批次也扣住不給 Claude。兩種情形都用和 `next_batch` 相同的格式回答：**最新的 `stage`**、空的 `items`、`batch: null`，以及「這一階段已經結束，請停止」。背景執行靠這個 `stage` 判斷完成或退回，少了它會多啟動一段，或誤報沒有進展。元件不用改。終端機對話不加 `--task`，但一樣有 `--at`。

**啟動**
- 尋找 `claude`：`ANVILKIT_CLAUDE`（測試用）→ `PATH` 的 `claude.exe`、`claude.cmd` → 使用者資料夾的 `.local\bin\claude.exe`。找不到時給官方安裝頁，不代為下載。
- 工作資料夾 `Home/agent/`，取得 lock 後才寫 `mcp.json`，內容含 `--at`、`--task`（只有背景執行）與 `env.ANVILKIT_HOME`，避免測試時連到使用者平常的資料夾。不改使用者的 Claude 設定。
- 參數：`-p --output-format stream-json --verbose --max-turns 60 --strict-mcp-config --mcp-config mcp.json --tools= --allowedTools mcp__anvilkit-map --setting-sources project --no-session-persistence`，選了模型才加 `--model`。不使用任何略過權限的參數，也不用 `--bare`（不能用訂閱登入）。`CREATE_NO_WINDOW`，UTF-8。
- 子程序放進 Job Object（`KILL_ON_JOB_CLOSE`），`claude` 和它開的 `mcp map` 一起結束。

**開始前的檢查**：背景執行與終端機對話用**同一個 Rust 函式**：看過說明、元件已安裝、已選地圖、已登入、使用 API key 時介面已取得同意（`allow_api_key`）、`task` 符合目前階段。只取登入狀態與計費方式，不顯示也不記錄信箱。`claude auth login` 不受限制。
- 看過「複製設定」舊說明的人沒看過新的用途，所以另記 `agent_read`，第一次一定顯示。設定存好才往下走，存不了就說明原因並停止。

**背景執行**
1. 取得 `Home/agent/lock`（獨占開啟，當掉時系統釋放）。已被占用時說明「另一個視窗或終端機正在翻譯」。
2. 依 `task` 送固定的 prompt（`prompts.rs`）。
3. 逐行讀事件。`next_batch`、`submit_translations` 結果的 `stage` 一離開目標階段，就結束程序。最後一次的 `stage` 就是接續與完成的依據，**不讀介面 `Session` 的 `progress`**：那是使用者目前選的地圖，可能已經換了。
4. `names` 到 `waiting_for_person`、`text`、`done` 算完成；`text` 到 `done` 算完成，回到 `names` 時停止並說明。
5. 還沒離開目標階段就結束，有兩種情形：`error_max_turns`，以及 Claude 自己提早正常結束（`success`，例如翻完一批就問要不要繼續）。兩種都**不是錯誤**：這一段的 `accepted` 大於 0 就用全新的對話接下一段，等於 0（含沒有呼叫工具）就停止並說明沒有進展。每一段至少多一筆合格的譯文，所以一定會結束。不看待翻筆數，因為取批太多次、被退回也會讓它減少。
6. 其他錯誤一律停止、不重試：沒有登入、額度用完（有重置時間就顯示）、MCP 連不上、不認得參數、模型不能用、當掉、10 分鐘沒有任何事件、其他（附原始訊息）。`auth status` 上限 20 秒。`stderr` 同時讀取，只留最後 8 KB。
7. `api_retry` 顯示「正在等待重試」。

`t3/agent.rs` 的 `read()` 解析的是整份 JSON，不能直接搬。拆出「一個 `result` 物件＋`stderr` → 分類」的函式共用，`accept` 的行為不變。

`logs/agent.log` 只寫事件種類、工具名稱與錯誤分類，不寫地圖文字與 `stderr`（`component/src/log.rs` 的 `open_log` 要能接受這個檔名）。

**終端機**：`portable-pty`（=0.9.0，MIT）。只執行兩種固定的程式：`claude`（同樣的工具限制與模型）、`claude auth login`，不提供一般 shell。對話和背景執行共用 lock。同時只開一個；大小至少 20×5；`Channel` 送出內容與「已結束」。

**Commands**（`commands/agent.rs`）：`agent_check`、`agent_start(task, model, allow_api_key)`、`agent_state`、`agent_stop`、`terminal_open(purpose, …)`、`terminal_write`、`terminal_resize`、`terminal_close`。

**關閉順序**：設定「已停止」→ 關閉 Job Object（含終端機）→ 等程序全部結束並釋放 lock → 才 `Session::close()`（最多等 10 秒）。啟動下一段 `claude` 之前先看旗標，否則停止之後又會開起來。重新安裝元件、換工作區資料夾前也走同一個流程，等到程序結束、檔案釋放才繼續；5 秒內沒結束就說明原因，不往下做。

### 5.3 U3.2 介面（`ui/src/tools/map/`）

- `runner.ts`：一排按鈕與狀態。「翻譯名稱」「翻譯其他文字」依階段切換；`waiting_for_person` 時指向「全部確認」；`done` 時隱藏。執行中顯示「已交回 N 筆」和「停止」。模型選單：帳號預設、Sonnet、Haiku、Opus。
- `agent_state` 自己輪詢並處理錯誤，**不進 `update()` 的 `report()`**：那裡會重建整個畫面，而且頁籤隱藏時不更新。
- `terminal.ts`：動態載入 `@xterm/xterm`（6.0.0，MIT）與 `@xterm/addon-fit`（0.11.0，MIT）。按鈕把固定的單行 prompt 送進終端機；程式結束後停用。選取後 Ctrl+C 是複製，登入網址可以複製。
- 沒有登入時，「登入 Claude」用終端機執行 `claude auth login`，由使用者自己登入；收到「已結束」後重新檢查。
- 使用者換地圖時，先確認再停止；`leave()` 也會停止背景執行與終端機。
- 「連接 Agent」改名「連接其他 Agent」，一起改 `start.ts`、`screen.ts`、`tools/shared/agent.ts`、`gallery/`、`docs/命令列.md`、`docs/usage.md`（標題和指向它的兩個連結）與測試。
- `privacy.ts`、`about.ts` 補上：按下翻譯按鈕，會由你電腦上的 Claude Code 把地圖文字送到 Anthropic。

### 5.4 U3.3 假 Agent 與驗收

`crates/agent/examples/fake_claude.rs` 先看子命令：`auth status --json`（未登入／訂閱／API key）、`auth login`；再看有沒有 `-p`。真的讀 `mcp.json` 並呼叫工具。模式：正常、過期、額度、只取批不交、每筆都不合格、翻一批就正常結束、什麼都不做就結束、卡住、當掉、不認得參數。自動測試一律用它，不連外部服務；`map.test.ts` 自己建置它並設定 `ANVILKIT_CLAUDE`。

| 驗收條件 | 證明方式 |
| :-- | :-- |
| 不離開 AnvilKit：翻名稱 → 全部確認 → 再按一次 → 翻完 → 建立中文地圖 | `npm run test:app -- map` |
| 翻名稱途中把名稱全部確認，包括剛好在檢查與取批之間：Claude 收不到任何一般文字；檢查時已經換階段的，元件也沒有記「已發出」。結果直接是「完成」，不多啟動一段，也不報「沒有進展」；翻其他文字途中回到 `names` 時停止並說明 | `crates/mcp`、`crates/agent` 測試 |
| 執行中換地圖（頁籤隱藏也一樣）：另一張地圖的 `next_batch` 次數是 0，也不會依另一張的進度判斷完成或接續 | 同上 |
| 超過 60 回合、翻一批就正常結束，都會接續到完成；只取批不交、每筆都不合格、什麼都不做，都在一段內停止 | 同上 |
| 停止後不會再啟動下一段；執行中重新安裝元件，會先等程序結束且 lock 已釋放 | 同上 |
| 第 6 點的每一種錯誤都得到對應的分類與下一步，`claude` 只啟動一次 | 同上 |
| 停止、關閉視窗、強制結束主程式後 5 秒內，`claude` 與 `mcp map` 都不在（元件收尾慢時也一樣）；已交回的譯文還在，沒交的仍是待翻 | 同上＋`test:app -- map` |
| 沒看過說明、API key 沒有同意、階段不符：`agent_start` 與 `terminal_open`（對話）都拒絕；登入不受限制 | `commands/agent.rs` 測試 |
| 兩個視窗、背景與終端機互斥，但不擋登入 | `crates/agent` 測試 |
| 啟動參數含工具限制，沒有略過權限的參數；記錄檔與 `agent_check` 沒有地圖文字與信箱 | 同上 |
| 終端機：調整後 PTY 收到新行列數、中文往返相同、按鈕只送一行、結束後收到「已結束」 | 同上＋`test:app -- map` |
| 登入完成後，按鈕自動變成可以用；`agent_state` 失敗不會重建畫面 | `ui/tests/map.test.ts` |
| 真的 Claude Code 翻完一張自編地圖（兩個階段都完成、沒有不合格、建出的地圖讀得到譯文） | 人工一次，寫進 `docs/acceptance/v2.2.0.md`；**沒做就不發佈 v2.2.0** |

用沒有授權的真實地圖測試會把文字送到外部，**要另外問過使用者**，結果不能進 repo。

要跑的指令：`cargo test --locked --workspace`、`npm test`、`npm run test:pixels`、`npm run test:app -- map`、`npm run pack`、`cargo run -p accept -- T0`、`-- T3`（不加 `--claude`，不用額度）。

## 6. U4 自動更新

主程式自己從 GitHub 的發佈頁取得新版本，連同它需要的元件一起裝好。預設開啟，可以在「設定」關閉。

### 6.1 使用者看到的

| 設定 | 行為 |
| :-- | :-- |
| 自動更新：開（預設） | 啟動 10 秒後在背景檢查，每 24 小時最多一次。有新版就先下載好，用通知說明，提供「現在更新」「這次關閉時更新」「略過這一版」 |
| 自動更新：關 | 完全不自動連線。要更新時自己按「檢查更新」 |

- 「設定」顯示目前版本、上次檢查的時間與結果，以及「檢查更新」。
- **沒有經過使用者按下按鈕，不會關掉或重新開啟程式。**只下載好而沒有選擇時，下次啟動再問一次。
- 自動檢查失敗（例如沒有網路）時不跳通知，只寫在「設定」；自己按的才顯示原因。
- 第一次使用時先用通知說明會自動檢查，並附上關閉的按鈕；**下一次啟動才開始連線**。
- 匯入、建立地圖、U3 的翻譯正在執行，或有還沒存檔的內容時，「現在更新」停用並說明原因。
- 有「看這一版改了什麼」，用瀏覽器開啟發佈頁。

### 6.2 怎麼知道有新版本

讀取固定的網址 `https://github.com/ALL-GGininder/AnvilL10n/releases/latest/download/update.json`。GitHub 會轉到標示「Latest」的發佈版。不用 GitHub API，因為沒有登入時有次數限制。

2026-12-24 實測：同樣的網址換成 `SHA256SUMS.txt`，轉到 v2.1.1，沒有拿到較晚發佈的元件；檔案不存在時是 404。

```json
{
  "format": 1,
  "version": "2.3.0",
  "file": "AnvilKit-2.3.0-windows-x64.zip", "size": 2820743, "sha256": "…",
  "component": { "name": "anvill10n", "version": "1.2.0", "protocol": 1, "url": "https://github.com/ALL-GGininder/AnvilL10n/releases/download/component-v1.2.0/…", "size": 26118902, "sha256": "…" }
}
```

- `npm run release` 產生這個檔案，`component` 直接取自 `component.lock.json`。
- **只裝主程式指定的元件**，不自己找最新的元件。元件比主程式新時，協定可能不合。
- 版本要**大於**目前的才更新，用數字逐段比較（`1.10.0` 大於 `1.9.0`）。發佈頁被改回舊版時不會降版。
- 主程式的下載網址由版本號組成，不用檔案裡寫的網址；元件的網址一定要在這個 repo 的 `releases/download/` 底下。
- `update.json` 最大 64 KB。`format` 較新時不更新，請使用者到發佈頁下載。

### 6.3 確認檔案真的是我們發佈的

SHA-256 和檔案放在同一個地方，只能確認下載完整，**不能防止發佈頁被盜用**。程式自己下載的檔案也不會經過 SmartScreen 提醒。所以自動安裝之前一定要驗證簽章：

- 發佈時用私鑰簽 `update.json`，附上 `update.json.sig`。公鑰寫在主程式裡，驗證不過就不下載、不安裝，也沒有「照樣安裝」。
- 用 Windows 內建的 CNG 驗證 ECDSA P-256（`BCryptVerifySignature`），不增加套件。`update.json` 裡的 SHA-256 再去核對 zip 和元件。
- 私鑰不放進 repo、GitHub 或 CI。公鑰可以放兩把，兩位作者各自保管自己的私鑰；換鑰匙時，先發佈同時認得新舊兩把的版本。
- 遺失一把時，用另一把簽，並在下一版換掉遺失的公鑰；兩把都遺失，才要請使用者手動下載。
- 外洩時，立刻用另一把發佈不認得那一把的版本。還沒更新的人仍有風險，要在發佈頁說明。
- 先驗證簽章，再比較版本。

這是防止被盜用的發佈頁把惡意程式送到每一台電腦，**不能**取代 Windows 的程式碼簽章；防毒軟體仍然可能擋下。

### 6.4 安裝的順序

新增 `crates/component/src/update.rs`。下載沿用 `download.rs`；元件用 `update.json` 的 `component` 組成 `Lock`，直接交給現有的 `Installer`。主程式的 zip 沒有 `component.json`，解開的部分要另外寫。

1. 取得更新的 lock（`%LOCALAPPDATA%\AnvilKit\update\.lock`），同一時間只有一個視窗能下載或安裝。
2. 確認程式的資料夾可以寫入（`try_write`）。不行就只提供發佈頁的連結，不要求系統管理員權限。
3. 裝過元件的（`components/anvill10n/` 裡有任何版本），先把新元件裝到自己的版本資料夾。舊元件還在，這時舊的主程式照常能用。先前為略過的版本裝的元件要先刪掉，否則 `clean()` 只留版本最高的一個，會刪掉真正在用的前一版。
4. 下載 zip，核對大小與 SHA-256，解到程式資料夾裡的暫時名稱，第 5 步也通過才改成 `.update-<版本>\`。同一個磁碟才能直接改名。只收 `anvilkit.exe`、`WebView2Loader.dll`、`讀我.txt` 和 `licenses/`，其他路徑一律拒絕。
5. 執行新的 `anvilkit.exe self-check`：只確認能載入 DLL，並印出版本。被防毒軟體擋下、版本不符或 20 秒沒有回應，就停在這裡，**目前的程式完全沒有動到**。
6. 使用者選擇更新後，照平常的流程關閉視窗與元件，再換檔：
   - 先確認磁碟上的 `anvilkit.exe` 還是啟動時的那一份。別的視窗已經換過就不再換，只請使用者重新開啟。
   - 舊檔改名成 `<檔名>.old-<舊版本>`，已經有同名的就再加序號。先換 `licenses/` 和 `讀我.txt`，**最後才換 DLL 和 exe**，兩次改名緊接著做。
   - 任何一步失敗，就把已經改名的全部改回來，原因寫進 `state.json`。「現在更新」失敗時重新開啟舊版並說明；「這次關閉時更新」失敗時，下次開啟再說明。
   - Windows 正在關機時不換，留到下次。換檔的進度記在程式資料夾，中途被強制結束的話，下次啟動先收尾；連 exe 都不在時，由使用者把 `.old-…` 改回原名，寫進使用說明的常見問題。
7. 「現在更新」會開啟新的主程式。新的視窗正常顯示後，刪掉 `.old-*` 和 `.update-*`；刪不掉就下次啟動再刪。

- Windows 可以改名正在執行的 exe，但不能覆寫。所以 Agent 還開著 `anvilkit.exe mcp …` 時也能更新：它繼續用舊的程式和舊的元件，重新連線後才是新版。
- 程式的位置不變，Agent 的設定不用重新複製。
- 只動自己的檔案。使用者放在同一個資料夾的其他檔案不碰。
- 有好幾份 AnvilKit 時，只更新正在執行的那一份。

### 6.5 設定與介面

- `settings.rs` 加 `auto_update: Option<bool>`，`None` 等於開。**不能用 `bool`**：`Settings` 的預設值來自 `derive(Default)`，舊的設定檔沒有這一欄，會變成 `false`。設定檔存在但讀不到或損壞時，這次不自動連線。舊版一存設定就會丟掉這一欄，變回開啟，和 `enchant_order` 一樣寫進說明。
- 上次檢查的時間、略過的版本和上次失敗的原因，存在 `update/state.json`，不放進設定。檔案壞掉時當成沒有。
- 有沒有下載好，看自己的程式資料夾裡有沒有 `.update-<版本>`，不記在 `state.json`：好幾份 AnvilKit 共用同一個 `state.json`。
- 關掉自動更新時，刪掉已經下載、還沒安裝的檔案。
- Commands（`commands/update.rs`）：`update_state`、`update_check`、`update_apply(when)`、`update_skip(version)`。
- `privacy.ts`、`README.md`、`docs/usage.md`、`toolkit/讀我.txt` 和發佈說明的隱私一節都要改。現在寫的是「只有按『安裝』下載元件時，程式才會連到 GitHub」。檢查更新時只送出一般的下載要求，不附電腦、地圖或使用情形的資料；GitHub 會看到 IP 位址。

### 6.6 發佈流程要跟著改

- `npm run release` 多產生 `update.json`；另外用一支簽章程式產生 `update.json.sig`。私鑰的位置由環境變數指定。
- 先建立**草稿**，全部檔案都上傳後才公開。否則剛公開的幾秒內，程式會讀到不完整的發佈版。
- 元件一定要加 `--latest=false`，否則 `latest/download/` 會指到元件，所有人都收不到更新。
- 發佈後執行檢查：從 `latest/download/` 取得兩個檔案，驗證簽章，並核對 zip 與元件的網址、大小和 SHA-256。再用發佈版的程式按一次「檢查更新」，要顯示已是最新版；這樣才能確認寫在程式裡的網址與公鑰正確。
- `pack.mjs` 比照 `ANVILKIT_LOCK`：執行檔裡有更新用的測試變數名稱或測試公鑰就失敗。
- 2.2.0 以前的版本沒有這個功能，使用者要自己下載一次。

### 6.7 U4.0 先試再做

| 項目 | 通過標準 |
| :-- | :-- |
| 視窗與 `mcp map` 都在執行時，把 exe 和 DLL 改名、換上新檔 | 都成功；舊的程序照常工作，新開的是新版。同一個 `mcp map` 一直開著，連續換兩次也成功 |
| 新程式由主程式下載後直接執行 | Windows 內建防毒與這台電腦的 PC-cillin 沒有擋下；被擋時停在第 5 步，舊版照常能用 |
| CNG 驗證簽章 | 正確的通過；改一個位元組、換一把鑰匙、空的簽章都不過 |
| 大小 | `anvilkit.exe`＋`WebView2Loader.dll` 仍在 6,000,000 以內（v2.1.3 是 5,418,608） |

防毒軟體常把「下載程式再執行」當成可疑行為。會被擋的話，改成只下載好並開啟資料夾，由使用者自己換檔案；開工前先問使用者。

### 6.8 驗收

自動測試用本機的伺服器和測試用的鑰匙，不連 GitHub。只有開發版能換掉網址與公鑰，做法和現在的 `ANVILKIT_LOCK` 相同。

| 驗收條件 | 證明方式 |
| :-- | :-- |
| 舊版 → 檢查 → 下載 → 「現在更新」→ 新版開啟，元件也是新的；地圖、譯文、設定與存檔都相同 | `tests-pixel/real.test.ts` |
| 選「這次關閉時更新」，關閉後檔案已換好，不會自己開啟 | 同上 |
| 關閉自動更新後，啟動時伺服器收到 0 個要求；「檢查更新」仍可使用 | 同上 |
| 第一次使用只顯示說明，不連線；24 小時內不重複檢查；略過的版本不再通知，更新的版本會 | `update.rs`、`ui/tests/settings.test.ts` |
| 簽章不符、沒有簽章、SHA-256 不符、大小不符、版本相同或較舊、`format` 較新、元件網址在別的地方、zip 有多餘或 `..` 路徑：都不安裝，程式資料夾逐位元組不變 | `update.rs` |
| 斷線、404、磁碟空間不足、資料夾不能寫入、`self-check` 失敗：說明原因與下一步，舊版照常能用 | 同上 |
| 換檔的每一步失敗，都改回原狀，舊版開啟後看得到原因與下一步；同一個資料夾的其他檔案不變 | 同上（逐步注入錯誤） |
| 換檔的每一步之間強制結束程序：再開啟就收尾完成；連 exe 都不在時，照使用說明改回檔名後舊版能用 | 同上 |
| 略過一版後再更新：原本使用的元件還在 | 同上 |
| 發佈版不理會測試用的網址與公鑰 | `tests-pixel/real.test.ts` |
| 兩個視窗同時更新，只有一個執行；先後各按一次，第二次不動檔案；有工作在進行或內容沒存時不能更新 | `update.rs`、`ui/tests/settings.test.ts` |
| Agent 連線中更新：舊的連線能做完，重新連線後是新版 | `tests-pixel/real.test.ts` |
| 舊的設定檔（沒有 `auto_update`）是開啟；關閉後重開仍是關閉；設定檔損壞時，伺服器收到 0 個要求 | `settings.rs` |
| 從已發佈的版本更新到下一個已發佈的版本 | 〔人〕2.2.0 之後的第一次發佈時做，寫進那一版的測試紀錄 |

要跑的指令：`cargo test --locked -p anvilkit-component -p anvilkit`、`npm test`、`npm run test:pixels`、`npm run pack`、`npm run test:app -- app`、`-- real`、`cargo run -p accept -- T0`。

### 6.9 開工前要使用者決定

| 問題 | 建議 |
| :-- | :-- |
| 要不要做簽章，私鑰由誰保管 | 要做，兩位作者各保管一把。不做的話，就只通知有新版，不自動下載與安裝 |

## 7. 收尾

1. `scripts/licenses.mjs` 目前只寫死 `@tauri-apps/api`，改成讀 `package.json` 的全部 `dependencies`，並在 `licenses.test.ts` 測試；`portable-pty` 的相依套件缺授權檔時照 `toolkit/licenses/` 的做法補上。
2. 在 `toolkit/` 全部重跑：`cargo test --locked --workspace` → `npm test` → `npm run test:pixels` → `npm run pack` → `npm run test:app` → `cargo run -p accept -- T0`（6 MB 上限）。改動的 Rust 檔案各自跑 `rustfmt --check`。
3. `api.ts`：新 command 的 Rust 測試各輸出一份固定 JSON，和 `ui/tests` 用同一份檔案核對欄位。
4. 文件：`README.md`、`docs/usage.md`、`toolkit/README.md`（`library/`、`agent/`、`ANVILKIT_CLAUDE`、移除時存檔也會刪掉）、`toolkit/讀我.txt`、`docs/開發.md`、本文件第 0 節。
5. 版本改成 2.2.0 → 驗收紀錄 → PR、合併 → 從合併後的 commit `npm run release` → 簽 `update.json` → 照 6.6 發佈。不發佈元件。推送和發佈都先問使用者。

## 8. 風險

| 風險 | 處理 |
| :-- | :-- |
| 執行檔超過 6 MB（v2.1.3 只剩約 581 KB） | 動態載入不會變小。U3.0 分別量 `portable-pty` 與 xterm，U1、U2、U4 合併後都再量；超過時問使用者要不要捨棄終端機，不自行放寬 |
| Claude Code 改版 | 只依賴少數欄位，不認得的事件忽略，認不出的錯誤附原文 |
| 大地圖用掉很多額度 | 按了才開始、可以停止、沒有合格譯文就停 |
| 反覆停止讓少數文字變成「不合格」 | 元件的既有規則（發出 5 次就交給人）；使用說明寫明可以「退回重翻」 |
| 發佈頁被盜用，把惡意程式送給所有人 | 自動安裝前驗證簽章，私鑰不放在 GitHub（6.3） |
| 更新到一半失敗，程式打不開 | 先試跑新程式再換檔；換檔失敗就改回來，中途被結束就下次收尾（6.4） |
| 自動更新被防毒軟體當成可疑行為 | U4.0 先試；不行就改成只下載，由使用者換檔案 |
| 地圖文字裡藏有指示 | Agent 只有 5 個翻譯工具，譯文仍經過元件檢查 |

## 9. 假設與審查

1. 依 Claude Code 官方說明（頁面日期 2026-10-30），用訂閱登入時 `claude -p` 算在一般訂閱額度。官方沒有寫明由其他程式啟動使用者自己安裝的 Claude Code 有沒有別的限制，發佈 v2.2.0 前要再查一次條款。
2. 存檔只放在本機，不同步；MCP 的 `anvilkit-items` 不增加讀取存檔的工具。

U1～U3 經過三輪跨模型審查（logic、gaps、verifiability 三個角度），提出的問題全部採納。審查者只看計畫本文，沒有讀程式碼。第 3 輪後又修了兩處，**沒有再審查**：擋下取批時一併回傳最新的 `stage`；存檔的檔名先截斷，再檢查保留名稱。

**還沒有實測的部分**：Claude Code 的參數組合、ConPTY、防毒軟體的反應、執行檔大小。都要等 U3.0；終端機可能因此不做，到時先問使用者。

**U4 是後來加上的，沒有經過跨模型審查**，只由 Claude 對照程式審查過一輪；也還沒有試過換檔、簽章驗證與防毒軟體的反應。只實測過 `latest/download/` 的轉址。

## 10. 變更紀錄

| 版本 | 日期 | 內容 |
| :-- | :-- | :-- |
| 4.0 | 2026-12-24 | 第一版 |
