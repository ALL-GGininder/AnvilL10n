# AnvilL10n 計畫 v2.0

版本規則：文字、流程細節或驗收條件的修正 +0.1（1.9 之後是 1.10）；抽取範圍、翻譯決策、植入層順序或里程碑結構改變 +1.0。

## 1. Context

目標：把 Minecraft Java 版英文地圖漢化成台灣繁體中文，能重複執行、能逐層回退、不破壞地圖機制。
目前只有兩份舊計畫書，專案資料夾是空的。本文取代兩份舊計畫，重寫三個部分：抽取範圍（第 3 節）、翻譯方式（第 4 節）、逐層植入（第 5 節）。

最高原則：LLM 與機翻只產生譯文；解析、定位、寫入、驗證全部由確定性程式負責。原始地圖永不修改。

舊計畫的三個缺陷，本版已改：

| 缺陷 | 後果 | 本版做法 |
|---|---|---|
| 每批在上一批改過的檔案上寫入，但座標與 SHA-256 來自原檔 | 第二次改同一檔案時比對失敗或位置錯誤 | 每次都由原檔重新產生整份檔案（5.1） |
| 名詞表在讀取世界存檔之前就鎖定 | 箱子、NPC、告示牌的名稱漏列 | 全部來源抽取完才建名詞表 |
| 沒有方法證明「沒有漏抽」 | 漏抽只能靠玩家發現 | 欄位對照表＋殘留掃描（3.5） |

### 已決定
| 項目 | 決定 |
|---|---|
| 翻譯 | Agent（Gemini，經 `agy`）主翻，機翻備援 |
| 第一個支援的範圍 | 1.21.5～1.21.11 的七個正式版，DataVersion 必須等於 4325、4435、4438、4440、4554、4556、4671 之一，其他一律拒絕（M14 再擴充）。開發主版本 1.21.8，邊界版本 1.21.5 與 1.21.11 |
| 文字形式 | 資料包與世界直接寫入中文，不改成翻譯鍵；資源包新增 `zh_tw.json` |
| 開發環境 | 這台電腦，缺的軟體在 M0 安裝，每次下載前先徵求同意 |
| 人工審閱 | 名詞表逐條看；譯文看必審項目加隨機抽樣 |

### 使用者的前置事項
| 時間 | 事項 | 沒有時 |
|---|---|---|
| M0 | 同意下載項目 | 停止 |
| M4 前 | 親自閱讀並同意 Minecraft EULA，自行修改 `server/eula.txt` | M4、M5、M8～M12 停止；M6、M7 可只用資料包先做 |
| M8 前 | 在已安裝的 Minecraft 啟動器新增 1.21.8 安裝檔並啟動一次（目前只有 26.4.1）；M12 前再加上真實地圖的版本 | 遊戲內檢查（5.2 步驟 8）與寬度校正（4.4）延後，寬度沿用暫定值；最晚在 M12 前補完 |
| M12 前 | 提供有權使用的地圖 | M12 停止 |
| 選配 | 自行申請 DeepL 金鑰並設為環境變數 | 機翻維持關閉，不影響其他流程 |

## 2. 整體流程與資料

`scan → extract（唯讀、全部來源）→ classify（引用圖譜、分層）→ glossary → translate → 逐層 apply → export`

工作區 `workspaces/<地圖>/`：`source/`（原樣複製的地圖，含未解開的壓縮檔，唯讀）、`base/`（解包後的原檔，唯讀）、`map/`（漢化結果，解包形式）、`l10n/`（`strings.jsonl`、`glossary.json`、`layers/`、報告），自有 git，設 `core.autocrlf=false`、`* -text`、`core.longpaths=true`。所有指令（包含 `validate`、`export`、`report`）都先取得同一個作業系統層級的檔案鎖（程式當掉會自動釋放），取不到就拒絕，避免讀到寫一半的狀態。

**輸入與輸出處理**
- `resources.zip`、`datapacks/*.zip` 在 `base/` 解包並記錄原始形式。
- `build` 把 `map/`（或指定 commit 的 `map/`）還原成原始形式：沒改過的壓縮檔直接複製 `source/` 的原檔；改過的依原本的項目順序重新壓縮，時間戳與壓縮參數固定，因此輸出可重現。**伺服器副本、進遊戲看的副本、`export` 都用 `build` 的結果**，因為遊戲只認 `resources.zip`，`level.dat` 也以 `file/<名稱>.zip` 記錄資料包，直接用解包資料夾會變成沒載入卻沒有錯誤。
- 拒絕：路徑穿越、符號連結與 junction、單一壓縮檔解壓後超過 4 GB 或 20 萬個項目、正被遊戲開啟的地圖、可用空間小於地圖 8 倍（三份檔案、git、預演、兩份伺服器副本、餘裕）。
- 原檔本來就有的 BOM 原樣保留並列入報告；本工具不新增 BOM。非 UTF-8 的文字檔標 `unparsed`，不修改。
- 原版語言檔與 `server.jar` 依地圖的版本，從 Mojang 官方清單下載到 `cache/<版本>/` 並核對 SHA-1。

**`strings.jsonl` 欄位**：`uid`、`source`（S 編號）、`file`、`locator`（文字檔用原檔位元組區間；NBT 用區塊座標＋路徑；巢狀指令用多段 locator）、`kind`（name／dialogue／ui／sign／book／system）、`group`、`name_group`、`markup`、`placeholders`、`limits`、`risk`、`layer`、`status`、`reason`、`engine`、`translation`。

- `risk`：`SAFE`、`MACRO`、`LOGIC_BOUND`。
- `status`：`pending → translated → approved`，或 `guard_failed`、`skip`、`manual`、`unparsed`。
- 是否已寫入只由 `layers/applied.json` 判定。任何沒處理的內容都要留一筆並寫 `reason`。

## 3. 抽取文本範圍

### 3.1 來源清單
依據：vanilla-mcdoc（社群維護的資料格式 schema）中型別為文字元件的欄位，並對照 WorldTranslationExtractor 的來源清單。「層」見第 5 節。

