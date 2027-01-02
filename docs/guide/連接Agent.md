# 連接其他 Agent

← [使用說明](../usage.md)｜第一次用先看[開始之前](../usage.md#開始之前)

想用 Claude Code 以外的 AI 助理，或想在自己的終端機裡用時，才需要這一頁。

Agent 就是 AI 助理。先打開一張地圖，或選好要翻的模組，再按左下角的「連接其他 Agent」。還沒安裝翻譯元件時，安裝畫面上也有這個按鈕。第一次會先說明文字會送到哪裡，看過後按「知道了，繼續」。

1. 在「Agent：」選你用的那一個。
2. 在「工具：」選「地圖翻譯」、「模組翻譯」或「物品產生器」。要用幾個，就各做幾次。
3. 按「複製設定」，照下面的說明貼上。
4. 按「測試連線」。這只測 AnvilKit 自己能不能回答，還要到 Agent 裡看它有沒有連上。
5. **到 Agent 的對話裡叫它開始。** Agent 已經開著的話，先關掉再開，才看得到新的工具。連上之後它不會自己翻，AnvilKit 也不能叫它開始。

第 5 步要說的話（模組把 `anvilkit-map` 換成 `anvilkit-mods`，「地圖」換成「模組」，「名稱」換成「常用詞」）：

> 請用 anvilkit-map 的工具翻譯目前的地圖，翻成台灣繁體中文，直到全部翻完。要等我確認名稱時，停下來告訴我；我說確認好了再繼續。

物品產生器直接說要什麼，例如「做一把 1.21.8 的鐵劍，名字叫霜刃，鋒利 5」。

下一版（還沒發佈）的視窗會直接寫出這段話，按「複製提示詞」就能貼上；翻譯時，「連接其他 Agent」在畫面上方。

它停下來時，在 AnvilKit 看過名稱，按「全部確認」，再對它說「我確認好了，請繼續」。

下面的例子是地圖翻譯，名稱是 `anvilkit-map`；模組翻譯是 `anvilkit-mods`，物品產生器是 `anvilkit-items`。

設定的寫法照各家的官方說明。Claude Code 用真的帳號翻完過自編的小地圖和小模組。Antigravity CLI 在人工測試時接上過，也交回了譯文，還沒有確認過整張翻完。Codex 和 Claude Desktop 還沒有測過。

## Claude Code

打開終端機，貼上複製的指令，執行一次。以前加過的話，先執行：

```powershell
claude mcp remove --scope user anvilkit-map
```

翻譯時建議這樣啟動，它就只能用這個工具，不能動你電腦上的其他東西：

```powershell
claude --tools= --allowedTools mcp__anvilkit-map
```

## Claude Desktop

1. 在 Claude Desktop 開啟「設定 → 開發人員 → 編輯設定」。
2. 把複製的內容貼進打開的設定檔，存檔。
3. 重新開啟 Claude Desktop。

建議先關閉其他能執行指令或改檔案的工具。

## Antigravity CLI

1. 把這行貼到檔案總管的網址列，按 Enter：

   ```text
   %USERPROFILE%\.gemini\config
   ```

2. 用記事本打開 `mcp_config.json`，貼上複製的內容，存檔。沒有這個檔案就新增一個；裡面已經有內容時，看[後面的說明](#設定檔裡已經有別的內容)。
3. 在終端機確認看得到 `anvilkit-map`：

   ```powershell
   agy mcp list
   ```

4. 執行 `agy`，貼上要說的話。已經開著的要先關掉再開。

照官方的說明，它用到新的工具時預設會先問你，請選允許，沒有允許就不會翻。它要求執行指令或改檔案時請拒絕，翻譯用不到。

## Codex

把複製的內容加進使用者資料夾的 `.codex\config.toml`。建議這樣啟動，它就不能改檔案：

```powershell
codex --sandbox read-only
```

## 設定檔裡已經有別的內容

Claude Desktop 和 Antigravity CLI 的設定檔裡已經有 `mcpServers` 時，不要整個蓋掉。只把 `"anvilkit-map": { … }` 那一段加進去，和前一項用逗號分開。

## 搬動 AnvilKit 之後

Agent 記得的是舊位置，會連不上。下次開啟 AnvilKit 時會提醒「請重新複製 Agent 的設定」，照著再做一次就好。
