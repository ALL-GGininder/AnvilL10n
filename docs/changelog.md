# 修改記錄與交接

給兩位作者的 Claude 看的。**只讀前 100 行**：「交接中」和最近 3 則都在裡面。要查更早的，先搜尋關鍵字，再只讀那一則：

```bash
grep -rn "關鍵字" docs --include="changelog*.md"
```

怎麼寫、什麼時候封存，見[命名規則](命名規則.md#修改記錄與交接)。

## 交接中

### 給 elvischen0226-sudo：檔案換了位置

2.1.0 依功能重新分了資料夾，`docs/` 也整理過。功能、MCP 工具和工作區格式都沒有改變。

| 原本 | 現在 |
| :-- | :-- |
| `src/anvill10n/workspace.py`、`records.py` | `workspace/`；檔案讀寫在 `common/files.py`，錯誤在 `common/errors.py` |
| `src/anvill10n/progress.py`、`table.py`、`glossary.py` 等 | `translate/`；`Progress` 拆成 `reading.py`、`writing.py`、`progress.py`，名稱與狀態的部分在 `names.py`、`state.py`；`translate.py` 改名 `session.py` |
| `src/anvill10n/build.py`、`validate.py` | `build/rebuild.py`、`build/checking.py` |
| `src/anvill10n/server.py`、`serve.py` | `server/process.py`；`serve/` 的 `service.py`、`agent_tools.py`、`ui_tools.py`、`stdio.py` |
| `toolkit/crates/core/src/*.rs` | `item/`、`entity/`、`syntax/`；其他 crate 用的名稱不變 |
| `toolkit/ui/src/`、`tools/`、`tools/items/` | `app/`、`tools/shared/`、`tools/items/` 的 `item`、`entities`、`shared` |
| `docs/` 的更新計畫、`T4-…md`、`acceptance/<里程碑>.md` | `docs/plans/`、`docs/archive/`、`docs/acceptance/P3/` |

手上有還沒推送的修改時：

1. 先 commit 並另開一個備份分支，再 `git rebase origin/main`。只搬位置的檔案，Git 會自動跟過去。
2. 改到 `workspace.py`、`progress.py`、`serve.py`、`extract/__init__.py` 的，要自己搬到拆開後的檔案。
3. **沒有衝突也要跑測試**：`monkeypatch` 指到舊的模組時，Git 不會提醒。

完成條件：手上的分支都接好了。

### 給 elvischen0226-sudo：2.1.2 留給你

內容由你決定。DreamOver9183 這邊的版本已經改成 2.1.3，等 2.1.2 進到 `main` 才推送，而且先不打包。

完成條件：2.1.2 已經推送到 `main`，或告訴 DreamOver9183 不用等。

## 修改記錄

### 2026-12-24｜DreamOver9183｜整理 docs，加上命名規則與修改記錄

- `docs/` 分成 `plans/`、`acceptance/`、`archive/`，新增[文件目錄](README.md)和[命名規則](命名規則.md)。里程碑代號改成 `P4-U1` 這種寫法。
- 交接從 `CLAUDE.md` 移到這裡。
- 更新計畫 v4.0 加上 P4-U4 自動更新。四個新功能都還沒開工；U4 要不要簽章、私鑰由誰保管，等兩位作者決定。

### 2026-12-24｜DreamOver9183｜主程式 2.1.3（還沒打包）

- 內容是修正兩個 bug，元件改用 1.1.2。
- `README.md` 和使用說明的下載連結仍是已經發佈的版本，打包發佈時才改。
- `items` 偶爾 3 項失敗的原因查到了，是測試的先後順序，已經修正，見[測試紀錄](acceptance/v2.1.3.md)。
- 沒做完：打包、從正式網址安裝，都等使用者決定。

### 2026-12-24｜DreamOver9183｜修正多色名稱存不進去、下拉選單外框太短（元件 1.1.2）

- 多種顏色的名稱打純文字時，元件會自動分配樣式。工作區多一個 `l10n/styles.json`，舊元件會忽略它。
- `edit_text`、`list_names` 等的回答多了欄位，協定仍是 1，見[介面規格](介面規格.md)。
- `component-v1.1.2` 已經發佈，不能更換檔案。

### 2026-12-24｜DreamOver9183｜改用 AGPL v3 授權（主程式 2.1.1、元件 1.1.1）

- `d1d904b` 加上授權，功能不變。兩個都已經發佈，不用再打包。新增套件前先確認授權相容，見[開發](開發.md#第三方元件)。

### 2026-12-24｜DreamOver9183｜依功能重新分資料夾（主程式 2.1.0、元件 1.1.0）

- 功能、MCP 工具和工作區格式都沒有改變，大地圖的匯入與查詢變快。兩個都已經發佈，不用再打包。
- 現在的資料夾分工見[開發](開發.md#資料夾)和 [toolkit/README.md](../toolkit/README.md)。
- 新增 `tools/bench.py`，整理程式時用它確認輸出完全相同。
