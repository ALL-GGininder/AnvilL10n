# AnvilL10n

把 Minecraft Java 版英文地圖漢化成台灣繁體中文的工具。

語言模型只負責翻譯文字；解析、定位、回填與驗證都由程式處理，避免翻譯弄壞地圖。

**目前狀態**：開發初期，語言檔、資料包、世界存檔與命令方塊的文字都可走完整個流程。已用真正的伺服器驗證（1.17.1、1.19.3、1.21.4、1.21.8），並以兩張不同類型的真實地圖試跑過；但還沒有實際呼叫模型翻譯，也還沒有進遊戲走完主線。技術試驗的結論見 [docs/spikes.md](docs/spikes.md)，完整步驟見 [使用說明](docs/usage.md)。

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

翻譯有三種方式，可以混用，都經過同一套檢查：

- **AI 助理**：見下面的「讓 AI 助理翻譯（MCP）」。
- **Excel 表格**：匯出後改「譯文」那一欄，存檔再匯入。匯入預設只預覽，加上 `--apply` 才套用，視同你確認過的譯文。名稱還沒全部確認時只匯出名稱，確認之後再匯出一次：

  ```powershell
  .venv\Scripts\python.exe -m anvill10n export-table workspaces\my_map my_map.xlsx
  ```

  ```powershell
  .venv\Scripts\python.exe -m anvill10n import-table workspaces\my_map my_map.xlsx --apply
  ```

- **Gemini（選配）**：`translate workspaces\my_map --engine gemini`，透過 Antigravity CLI 呼叫，要自備批次翻譯工具，並在 `anvill10n.toml` 的 `[gemini]` 設定；**地圖的文字會送到 Google**。不設定也不影響其他功能。`--engine fake` 可以不連網測試流程。

產生漢化後的地圖。每次都從匯入時的原圖重新組出來，換上之前自動檢查一次；檢查發現新問題、失敗或中斷時，上一次的成品不變：

```powershell
.venv\Scripts\python.exe -m anvill10n build workspaces\my_map
```

預設四批全選，也可以用 `--batches 1 2` 只選其中幾批（1：語言檔與說明，2：資料包的文字，3：告示牌、書、容器等世界存檔內容，4：命令方塊的文字與機關使用的名稱）。

同一個名稱在所有地方的譯名都相同。只要有一處改不動，整組就保留英文，並列在結果裡；機關會拿來比對的名稱（例如「手上拿著 Old Key 才開門」）也一樣。

再檢查一次目前的成品：

```powershell
.venv\Scripts\python.exe -m anvill10n validate workspaces\my_map
```

列出需要人工看過的地方：可能放不下的譯文、字型缺字、圖片裡的英文，以及可能的配音。圖片用 Windows 內建的 OCR 檢查，不會離開你的電腦：

```powershell
.venv\Scripts\python.exe -m anvill10n visual workspaces\my_map
```

把圖片裡的英文重畫成中文。`render` 會產生原圖與候選圖的對照，**你逐張看過並用 `approve` 確認編號之後，下次 `build` 才會寫入**：

```powershell
.venv\Scripts\python.exe -m anvill10n media workspaces\my_map prepare
```

```powershell
.venv\Scripts\python.exe -m anvill10n media workspaces\my_map translate --engine gemini
```

```powershell
.venv\Scripts\python.exe -m anvill10n media workspaces\my_map render
```

