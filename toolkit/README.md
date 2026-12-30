# AnvilKit（暫名）

Minecraft Java 版的工具包：物品產生器、地圖翻譯、模組翻譯和伺服器管理的圖形介面，以及給 Agent 用的 MCP 入口。兩種翻譯共用一個另外安裝的元件（Python），在主程式裡按「安裝」下載。

這份文件給開發者；一般使用請看[使用說明](../docs/usage.md)。

約定在 [介面規格](../docs/介面規格.md)，各里程碑的驗收結果在 [docs/acceptance/](../docs/acceptance/)。

## 需要的工具

**把 repo 放在只有英文、沒有空白的路徑再建置**，例如 `C:\src\AnvilL10n`。`windres` 在含中文的路徑會失敗。做好的程式沒有這個限制。

- Rust 1.92 以上（開發時用 1.100.1，`x86_64-pc-windows-gnu`）
- MinGW-w64，`bin` 要在 `PATH` 裡（需要 `gcc`、`windres`、`ar`）
- Node.js 24
- Windows 11（內建 WebView2）
- 打包和 `test:app -- real` 需要 `../dist/` 裡的元件 zip：在 repo 執行 `tools/package.py --release`，或放入元件發佈頁的 zip

在 Git Bash：

```bash
export PATH="$HOME/.cargo/bin:/d/anvilkit-tools/mingw64/bin:$PATH"
export CARGO_TARGET_DIR=/d/anvilkit-tools/target   # 選用；多人同時建置時各用一個，才不會互相等待
```

## 指令

都在 `toolkit/` 執行。