| 編號 | 來源 | 抽取內容 | 層 |
|---|---|---|---|
| S01 | 資源包 `assets/*/lang/en_us.json`（含 `overlays` 目錄） | 全部鍵；與原版同鍵同值者 `skip` | L1 |
| S02 | `pack.mcmeta` | `description` | 資源包 L1、資料包 L2 |
| S03 | `assets/minecraft/texts/` | `splashes.txt`、`end.txt`、`credits.json`、`postcredits.txt` | L1 |
| S04 | `sounds.json` | `subtitle`；若不是任何語言檔的鍵，視為直接顯示的文字 | L1 |
| S05 | 任何來源中，`translate` 的鍵直接寫成英文句子（語言檔查不到） | 該鍵 | L1 |
| S10 | `.mcfunction` 顯示指令 | `tellraw`、`title`、`bossbar`、`say`、`me`、`msg`、`teammsg`、`kick`、記分板與隊伍的顯示名稱／前後綴／固定數字格式、內嵌 `dialog` | L2 |
| S11 | `.mcfunction` 內的物品、實體、方塊資料 | `give`、`summon`、`setblock`、`fill`、`item`、`loot`、`data` 內的名稱、說明、書、告示牌 | L3 |
| S20 | 進度、對話框（1.21.6 起） | 進度 `title`／`description`；對話框標題、內文、內文中的物品、按鈕、提示、輸入欄標籤與選項 | L3 |
| S21 | 戰利品表、物品修飾器、配方結果 | `set_name`、`set_lore`、`set_components`、完成的書的頁面、`set_book_cover.title` | L3 |
| S22 | 其他註冊項目 | 附魔、畫作（標題、作者）、唱片、紋飾材質與樣式、樂器的說明 | L3 |
| S23 | 含巢狀資料的設定：`trial_spawner/*.json` 的 `spawn_potentials`、`worldgen/processor_list` 的 `output_nbt` 與 `block_entity_modifier` | 其中的實體與方塊資料，規則同 S31～S33 | L3 |
| S30 | `level.dat`、`scoreboard.dat` | 世界名稱、Boss 血條名稱、記分項與隊伍顯示文字 | L4a |
| S31 | 告示牌、講台與完成的書、文字顯示實體 | 告示牌兩面（含 `filtered_messages`）、書名、各頁、`text` | L4a |
| S32 | 方塊實體 | 可命名方塊的 `CustomName`（含旗幟、烽火台、附魔台、頭顱的 `custom_name`）；內容物：箱子類、熔爐類、釀造台、漏斗、發射器、合成器、唱片機、浮雕書櫃、飾紋陶罐、營火、可疑的沙與礫石；蜂箱與蜂窩內的實體；生怪磚、試煉生怪磚的實體；寶庫的 `items_to_eject`、`display_item` | L4b |
| S33 | 實體 | 所有實體的 `CustomName`；`equipment`、`Inventory`、`Items`（馱獸、運輸礦車、運輸船）；物品展示框、物品展示實體、掉落物、投射物（箭、三叉戟、藥水、煙火等）的物品與 `weapon`；`Passengers`；生怪磚礦車；掉落的方塊的 `TileEntityData`；村民與流浪商人交易的 `sell`；玩家模型的 `description`；1.21.5 畫作的內嵌標題與作者 | L4b |
| S34 | 結構檔：資料包 `data/*/structure/**/*.nbt`、世界 `generated/*/structures/**/*.nbt` | 與 S31～S33 相同的方塊與實體 | L4b |
| S35 | `playerdata/`、`level.dat` 的 `Player` | 只處理與其他來源同名的物品，範圍含背包、裝備、終界箱、`RootVehicle` 與肩上的實體 | L4b |
| S36 | `data/map_*.dat` | 旗幟標記名稱；地圖像素列入 S50 | L4b |
| S40 | 指令方塊、指令方塊礦車 | `Command` 用 S10／S11 的解析器，寫回後 ≤ 32,500 字元；`CustomName`；`LastOutput` 不碰 | L5 |
| S41 | `data/command_storage_*.dat` 與 `data modify storage` 的字串 | 只有引用圖譜證明「只用於顯示」才翻，否則 `manual` | L5 |
| S50 | 貼圖英文、地圖畫、配音、自訂字型 | 只列入 `visual_todo.json`，不自動修改 | — |

維度包含主世界、`DIM-1`、`DIM1` 與 `dimensions/<ns>/<path>/`；`region/` 與 `entities/` 都掃。

### 3.2 文字元件內要抽的部分
- 抽：`text`、`translate` 的 `fallback`、`separator`、`hover_event` 內的文字與物品／實體名稱、`extra` 與 `with` 的子元件。
- S05 寫入地圖資源包的 `assets/minecraft/lang/zh_tw.json`（已有檔案就只補鍵），原來源檔案不動；沒有資源包就標 `manual`。
- `click_event` 的 `run_command` 遞迴解析，最多 4 層，更深標 `manual`；網址、剪貼簿內容不翻。
- `selector`、`score`、`keybind`、`nbt` 是不可翻的佔位標記。

### 3.3 物品、實體、方塊互相包含時的遞迴規則
三種資料會互相包含（例：箱子 → 界伏盒 → 生怪蛋 → 騎乘的實體 → 手上的書），所以用同一組走訪器遞迴處理，任何來源遇到都套用同樣規則。深度超過 64 層標 `manual`。

| 走訪器 | 直接抽取的文字 | 往下遞迴 |
|---|---|---|
| 物品元件 | `custom_name`、`item_name`、`lore`；`written_book_content` 的書名（≤ 32 字元）與各頁，含 `filtered`；`writable_book_content` 各頁；`attribute_modifiers` 的覆寫顯示文字；內嵌的唱片、樂器、紋飾、畫作說明 | `container`、`bundle_contents`、`charged_projectiles`、`use_remainder` → 物品；`entity_data`、`bucket_entity_data`、`bees` → 實體；`block_entity_data` → 方塊 |
| 實體 | S33 所列 | 物品、`Passengers`、`SpawnData`／`SpawnPotentials`、`TileEntityData` |
| 方塊實體 | S31、S32 所列 | 物品、實體 |

不抽取：`custom_data` 與實體的 `data`（識別資料，但納入引用圖譜；標記實體的 `data` 若被 `nbt` 元件顯示，比照 S41 處理）、書的作者、`profile` 的名稱與材質、`Tags`、`Team`、`LootTable`、`DeathLootTable`、測試方塊的訊息。
沒有自訂名稱的物品與實體由客戶端依語言自動顯示中文，不需處理。

### 3.4 不翻與需要判斷的內容
| 類別 | 例子 | 處理 |
|---|---|---|
| 識別符 | tag、記分項內部名、隊伍 ID、storage 路徑、函式名、`custom_data`、bossbar ID | 永不翻，不進 `strings.jsonl` |
| 邏輯比對字串 | `@e[name=…]`、`if items`／`clear` 的名稱條件、`if data`、predicate、進度條件、容器 `lock` | 與顯示端連成一組，`risk=LOGIC_BOUND`、`layer=L6` |
| 比對型物品欄位 | 村民交易的 `buy`／`buyB`（精確比對元件）、寶庫的 `key_item`、進度與戰利品條件的 `ItemPredicate` | 遊戲拿玩家的物品與它比對，只翻一邊就無法交易或開啟；與同名物品連成一組，`LOGIC_BOUND` |
| 假玩家名稱 | 側欄顯示的 `Time Left` | 同時是識別符與可見文字，`LOGIC_BOUND` |
| 巨集行（`$`） | `$tellraw @a "Hi $(name)"` | 變數換成假值後能解析，且變數只在文字內 → `pending`，`risk=MACRO`；否則 `manual` |
| 除錯文字 | 只傳給帶有 `debug`／`dev` 標籤玩家的訊息 | `skip`，寫原因 |
| 非英文 | 已是中文、只有符號或數字 | `skip`，寫原因 |

無法解析的行若含有某個名稱字串，該名稱也視為命中邏輯比對：寧可漏翻，不可弄壞。

