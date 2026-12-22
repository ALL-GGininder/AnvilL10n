# AnvilL10n

把 Minecraft Java 版英文地圖漢化成台灣繁體中文的工具。

語言模型只負責翻譯文字；解析、定位、回填與驗證都由程式處理，避免翻譯弄壞地圖。

**目前狀態**：開發初期，只有專案骨架與技術試驗，還不能翻譯地圖。試驗結論見 [docs/spikes.md](docs/spikes.md)。

## 開發環境

需要 Python 3.14 以上。部分測試會用到本機已安裝的 Minecraft（1.19.3、1.21.4、1.21.8），沒有安裝時會自動略過。

建立環境：

```powershell
py -3.14 scripts\setup_dev.py
```

執行測試：

```powershell
.venv\Scripts\python.exe -m pytest -q
```

需要完整伺服器（`server`）或呼叫 Gemini（`live`）的測試預設不執行。

## 聲明

本專案與 Mojang、Microsoft 無關，也不包含任何 Minecraft 遊戲檔案。發佈漢化後的地圖前，請先取得原作者同意。
