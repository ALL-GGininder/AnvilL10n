// 關閉視窗或重新載入之前，先把打到一半的字存好。
//
// 按下視窗的關閉時，主程式先送出 `appclosing` 事件，等這裡回答；登出或關機時是 `appending`，只能存，不能問
// （`src-tauri/src/closing.rs`）。
import { answerClose } from "../../api";
import { button, dialog, message } from "../../kit";

export interface Keeper {
  /** 還有沒存檔的字。 */
  unsaved(): boolean;
  /** 能存的都存好；要使用者決定的會留著。 */
  save(): Promise<void>;
}
/** 每個分頁各登記自己的，藏起來的分頁也可能有打到一半的字。 */
const keepers = new Set<Keeper>();
const unsaved = () => [...keepers].some((keeper) => keeper.unsaved());

/** 登記一個畫面，回傳取消登記的函式。 */
export function keep(next: Keeper): () => void {
  keepers.add(next);
  return () => keepers.delete(next);
}

const store = () => Promise.all([...keepers].filter((keeper) => keeper.unsaved()).map((keeper) => keeper.save()));

/** 說明出現多久之後，再按一次關閉才算「真的不要了」；連按兩下時，第二下還沒看到說明。 */
const SEEN_MS = 1000;
/** 最多等存檔多久（毫秒）；元件沒有回應時，也要讓使用者決定。 */
const STORE_MS = 5000;

export function guardWindow(): void {
  /** 已經說明過，還開著。 */
  let warned: HTMLDialogElement | null = null;
  let since = 0;
  /** 正在存檔；存好會自己關閉。 */
  let busy = false;
  const closing = async () => {
    if (busy) return answerClose(false);
    if (warned) return answerClose(performance.now() - since > SEEN_MS);
    if (!unsaved()) return answerClose(true);
    busy = true;
    try {
      await answerClose(false);
      await Promise.race([store(), new Promise((done) => setTimeout(done, STORE_MS))]);
    } finally { busy = false; }
    if (!unsaved()) return answerClose(true);
    since = performance.now();
    warned = dialog({
      title: "還有譯文沒有存檔", calm: true,
      body: [message("warning", "請先決定要不要保留，再關閉視窗。直接關閉的話，沒存檔的字會不見。")],
      actions: [button("回去處理", () => warned?.close()), button("放棄並關閉", () => answerClose(true))],
      onClose: () => { warned = null; },
    });
  };
  addEventListener("appclosing", () => void closing());
  addEventListener("appending", () => void store().catch(() => {}).then(() => answerClose(false)));
  // 這是程式，不是網頁：重新載入只會弄丟打到一半的字，和正在做的工作的進度。
  addEventListener("keydown", (event) => {
    if (event.key === "F5" || (event.ctrlKey && event.code === "KeyR")) event.preventDefault();
  }, true);
  addEventListener("beforeunload", (event) => { if (unsaved()) event.preventDefault(); });
}
