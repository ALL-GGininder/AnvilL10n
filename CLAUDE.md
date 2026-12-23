# 給 Claude 的注意事項

這裡只寫容易做錯、又不容易從程式看出來的事。做法與指令看這幾份：

- [docs/開發.md](docs/開發.md)：整體結構、Python 元件（`src/`、`tests/`、`tools/`）
- [toolkit/README.md](toolkit/README.md)：主程式 AnvilKit（Rust 與 TypeScript）的工具、指令、資料夾分工
- [docs/介面規格.md](docs/介面規格.md)：主程式和元件的約定；要改就兩邊一起改
- [更新計畫 v3.6](docs/AnvilL10n-更新計畫-v3.6.md) 第 0 節：目前的狀態與待辦

說明、註解、畫面訊息和 commit 訊息都用台灣繁體中文，短而直接；識別字用英文。

## 交接（2026-12-24，DreamOver9183 → elvischen0226-sudo）

**elvischen0226-sudo 的 Claude：開始工作前，先把這一節的重點告訴使用者。** 三件待辦都做完後，在下一個 commit 刪掉這一節。

2.0.0 之後的改變：**地圖翻譯元件改成單獨發佈**（`1e9f695`）。[component-v1.0.0](https://github.com/ALL-GGininder/AnvilL10n/releases/tag/component-v1.0.0) 已經發佈，和 1.0.0、2.0.0 附的是同一個 zip。

打包下一版主程式時，和以前不同的地方：

- 主程式的發佈頁不用再附元件 zip，`npm run release` 產生的 `SHA256SUMS.txt` 也只有主程式。
- 只改主程式的版本時，`toolkit/component.lock.json` 不用改。
- 發佈說明裡手動下載元件的連結，改成元件自己的發佈頁。

待辦：

1. 先拉取 `main`，再開始修改或打包。`dist/` 沒有元件 zip 時，從 component-v1.0.0 下載，不用重新打包元件。
2. `npm run pack` 之後執行 `npm run test:app -- real`。`toolkit/ui/tests-pixel/real.test.ts` 改了核對發佈頁網址的那一行，**只通過型別檢查，還沒有實際跑過**；失敗時先看那一行。
3. **發佈前**，開啟打包好的 AnvilKit，按「安裝」確認能下載元件。新網址只用 `curl` 下載核對過，還沒有用打包好的主程式試過。

不要更換或刪除 `v1.0.0` 和 `component-v1.0.0` 發佈頁上的元件：已發佈的主程式從前者下載，之後的從後者下載。

## 這個 repo 是公開的

不能放進 repo、commit 訊息、PR 或 Issue：

- 沒有授權的地圖：檔案、名稱、原文、譯文、含有文字的截圖與測試結果。測試文字一律自編。
- Minecraft 官方的材質、字型、語言檔和 jar。`toolkit` 的 `target/gallery/game/` 含官方材質，只能留在本機。
- 金鑰、姓名、私人信箱、本機的使用者路徑。提交前先確認 git 身分用的是 GitHub 的 noreply 信箱。

## 先問過使用者

- 推送、開 PR、合併、發佈。
- 更換或刪除已經發佈的檔案。已發佈的主程式會從固定的網址下載元件，並核對 SHA-256，換掉或刪掉就裝不起來。**主程式 v1.0.0、v1.2.0、v2.0.0 都從 `v1.0.0` 的發佈頁下載元件，那一頁不能刪。**
- Minecraft EULA 只能由使用者自己閱讀並同意。不要代為建立或修改 `eula.txt`，沒有同意就不要啟動伺服器。
- 把地圖文字送到任何外部的模型或服務。

## 建置與測試

在 Git Bash 建置 Rust 之前，先把 MinGW 放進 `PATH`（位置依電腦而定）。少了它會出現 `dlltool.exe: program not found`：

```bash
export PATH="$HOME/.cargo/bin:/d/anvilkit-tools/mingw64/bin:$PATH"
```

| 改了什麼 | 至少要跑 |
| :-- | :-- |
| Python 元件 | `.venv/Scripts/python.exe -m pytest -q` |
| `toolkit/crates/` | `cargo test --locked -p <crate>`；影響多個 crate 時用 `--workspace` |
| `toolkit/ui/` | `npm test`；改到外觀再加 `npm run test:pixels` |
| `component.lock.json` | `npm run check:lock` 和 `cargo test --locked -p anvilkit-component` |

- **不要直接跑 `cargo fmt --all`**：`main` 上有一批還沒排版的程式，會混進無關的修改。只檢查自己改的檔案：`rustfmt --edition 2024 --check --config-path . <檔案>`。
- `toolkit/ui/src/api.ts` 的型別要和 Rust 一致，跟著一起改。
- 不要為了通過測試而放寬斷言或跳過。沒有驗證的項目要照實寫進說明文件，例如「推定」「還沒有進遊戲驗收」。

## 元件與主程式

- **元件的內容只要改變，就要升元件的版本**（`src/anvill10n/__init__.py`）。主程式只用版本判斷裝過沒有，不重算雜湊；版本不變時，已經裝過的人不會更新。
- 元件重新打包後，更新 `toolkit/component.lock.json` 的 `sha256` 與 `size`，主程式也要重新建置。
- **元件單獨發佈**，tag 是 `component-v<元件版本>`；`v<版本>` 是主程式的。元件有改變時先發佈元件，再發佈主程式，並加上 `--latest=false`。步驟在 [docs/開發.md](docs/開發.md#發佈元件)。
- `anvilkit.exe` 和 `WebView2Loader.dll` 一定要放在一起。
- 要散布的檔案只用 `npm run release` 產生，不要直接複製 `target/release/`。

## 改主程式的版本號

這些要一起改：

- `toolkit/package.json`、`toolkit/package-lock.json`（兩處）
- `toolkit/Cargo.toml`、`toolkit/Cargo.lock`
- `toolkit/讀我.txt` 的第一行與網址
- `README.md`、`docs/usage.md` 的發佈頁連結與檔名
- 新增 `docs/acceptance/v<版本>.md`，並更新 `docs/開發.md` 的連結

`toolkit/component.lock.json` 跟著元件的版本，不用改。

## 里程碑編號有三套

- `M0`～`M15` 和 tag `m0`～`m14`：最早的實作計畫
- [計畫書 v2.0](docs/AnvilL10n-計畫書-v2.0.md) 的 `M<N>`：編號相同，內容不同
- `A`、`T`、`S`、`J` 開頭：更新計畫 v3.x，**目前用這一套**

談進度時先說明是哪一套，並以程式的實際行為為準，不要只看 tag。
