# AnvilKit（暫名）

Minecraft Java 版的工具包：物品產生器和地圖翻譯的圖形介面，以及給 Agent 用的 MCP 入口。目前是骨架，兩個工具都還不能用。

約定在 [介面規格](../docs/介面規格.md)，T0 的量測結果在 [docs/acceptance/T0.md](../docs/acceptance/T0.md)。

## 需要的工具

- Rust 1.92 以上（開發時用 1.100.1，`x86_64-pc-windows-gnu`）
- MinGW-w64，`bin` 要在 `PATH` 裡（需要 `gcc`、`windres`、`ar`）
- Node.js 24
- Windows 11（內建 WebView2）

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
| `npm run pack` | 建置 release 版，放到 `dist/AnvilKit/` |
| `cargo run -p accept -- T0` | 對 `dist/AnvilKit/` 做〔機〕驗收，約 2 分鐘，會開啟視窗 |
| `cargo run -p accept -- T1 --server …` | 用真正的伺服器核對指令，見下方「伺服器驗收」 |
| `cargo run -p accept -- data …` | 重新產生內附的版本資料，見下方「版本資料」 |
| `cargo run -p accept -- T0 --claude` | 再加上用 Claude Code 實際呼叫一次；要先登入 `claude`，會用掉一點額度 |

**要散布的檔案一律由 `npm run pack` 產生**，不要直接複製 `target/release/`：

- `anvilkit.exe` 旁邊一定要有 `WebView2Loader.dll`，否則連 `mcp` 模式都打不開。
- 直接建置的執行檔會含有這台電腦的使用者名稱（原始碼路徑），`pack` 會換掉並檢查。

### 版本資料

`crates/core/data/versions.zip` 是 21 個版本的物品、附魔、屬性與元件，只有 ID 和數值。平常不必重新產生；支援新版本或改格式時才需要：

```bash
cargo run -p accept -- data --servers ../cache/servers \
  --java21 <Java 21 的 java.exe> --java25 <Java 25 的 java.exe> [--mcmeta <比對用的資料夾>]
```

它依 Mojang 官方清單下載 `server.jar`（合計約 1.2 GB）、核對 SHA-1，再執行 jar 裡的資料產生器；不會啟動伺服器。第一次約 5 分鐘，之後跳過做完的版本。8 個代表版本的 jar 會留下，其他的用完就刪。`--servers` 要放在 repo 外，或已被忽略的 `cache/`。

### 伺服器驗收

會啟動 8 個代表版本的 Minecraft 伺服器，把標準答案放進箱子再讀回比對。**要先由使用者自己同意 [Minecraft EULA](https://aka.ms/MinecraftEULA)**：在 repo 的 `server/` 資料夾（已被忽略）建立 `eula.txt`，寫一行 `eula=true`。沒有這一行，程式會拒絕啟動；它不會代為建立。

```bash
cargo run -p accept -- T1 --server --servers ../cache/servers \
  --java21 <Java 21 的 java.exe> --java25 <Java 25 的 java.exe> [--only 1.21.4,26.4.1]
```

伺服器只接受本機連線，一次開一個。測試世界在 `server/t1/`，每次重新產生；`server/server.properties` 會被覆寫。`--run` 可以換資料夾，請不要指向平常在用的伺服器。

## 執行

| 指令 | 用途 |
|---|---|
| `anvilkit.exe` | 開啟介面 |
| `anvilkit.exe mcp items` | 物品產生器的 MCP（stdio） |
| `anvilkit.exe mcp map` | 啟動地圖翻譯元件並轉送（stdio） |

環境變數只給開發和測試用：`ANVILKIT_HOME` 換掉 `%LOCALAPPDATA%\AnvilKit`；`ANVILKIT_MINECRAFT` 指定遊戲資料夾。

## 資料夾與負責的里程碑

| 位置 | 內容 | 負責 |
|---|---|---|
| `crates/core/` | 中介格式、版本資料、編譯器、讀取遊戲檔案（各檔案的分工寫在 `src/lib.rs`） | T1；`parse.rs` 是 T3 |
| `crates/mcp/` | `items.rs`、`map.rs`、`link.rs` | T3；後兩個是 J1 |
| `crates/component/` | 元件的位置、核對、啟動 | J1 |
| `component.lock.json` | 固定的元件版本；網址與雜湊在 J4 填入 | J1、J4 |
| `crates/accept/` | 〔機〕驗收，一個里程碑一個檔案；`cdp.rs` 可以操作 release 版的視窗 | 各里程碑 |
| `src-tauri/src/commands/` | 介面呼叫的 command；`items.rs` 是 T2，`map.rs` 由 J1 新增 | T2、J1 |
| `src-tauri/src/mcasset.rs` | 提供遊戲 jar 裡的圖片 | S1 |
| `ui/src/kit/` | 介面元件，工具只從這裡取用 | S1 |
| `ui/src/tools/items/`、`map/` | 各工具的畫面 | T2、J1 |
| `ui/src/api.ts` | 呼叫 Rust 的唯一通道，型別要和 `crates/core` 一致 | 跟著 Rust 一起改 |

## 指令產生器的標準答案

`crates/core/tests/golden/cases.json` 是輸入，`answers.json` 是 21 個版本的輸出，`cargo test` 會重跑。有意改變輸出時：

1. 設定環境變數 `ANVILKIT_BLESS=1`，執行 `cargo test -p anvilkit-core --test golden outputs`，然後檢查差異。
2. 執行 `python scripts/check_mcdoc.py <vanilla-mcdoc 資料夾>`，逐版核對欄位寫法。要用的版本寫在檔案開頭。

程式圖示是自己畫的，用 `python scripts/make_icon.py` 重新產生。
