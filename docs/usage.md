# 使用說明

這份文件說明怎麼把一張 Minecraft Java 版英文地圖漢化成台灣繁體中文。

## 開始之前

- Windows 10 以上、Python 3.14 以上。
- 磁碟空間至少要有地圖大小的兩倍。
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

工作區裡的 `original` 是原圖的複本，設成唯讀，之後每次產生地圖都從這裡開始。**不要修改它**；內容和匯入時不同，程式就會停下來，請你重新匯入。

### 3. 決定名稱

名稱獨立記在名稱表：同一個名稱只有一個譯名，只審一次，所有地方照用。先看程式找到哪些名稱，也可以請模型建議譯名：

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

想修改某一句時，編輯 `strings.jsonl` 裡那一筆的 `translation`，再重新執行第 5 步。名稱不要在這裡改，用第 3 步的 `glossary --set … --lock`，才會套用到每一處；在這裡改成幾種不同的譯名時，整組會保留英文。

同名但意思不同的地方，可以把那一筆的 `separate` 改成 `true`，之後它有自己的譯名，不跟著名稱表。機關會比對的那幾處不能這樣做。

想把某一句改回英文時，把 `status` 改成 `skip`，再重新執行第 5 步。

#### 讓 AI 助理翻譯

不想用 Gemini 時，可以讓 Claude Code 等支援 MCP 的助理翻譯，取代第 3、4 步的模型。**地圖的文字會送到助理使用的模型服務。** 設定範例在 [README](../README.md)，之後請助理「翻譯目前的地圖」。

1. 助理先翻名稱，翻完會停下來請你確認。助理認為不用翻的名稱會列成「保留原文」，也要由你確認。
2. 用 `glossary` 看譯名，用 `--set` 修改，滿意之後鎖定。全部確認之後，助理才會拿到其他文字，而且一定要照用這些譯名：

   ```powershell
   l10n glossary workspaces\some_map --lock
   ```

3. 請助理繼續。中途斷線或換一個對話都可以接續。

同一句譯文退回 3 次，或發出 5 次都沒有收到合格的譯文，就會標成 `guard_failed` 留給你處理；約 20,000 字元以上的標成 `manual`。

確認之後又改了名稱時，助理翻的句子如果用到舊譯名，會退回 `pending` 重翻。你自己改過或確認過的句子不會被退回，`reason` 會變成 `name_changed`，`validate` 也會提醒。手動編輯 `strings.jsonl` 時，請把那一筆的 `by` 設成 `"person"`，程式才知道是你改的。

### 5. 產生漢化後的地圖

```powershell
l10n build workspaces\some_map
```

每次都從原圖重新組出整張地圖，同樣的譯文一定得到相同的結果，不必擔心做過幾次。內容分四批，預設全選；想先看一部分時，加上 `--batches 1 2`。沒選到的維持英文：

| 批次 | 內容 |
| :-- | :-- |
| 1 | 語言檔，資料包與資源包的說明 |
| 2 | 資料包裡的對話、標題、進度、物品 |
| 3 | 告示牌、書、箱子、實體、記分板等世界存檔內容 |
| 4 | 命令方塊的文字，以及機關會比對的名稱 |

結果會列出「保留英文」的名稱與原因：有一處還沒有譯文、各處的譯名不同、機關會比對但有地方無法一起改，或有一處放不下（例如命令方塊超過長度上限）時，整組都保留英文，才不會有的地方改了、有的沒改。放不下的換一個較短的譯名再試。

換上之前會自動檢查一次。發現新問題時**不會換掉上一次的成品**，問題會列出來；修改相關的譯文，或把它們改成 `skip`，再執行一次。不影響使用的只會提醒，例如兩個機關名稱翻成同一個譯名，或只選部分批次時各處的名稱不一致。

產生地圖時只在開頭複製譯文的那一下鎖住，之後可以繼續翻譯；新翻的要再 `build` 一次才會寫入。失敗或中斷時，上一次的成品不變，再執行一次就好。成品正被別的程式開著時，新的會先保留，關閉那個程式後再執行一次就會換上。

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

確認過的圖片，之後每次 `build` 都會寫入。不滿意的可以直接用繪圖軟體修改候選圖（尺寸不能變），再確認一次。