### 3.5 如何證明沒有漏抽
1. **欄位對照表**：`data/mcdoc.lock` 記錄 vanilla-mcdoc（GitHub `SpyglassMC/vanilla-mcdoc`）的 commit 與壓縮檔 SHA-256。`tools/mcdoc_fields.py` 由該版本產生 `data/text_fields.json`，只解析結構名、欄位名、型別與 `since`／`until`，並依七個支援版本各展開一次。欄位分三類：
   - 文字型：`Text`、`#[text_component] string`、書名與書頁的字串。
   - 容器型：`ItemStack`、`SlottedItem`、`AnyEntity`、`SpawnerEntry`、巢狀方塊資料。只查文字型會漏掉試煉生怪磚設定這類間接包含文字的來源。
   - 比對型：`ItemPredicate`、`DataComponentExactPredicate`、`key_item`、`nbt` 條件，必須進引用圖譜。

   測試要求：重新產生的結果與檔案相同；每一類解析到的引用數等於純文字搜尋的數量；每個欄位都對應到 S 編號、走訪器或引用圖譜規則，或列在 `data/excluded_fields.toml` 並寫原因。
2. **殘留掃描**：另一支不共用抽取器程式碼的掃描器，列出所有 NBT 字串、JSON 字串值、`.mcfunction` 引號字串與 `say` 類尾段中含兩個以上連續英文字母者，扣除已抽取項目與識別符規則後，剩下的依「檔案類型＋路徑樣式」分組寫入 `unclaimed.json`。每組都要有人工結論（補抽取規則，或加入排除並寫原因），未處理組數為 0 才能進入翻譯。

## 4. 如何翻譯

### 4.1 機翻與 Agent 的取捨
| 面向 | 機翻（DeepL／Google） | Agent（Gemini） | 對本專案的影響 |
|---|---|---|---|
| 上下文 | 逐句為主；DeepL 有 `context` 參數 | 可一次看整條對話鏈與說話者 | 任務對話、代名詞、雙關語靠 Agent |
| 判斷該不該翻 | 不能 | 可回傳 `SKIP` 與理由 | 地圖有大量半識別符字串 |
| 術語 | 名詞表功能 | 名詞表放進提示，再由護欄檢查 | 兩者都要護欄確認 |
| 標記 | DeepL 可用 XML 模式保留標記 | 可能漏標記 | 兩者都用同一套護欄 |
| 語氣與台灣用語 | 較平、較難控制 | 可給風格指示 | 預期 Agent 較佳，由 M7 試譯驗證 |
| 穩定性 | 同一輸入結果較穩定 | 每次可能不同 | 用快取固定結果 |
| 速度與費用 | 快；DeepL 免費版每月 50 萬字元 | 較慢，受 `agy` 額度限制 | 額度用完時才需要機翻 |
| 隱私 | 文字送到 DeepL／Google | 文字送到 Google | 啟用機翻前另外徵求同意 |

不採用「機翻初稿＋Agent 潤飾」：多一道成本，而且初稿容易讓 Agent 沿用直譯句型。

### 4.2 每筆文字走哪條路
依序判斷，符合就停：
1. **官方譯名**：`kind=name` 且原文等於該版本原版 `en_us.json` 的值，只對應一種繁中 → 直接採用，不呼叫模型。對應多種時，把候選交給 Agent（實測 1.21.5、1.21.8、1.21.11 的物品、方塊、實體、效果、附魔、生態域名稱，只有 Wither 對應「凋零」與「凋零怪」兩種）。
2. **快取**：相同的（標記文字、類型、分組、名詞表版本、提示版本、模型）已有合格譯文 → 沿用。
3. **Agent**：其餘全部。
4. **機翻備援**：必須同時符合兩個條件：
   - 觸發：`agy` 額度用完且使用者選擇不等待，或 Agent 連續 3 輪不合格。
   - 適用：`kind` 為 `ui`、`sign`、`system`，原文 ≤ 80 字元，`risk=SAFE`。

   對話、書、名稱、邏輯字串、巨集一律不用機翻，保留 `pending` 或 `guard_failed`。

機翻結果標 `engine=mt`，100% 進人工審閱，之後可用 Agent 重翻覆蓋。機翻預設關閉。首選 DeepL（XML 標記與 `context`）；它的繁中目標與名詞表能否併用尚未確認，由 M7 試驗。錯誤處理：429 與 5xx 指數退避最多 5 次；456（額度用完）立即停用；其他錯誤視為沒有結果。

### 4.3 Agent 翻譯步驟
1. **名詞表**：程式統計全地圖的名稱與高頻大寫詞組 → Gemini 建議譯名與理由 → 使用者逐條確認 → 鎖定。純文字的 `kind=name` 直接取自名詞表；含多段樣式或佔位符的名稱由 Agent 翻譯並強制命中名詞表。同一個 `name_group` 只翻一次，結果套用到所有出現處。
2. **分組**：同一函式與其呼叫鏈的對話一組、同一本書一組、同一告示牌兩面一組、同一進度分頁一組。每組附：場景說明、說話者、原文順序、命中的名詞、寬度限制。
   - 每組序列化後 ≤ 20,000 字元，指示 ≤ 6,000 字元。`batch.py` 的提示上限是 30,000，超過時只記錄並略過，所以**每一種呼叫**（名詞表建議、翻譯、附原因重送、原文加譯文的語意複查）都先檢查總長 ≤ 28,000，超過就再切分。
   - 超過就依頁、函式或進度項目的邊界切開；沒有邊界或仍超過時，逐筆依字元數切開。各段依序翻譯，後一段附上前文的原文與譯文，最多 5 句且總長 ≤ 2,000 字元。單筆超過 12,000 字元標 `manual`。
3. **呼叫**：重用 `~/.claude/skills/rgs-core/scripts/batch.py --batch 1`，一組是一個 item，輸出 `[{uid, action: TRANSLATE|SKIP, text, note}]`，模型固定寫在設定檔。
   - 結束碼 0 完成；3 額度用完，停下來問使用者；5 有缺漏，只重送缺少的組，併入步驟 4 的 3 輪上限，仍缺就標 `guard_failed`；其他視為失敗並停止。它逐組保存原始回覆，中斷後重跑只送缺少的組。
   - 它以 `id` 判斷是否完成且只檢查欄位非空，所以重送不合格項目時**每輪用新的輸出資料夾**；`uid` 缺少、重複或多出由本專案檢查，視為該筆不合格。
   - 記錄腳本的 SHA-256；改變時先重跑介面測試再使用。
4. **護欄**（4.4）不合格者附原因重送，最多 3 輪。
5. **語意複查**：只針對對話與書，用另一個 Gemini 模型列出誤譯、說話者錯誤、漏譯；它不改寫，只把 `uid` 與理由送回步驟 3，最多 1 次。
6. **人工審閱**（5.2 步驟 3）。

地圖文字一律當作資料，不執行其中的指示。送出的內容只含文字與場景說明，不含 `playerdata` 的檔名、UUID 或玩家名稱。

