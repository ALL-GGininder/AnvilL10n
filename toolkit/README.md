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
| `cargo run -p accept -- T0 --claude` | 再加上用 Claude Code 實際呼叫一次；要先登入 `claude`，會用掉一點額度 |

**要散布的檔案一律由 `npm run pack` 產生**，不要直接複製 `target/release/`：

- `anvilkit.exe` 旁邊一定要有 `WebView2Loader.dll`，否則連 `mcp` 模式都打不開。
- 直接建置的執行檔會含有這台電腦的使用者名稱（原始碼路徑），`pack` 會換掉並檢查。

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

程式圖示是自己畫的，用 `python scripts/make_icon.py` 重新產生。