### 7. 檢查

```powershell
l10n validate workspaces\some_map
```

加上 `--server` 會用測試伺服器實際載入，和原圖的記錄檔比對；再加上 `--fix` 會把造成錯誤的譯文退回重翻。使用前要先閱讀並同意 [Minecraft EULA](https://aka.ms/MinecraftEULA)，把 `server\eula.txt` 裡的 `eula=false` 改成 `eula=true`。

### 8. 匯出

```powershell
l10n export workspaces\some_map
```

結果在 `workspaces\some_map\out`，形式和匯入時相同。匯出前會核對原圖與成品，被其他程式改過或刪掉時不會匯出，請先重新執行 `build`。

**最後一定要自己進遊戲走一遍**：語言設成「繁體中文（台灣）」，檢查主線能不能完成、告示牌與書的排版，以及有沒有方塊字。

### 還原

每次 `build` 都會存一份快照：譯文、名稱、圖片，以及選了哪幾批。保留最近 20 份，和上一份相同時不重複存。

```powershell
l10n snapshots workspaces\some_map
```

```powershell
l10n restore workspaces\some_map 0001
```

還原會把譯文、名稱、圖片與批次整個換回當時的內容，再重新產生地圖，結果和當時的成品逐檔相同。換之前會先把目前的狀態存成一份快照，所以再還原一次就能換回來。AI 助理在還原之前拿到的批次會整批作廢，重新取批即可。

還原到一半中斷、磁碟滿，或成品正被遊戲使用時，處理好原因後執行 `build`，不要加 `--batches`，就會用快照當時的批次把它做完。損壞的快照不會列出來，下次 `build` 時刪除。

想要原圖時，直接用匯入前的檔案；程式從不修改它。

舊版程式建立的工作區不能直接使用，請重新匯入地圖。

## 文字的狀態

`validate` 會列出所有沒有寫入譯文的文字與原因；已經寫進成品的另外算在 `written`：

| 狀態 | 意思 | 怎麼處理 |
| :-- | :-- | :-- |
| `pending` | 還沒翻譯 | 執行 `translate` |
| `translated` | 有譯文 | 還沒寫入成品時，執行 `build` |
| `skip` | 不需要翻譯：沒有英文、已經是中文，或模型判斷不是給玩家看的 | 不同意時，手動填入 `translation` 並把 `status` 改成 `translated`；重新抽取時會保留 |
| `guard_failed` | 三次都沒通過檢查，或發出五次都沒有收到合格的譯文 | 看 `reason`，手動修改，或用 `translate --retry-failed` |
| `logic_bound` | 機關或資源包會比對這段文字，而且有地方無法一起改 | 保留英文；硬翻會讓機關失效 |
| `manual` | 用途不明、巨集、太長、譯文組不回去，或含有玩家名稱（`player_name`） | 需要時自己修改 |
| `unparsed` | 指令或區塊無法解析 | 可能是原圖本來就有的錯誤，或遊戲接受、但工具看不懂的寫法；看一下裡面有沒有玩家看得到的文字 |

## 已知限制

- 含有玩家名稱的文字不會送給 AI，也不會寫進 `strings.jsonl`，在地圖裡維持英文。玩家名稱從記分板、隊伍、玩家檔、玩家頭顱與指令判斷；只在文字裡出現過的名稱（例如作者名單）認不出來，仍會送出。記分板的假玩家如果是一般單字，而且沒有任何指令設定過它，也會被當成玩家。
- 用巨集（`$` 開頭）或程式拼接出來的文字無法自動翻譯，會留下英文並列在報告裡，所以不能保證百分之百漢化。
- 1.21.5 起的 `\x`、`\N{}` 跳脫字元，以及 `bool()`、`uuid()` 寫法，整行會標成 `unparsed`。
- 滑鼠提示裡的物品，物品名稱不會翻譯。
- 自訂字型的文字不會翻譯，因為多半沒有中文字；`visual` 會列出來。
- 動畫貼圖和配音不會自動處理。
- 測試伺服器不會載入資源包，字型、語言檔與圖片只能進遊戲確認。
- 不支援基岩版。它的語言檔是 `texts/zh_TW.lang`，存檔是 LevelDB，格式完全不同。