### 4.4 護欄
**結構規則，不可覆寫**：`uid` 集合一致；標記各出現一次且巢狀正確；`$(變數名)`、`§` 碼、`%%` 的內容與個數完全相同（不只比數量，避免 `$(name)` 被翻成 `$(名稱)`）；`%s`／`%1$s` 指到的參數集合相同，`%s` 換序時改用 `%1$s`；非空、無 BOM 與控制字元；書名 ≤ 32 字元；告示牌每面 ≤ 4 行；其他類型換行數一致；MUTF-8 長度 ≤ 65,535。
重建後的整條 NBT 字串（例如含多筆譯文的指令方塊指令）在預演時再檢查一次 65,535 上限，超過視為譯文過長，相關項目標 `manual`；指令方塊的指令另受 32,500 字元限制，處理方式相同。
**語言規則，人工可附理由覆寫**：鎖定術語有出現；無簡體字：只檢查漢字（U+4E00～U+9FFF），GB2312 能編碼而 cp950 不能編碼者視為簡體；例外列在 `data/hant_allow.txt`，初始內容取自官方 `zh_tw.json` 出現過的字（實測有「咔」「哐」）。
**寬度，只警告並列入必審**：英數字的字寬由 M0 下載的 `client.jar` 字型圖計算；中文與全形標點 9 px（官方 `unifont.json` 把這些字定為 16 點寬，縮小一半再加 1 px 間距）。上限寫在設定檔，先用暫定值：告示牌一行 90 px、懸掛式 60 px、書頁 114 px × 14 行、對話框按鈕用該按鈕的 `width`（預設 150 px）；M8 有客戶端後，用測試地圖實測這四種元件並校正。文字展示實體依 `line_width`（預設 200 px）自動換行，只在行數比原文多時警告。其他介面文字以原文 1.6 倍為限。

## 5. 逐層植入

### 5.1 五條共通規則
1. **從原檔重新產生，只寫差異**：目標結果 = `base/` 原檔 + 第 1～N 層的 `approved` 譯文，座標永遠對原檔，不會漂移。寫入清單是「目標結果與 `map/` 現況不同的檔案」，包含要還原的舊譯文與要刪除的新建檔（如 `zh_tw.json`、`.mcc`），所以重做與回退都不會殘留。
2. **只接受工具產生的狀態**：`layers/state.json` 記錄最後一次 commit 的 `map/` tree 雜湊，`applied.json` 記錄每個完成層的 commit；兩者不進 git，以暫存檔加取代的方式寫入。`apply` 寫入每個單位前與 `rollback` 執行前，先把「進行中：操作、層、單位、寫入前雜湊」落盤；commit 並更新雜湊後才清除。
   - 沒有「進行中」標記，但工作區不乾淨或雜湊不符 → 有人手動改過，停止，不覆寫。
   - 有「進行中」標記 → 依 5.6 第 5 點復原。
3. **名稱歸屬最高層**：同一個 `name_group` 的所有出現處一起寫入，時間點是其中最高的那一層。例：鑰匙同時在 `give`（L3）與箱子（L4b）→ 全部在 L4b 寫入。任一處是 `LOGIC_BOUND` → 整組在 L6。
4. **邏輯組整組處理**：L6 一組一個 commit；重做時先還原到 L5 的結果再逐組寫入。所有出現處都可解析才改，否則整組保留英文。
5. **每個檔案固定屬於一個植入單位**：每個資源包、每個資料包命名空間（含 `pack.mcmeta` 歸該包第一個命名空間）、每個維度、每包結構檔、全域 `.dat`、玩家資料、storage 各為一個單位。L1～L5 各層的單位就是「規則 1 的寫入清單中，檔案所屬的單位」，跨層提升的檔案自然包含在內。

### 5.2 每一層的標準流程
| 步驟 | 動作 | 通過條件 | 失敗時 |
|---|---|---|---|
| 0 進入 | 檢查 `applied.json` 與 5.1 規則 2 | 上一層「完成且有效」，而且比 N 高的層都不是有效狀態（否則先 `rollback`） | 停止 |
| 1 凍結 | `layer freeze N`：寫 `manifest.json`（uid、檔案、原檔 SHA-256、改到的檔案類型） | 本層每筆都有 `kind`、`risk`、`group` | 回第 3 節補分類 |
| 2 翻譯 | `translate --layer N` | 沒有 `pending` | 續跑，或走機翻備援 |
| 3 審閱核准 | 產生 `review.tsv`；使用者修改後執行 `layer approve N` | 必審項目都有結論（改譯或保留英文）；修改過的譯文重跑護欄；記錄譯文雜湊，之後有變就失效 | 退回步驟 2 或 3 |
| 4 預演 | `apply --layer N --dry-run`：寫到暫存資料夾，產生差異與統計 | 差異只在 manifest 列出的位置 | 修程式，不修譯文 |
| 5 寫入 | `apply --layer N`：結果與現況相同就不動作；否則先把第 N 層標為失效，再依植入單位逐一寫入並 commit | 全部單位完成後，逐檔 SHA-256 與預演相同 | 還原該單位，停止 |
| 6 靜態檢查 | `validate --layer N`（5.4） | 錯誤 0 | 依 5.6 |
| 7 伺服器檢查 | `validate --layer N --server`（5.4） | 新增 WARN／ERROR 為 0，讀回內容相符 | 依 5.6 |
| 8 進遊戲看 | 產生檢查表（座標、`/tp` 指令、預期文字），使用者逐項填「正確／錯誤／延後」 | 沒有「錯誤」 | 依 5.6 |
| 9 完成 | `applied.json` 標為有效，寫層報告，打 tag `L<N>-ok-r<次數>` | — | — |

- 步驟 3 的必審項目：`guard_failed`、`manual`、機翻、巨集、重送 2 次以上、寬度警告、語意複查有意見、模型回 `SKIP`、`LOGIC_BOUND`。其餘項目隨機抽 5%，最少 20、最多 100 筆。
- `review.tsv`：UTF-8；反斜線、換行、歸位、Tab 依序寫成 `\\`、`\n`、`\r`、`\t`；讀回時容許 BOM 與 CRLF 行尾，`uid` 與原文雜湊不符就拒絕整份檔案；`override_reason` 欄只對語言規則有效。
- 步驟 8 選「延後」可以進入下一層，但層報告會註明，而且 M12 不接受任何延後項。
- 完成狀態只看 `applied.json`，tag 只供人查閱。

### 5.3 各層內容
| 層 | 內容 | 本層特有要求 |
|---|---|---|
| L0 基準 | 不翻譯 | `scan → export` 後逐檔 SHA-256 相同；原圖跑 2 次伺服器，記錄原有錯誤與雜訊 |
| L1 資源包 | S01～S05 | 覆寫原版鍵的項目**一定**要進 `zh_tw.json`，沒有合格譯文就寫入英文原文，否則會顯示原版中文名稱；已有的 `zh_tw.json` 只補缺鍵；自訂字型缺中文字時停下來問 |
| L2 顯示指令 | S10、資料包 S02 | 變更只限顯示指令 |
| L3 資料包資料 | S11、S20～S23 | 已寫入的名稱與名詞表一致；延後到高層的名稱列入報告 |
| L4a 世界文字 | S30、S31 | 告示牌與書通過行數、頁數檢查 |
| L4b 世界物品與實體 | S32～S36 | 同一個 `name_group` 在所有來源的 `custom_name`，解析後 NBT 結構相等（否則不能堆疊） |
| L5 指令方塊 | S40、S41 | 指令方塊與指令方塊礦車的指令前綴 `/` 原樣保留 |
| L6 邏輯組 | `LOGIC_BOUND`，一組一個 commit | 選擇器內中文加引號；字串比對的兩端文字相等；精確比對（交易 `buy`、`key_item`、元件條件）的兩端 NBT 結構相等 |

### 5.4 依檔案類型執行的檢查
每一層都執行 5.3 的本層特有要求，並對**實際改到的所有檔案類型**執行對應檢查，包含因 5.1 規則 3 而跨層改到的檔案。所有伺服器檢查先用 `datapack list` 確認啟用的資料包與原圖相同，不同就算失敗。

