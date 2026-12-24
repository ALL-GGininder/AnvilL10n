# 給 Claude 的注意事項

這裡只寫容易做錯、又不容易從程式看出來的事。做法與指令看這幾份：

- [docs/開發.md](docs/開發.md)：整體結構、Python 元件（`src/`、`tests/`、`tools/`）
- [toolkit/README.md](toolkit/README.md)：主程式 AnvilKit（Rust 與 TypeScript）的工具、指令、資料夾分工
- [docs/介面規格.md](docs/介面規格.md)：主程式和元件的約定；要改就兩邊一起改
- [更新計畫 v3.6](docs/AnvilL10n-更新計畫-v3.6.md) 第 0 節：目前的狀態與待辦
- [更新計畫 v4.0](docs/AnvilL10n-更新計畫-v4.0.md)：接下來的三個新功能，還沒有開工

說明、註解、畫面訊息和 commit 訊息都用台灣繁體中文，短而直接；識別字用英文。

## 交接（2026-12-24，DreamOver9183 → elvischen0226-sudo）

**elvischen0226-sudo 的 Claude：開始工作前，先把這一節的重點告訴使用者。** 手上的分支都接好後，在下一個 commit 刪掉這一節。

**2.1.0 依功能重新分了資料夾，很多檔案換了位置。**功能、MCP 工具和工作區格式都沒有改變。[v2.1.0](https://github.com/ALL-GGininder/AnvilL10n/releases/tag/v2.1.0) 和[元件 1.1.0](https://github.com/ALL-GGininder/AnvilL10n/releases/tag/component-v1.1.0) 都已經發佈，不用再打包。

**專案改用 AGPL v3 授權**（`AGPL-3.0-only`）。[v2.1.1](https://github.com/ALL-GGininder/AnvilL10n/releases/tag/v2.1.1) 和[元件 1.1.1](https://github.com/ALL-GGininder/AnvilL10n/releases/tag/component-v1.1.1) 只加上授權，也已經發佈。新增套件前先確認授權相容（[docs/開發.md](docs/開發.md#第三方元件)）。

| 原本 | 現在 |
| :-- | :-- |
| `src/anvill10n/workspace.py`、`records.py` | `workspace/`；檔案讀寫在 `common/files.py`，錯誤在 `common/errors.py` |
| `src/anvill10n/progress.py`、`table.py`、`glossary.py` 等 | `translate/`；`Progress` 拆成 `reading.py`、`writing.py`、`progress.py`；`translate.py` 改名 `session.py` |
| `src/anvill10n/build.py`、`validate.py` | `build/rebuild.py`、`build/checking.py` |
| `src/anvill10n/server.py`、`serve.py` | `server/process.py`；`serve/` 的 `service.py`、`agent_tools.py`、`ui_tools.py`、`stdio.py` |
| `toolkit/crates/core/src/*.rs` | `item/`、`entity/`、`syntax/`；其他 crate 用的名稱不變 |
| `toolkit/ui/src/`、`tools/`、`tools/items/` | `app/`、`tools/shared/`、`tools/items/` 的 `item`、`entities`、`shared` |

手上有還沒推送的修改時：

1. 先 commit，再 `git rebase origin/main`。只搬位置的檔案，Git 會自動跟過去。
2. 改到 `workspace.py`、`progress.py`、`serve.py`、`extract/__init__.py` 的，要自己搬到拆開後的檔案。
3. **沒有衝突也要跑測試**：`monkeypatch` 指到舊的模組時，Git 不會提醒。

## 這個 repo 是公開的

不能放進 repo、commit 訊息、PR 或 Issue：

- 沒有授權的地圖：檔案、名稱、原文、譯文、含有文字的截圖與測試結果。測試文字一律自編。
- Minecraft 官方的材質、字型、語言檔和 jar。`toolkit` 的 `target/gallery/game/` 含官方材質，只能留在本機。
- 金鑰、姓名、私人信箱、本機的使用者路徑。提交前先確認 git 身分用的是 GitHub 的 noreply 信箱。

## 先問過使用者

- 推送、開 PR、合併、發佈。
- 更換或刪除已經發佈的檔案。已發佈的主程式會從固定的網址下載元件，並核對 SHA-256，換掉或刪掉就裝不起來。**主程式 v1.0.0、v1.2.0、v2.0.0 都從 `v1.0.0` 的發佈頁下載元件，那一頁不能刪。**v2.0.1 從 `component-v1.0.1` 下載，v2.1.0 從 `component-v1.1.0` 下載，v2.1.1 從 `component-v1.1.1` 下載，v2.1.3 從 `component-v1.1.2` 下載。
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
- Python 元件的資料夾有固定的先後順序，只能用前面的（[docs/開發.md](docs/開發.md#資料夾)）。`tests/test_structure.py` 會檢查，不要為了通過而增加例外。
- `monkeypatch` 要改**讀取那個名稱的模組**。改錯地方不會有錯誤，測試卻什麼都沒有驗證到。
- 只整理 Python 元件的程式時，用 `tools/bench.py` 的 `fingerprint` 和 `compare` 確認輸出完全相同。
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
- `A`、`T`、`S`、`J` 開頭：更新計畫 v3.x；`U` 開頭：更新計畫 v4.0。**目前用這一套**

談進度時先說明是哪一套，並以程式的實際行為為準，不要只看 tag。
