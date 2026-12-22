# AnvilL10n

把 Minecraft Java 版英文地圖漢化成台灣繁體中文的工具。

語言模型只負責翻譯文字；解析、定位、回填與驗證都由程式處理，避免翻譯弄壞地圖。

**目前狀態**：開發初期，語言檔、資料包、世界存檔與命令方塊的文字都可走完整個流程。已用真正的伺服器驗證（1.19.3、1.21.4、1.21.8），並以兩張不同類型的真實地圖試跑過；但還沒有實際呼叫模型翻譯，也還沒有進遊戲走完主線。技術試驗的結論見 [docs/spikes.md](docs/spikes.md)，完整步驟見 [使用說明](docs/usage.md)。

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

整理專有名詞。先填譯名，確認後再鎖定；鎖定的譯名一定會照用：

```powershell
.venv\Scripts\python.exe -m anvill10n glossary workspaces\my_map --set "Old Tom" "老湯姆" --lock
```

翻譯。透過 Antigravity CLI 呼叫 Gemini，設定在 `anvill10n.toml`；**地圖的文字會送到 Google**。額度用完時重跑同一個指令會接續。加上 `--engine fake` 可以不連網測試流程：

```powershell
.venv\Scripts\python.exe -m anvill10n translate workspaces\my_map
```

寫入地圖，一次一批（1：語言檔與說明，2：資料包的文字，3：告示牌、書、容器等世界存檔內容，4：命令方塊的文字與機關使用的名稱）：

機關會拿來比對的名稱（例如「手上拿著 Old Key 才開門」），顯示與比對會在第 4 批一起改；只要有一處改不動，整組就保留英文。

```powershell
.venv\Scripts\python.exe -m anvill10n apply workspaces\my_map --batch 1
```

檢查漢化後的地圖：

```powershell
.venv\Scripts\python.exe -m anvill10n validate workspaces\my_map
```

列出需要人工看過的地方：可能放不下的譯文、字型缺字、圖片裡的英文，以及可能的配音。圖片用 Windows 內建的 OCR 檢查，不會離開你的電腦：

```powershell
.venv\Scripts\python.exe -m anvill10n visual workspaces\my_map
```

把圖片裡的英文重畫成中文。`render` 會產生原圖與候選圖的對照，**你逐張看過並確認編號之後才會寫入**：

```powershell
.venv\Scripts\python.exe -m anvill10n media workspaces\my_map prepare
```

```powershell
.venv\Scripts\python.exe -m anvill10n media workspaces\my_map translate
```

```powershell
.venv\Scripts\python.exe -m anvill10n media workspaces\my_map render
```

也可以用測試伺服器實際載入，比對漢化前後的記錄檔。第一次使用前，請先閱讀 [Minecraft EULA](https://aka.ms/MinecraftEULA)，同意的話建立 `server\eula.txt` 並寫入 `eula=true`：

```powershell
.venv\Scripts\python.exe -m anvill10n validate workspaces\my_map --server
```

把工作區匯出成原本的形式，結果在 `workspaces\my_map\out`：

```powershell
.venv\Scripts\python.exe -m anvill10n export workspaces\my_map
```

還原成剛匯入時的內容：

```powershell
.venv\Scripts\python.exe -m anvill10n rollback workspaces\my_map
```

支援 1.17～1.21.11；26.1～26.4.1 是實驗性支援。其他版本會拒絕匯入。

### 讓 AI 助理翻譯（MCP）

`serve` 指令會啟動 MCP 伺服器，分成兩種模式：

- `--mode agent` 給 AI 助理：`component_info`、`progress`、`next_batch`、`submit_translations`、`lookup_names`。助理只能取批、提交譯文和查詢，不能寫入地圖、匯出、還原或換地圖，也不能覆蓋你改過的譯文。
- `--mode ui` 給工具包的介面，另外有匯入、修改、確認名稱、寫入、檢查與匯出。

程式會記住哪些還沒翻好，中斷後重新連線就能接續。流程見[使用說明](docs/usage.md)的「讓 AI 助理翻譯」。設定範例，`--workspace` 是工作區的名稱：

```json
{
  "mcpServers": {
    "anvill10n": {
      "command": "C:\\path\\to\\AnvilL10n\\.venv\\Scripts\\python.exe",
      "args": ["-m", "anvill10n", "serve", "--mode", "agent", "--workspaces", "C:\\path\\to\\AnvilL10n\\workspaces", "--workspace", "my_map"]
    }
  }
}
```

**地圖的文字會送到助理使用的模型服務。** 工具、欄位與回傳內容見[介面規格](docs/介面規格.md)。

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

測試會分給所有核心平行執行；要逐一執行時加上 `-n0`。已知還沒修好的列在 `tests/expected_failures.py`，會顯示為 `xfailed`。`tools/accept.py` 是需要真實地圖或 AI 助理的驗收，用法寫在檔案開頭。

重建測試用的工作區：

```powershell
.venv\Scripts\python.exe tests\make_demo.py
```

需要完整伺服器（`server`）或呼叫 Gemini（`live`）的測試預設不執行。同意 EULA 之後，可以這樣執行伺服器測試，大約需要 8 分鐘：

```powershell
.venv\Scripts\python.exe -m pytest -q -m server -rs
```

## 聲明

本專案與 Mojang、Microsoft 無關，也不包含任何 Minecraft 遊戲檔案。發佈漢化後的地圖前，請先取得原作者同意。