| 檔案類型 | 靜態檢查 | 伺服器檢查 |
|---|---|---|
| 資源包檔 | JSON 可解析、無新增 BOM、`en_us` 的鍵齊全、字型缺字 | 伺服器不載入，靠步驟 8 |
| `.mcfunction`、`pack.mcmeta` | 除目標文字外，指令解析樹（或 JSON）相同 | 啟動後 `reload` |
| 資料包 JSON | 解析後除目標欄位外相同 | **重新啟動**（註冊項目與對話框不隨 `reload` 重載） |
| 區塊與實體 | 差異只在目標路徑；未改區塊的壓縮資料逐位元組相同 | 強制載入區塊，用 `data get` 讀回 |
| 結構檔 | 差異只在目標路徑 | 放在清空且有支撐平台的區域，再用 `data get` 讀回 |
| `command_storage_*.dat` | 差異只在目標路徑 | `data get storage` |
| `scoreboard.dat`、`level.dat` 的 Boss 血條 | 差異只在目標路徑 | `scoreboard objectives list`、`team list`、`bossbar list` 的顯示名稱，這些輸出沒有樣式，只比純文字；樣式、事件與前後綴由靜態檢查負責 |
| 世界名稱、`playerdata/`、`Player`、`map_*.dat` | 差異只在目標路徑 | 無玩家的伺服器讀不到，只確認啟動無新增錯誤，內容由步驟 8 檢查 |
| 指令方塊指令 | 指令解析樹除目標文字外相同 | 在副本裡把改過的指令（去掉開頭 `/`）**各自**寫成一個函式，看載入結果，不執行；不能合成一個，因為遇到第一行錯誤就會停止解析。原圖的同一批指令也做一次當基準。`#` 或 `$` 開頭的不是有效的指令方塊指令，標 `unparsed` 不修改 |

`data get` 的讀回比對：兩邊都解析成（文字、樣式、事件）序列後比較，不比字串。目標 ≤ 200 個時全查，更多時依 S 編號分層抽 200 個，每個 S 編號至少 1 個。

### 5.5 伺服器執行方式
- 用與地圖相同版本的 `server.jar`，在拋棄式副本執行，副本不匯出；只綁 `127.0.0.1` 與系統分配的空閒埠；用 stdin 下指令；記憶體預設 4 GB，可設定。
- 啟動逾時 10 分鐘、單一指令 60 秒。逾時、結束碼非 0、沒有出現啟動完成訊息，都算失敗，即使 log 沒有 ERROR。
- 讀回檢查用另一份副本：關閉指令方塊、移除 `minecraft:tick` 與 `minecraft:load` 函式標籤、執行 `tick freeze`，避免腳本改動目標。
- 新增錯誤 = 漢化圖的 WARN／ERROR 集合（去除時間戳與座標）減去 L0 兩次執行的聯集。
- 只結束自己啟動的程序；結束與下次啟動時清理殘留副本。

### 5.6 失敗與回退
1. 錯誤能對應到 `uid` → 該筆改回原文並標 `manual`；若屬於 `name_group` 或邏輯組，**整組**一起改回。重新產生本層，最多 3 輪。
2. 對應不到 → 在副本中依植入單位二分找出問題單位，再在單位內二分。
3. 同一層改回原文超過 5% 且多於 3 筆，或二分後仍找不到 → 整層回退並停下來回報。
4. `rollback --layer N`（N ≥ 1）：先通過 5.1 規則 2 的手動修改檢查，再依序：寫「進行中」標記 → `applied.json` 把第 N 層及更高的層標為失效 → 寫入第 N-1 層的結果並另建 commit（不改寫歷史）→ 更新 `state.json` → 清除標記。舊 tag、譯文與核准紀錄保留。
5. 寫入中斷（當機、磁碟滿），即有「進行中」標記時：
   - HEAD 的 `map/` 雜湊等於寫入前雜湊 → 還沒 commit，還原工作區後重做該操作。
   - HEAD 是該操作的 commit，且上一個 commit 等於寫入前雜湊 → 已 commit，補寫 `state.json` 後繼續。
   - 其他情況 → 停止並回報。

`export` 從 `applied.json` 找出最後一個「完成且有效」的層，用**該層的 commit** 執行 `build`，不直接用 `map/` 現況（可能含尚未通過檢查的層）。報告註明未完成的層與保留英文的項目。

## 6. 里程碑

共通：proof 在 repo 根目錄用 PowerShell 執行，`$py = ".venv\Scripts\python.exe"`；每個里程碑另需 `& $py -m pytest -q` 全過才 commit 並 tag `m<N>`。`server`、`live` 標記的測試預設排除。「逐檔相同」一律指檔案清單與 SHA-256 都相同。

