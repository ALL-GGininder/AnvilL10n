# AnvilL10n

把 Minecraft Java 版英文地圖漢化成台灣繁體中文的工具。

語言模型只負責翻譯文字；解析、定位、回填與驗證都由程式處理，避免翻譯弄壞地圖。

**目前狀態**：開發初期，可以匯入、匯出地圖並抽取文字，還不能翻譯。技術試驗的結論見 [docs/spikes.md](docs/spikes.md)。

## 使用方式

匯入地圖（世界資料夾，或下載來的 zip）。只會複製，不會修改原始地圖：

```powershell
.venv\Scripts\python.exe -m anvill10n scan "地圖.zip" --name my_map
```

資源包不在存檔裡時，用 `--resource-pack` 另外指定。

抽取要翻譯的文字，結果在 `workspaces\my_map\l10n\strings.jsonl`：

```powershell
.venv\Scripts\python.exe -m anvill10n extract workspaces\my_map
```

把工作區匯出成原本的形式，結果在 `workspaces\my_map\out`：

```powershell
.venv\Scripts\python.exe -m anvill10n export workspaces\my_map
```

還原成剛匯入時的內容：

```powershell
.venv\Scripts\python.exe -m anvill10n rollback workspaces\my_map
```

支援 1.19.3～1.21.11；26.1～26.4.1 是實驗性支援。其他版本會拒絕匯入。

## 開發環境

需要 Python 3.14 以上與 Git。部分測試會用到本機已安裝的 Minecraft（1.19.3、1.21.4、1.21.8），沒有安裝時會自動略過。

建立環境：

```powershell
py -3.14 scripts\setup_dev.py
```

執行測試：

```powershell
.venv\Scripts\python.exe -m pytest -q
```

重建測試用的工作區：

```powershell
.venv\Scripts\python.exe tests\make_demo.py
```

需要完整伺服器（`server`）或呼叫 Gemini（`live`）的測試預設不執行。

## 聲明

本專案與 Mojang、Microsoft 無關，也不包含任何 Minecraft 遊戲檔案。發佈漢化後的地圖前，請先取得原作者同意。
