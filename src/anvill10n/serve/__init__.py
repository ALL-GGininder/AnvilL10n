"""MCP 伺服器：工具包的介面與 AI 助理都透過它操作，規格見 docs/介面規格.md。

agent 模式只有取批、提交譯文與查詢；不能產生地圖、匯出、還原，也不能換工作區。ui 模式另外
有使用者的操作。標準輸出只有協定訊息，記錄寫到標準錯誤。
"""

from anvill10n.serve.service import NAME, PROTOCOL  # noqa: F401
from anvill10n.serve.stdio import run  # noqa: F401