| 里程碑 | 內容 | 驗收 | proof |
|---|---|---|---|
| M0 環境與試驗 | 安裝 Python 3.14、Java 21；下載 1.21.8 的 `server.jar`、`client.jar`、`zh_tw.json`；鎖定 beet 0.122.0、mecha 0.107.0、mutf8、lz4、pytest、hypothesis 與 `mcdoc.lock`；確認 `agy` 與 `batch.py`。試驗：mecha 節點位置能否切出原文；伺服器能否啟動到 EULA 提示 | `doctor` 逐項通過（版本、SHA-1、SHA-256）；`docs/spikes.json` 每項試驗寫 `ok` 或 `fallback`，測試驗證被採用的方案可用 | `& $py -m anvill10n doctor`；`& $py -m pytest -q tests/test_spikes.py` |
| M1 工作區與資料包測試地圖 | `scan`、`export`、版本判定（含只讀 `level.dat` 的最小 NBT 讀取器）、檔案鎖；手寫 S01～S23 測試資料與最小世界骨架；`expected/*.json` 手寫，每個 S 編號至少一個可見字串和一個誘餌（識別符） | `scan → export` 逐檔相同；改過的壓縮檔重複 `build` 逐檔相同；第 2 節每種拒絕情況各一測試；七個 DataVersion 全部接受，4324、4436、4672 被拒絕 | `& $py -m pytest -q tests/test_workspace.py` |
| M2 文字元件 | SNBT／JSON 元件 ↔ 標記文字 | hypothesis 500 例：轉換再重建後（文字、樣式、事件）序列相等 | `& $py -m pytest -q tests/test_textcomp.py` |
| M3 資源包與資料包抽取 | S01～S23、3.3 的三個走訪器 | 與 `expected` 雙向相等；重跑輸出位元組相同 | `& $py -m pytest -q tests/test_extract_packs.py` |
| M4 NBT 與 region 編解碼 | `tests/make_world.py` 用伺服器指令建立 S30～S34、S40、S41 的測試世界與 M11 的任務，產生後存成固定測試資料，並包含 3.3 的每一條遞迴路徑（至少一個三層巢狀）、具名貨幣的村民交易與具名鑰匙的寶庫；S35、S36 與世界名稱無法用指令建立，由測試腳本以第三方 `nbtlib` 產生（只在測試使用，避免用自己的寫入器驗證自己）；deflate、LZ4、不壓縮由伺服器設定產生，gzip 與外部 `.mcc` 由腳本轉換 | 讀取再編碼後解壓位元組相同；改一個區塊時其他區塊不變；區塊變大跨扇區、超過 1 MiB 轉 `.mcc`、縮小轉回都正確 | `& $py -m pytest -q -m server tests/test_make_world.py`；`& $py -m pytest -q tests/test_nbt.py tests/test_region.py` |
| M5 全量抽取與分類 | S30～S50、引用圖譜、分層、欄位對照表、殘留掃描 | 與 `expected` 雙向相等；七個版本的對照表三類欄位都無未歸類；3.3 每條遞迴路徑都抽到；交易 `buy` 與寶庫 `key_item` 標為 `LOGIC_BOUND`；`unclaimed` 為 0；誘餌全部未被抽取 | `& $py -m pytest -q tests/test_extract_world.py tests/test_refgraph.py tests/test_coverage.py` |
| M6 翻譯流程（離線） | 名詞表、分組與切分、路由、護欄、快取、`batch.py` 與 DeepL 轉接器（用 `fake` 引擎與假回應）；`review.tsv`；自寫 60 句以上的試譯資料集 `tests/fixtures/pilot/` | 每條護欄各有合格與不合格案例；4.2 每條路由有測試；額度中斷後只送未完成的組；重送不沿用舊結果；超長函式、無邊界清單、長前文、重送、語意複查的提示都不超過上限；`batch.py` 持續回傳結束碼 5 時會在 3 輪後停止；`$(name)` 改名、重複參數、`§` 碼改壞都被擋下；含多段樣式的名稱保留樣式；官方 `zh_tw.json` 全部內容通過簡體字規則，沒有誤判；`review.tsv` 含反斜線、字面 `\n`、BOM、CRLF 時往返不變；語意複查只處理對話與書且最多 1 次；送出內容不含玩家識別資料；譯文改變後核准失效 | `& $py -m pytest -q tests/test_translate.py tests/test_guardrail.py tests/test_routing.py tests/test_review.py` |
| M7 試譯評比（live） | 對話 30、介面 15、告示牌與書 15，固定亂數種子抽出；比較 `gemini-4-hydrogen-medium` 與 `gemini-helium-medium`，有金鑰時加 DeepL 並試名詞表併用；隱藏來源，使用者每句給 1～5 分 | 護欄首次通過率低於 90% 的模型淘汰；平均分高者為預設，差距小於 0.3 選較快者；DeepL 在介面與告示牌平均低於 3.5 就停用備援；名詞表併用以 5 句含鎖定術語的句子判定，API 接受且 5 句都用對術語才啟用，否則不送名詞表、只靠護欄；沒有金鑰則記為「未評估，維持關閉」；結論寫入 `docs/translation-pilot.md` | `& $py -m anvill10n pilot run`，評分後 `& $py -m anvill10n pilot decide`（評分不齊時結束碼非 0） |
| M8 植入引擎、L0～L2 | 第 5 節流程、伺服器執行、回退；開工時徵求同意並下載 1.21.5、1.21.11 的官方檔案（核對 SHA-1）；測試腳本依版本寫入對應的 DataVersion 與 pack 格式，產生三個版本的 L2 測試地圖（含壓縮檔形式的資料包）；用客戶端校正 4.4 的寬度上限並記入 `docs/spikes.json`；`docs/usage.md` 初版 | 重複 `apply` 逐檔相同；`rollback` 後與上一層逐檔相同、第 N 層已失效、`export` 輸出上一層；有較高的有效層時拒絕重做；未 commit 的手動修改被擋下且未被覆寫；`apply` 與 `rollback` 在寫入中途、commit 後未更新紀錄時當機都能續做；譯文改回原文後重做，該檔與新建檔都不殘留；第 N 層已寫入但未完成時，`export` 仍輸出第 N-1 層；資料包沒載入時檢查失敗；`docs/spikes.json` 的四項寬度各記為「實測值」且與設定檔一致，或記為「延後」；5.6 的五種情況各一測試；L1 三項特有要求各一測試；故意弄壞的 `.mcfunction` 與 JSON 被 `validate` 指出檔案與行號；1.21.5、1.21.8、1.21.11 各跑一次 L2，新增錯誤為 0 | `& $py -m pytest -q tests/test_layers.py tests/test_recovery.py tests/test_spikes.py`；`& $py -m pytest -q -m server tests/test_server_l2.py` |
| M9 L3 | 資料包資料 | 5.4 對應檢查全過；同名跨層項目沒有在 L3 寫入 | `& $py -m pytest -q -m server tests/test_server_l3.py` |
| M10 L4a、L4b | 世界存檔 | 5.4 對應檢查全過；被提升的資料包檔案在 L4b 一起寫入並重新檢查；同名物品在 `give`、箱子、結構檔的 `custom_name` NBT 結構相等，故意改成不同時檢查會失敗 | `& $py -m pytest -q -m server tests/test_server_l4.py` |
| M11 L5、L6 | 指令方塊與邏輯組 | L5：解析樹與函式載入檢查通過；其中一條指令原本就有錯時，其他指令的新錯誤仍會被抓到；整條指令超過 65,535 位元組時標 `manual`；S41 兩種分流各一測試。L6：選擇器名稱、`if items` 物品名稱兩個任務的指定記分項與原圖相同；容器鎖、村民交易、寶庫需要玩家操作，改為靜態比對兩端相等並列入步驟 8；故意只改一端時檢查會失敗；其中一處無法解析時整組保持英文 | `& $py -m pytest -q -m server tests/test_server_l5.py tests/test_server_l6.py` |
| M12 真實地圖 | 跑完 L0～L6，使用者走完主線 | `report` 檢查：L0～L6 都完成且有效、層報告欄位齊全（各狀態筆數、改回原文清單、檢查結果、延後項）、未翻項目都有原因、檢查表沒有「錯誤」與「延後」、寬度校正沒有「延後」；任一不符結束碼非 0 | `& $py -m anvill10n report workspaces\<地圖>` |
| M13 MCP 介面 | 包裝既有指令，路徑限制在 `workspaces/`；`docs/mcp.md` | 經 MCP 與 CLI 處理後工作區逐檔相同、回傳欄位相同（時間除外）；越界路徑與 junction 被拒；`apply` 執行中呼叫 `apply`、`export`、`validate` 都被鎖擋下 | `& $py -m pytest -q tests/test_mcp.py` |
| M14 擴充（各自開工前再細化） | 1.19.3～1.21.4、26.x 版本；貼圖 OCR；配音 | 開工時另寫計畫 | — |

`docs/usage.md` 在 M12 定稿：安裝、環境變數、EULA、`unclaimed.json` 與 `review.tsv` 的審閱方式、回退與部分匯出、已知限制。

## 7. 風險與假設

| 項目 | 說明與對策 |
|---|---|
| 無法 100% 漢化 | 巨集、動態組字、無法解析的內容保留英文並列報告 |
| mecha 節點位置不夠精確 | M0 試驗；失敗則只為顯示類指令自寫詞法器 |
| 地圖很大 | 大於 5 GB 時 `scan` 先警告；git 只存有變更的檔案版本，仍會隨層數變大 |
| 外部文字送出 | Agent 送 Google；機翻另送 DeepL，啟用前徵求同意 |
| 發佈權利 | 發佈漢化版前須取得原作者同意，工具不自動發佈 |

尚未查證，實作時確認：4.4 的寬度上限（M8）；DeepL 繁中目標與名詞表併用（M7）；伺服器的區塊壓縮設定值（M4，不支援的類型改由腳本轉換）。

