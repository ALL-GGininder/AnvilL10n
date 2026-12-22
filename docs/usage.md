# 使用說明

這份文件說明怎麼把一張 Minecraft Java 版英文地圖漢化成台灣繁體中文。

## 開始之前

- Windows 10 以上、Python 3.14 以上、Git。
- 用官方啟動器安裝並執行過任一支援的 Minecraft 版本；官方譯名和字型從這裡讀取。
- 翻譯使用 Antigravity CLI（`agy`）呼叫 Gemini。**地圖裡的文字會送到 Google**；地圖檔案、圖片與帳號資料不會。
- **公開發佈漢化版之前，要先取得地圖原作者的同意。**

支援 1.17～1.21.11，26.1～26.4.1 是實驗性支援。更舊的地圖，請先用支援的版本開啟一次讓遊戲升級，再匯入升級後的存檔。

建立環境（只要做一次）：

```powershell
py -3.14 scripts\setup_dev.py
```

以下的指令都在專案資料夾執行。先設定簡稱，後面比較好打：

```powershell
function l10n { & .venv\Scripts\python.exe -m anvill10n @args }
```

## 步驟

### 1. 匯入

```powershell
l10n scan "C:\下載\Some Map.zip" --name some_map
```

可以是下載來的 zip，或世界資料夾。原始檔案只讀取，不會修改。資源包如果是另外下載的，加上 `--resource-pack "路徑"`。

### 2. 抽取文字

```powershell
l10n extract workspaces\some_map
```

結果在 `workspaces\some_map\l10n\strings.jsonl`。

### 3. 決定專有名詞

先看程式找到哪些名詞，也可以請模型建議譯名：

```powershell
l10n glossary workspaces\some_map --suggest
```

用 `--set` 修改，滿意之後用 `--lock` 鎖定。鎖定的譯名一定會照用：

```powershell
l10n glossary workspaces\some_map --set "Old Tom" "老湯姆" --lock
```

### 4. 翻譯

建議先試翻 20 筆看看風格：

```powershell
l10n translate workspaces\some_map --limit 20
```

再翻譯全部。額度用完時，等重置後重跑同一個指令，會從中斷的地方接續：

```powershell
l10n translate workspaces\some_map
```

網路或翻譯工具出錯時會直接說明原因，還沒翻的文字維持 `pending`；修正後重跑同一個指令即可。

想修改某一句時，編輯 `strings.jsonl` 裡那一筆的 `translation`，再重新執行第 5 步。物品的名稱要把同名的每一筆都改成一樣，否則不能堆疊，也可能無法交易或開啟寶庫；漏改時第 7 步會指出來。

想把某一句改回英文時，把 `status` 改成 `skip`，再重新執行第 5 步。

### 5. 寫入地圖

分四批，每一批是一個獨立的版本紀錄，可以個別還原：

| 批次 | 內容 |
| :-- | :-- |
| 1 | 語言檔，資料包與資源包的說明 |
| 2 | 資料包裡的對話、標題、進度、物品 |
| 3 | 告示牌、書、箱子、實體、記分板等世界存檔內容 |
| 4 | 命令方塊的文字，以及機關會比對的名稱 |

```powershell
1..4 | ForEach-Object { l10n apply workspaces\some_map --batch $_ }
```

同一個工作區一次只能執行一個指令，例如翻譯還沒結束時不能寫入。寫入途中中斷的話，重新執行同一批就會補完；補完之前不能匯出。

資源包如果依物品的名稱決定外觀（`assets/*/items/*.json`），條件會自動加上譯名。

### 6. 圖片裡的英文（可以略過）

```powershell
l10n visual workspaces\some_map
```

這會列出放不下的譯文、缺字、有英文的圖片與可能的配音。接著處理圖片：

```powershell
l10n media workspaces\some_map prepare
```

辨識錯誤的字可以在 `l10n\media\pictures.json` 的 `source` 校正；漏掉的文字可以把 `box`（左、上、右、下）調大。

```powershell
l10n media workspaces\some_map translate
```

```powershell
l10n media workspaces\some_map render
```

打開 `l10n\media` 裡的 `.preview.png`，左邊是原圖、右邊是候選圖。逐張看過後，用編號確認：

```powershell
l10n media workspaces\some_map approve 1a2b3c4d 5e6f7a8b
```

```powershell
l10n media workspaces\some_map apply
```

不滿意的可以直接用繪圖軟體修改候選圖（尺寸不能變），再確認一次。

### 7. 檢查

```powershell
l10n validate workspaces\some_map
```

加上 `--server` 會用測試伺服器實際載入，和原圖的記錄檔比對；再加上 `--fix` 會把造成錯誤的譯文退回重翻。使用前要先閱讀並同意 [Minecraft EULA](https://aka.ms/MinecraftEULA)，把 `server\eula.txt` 裡的 `eula=false` 改成 `eula=true`。

### 8. 匯出

```powershell
l10n export workspaces\some_map
```

結果在 `workspaces\some_map\out`，形式和匯入時相同。

**最後一定要自己進遊戲走一遍**：語言設成「繁體中文（台灣）」，檢查主線能不能完成、告示牌與書的排版，以及有沒有方塊字。

### 還原

```powershell
l10n rollback workspaces\some_map
```

地圖回到剛匯入時的內容，譯文都還在。加上 `--to` 可以指定工作區 `git log` 裡的任何一個版本。

## 文字的狀態

`validate` 會列出所有沒有寫入譯文的文字與原因：

| 狀態 | 意思 | 怎麼處理 |
| :-- | :-- | :-- |
| `pending` | 還沒翻譯 | 執行 `translate` |
| `translated` | 有譯文，還沒寫入 | 執行 `apply` |
| `patched` | 已寫入地圖 | |
| `skip` | 不需要翻譯：沒有英文、已經是中文，或模型判斷不是給玩家看的 | 不同意時，手動填入 `translation` 並把 `status` 改成 `translated`；重新抽取時會保留 |
| `guard_failed` | 三次都沒通過檢查 | 看 `reason`，手動修改，或用 `translate --retry-failed` |
| `logic_bound` | 機關或資源包會比對這段文字，而且有地方無法一起改 | 保留英文；硬翻會讓機關失效 |
| `manual` | 用途不明、巨集，或譯文組不回去 | 需要時自己修改 |
| `unparsed` | 指令或區塊無法解析 | 可能是原圖本來就有的錯誤，或遊戲接受、但工具看不懂的寫法；看一下裡面有沒有玩家看得到的文字 |

## 已知限制

- 用巨集（`$` 開頭）或程式拼接出來的文字無法自動翻譯，會留下英文並列在報告裡，所以不能保證百分之百漢化。
- 1.21.5 起的 `\x`、`\N{}` 跳脫字元，以及 `bool()`、`uuid()` 寫法，整行會標成 `unparsed`。
- 滑鼠提示裡的物品，物品名稱不會翻譯。
- 自訂字型的文字不會翻譯，因為多半沒有中文字；`visual` 會列出來。
- 動畫貼圖和配音不會自動處理。
- 測試伺服器不會載入資源包，字型、語言檔與圖片只能進遊戲確認。
- 不支援基岩版。它的語言檔是 `texts/zh_TW.lang`，存檔是 LevelDB，格式完全不同。
