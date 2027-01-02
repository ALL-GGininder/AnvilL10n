# 給 Claude 的注意事項

這裡只寫容易做錯、又不容易從程式看出來的事。做法與指令看這幾份：

- [docs/dev/開發.md](docs/dev/開發.md)：整體結構、Python 元件（`src/`、`tests/`、`tools/`）
- [toolkit/README.md](toolkit/README.md)：主程式 AnvilKit（Rust 與 TypeScript）的工具、指令、資料夾分工
- [docs/介面規格.md](docs/介面規格.md)：主程式和元件的約定；要改就兩邊一起改
- [docs/README.md](docs/README.md)：文件目錄；計畫的狀態、驗收紀錄放在哪裡
- [更新計畫 v3.6](docs/plans/AnvilL10n-更新計畫-v3.6.md) 第 0 節：目前的狀態與待辦
- [更新計畫 v4.2](docs/plans/AnvilL10n-更新計畫-v4.2.md)：四個新功能，都在 3.0.0 裡，還缺由人操作的驗收
- [更新計畫 v5.2](docs/plans/AnvilL10n-更新計畫-v5.2.md)：記憶體與檔案佔用最佳化。9 個問題在 3.0.1 修好，最佳化只做完 `P5-T5`；寫程式之前要先通知另一位作者，見第 7 節
- [更新計畫 v6.1](docs/plans/AnvilL10n-更新計畫-v6.1.md)：伺服器管理。除了 `P6-U7` 都做完了，等進遊戲驗收，見 [P6-J1](docs/acceptance/P6/J1.md)
- [更新計畫 v7.1](docs/plans/AnvilL10n-更新計畫-v7.1.md)：伺服器管理的檢查與提醒、NeoForge 與 Forge、模組包。等 4.0.0 正式版發佈之後才動工，先看第 1 節要決定的事
- [更新計畫 v8.0](docs/plans/AnvilL10n-更新計畫-v8.0.md)：把使用說明改寫得清晰易讀，再複製到 GitHub Wiki。還沒動工；改 `docs/usage.md` 或 `docs/guide/` 時先看第 4 節的寫法

說明、註解、畫面訊息和 commit 訊息都用台灣繁體中文，短而直接；識別字用英文。

## 開始與結束工作時，看修改記錄

兩位作者的 Claude 用 [docs/changelog.md](docs/changelog.md) 交接。