已查證（2026-12-22）：
- 本機：Python 3.12.10、Java 17。Minecraft 啟動器已安裝並登入，但只有 26.4.1 的版本說明檔，還沒有任何遊戲 jar、語言檔或存檔。1.21.5～1.21.11 都在官方版本清單中，需要 Java 21；1.21.8 的 client 約 29.5 MB、server 約 57.6 MB。
- 官方檔案（從 Mojang 伺服器讀取，未存檔）：1.21.5、1.21.8、1.21.11 的 DataVersion 為 4325、4440、4671；`zh_tw.json` 只缺 2～4 個鍵；S03 的四個檔案都在 1.21.8 的 `client.jar`，而且不分語言，翻譯後所有語言都會看到中文。
- 資料格式（vanilla-mcdoc）：第 3 節的欄位、物品元件與比對型欄位。
- 套件：beet 0.122.0、mecha 0.107.0 要求 Python ≥ 3.14；mutf8、lz4 有 Python 3.14 的 Windows 版本；`batch.py` 的行為如 4.3 所述（讀過原始碼）。

## 變更紀錄
| 版本 | 變更 |
|---|---|
| v1.0 | 重寫舊計畫：抽取範圍、翻譯方式、逐層植入 |
| v1.1 | 第 1 輪審查後：核准移到預演前、完成標記移到遊戲內檢查後、多版本資產、依檔案類型檢查、伺服器執行方式 |
| v1.2 | 第 2 輪審查後：中斷與手動修改的區分、`build` 還原壓縮檔形式、固定植入單位、`.dat` 分類檢查 |
| v1.3 | 第 3 輪審查後：差異驅動寫入、`export` 取用完成層的 commit、護欄比對變數名稱、指令方塊逐條檢查 |
| v2.0 | 讀取 Minecraft 實體定義與官方檔案後：擴大抽取範圍（S23、S32、S33、S35）、新增 3.3 遞迴規則、比對型欄位移到 L6、對照表改查三類欄位、修正簡體字誤判、改用台灣官方譯名、更新本機狀態；核准後只匯出計畫書 |

v1.1～v1.3 沒有改變抽取範圍、翻譯決策、層順序與里程碑結構，所以只增加小數位；v2.0 改變了抽取範圍。

## 審查摘要
- 審查模型（替補清單：gemini-4-neon-high、gemini-helium-xhigh、gemini-4-hydrogen-xhigh、claude-opus-5-5-high）：
  - logic：gemini-4-neon-high（agy 回報：Gemini Neon (High)）
  - gaps：gemini-4-neon-high（agy 回報：Gemini Neon (High)）
  - verifiability：gemini-4-neon-high（agy 回報：Gemini Neon (High)）
  - 改用替補模型的原因：無
  - 非跨模型審查的角度：無
- 輪數：3 / 3
- 最終 verdict（針對 v1.2）：logic REVISE、gaps REVISE、verifiability REVISE
- 收斂方式：達到輪數上限。**v1.3 是第 3 輪後的修訂，v2.0 又依實際資料擴大抽取範圍，兩者都未經審查。**
- 採納的 findings：共 63 條（第 1 輪 33、第 2 輪 17、第 3 輪 13），完整清單在附錄。最重要的幾項：
  - 流程順序：預演在核准之前、完成標記早於遊戲內檢查（R1 logic F1、F4）
  - 狀態安全：當機與手動修改無法區分、重做殘留舊譯文、匯出未驗證的層（R2 logic F12、R3 logic F17、R3 gaps F18～F20）
  - 假通過：解包形式的資料包沒載入卻無錯誤、指令方塊合成一個函式只檢查到第一個錯誤（R2 gaps F12、R3 gaps F22）
  - 變數保護：只比數量會放過被翻譯的 `$(name)`（R3 gaps F23）
  - 版本範圍：宣稱支援七個版本卻只準備 1.21.8（R1 logic F3、gaps F1、verifiability F9）
- 駁回的 findings 與理由：沒有整條駁回；R1 gaps F5 只採納一部分，建議把 `batch.py` 封裝進專案，改為記錄雜湊並在改變時重跑介面測試，避免維護兩份。
- 剩餘風險與未覆蓋範圍：
  - 三輪都由同一個模型審查，盲點可能相同；審查者只看文字，沒有執行程式，也沒有核對 Minecraft 的實際行為。
  - mecha 節點位置的精確度、寬度上限、DeepL 名詞表併用、區塊壓縮設定值都要等實作才能確認。
  - 第 5 節的狀態管理是問題最多的部分，M8 開工時應先寫當機與回退測試，再寫功能。
- 原始紀錄：本機暫存資料夾（不公開）
- 註：APPROVED 只表示審查者未發現問題，不代表計畫正確。

# 附錄：跨模型計畫審查紀錄

本附錄記錄 v1.0～v1.2 的審查，表中的節次為當時編號（v2.0 新增 3.3 後，原 3.3、3.4 改為 3.4、3.5）。
九次審查的要求模型都是 gemini-4-neon-high，agy 回報都是 Gemini Neon (High)，沒有使用替補。

## 逐輪審查結果

### 第 1 輪（v1.0）
- logic：verdict = REVISE（11 條）。coverage：第 1～7 節交叉一致性。limitations：未驗證本機環境、外部腳本與各版本欄位差異。
- gaps：verdict = REVISE（10 條）。coverage：全文邊界條件、依賴、失敗處理。limitations：未檢查 `batch.py`、mcdoc 與套件實作。
- verifiability：verdict = REVISE（12 條）。coverage：驗收條件與 proof 對應。limitations：未驗證外部工具行為，M14 未納入。

### 第 2 輪（v1.1）
- logic：verdict = REVISE（5 條；前輪 11 條中 10 條解決，F11 未解決）。limitations：純文字審查，未驗證第 7 節的已查證與未查證項目。
- gaps：verdict = REVISE（7 條；前輪 10 條中 8 條解決，F3、F4 未解決）。limitations：未檢視 `batch.py` 與實測伺服器。
- verifiability：verdict = REVISE（5 條；前輪 12 條全部解決）。limitations：未驗證遊戲內寬度、模型名稱與 DeepL 相容性。

### 第 3 輪（v1.2）
- logic：verdict = REVISE（3 條；前輪 6 條全部解決）。limitations：mcdoc 引用數、壓縮設定、DeepL 相容性無法由文字確認。
- gaps：verdict = REVISE（9 條；前輪 9 條全部解決）。limitations：未查驗 `batch.py` 與 mcdoc 細節。
- verifiability：verdict = REVISE（1 條；前輪 5 條中 4 條解決，F13 未解決）。limitations：未存取檔案系統，未檢視測試實作。

## 逐輪處置表