也可以用測試伺服器實際載入，比對漢化前後的記錄檔。第一次使用前，請先閱讀 [Minecraft EULA](https://aka.ms/MinecraftEULA)，同意的話建立 `server\eula.txt` 並寫入 `eula=true`：

```powershell
.venv\Scripts\python.exe -m anvill10n validate workspaces\my_map --server
```

把成品匯出成原本的形式，結果在 `workspaces\my_map\out`：

```powershell
.venv\Scripts\python.exe -m anvill10n export workspaces\my_map
```

每次 `build` 都會存一份快照（譯文、名稱、圖片與選擇的批次），保留最近 20 份。先列出，再用編號還原；還原前會自動保存目前的狀態，所以可以再換回來：

```powershell
.venv\Scripts\python.exe -m anvill10n snapshots workspaces\my_map
```

```powershell
.venv\Scripts\python.exe -m anvill10n restore workspaces\my_map 0001
```

支援 1.17～1.21.11；26.1～26.4.1 是實驗性支援。其他版本會拒絕匯入。

### 讓 AI 助理翻譯（MCP）

`serve` 指令會啟動 MCP 伺服器，分成兩種模式：

- `--mode agent` 給 AI 助理：`component_info`、`progress`、`next_batch`、`submit_translations`、`lookup_names`。助理只能取批、提交譯文和查詢，不能產生地圖、匯出、還原或換地圖，也不能覆蓋你改過的譯文。
- `--mode ui` 給工具包的介面，另外有匯入、修改、確認名稱、產生地圖、檢查、匯出、快照與還原。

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

需要 Python 3.14 以上；元件執行時不使用 Git。部分測試會用到本機已安裝的 Minecraft（1.17.1、1.19.3、1.21.4、1.21.8），沒有安裝時會自動略過。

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

需要完整伺服器（`server`）的測試預設不執行；其餘測試都不需要網路或個人腳本。同意 EULA 之後，可以這樣執行伺服器測試，大約需要 10～15 分鐘：

```powershell
.venv\Scripts\python.exe -m pytest -q -m server -rs
```

## 打包成元件

工具包使用的是打包好的元件，不需要安裝 Python 或 Git。一個指令就能重做，結果在 `dist/`（不進版控）：

```powershell
.venv\Scripts\python.exe tools\package.py
```

| 產物 | 內容 |
| :-- | :-- |
| `dist/anvill10n-component/` | 元件資料夾；`component.json` 列出每個檔案的 SHA-256，`licenses/` 是第三方授權 |
| `dist/anvill10n-component-<版本>.zip` | 同樣的內容，發佈用 |
| `dist/component.lock.json` | zip 的大小與 SHA-256，格式和 `toolkit/component.lock.json` 相同；網址要在發佈後填入 |

- 用 PyInstaller 的資料夾模式。原始碼與套件相同時，每次做出來的檔案都相同。
- 不包含選配的 Gemini、測試工具與 numpy。程式不使用 Git。
- 做完會檢查：檔案只來自本專案、`.venv` 與 Python，每個套件都有授權文字，沒有本機的路徑或使用者名稱。有一項不對就失敗。
- **公開散佈前要加上 `--release`**。有些套件把別人的程式庫編進 `.pyd`，它們的授權文字放在 `tools/licenses/static/<名稱>.txt`；沒有 `--release` 時只列出還缺的，加上後有缺就失敗，不產生 zip。
- 換元件版本時，只改 `src/anvill10n/__init__.py`；`component.json`、`component_info` 與 `pyproject.toml` 都從那裡讀。

執行檔沒有簽章，**有些防毒軟體會擋下剛做好的程式**（例如從 PowerShell 啟動時出現「存取被拒」），這時可以改從命令提示字元啟動。

元件的指令和原始碼執行相同，例如 `dist\anvill10n-component\anvill10n-component.exe scan 地圖.zip`。驗收方法見 [A4 驗收](docs/acceptance/A4.md)。

## 圖形介面

[toolkit/](toolkit/README.md) 是 Windows 的圖形介面 AnvilKit，包含地圖翻譯和物品產生器。地圖、譯文、設定和元件預設都放在 `%LOCALAPPDATA%\AnvilKit`。移除時先匯出還要的地圖，再刪除程式的資料夾和這個資料夾；步驟見 [toolkit/README.md](toolkit/README.md#執行)。

## 第三方元件

直接使用的套件列在 `pyproject.toml`，完整的鎖定版本在 `requirements.lock`（numpy 只有測試使用）。打包好的元件裡，`licenses/README.txt` 列出所有第三方程式與授權。表格與簡體字規則用到：

| 名稱 | 版本 | 授權 | 用途 |
| :-- | :-- | :-- | :-- |
| [openpyxl](https://openpyxl.readthedocs.io/) | 3.1.5 | MIT | 讀寫 `.xlsx` |
| et_xmlfile | 2.0.0 | MIT | openpyxl 的相依套件 |
| [OpenCC](https://github.com/BYVoid/OpenCC) 的字典 | 取自 opencc-python-reimplemented 0.1.7 | Apache 2.0 | 簡體字對照表 `hans_data.py`，用 `tools/make_hans.py` 產生；授權全文與聲明在 `src/anvill10n/licenses/` |

## 聲明

本專案與 Mojang、Microsoft 無關，也不包含任何 Minecraft 遊戲檔案。發佈漢化後的地圖前，請先取得原作者同意。
