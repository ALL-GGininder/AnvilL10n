import "./kit/kit.css";
import "./app/shell.css";
import { startKit, toast } from "./kit";
import { start } from "./app/shell";

// 沒有材質也要能用，所以讀取失敗時照樣開啟畫面。
const failure = await startKit().then(() => null, String);
await start(document.querySelector<HTMLElement>("#app")!);
if (failure) toast("介面材質沒有載入", failure, 15);