| 輪次 | 角度 | ID | 嚴重度 | 摘要 | 處置 | 對應的計畫修改（理由：核對後成立） |
| :-- | :-- | :-- | :-- | :-- | :-- | :-- |
| 1 | logic | F1 | high | 預演早於核准，寫入必與預演不同 | 採納 | 5.2 調整順序 |
| 1 | logic | F2 | high | 「須等於 N-1 層」擋下重做與續跑 | 採納 | 5.1 規則 2 改用雜湊紀錄 |
| 1 | logic | F3 | high | 宣稱七個版本只準備 1.21.8 | 採納 | 依版本下載、邊界測試 |
| 1 | logic | F4 | medium | 完成標記過早，回退後 tag 未處理 | 採納 | 步驟 9 與 `applied.json` |
| 1 | logic | F5 | medium | M1 無法產生世界測試資料 | 採納 | 拆到 M1 與 M4 |
| 1 | logic | F6 | medium | M4 需要 EULA 但 M8 才同意 | 採納 | EULA 提前 |
| 1 | logic | F7 | medium | M7 缺語料與引擎轉接器 | 採納 | 移入 M6 |
| 1 | logic | F8 | medium | `logic_bound` 放在 `status` 會衝突 | 採納 | 移到 `risk` |
| 1 | logic | F9 | medium | `translate` 英文鍵的分層與檢查不符 | 採納 | 獨立為 S05 |
| 1 | logic | F10 | medium | 覆寫原版鍵未核准會顯示原版中文 | 採納 | 5.3 L1 寫入英文原文 |
| 1 | logic | F11 | low | 跨層提升與檢查範圍不一致 | 採納 | 5.4 依檔案類型檢查 |
| 1 | gaps | F1 | high | 版本支援與資產不符 | 採納 | 同 logic F3 |
| 1 | gaps | F2 | high | 完成標記早於遊戲內檢查 | 採納 | 同 logic F4 |
| 1 | gaps | F3 | high | 單位中斷後無法續跑 | 採納 | 5.1、5.6 |
| 1 | gaps | F4 | high | 跨層寫入缺檢查；單筆回退破壞同名組 | 採納 | 5.4、5.6 整組改回 |
| 1 | gaps | F5 | high | 缺 mcdoc、`agy`、客戶端前置 | 部分採納 | M0、前置事項表；`batch.py` 不封裝，改記錄雜湊 |
| 1 | gaps | F6 | medium | 超長分組與錯誤碼未定義 | 採納 | 4.2、4.3 |
| 1 | gaps | F7 | medium | 審閱範圍、覆寫、格式不明 | 採納 | 4.4、5.2 |
| 1 | gaps | F8 | medium | 壓縮檔、編碼、鎖、磁碟空間 | 採納 | 第 2 節 |
| 1 | gaps | F9 | medium | 伺服器執行細節不足 | 採納 | 5.5 |
| 1 | gaps | F10 | medium | 失敗路徑與文件未列入里程碑 | 採納 | M4、M6、M8、M13 |
| 1 | verifiability | F1 | high | M4 的 EULA 與測試資料來源 | 採納 | 前置事項表、M4 |
| 1 | verifiability | F2 | high | 遊戲內檢查缺客戶端 | 採納 | 前置事項表 |
| 1 | verifiability | F3 | high | M7 缺語料、量表、門檻 | 採納 | M6、M7 |
| 1 | verifiability | F4 | high | M8 漏驗多項規則 | 採納 | M8 驗收 |
| 1 | verifiability | F5 | high | M11 未驗 L5，缺任務資料 | 採納 | M4、M11；容器鎖改靜態比對 |
| 1 | verifiability | F6 | medium | 簡體字與寬度規則未定義 | 採納 | 4.4 |
| 1 | verifiability | F7 | medium | `report` 不檢核成敗 | 採納 | M12 |
| 1 | verifiability | F8 | medium | 「相同」沒有比對方式 | 採納 | 5.3、5.4、M13 |
| 1 | verifiability | F9 | medium | 其他版本沒有驗收 | 採納 | M1、M5、M8 |
| 1 | verifiability | F10 | medium | mcdoc 未鎖定 | 採納 | 3.4、M0 |
| 1 | verifiability | F11 | low | 語意複查等未驗收 | 採納 | M6、M9、M10 |
| 1 | verifiability | F12 | low | M0 通過條件不明 | 採納 | `doctor`、`spikes.json` |
| 2 | logic | F12 | high | 當機與手動修改無法區分 | 採納 | 「進行中」標記 |
| 2 | logic | F13 | medium | 重做低層時高層仍有效 | 採納 | 步驟 0、5、5.6 |
| 2 | logic | F14 | medium | M6 無客戶端可核對寬度 | 採納 | 改用 `client.jar`，M8 校正 |
| 2 | logic | F15 | medium | S35、S36 無法用伺服器建立或讀回 | 採納 | M4、5.4 |
| 2 | logic | F16 | low | L4a、L5 缺植入單位 | 採納 | 5.1 規則 5 |
| 2 | gaps | F11 | high | 復原會覆寫手動修改 | 採納 | 同 logic F12，加作業系統鎖 |
| 2 | gaps | F12 | high | 解包形式造成假通過 | 採納 | `source/`、`build`、`datapack list` |
| 2 | gaps | F13 | medium | 部分 `.dat` 無法讀回 | 採納 | 5.4 分類 |
| 2 | gaps | F14 | medium | L4、L5 缺植入單位 | 採納 | 5.1 規則 5 |
| 2 | gaps | F15 | medium | 無邊界長組無法切分 | 採納 | 4.3 步驟 2 |
| 2 | gaps | F16 | medium | `rollback` 範圍不清 | 採納 | 5.6 第 4 點 |
| 2 | gaps | F17 | low | `review.tsv` 跳脫不完整 | 採納 | 5.2 |
| 2 | verifiability | F13 | medium | 寬度核對沒有紀錄與驗收 | 採納 | 4.4、M8 |
| 2 | verifiability | F14 | medium | 邊界版本檔案來源不明 | 採納 | M8 |
| 2 | verifiability | F15 | medium | 兩項假設沒有驗收 | 採納 | M7；S05 改命名空間 |
| 2 | verifiability | F16 | medium | 同名物品相等沒有驗收 | 採納 | 5.4、M10 |
| 2 | verifiability | F17 | low | 抓不到區間判斷錯誤 | 採納 | M1 |
| 3 | logic | F17 | high | 重做時殘留已剔除的譯文 | 採納 | 5.1 規則 1 差異驅動 |
| 3 | logic | F18 | medium | `list` 指令沒有樣式可比 | 採納 | 5.4 只比純文字 |
| 3 | logic | F19 | low | 缺客戶端時寬度校正未說明 | 採納 | 前置事項表、M12 |
| 3 | gaps | F18 | high | `export` 可能匯出未驗證的層 | 採納 | 用完成層的 commit |
| 3 | gaps | F19 | high | `rollback` 沒有中斷復原 | 採納 | 5.1、5.6 |
| 3 | gaps | F20 | high | 舊單位與新建檔殘留 | 採納 | 5.1 規則 1 |
| 3 | gaps | F21 | medium | 複查與重送可能超過提示上限 | 採納 | 4.3 步驟 2 |
| 3 | gaps | F22 | medium | 合成一個函式會假通過 | 採納 | 5.4、M11 |
| 3 | gaps | F23 | medium | 只比數量放過改名；整條字串超長 | 採納 | 4.4、M6、M11 |
| 3 | gaps | F24 | low | 讀取指令沒有鎖 | 採納 | 第 2 節、M13 |
| 3 | gaps | F25 | low | 多段樣式名稱無法套名詞表 | 採納 | 4.3 步驟 1 |
| 3 | gaps | F26 | low | 結束碼 5 沒有處置 | 採納 | 4.3 步驟 3 |
| 3 | verifiability | F18 | medium | 寬度校正沒有驗收與延後規則 | 採納 | 4.4、M8、M12 |
