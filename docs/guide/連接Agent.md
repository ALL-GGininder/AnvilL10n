# 連接其他 Agent

← [使用說明](../usage.md)｜第一次用先看[開始之前](../usage.md#開始之前)

想用 Claude Code 以外的 AI 助理，或想在自己的終端機裡用時，才需要這一頁。

在「地圖翻譯」或「模組翻譯」按「連接其他 Agent」。第一次會先說明文字會送到哪裡，看過後按「知道了，繼續」。

1. 在「Agent：」選你用的那一個。
2. 在「工具：」選「地圖翻譯」、「模組翻譯」或「物品產生器」。要用幾個，就各做幾次。
3. 按「複製設定」，照下面的說明貼上。
4. 按「測試連線」。這是測 AnvilKit 自己能不能回答，還要到 Agent 裡看它有沒有連上。

下面的例子是地圖翻譯，名稱是 `anvilkit-map`；模組翻譯是 `anvilkit-mods`，物品產生器是 `anvilkit-items`。

設定的寫法照各家的官方說明。Claude Code 用真的帳號翻完過自編的小地圖和小模組，其他幾種還沒有。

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

把複製的內容加進使用者資料夾的 `.gemini\config\mcp_config.json`。Agent 要求執行指令或改檔案時請拒絕，翻譯用不到。

## Codex

把複製的內容加進使用者資料夾的 `.codex\config.toml`。建議這樣啟動，它就不能改檔案：

```powershell
codex --sandbox read-only
```

## 設定檔裡已經有別的內容

Claude Desktop 和 Antigravity CLI 的設定檔裡已經有 `mcpServers` 時，不要整個蓋掉。只把 `"anvilkit-map": { … }` 那一段加進去，和前一項用逗號分開。

## 搬動 AnvilKit 之後

Agent 記得的是舊位置，會連不上。下次開啟 AnvilKit 時會提醒「請重新複製 Agent 的設定」，照著再做一次就好。