- **開始工作前，只讀前 100 行**（`Read` 加 `limit: 100`）。不要整份讀完，也不要讀 `docs/archive/` 裡封存的。「交接中」有給這位使用者的，先把重點告訴使用者；分不出使用者是哪一位時也要說。
- **前 100 行找不到的，才用關鍵字搜尋**，再只讀找到的那一則。指令在 changelog 的開頭。
- **準備推送時，加一則到最上面**，並更新「交接中」。寫法和封存的方式見[命名規則](docs/dev/命名規則.md#修改記錄與交接)。

## 取名字之前，先讀命名規則

要做下面任何一件事，**先打開 [docs/dev/命名規則.md](docs/dev/命名規則.md) 讀對應的一節**，不要照舊檔案或舊 commit 的寫法猜。以前的寫法和現在不同。

| 要做的事 | 讀這一節 |
| :-- | :-- |
| 改版本號、準備發佈 | [版本號](docs/dev/命名規則.md#版本號)；怕和另一位作者撞號時看[兩個人同時要發佈](docs/dev/命名規則.md#兩個人同時要發佈) |
| 修改或新增更新計畫 | [計畫的版本](docs/dev/命名規則.md#計畫的版本) |
| 新增里程碑，或提到 `P4-U1`、`T3` 這類代號 | [里程碑代號](docs/dev/命名規則.md#里程碑代號) |
| 看到沒有 `P` 的代號，例如 `M3`、`S1` | [以前的代號](docs/dev/命名規則.md#以前的代號) |
| 開分支、寫 commit、打 tag | [分支、commit 與 tag](docs/dev/命名規則.md#分支commit-與-tag) |
| 新增或搬動文件 | [文件](docs/dev/命名規則.md#文件) |

最容易寫錯的兩點：

- 里程碑寫成 `P<計畫主版本>-<字母><編號>`。不同計畫會有相同的字母與編號，**離開計畫本文一定要寫 `P`**。
- `P` 是計畫，單獨的 `v` 是主程式的發佈版。

談進度時以程式的實際行為為準，不要只看 tag。

## 這個 repo 是公開的

不能放進 repo、commit 訊息、PR 或 Issue：

- 沒有授權的地圖和**模組**：檔案、名稱、原文、譯文、含有文字的截圖與測試結果。測試文字一律自編，模組用 `tests/build_mods.py`。
- Minecraft 官方的材質、字型、語言檔和 jar。`toolkit` 的 `target/gallery/game/` 含官方材質，只能留在本機。
- 金鑰、姓名、私人信箱、本機的使用者路徑。提交前先確認 git 身分用的是 GitHub 的 noreply 信箱。

## 先問過使用者

- 推送、開 PR、合併、發佈。
- 更換或刪除已經發佈的檔案。已發佈的主程式會從固定的網址下載元件，並核對 SHA-256，換掉或刪掉就裝不起來。**主程式 v1.0.0、v1.2.0、v2.0.0 都從 `v1.0.0` 的發佈頁下載元件，那一頁不能刪。**v2.0.1 從 `component-v1.0.1` 下載，v2.1.0 從 `component-v1.1.0` 下載，v2.1.1 從 `component-v1.1.1` 下載，v2.1.2 從 `component-v1.1.3` 下載，v2.1.3 從 `component-v1.1.4` 下載，v3.0.0 從 `component-v1.2.0` 下載，v3.0.1 從 `component-v1.2.1` 下載，v3.0.2 從 `component-v1.2.2` 下載。元件 1.1.2 沒有主程式使用。
- Minecraft EULA 只能由使用者自己閱讀並同意。不要代為建立或修改 `eula.txt`，沒有同意就不要啟動伺服器。使用者在 AnvilKit 的畫面上自己按「我已閱讀並同意」，由程式寫入，不算代為同意；AI 助理不能代按，自動測試只能對假伺服器按。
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
| `toolkit/crates/server/` | `cargo test --locked -p anvilkit-server`；改到送給伺服器的指令或啟動方式時，再用真的伺服器跑 [`accept -- server`](toolkit/README.md#伺服器管理的驗收)：假伺服器測不出真的伺服器的規矩 |
| `toolkit/ui/` | `npm test`；改到外觀再加 `npm run test:pixels` |
| 任何 `.md` | `.venv/Scripts/python.exe -m pytest -q -n0 tests/test_docs.py`，檢查全部的連結 |
| `docs/changelog.md` | `.venv/Scripts/python.exe -m pytest -q -n0 tests/test_changelog.py` |
| `component.lock.json` | `npm run check:lock` 和 `cargo test --locked -p anvilkit-component` |
| `.github/`、`tools/release_check.py` | `.venv/Scripts/python.exe -m pytest -q -n0 tests/test_release_check.py`，並在 PR 看 CI 的結果 |

合併到 `main` 之前，PR 的「CI 通過」要是綠色。CI 沒有測的項目在 [docs/dev/開發.md](docs/dev/開發.md#合併之前)。

- 新增套件前，先確認授權和 `AGPL-3.0-only` 相容（[docs/dev/開發.md](docs/dev/開發.md#第三方元件)）。
- **不要直接跑 `cargo fmt --all`**：`main` 上有一批還沒排版的程式，會混進無關的修改。只檢查自己改的檔案：`rustfmt --edition 2024 --check --config-path . <檔案>`。
- Python 元件的資料夾有固定的先後順序，只能用前面的（[docs/dev/開發.md](docs/dev/開發.md#資料夾)）。`tests/test_structure.py` 會檢查，不要為了通過而增加例外。
- `monkeypatch` 要改**讀取那個名稱的模組**。改錯地方不會有錯誤，測試卻什麼都沒有驗證到。
- 只整理 Python 元件的程式時，用 `tools/bench.py` 的 `fingerprint` 和 `compare` 確認輸出完全相同。
- `toolkit/ui/src/api.ts` 的型別要和 Rust 一致，跟著一起改。
- 不要為了通過測試而放寬斷言或跳過。沒有驗證的項目要照實寫進說明文件，例如「推定」「還沒有進遊戲驗收」。

## 元件與主程式

- **元件的內容只要改變，就要升元件的版本**（`src/anvill10n/__init__.py`）。主程式只用版本判斷裝過沒有，不重算雜湊；版本不變時，已經裝過的人不會更新。
- 元件重新打包後，更新 `toolkit/component.lock.json` 的 `sha256` 與 `size`，主程式也要重新建置。
- **元件單獨發佈**，tag 是 `component-v<元件版本>`；`v<版本>` 是主程式的。元件有改變時先發佈元件，再發佈主程式。
- **發佈只走 Actions 的「發佈 1：做草稿」和「發佈 2：公開」**，步驟在 [docs/dev/開發.md](docs/dev/開發.md#發佈的步驟)。不要用 `gh release create`，也不要在草稿的頁面按「Publish release」：會跳過核對，元件也會變成「Latest」。
- `anvilkit.exe` 和 `WebView2Loader.dll` 一定要放在一起。
- 要散布的檔案只用 `npm run release` 產生，不要直接複製 `target/release/`。

## 改主程式的版本號

這些要一起改：

- `toolkit/package.json`、`toolkit/package-lock.json`（兩處）
- `toolkit/Cargo.toml`、`toolkit/Cargo.lock`
- `toolkit/讀我.txt` 的第一行與網址
- `README.md`、`docs/usage.md`、`docs/guide/` 的發佈頁連結與檔名：**真的要發佈時才改**，否則使用者會連到不存在的頁面
- 新增 `docs/acceptance/v<版本>.md`，並更新 `docs/dev/開發.md` 的連結

測試版（`4.0.0-rc.1`）只改前三項，`讀我.txt` 要寫這是測試版，見 [docs/dev/開發.md](docs/dev/開發.md#發佈的步驟)。

`toolkit/component.lock.json` 跟著元件的版本，不用改。

## 整理文件時

`docs/usage.md`、`docs/acceptance/v<版本>.md`、`docs/介面規格.md`、`docs/spikes.md` **不能搬動或改名**：發佈頁、`讀我.txt` 或元件的原始碼連到它們。

根目錄的 `README.md` 是介紹頁，只放圖和簡短的文字；細節寫在 `docs/guide/`（給使用者）和 `docs/dev/`（給開發者）。截圖只用正式發佈的版本拍，內容全部自編，不能有官方材質。