| 指令 | 用途 |
|---|---|
| `npm ci` | 安裝前端套件（第一次） |
| `npm run dev` | 開發模式，改介面會立即更新 |
| `cargo test --workspace` | Rust 測試 |
| `npm test` | 型別檢查與介面測試 |
| `npm run gallery` | 元件總表：開啟印出的網址，看得到每個元件和樣板畫面 |
| `npm run test:pixels` | 用 Edge 逐像素比對元件與文字，並測鍵盤、焦點、對比，約 2 分鐘 |
| `npm run test:app` | 在主程式的視窗裡測全部，約 12 分鐘；會開視窗，要先 `npm run pack` |
| `npm run test:app -- items` | 在真正的視窗裡操作物品產生器，兩種介面風格各一次；自己建置，不用先 `pack` |
| `npm run test:app -- entities` | 同上，操作村民商人與生怪磚的畫面 |
| `npm run test:app -- map` | 在真正的視窗裡走完地圖翻譯，用假元件，兩種介面風格各一次；自己建置。設定 `ANVILKIT_SHOTS=<資料夾>` 會留下截圖 |
| `npm run test:app -- mods` | 同上，走完模組翻譯，並和地圖翻譯同時使用 |
| `npm run test:app -- real` | 打包好的主程式接**打包好的元件**，從安裝走到還原，另測下載安裝與大地圖，約 3 分鐘；要先 `npm run pack`，並有 `../.venv`（只用來組出自編的測試地圖） |
| `npm run check:lock` | 核對 `component.lock.json` 和 `../dist/` 的元件 zip，不符就失敗 |
| `npm run pack` | 先做 `check:lock`，再建置 release 版，連同第三方授權和 `讀我.txt` 放到 `dist/AnvilKit/` |
| `npm run release` | 做 `pack`，再壓縮成 `dist/AnvilKit-<版本>-windows-x64.zip`，並把雜湊寫進 `dist/SHA256SUMS.txt`；要有 `../dist/` 裡的元件 zip 和 `../.venv`。要公開的檔案由[發佈的流程](../docs/dev/開發.md#發佈的步驟)執行它來產生 |
| `cargo run -p accept -- T0` | 對 `dist/AnvilKit/` 做〔機〕驗收，約 2 分鐘，會開啟視窗 |
| `cargo run -p accept -- S1` | 確認本機遊戲的材質都讀得到，要公開的檔案裡沒有官方材質與字型 |
| `cargo run -p accept -- T1 --server …` | 用真正的伺服器核對指令，見下方「伺服器驗收」 |
| `cargo run -p accept -- T4 --server …` | 用真正的伺服器核對村民商人與生怪磚，參數和 T1 相同 |
| `cargo run -p accept -- T3` | 物品產生器 MCP 的〔機〕驗收，見下方「物品產生器的 MCP」 |
| `npm run test:app -- servers` | 在真正的視窗裡管理伺服器，用假的 Mojang 和假的伺服器；自己建置 |
| `cargo run -p accept -- server --run …` | 用真正的伺服器核對伺服器管理，見下方「伺服器管理的驗收」 |
| `cargo run -p accept -- data …` | 重新產生內附的版本資料，見下方「版本資料」 |
| `cargo run -p accept -- T0 --claude` | 再加上用 Claude Code 實際呼叫一次；要先登入 `claude`，會用掉一點額度 |

**要散布的檔案一律由 `npm run release` 產生**（它會先做 `pack`），不要直接複製 `target/release/`。量執行檔大小用 `pack`：直接 `cargo build` 不會拿掉沒用到的 tauri 指令，會大將近 1 MB。

- `anvilkit.exe` 旁邊一定要有 `WebView2Loader.dll`，否則連 `mcp` 模式都打不開。
- `licenses/` 由 `scripts/licenses.mjs` 產生：`AnvilKit.txt` 是專案自己的授權（根目錄的 `LICENSE`），`Packages.txt` 列出連結進執行檔的每個套件、原始碼網址和授權全文。套件沒有附授權檔時，`pack` 會停下來，要把原專案的授權放進 `licenses/`。
- `讀我.txt` 給使用者看，改版本時要更新第一行和裡面的網址，不符就不能打包。
- 直接建置的執行檔會含有這台電腦的使用者名稱（原始碼路徑），`pack` 會換掉並檢查。

### 版本資料

`crates/core/data/versions.zip` 是 21 個版本的物品、附魔、屬性與元件，只有 ID 和數值。平常不必重新產生；支援新版本或改格式時才需要：

```bash
cargo run -p accept -- data --servers ../cache/servers \
  --java21 <Java 21 的 java.exe> --java25 <Java 25 的 java.exe> [--mcmeta <比對用的資料夾>]
```

它依 Mojang 官方清單下載 `server.jar`（合計約 1.2 GB）、核對 SHA-1，再執行 jar 裡的資料產生器；不會啟動伺服器。第一次約 5 分鐘，之後跳過做完的版本。8 個代表版本的 jar 會留下，其他的用完就刪。`--servers` 要放在 repo 外，或已被忽略的 `cache/`。

### 伺服器驗收

會啟動 8 個代表版本的 Minecraft 伺服器。`T1` 把標準答案放進箱子再讀回比對；`T4` 召喚村民、由發射器使用生怪蛋、放置生怪磚並召喚裡面的生物，讀回比對，再加速時間確認村民仍然在職。**要先由使用者自己同意 [Minecraft EULA](https://aka.ms/MinecraftEULA)**：在 repo 的 `server/` 資料夾（已被忽略）建立 `eula.txt`，寫一行 `eula=true`。沒有這一行，程式會拒絕啟動；它不會代為建立。

```bash
cargo run -p accept -- T1 --server --servers ../cache/servers \
  --java21 <Java 21 的 java.exe> --java25 <Java 25 的 java.exe> [--game <.minecraft>] [--only 1.21.4,26.4.1]
```

沒有某一版的 `server.jar` 時，加上 `--game` 就改用官方啟動器裝好的同一版（要啟動過一次）；遊戲本體也包含伺服器，只讀取，不會改動。`T4` 會讀 `<servers>/<版本>/registries.json`（官方資料產生器的 `--reports`），有這個檔案時，兩邊的清單要完全相同。

伺服器只接受本機連線，一次開一個。測試世界在 `server/t1/`（`T4` 也用它），每次重新產生；`server/server.properties` 會被覆寫。`--run` 可以換資料夾，請不要指向平常在用的伺服器。

### 伺服器管理的驗收

用 AnvilKit 自己的程式真的建立、啟動、操作和關閉伺服器：全部 21 個版本都啟動和關閉，三個代表版本另外做玩家、資料包、線上備份與還原、切換世界、換成 Paper、當掉後重開等操作。

```bash
cargo run -p accept -- server --run ../server [--servers ../cache/servers] [--core fabric|paper] \
  [--only 1.20.6,1.21.11] [--rounds 20] [--big] [--fresh-java]
```

- 和 T1 相同，**要先由使用者自己同意 EULA**，`--run` 是放那份 `eula.txt` 的資料夾。程式不建立也不修改它。
- 第一次執行時，資料夾裡原有的東西會收進 `before-accept/`，全部跑完再放回去；每個版本開始前都會清掉其他的檔案。**不要指向平常在用的伺服器。**
- `--rounds` 是備份和還原幾次；`--big` 另外量 2 GB 世界的備份；`--fresh-java` 當作電腦上沒有 Java，從 Mojang 下載。
- 官方檔案從 Mojang、FabricMC 和 PaperMC 下載。`--servers` 裡有的版本就用那一份。

平常的測試不需要這些：`cargo test -p anvilkit-server` 用假的伺服器（`crates/server/tests/bin/fake_server.rs`）。長時間的穩定性：`ANVILKIT_SOAK_HOURS=8 cargo test -p anvilkit-server --test keeper hours -- --ignored --nocapture`。

### 物品產生器的 MCP

Agent 的設定指向主程式。以 Claude Code 為例：

```bash
claude mcp add --scope user anvilkit-items -- "<放主程式的資料夾>/anvilkit.exe" mcp items
```

| 工具 | 參數 | 用途 |
|---|---|---|
| `search_items` | `query, version, limit?` | 用中文名稱或英文 ID 找物品。中文名稱讀自使用者的遊戲；沒有語言檔時請 Agent 改用英文 ID |
| `describe_item` | `id, version` | 原版數值、適用附魔、上限與互斥。數值與屬性可以直接填回 `item`；`enchantments` 是清單，填的時候要寫成「ID → 等級」 |
| `build_item` | `item, version, selector?` | 產生指令，附長度與提醒；有錯時一次列出每個欄位。`parse_item` 判定遊戲不會接受的內容，這裡也會拒絕 |
| `parse_item` | `command, version` | 把現有指令讀成 `item`；有錯時列出每個位置。讀得懂但 `build_item` 會拒絕的，提醒 `not_buildable` |
| `build_villager` | `villager, version, position?, selector?` | 村民商人的召喚指令、生怪蛋與 NBT。可以用的職業寫在 schema |
| `build_spawner` | `spawner, version, position?, selector?` | 生怪磚的放置指令、物品與 NBT。可以用的生物和效果寫在 schema |

`version` 都是必填，只接受支援的 21 個版本。`item` 的欄位就是 `crates/core/src/item/mod.rs` 的 `Item`，`villager`、`spawner` 是 `entity/mod.rs` 的 `Villager`、`Spawner`；給 Agent 的補充說明在 `crates/mcp/src/items.rs` 的 `DETAILS`，新增欄位時要一起寫，測試會檢查。

讀不懂的訊息（例如被切成一半的表情符號）會回覆 JSON-RPC 錯誤 `-32700`，讀得到 `id` 時一起附上。屬性最多 625 條，附魔、`extra`、`hidden` 最多 250 項，避免一個異常的請求卡住整條連線。

驗收：

```bash
cargo run -p accept -- T3 [--exe <anvilkit.exe>] [--claude [--model haiku]] [--server …]
```

- 平常會檢查中文搜尋（要裝有遊戲）、兩條示範指令，並由假的 Agent 照 `crates/accept/src/t3/script.json` 走完 5 題。
- 答案不能多出題目沒有要求的內容，每一層都會檢查。題目沒有說、填不填都可以的欄位，列在 `t3/tasks.json` 的 `free`。
- `--claude` 由 Claude Code 回答 `t3/tasks.json` 的 5 題，會用掉一些額度。登入過期或額度用完時說明原因並停止，不重試。
- `--server` 的參數和 T1 相同，把示範指令和 5 題的答案放進伺服器再讀回；要先由使用者同意 EULA。

### 地圖翻譯元件

元件由主程式核對、啟動和關閉，約定在介面規格第 3、4 節。

- **固定的版本**：`component.lock.json` 寫明網址、大小和 SHA-256，建置時編進主程式。重新打包元件後，把 `../dist/component.lock.json` 的 `sha256` 與 `size` 填進來，網址改成 `component-v<元件版本>` 的發佈頁，再執行 `npm run check:lock`。只改主程式的版本時不用動。
- **安裝**：可以下載，也可以從本機壓縮檔安裝；兩種都要和 `component.lock.json` 的大小與 SHA-256 相同。網址還沒公開或已移走（404）時，畫面會說明並請使用者改用本機壓縮檔。
- **測試用的 `ANVILKIT_LOCK`**：指向另一份 JSON，可以換掉網址與雜湊。只編進開發版，發佈版沒有這段程式，`npm run pack` 也會檢查。那一份的 `url` 是空的時候，畫面提供從本機壓縮檔或資料夾安裝；`sha256` 是空的時候不核對整個 zip，假元件要用這兩項。
- **假元件**：`cargo run -p fake-component --example pack -- <資料夾或 .zip> <版本> [選項=JSON]…`。選項列在 `crates/fake-component/src/lib.rs`，可以模擬當機（啟動時、呼叫工具時、背景工作做到一半）、沒有回應、協定不合、還原時成品被占用；`exec` 可以改接 Python 原始碼。
- 資料放在 `%LOCALAPPDATA%\AnvilKit`：

| 位置 | 內容 |
|---|---|
| `components/` | 元件，只留目前和前一版；正在使用的不刪 |
| `workspaces/` | 地圖，可以在「設定」換位置 |
| `mods/` | 模組翻譯的專案 |
| `settings.json` | 遊戲與地圖資料夾、介面大小、表格字型、看過隱私說明沒有 |
| `logs/` | 元件的記錄，介面和 Agent 各一份；`agent.log` 是在程式裡叫 Claude Code 翻譯的經過，不含地圖文字。超過 1 MB 換新檔並留一份舊的 |
| `library/` | 玩家的存檔：`items/`、`villagers/`、`spawners/`，一個 JSON 一份 |
| `agent/` | 在程式裡啟動 Claude Code 的工作資料夾：`mcp.json` 和 `lock` |
| `servers/<編號>/` | 一個伺服器：`server.json` 是設定，`files/` 是遊戲的檔案（匯入的在別的地方），`run.json`、`run.lock` 是正在執行的，`events.jsonl` 等是紀錄 |
| `java/` | 從官方啟動器複製，或從 Mojang 下載的 Java |
| `webview/` | WebView2 的暫存資料 |

## 執行

| 指令 | 用途 |
|---|---|
| `anvilkit.exe` | 開啟介面 |
| `anvilkit.exe mcp items` | 物品產生器的 MCP（stdio） |
| `anvilkit.exe mcp map` | 啟動地圖翻譯元件並轉送（stdio）。`--at <工作區完整路徑>` 固定在一張地圖，`--task names` 或 `text` 只給這個階段的文字；程式自己叫 Claude Code 翻譯時才用 |
| `anvilkit.exe mcp mods` | 同上，是模組翻譯；和 `mcp map` 各用自己的專案與元件程序，可以同時連線 |
| `anvilkit.exe server run <編號>` | 伺服器的保管程序：沒有視窗，啟動 Java、收主控台、排程備份，到伺服器停止才結束。由介面啟動，視窗關掉後照樣執行，再用具名管道 `\\.\pipe\anvilkit-server-<編號>` 接回來；管道只給目前的 Windows 使用者 |

不需要安裝，也不寫登錄檔。移除時：

1. 先匯出還要的地圖，並從 Agent 的設定拿掉 `anvilkit-items`、`anvilkit-map`、`anvilkit-mods`。
2. 停止全部的伺服器，再刪除程式的資料夾和 `%LOCALAPPDATA%\AnvilKit`。**地圖、譯文和伺服器的世界也在裡面**（`workspaces/`、`mods/`、`servers/`），刪掉就救不回來；在「設定」換過位置時，它們在你選的資料夾。

環境變數只給開發和測試用：`ANVILKIT_HOME` 換掉 `%LOCALAPPDATA%\AnvilKit`；`ANVILKIT_MINECRAFT` 指定遊戲資料夾；`ANVILKIT_CLAUDE` 指定要執行的 `claude`（自動測試用假的）。`ANVILKIT_LOCK` 見「地圖翻譯元件」，發佈版沒有作用。測試伺服器用的也一樣只編進開發版：`ANVILKIT_JAVA`、`ANVILKIT_MOJANG`、`ANVILKIT_FABRIC`、`ANVILKIT_PAPER`、`ANVILKIT_BACKUPS`、`ANVILKIT_SERVER_PATIENCE`、`ANVILKIT_SERVER_RESTART`、`ANVILKIT_SERVER_POWER`、`ANVILKIT_SERVER_OFTEN`，`npm run pack` 會檢查。

## 資料夾與負責的里程碑

| 位置 | 內容 | 負責 |
|---|---|---|
| `crates/core/` | 中介格式、版本資料、編譯器、讀取遊戲檔案；依功能分成 `item/`（物品）、`entity/`（村民商人與生怪磚）、`syntax/`（共用的語法），各檔案的分工寫在 `src/lib.rs` | T1；`item/` 的 `parse.rs`、`search.rs`、`describe.rs` 是 T3，`tooltip.rs`、`look.rs` 是 T2；`entity/` 是 T4 |
| `crates/theme/` | 介面的材質與字型：讀遊戲的，缺少的用自製的補上；內建字型在 `font/` | S1 |
| `crates/mcp/` | `items.rs`、`arguments.rs`、`input.rs`、`map.rs`、`link.rs` | T3；後兩個是 J1 |
| `crates/agent/` | 啟動 Claude Code：背景執行、終端機、登入狀態。`examples/fake_claude.rs` 是測試用的假 Claude Code | P4-U3 |
| `crates/component/` | 元件的位置、核對、啟動 | J1 |
| `crates/server/` | 伺服器管理：保管程序、具名管道、下載、備份、世界、玩家、Fabric 與 Paper；`src/` 依用途分成 `running/`、`output/`、`download/`、`files/`、`manage/`，各檔案的分工寫在 `src/lib.rs`，假的伺服器在 `tests/bin/` | P6 |
| `component.lock.json` | 固定的元件版本、網址與雜湊；`scripts/check-lock.mjs` 核對 | J1、J4 |
| `crates/accept/` | 〔機〕驗收，一個里程碑一個檔案；`cdp.rs` 可以操作 release 版的視窗 | 各里程碑 |
| `src-tauri/src/commands/` | 介面呼叫的 command；`items.rs` 是 T2，`agent.rs`、`library.rs` 是 P4，`entities.rs` 是 T4，`map.rs` 由 J1 新增；`server.rs`、`hosting.rs`、`cores.rs`、`people.rs`、`realms.rs`、`packs.rs` 是 P6 | T2、T4、J1、P6 |
| `src-tauri/src/mcasset.rs`、`theme.rs` | 提供遊戲 jar 裡的圖片，以及介面的材質與字型 | S1 |
| `ui/src/kit/` | 介面元件，工具只從這裡取用 | S1 |
| `ui/gallery/`、`ui/tests-pixel/` | 元件總表；像素、鍵盤、對比與捲動測試 | S1 |
| `ui/src/app/` | 視窗的外框：分頁、「設定」與「關於」 | S1 |
| `ui/src/tools/items/`、`map/`、`mods/`、`servers/` | 各工具的畫面；`items/` 再分成 `item/`、`entities/` 與兩者共用的 `shared/` | T2、T4、J1、P4-U5、P6 |
| `ui/src/tools/shared/` | 各工具共用：連接 AI 助理、選遊戲資料夾、隱私說明 | J1 |
| `ui/src/tools/shared/translate/` | 地圖和模組共用的翻譯畫面：`tab.ts` 決定顯示哪一頁，`screen.ts` 是主要畫面，不同的部分由 `map/work.ts`、`mods/work.ts` 提供。狀態每個分頁一份（`createDesk`） | J1、P4-U5 |
| `ui/src/api.ts` | 呼叫 Rust 的唯一通道，型別要和 `crates/core` 一致 | 跟著 Rust 一起改 |

## 介面元件

工具的畫面只用 `ui/src/kit`，不自己寫樣式。用法看各函式的說明，實例看 `ui/gallery/gallery.ts`。

- **尺寸用 GUI 像素**：樣式表寫 `20g`，程式裡寫 `calc(20 * var(--g))`。寬度與位置要是整數個 GUI 像素，否則像素字會破。
- **文字都用 `text()`**，不直接放字串，才有像素字和陰影。長文字與譯文用系統字型（`font: "system"`）。
- 黃、紅、綠的字只放在深色背景；淺灰面板（`panel("container")`）上的字用 `ink`。
- 倍率只有 2 倍和 4 倍（`setScale`）。預設是自動：視窗至少 1920×1080 實體像素時用 4 倍，否則用 2 倍。
- **譯文表格存檔**：`onEdit(id, 譯文, version)` 的 `version` 是開始編輯時的版本，直接當成 `edit_text` 的 `base_version`。資料變了就呼叫 `refresh(筆數)`，捲動位置、選取的列和正在打的字都會保留。

### 物品產生器

- 指令語法、說明框的行序與文字都由 Rust 決定，畫面只顯示。`preview_item` 一次算好指令和說明框，兩邊才不會是不同時候的內容。
- 三個畫面在 `ui/src/tools/items/`：`item/item.ts` 是物品，`entities/villager.ts`、`entities/spawner.ts` 是村民商人與生怪磚，共用的骨架在 `entities/entities.ts`、`shared/shell.ts`。後兩個用 `Shell.edit` 借用物品畫面設定交易的物品和裝備，不另外做一份。
- 說明框的字從使用者的語言檔讀；沒有遊戲時用 `tooltip.rs` 自己的字。工具畫不出來的元件（例如藥水的效果）會在說明框下面列出來。
- `ui/tests-pixel/fake-game.ts` 產生自編的假遊戲，測試不需要安裝 Minecraft。

新增材質時，`crates/theme/src/lib.rs` 和 `crates/theme/tests/textures.json` 都要填路徑；後者是測試用的另一份對照表，用來發現取錯圖。

改了元件的外觀，要一起改 `ui/gallery/cases.ts` 裡「應該長什麼樣子」的說明，再跑 `npm run test:pixels`。不同時，兩張圖會留在 cargo 的 `target/gallery/failed/`。

**`target/gallery/game/` 含官方材質，只能留在本機。**

### 內建字型

GNU Unifont 17.0.05 的子集（SIL OFL 1.1，授權檔在 `crates/theme/font/OFL.txt`，`npm run pack` 會一起放進下載包）。測試說缺字時，從 unifoundry.com 下載 `unifont-17.0.05.bdf.gz`，再執行：

```bash
python -I scripts/make_font.py <unifont-17.0.05.bdf.gz>
```

## 指令產生器的標準答案

`crates/core/tests/golden/cases.json` 是輸入，`answers.json` 是 21 個版本的輸出，`cargo test` 會重跑。有意改變輸出時：

1. 設定環境變數 `ANVILKIT_BLESS=1`，執行 `cargo test -p anvilkit-core --test golden outputs`，然後檢查差異。
2. 執行 `python scripts/check_mcdoc.py <vanilla-mcdoc 資料夾>`，逐版核對欄位寫法。要用的版本寫在檔案開頭。

程式圖示是自己畫的，用 `python scripts/make_icon.py` 重新產生。
