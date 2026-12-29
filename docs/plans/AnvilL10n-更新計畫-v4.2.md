# AnvilL10n 更新計畫 v4.2

日期：2026-12-25。主題是四個新功能：U1～U3 和 U5 模組翻譯。2026-12-25 四個都做完，一起放進 v3.0.0；本文寫 v2.2.0 的地方都當成 v3.0.0。還缺要由人操作的驗收。

[更新計畫 v3.6](AnvilL10n-更新計畫-v3.6.md) 的架構、狀態與待辦仍然有效，這份只加上新功能。里程碑的完整代號是 `P4-U1`～`P4-U5`（`P4-U4` 已取消），本文省略 `P4-`，規則見[命名規則](../dev/命名規則.md)。

## 0. 狀態

| 里程碑 | 內容 | 狀態 |
| :-- | :-- | :-- |
| 兩個 bug（v2.1.3、元件 1.1.4） | 多種顏色的名稱存不進去；下拉選單的外框太短 | 完成，已發佈，見[測試紀錄](../acceptance/v2.1.3.md) |
| U1 | 物品、村民商人、生怪磚存檔 | 待驗收：缺 3.3 的「刪除後可以從資源回收筒還原」〔人〕 |
| U2 | 一鍵最高階附魔，可以排優先順序 | 完成，見[測試紀錄](../acceptance/v3.0.0.md) |
| U3 | 在應用內翻譯 | 待驗收：真的 Claude 只翻過自編的小地圖，還沒有由人翻完一張真實的地圖〔人〕。試驗結果在 [spikes.md](../spikes.md) |
| U4 | 自動更新主程式與元件 | 取消；原因見[第 6 節](#6-u4-自動更新取消) |
| U5 | 模組翻譯 | 待驗收：缺[進遊戲的 7.8](P4-U5-模組翻譯.md#78-進遊戲)〔人〕；RPMTW 能補多少沒有量 |

## 1. 已經決定的事

使用者在 2026-12-24 決定，最後兩項是 2026-12-25：

| 項目 | 決定 |
| :-- | :-- |
| U3 的做法 | 背景執行和內嵌終端機**都做** |
| U3 支援的 Agent | 第一版只有 Claude Code；其他家保留「複製設定」 |
| 名稱確認之後 | 使用者**再按一次按鈕**，才翻其他文字 |
| 先後 | 先發佈修 bug 的 2.1.3，再做新功能 |
| U4 自動更新 | **不做** |
| U5 模組翻譯 | 要做，排在最後。第一版只做語言檔，用模組附的繁中加 RPMTW，放在新的分頁 |

沒有特別寫的做法是 Claude 提出的預設，可以再改。

## 2. 順序

U1～U3 的元件不變，沿用和 2.1.3 一起發佈的 1.1.4，除非開工前又有新的元件。每個里程碑一個分支，順序是 **U1 → U2 → U3 → U5**：

- U1、U2 不需要外部服務，先做。
- U3 風險最高，也要用到 Claude 額度，在 v2.2.0 裡放最後。拖太久時，可以先發佈另外兩個，到時先問使用者。
- U5 在 v2.2.0 發佈之後才開工，另外發佈一版。它會改到元件，也會搬動地圖翻譯的介面程式，和前面的里程碑同時做容易衝突。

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

## 6. U4 自動更新（取消）

使用者在 2026-12-25 決定不做。程式自己換檔案，就要先驗證簽章，否則發佈頁被盜用時，惡意程式會送到每一台電腦；簽章則要兩位作者長期保管私鑰。

- 照舊由使用者自己到發佈頁下載新版。程式仍然只有按「安裝」或「更新」下載元件時，才會連到 GitHub。
- 編號 U4 不再使用。原本的設計留在[更新計畫 v4.0](../archive/AnvilL10n-更新計畫-v4.0.md#6-u4-自動更新) 第 6 節；以後要做時，用新的編號重新規劃。

## 7. U5 模組翻譯

選一個 `mods` 資料夾或幾個模組，把缺少的繁體中文翻好，做成資源包；不修改模組。內容、查到的資料、驗收與風險都在[細部設計](P4-U5-模組翻譯.md)。

- 元件多一種專案（`serve --kind mods`），重用譯文紀錄、檢查、表格和 Agent 工具；主程式多一個分頁，和地圖翻譯共用同一份介面程式。
- 一個大型整合包有兩萬多筆要翻，所以先由使用者勾選模組、確認最多 300 個常用詞，不逐一確認物品名稱。
- 之後增加或更新模組，只翻新的和改過的；已經翻好的不會再送給 AI。
- RPMTW 的資源包只用來知道哪些已經有人翻好，它的文字不放進成品。
- 做 U3 時先替它留位置：`mcp map` 的 `--at` 和啟動 Agent 的程式，把 `map` 寫成參數。

## 8. 收尾（v2.2.0，U1～U3）

1. `scripts/licenses.mjs` 目前只寫死 `@tauri-apps/api`，改成讀 `package.json` 的全部 `dependencies`，並在 `licenses.test.ts` 測試；`portable-pty` 的相依套件缺授權檔時照 `toolkit/licenses/` 的做法補上。
2. 在 `toolkit/` 全部重跑：`cargo test --locked --workspace` → `npm test` → `npm run test:pixels` → `npm run pack` → `npm run test:app` → `cargo run -p accept -- T0`（6 MB 上限）。改動的 Rust 檔案各自跑 `rustfmt --check`。
3. `api.ts`：新 command 的 Rust 測試各輸出一份固定 JSON，和 `ui/tests` 用同一份檔案核對欄位。
4. 文件：`README.md`、`docs/usage.md`、`toolkit/README.md`（`library/`、`agent/`、`ANVILKIT_CLAUDE`、移除時存檔也會刪掉）、`toolkit/讀我.txt`、`docs/開發.md`、本文件第 0 節。
5. 版本改成 2.2.0 → 驗收紀錄 → PR、合併 → 從合併後的 commit `npm run release` → 發佈。不發佈元件。推送和發佈都先問使用者。

## 9. 風險（U1～U3）

| 風險 | 處理 |
| :-- | :-- |
| 執行檔超過 6 MB（v2.1.3 只剩約 581 KB） | 動態載入不會變小。U3.0 分別量 `portable-pty` 與 xterm，U1、U2 合併後都再量；超過時問使用者要不要捨棄終端機，不自行放寬 |
| Claude Code 改版 | 只依賴少數欄位，不認得的事件忽略，認不出的錯誤附原文 |
| 大地圖用掉很多額度 | 按了才開始、可以停止、沒有合格譯文就停 |
| 反覆停止讓少數文字變成「不合格」 | 元件的既有規則（發出 5 次就交給人）；使用說明寫明可以「退回重翻」 |
| 地圖文字裡藏有指示 | Agent 只有 5 個翻譯工具，譯文仍經過元件檢查 |

## 10. 假設與審查

1. 依 Claude Code 官方說明（頁面日期 2026-10-30），用訂閱登入時 `claude -p` 算在一般訂閱額度。官方沒有寫明由其他程式啟動使用者自己安裝的 Claude Code 有沒有別的限制，發佈 v2.2.0 前要再查一次條款。
2. 存檔只放在本機，不同步；MCP 的 `anvilkit-items` 不增加讀取存檔的工具。

U1～U3 經過三輪跨模型審查（logic、gaps、verifiability 三個角度），提出的問題全部採納。審查者只看計畫本文，沒有讀程式碼。第 3 輪後又修了兩處，**沒有再審查**：擋下取批時一併回傳最新的 `stage`；存檔的檔名先截斷，再檢查保留名稱。

**U5 是後來加上的，沒有經過跨模型審查**；速度、讀取和遊戲怎麼合併語言檔都試過，還沒有在遊戲畫面裡看過。

**還沒有實測的部分**：Claude Code 的參數組合、ConPTY、防毒軟體的反應、執行檔大小。都要等 U3.0；終端機可能因此不做，到時先問使用者。

## 11. 變更紀錄

| 版本 | 日期 | 內容 |
| :-- | :-- | :-- |
| 4.0 | 2026-12-24 | 第一版 |
| 4.1 | 2026-12-25 | 取消 U4 自動更新；元件版本改成目前的 1.1.4。U1～U3 的內容沒有改變 |
| 4.2 | 2026-12-25 | 新增 U5 模組翻譯；第 7 節以後的編號往後移。U1～U3 只多一項：替 U5 留參數 |
