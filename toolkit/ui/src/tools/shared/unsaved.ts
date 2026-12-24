// 關閉視窗或重新載入之前，先把打到一半的字存好。
//
// 按下視窗的關閉時，主程式先送出 `appclosing` 事件，等這裡回答（`src-tauri/src/closing.rs`）。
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

export function guardWindow(): void {
  /** 已經說明過，還開著；這時再按一次關閉，就是真的不要了。 */
  let warned: HTMLDialogElement | null = null;
  const closing = async () => {
    if (warned || !unsaved()) return answerClose(true);
    await answerClose(false);
    await Promise.all([...keepers].filter((keeper) => keeper.unsaved()).map((keeper) => keeper.save()));
    if (!unsaved()) return answerClose(true);
    warned = dialog({
      title: "還有譯文沒有存檔", calm: true,
      body: [message("warning", "請先決定要不要保留，再關閉視窗。直接關閉的話，沒存檔的字會不見。")],
      actions: [button("回去處理", () => warned?.close()), button("放棄並關閉", () => answerClose(true))],
      onClose: () => { warned = null; },
    });
  };
  addEventListener("appclosing", () => void closing());
  // 這是程式，不是網頁：重新載入只會弄丟打到一半的字，和正在做的工作的進度。
  addEventListener("keydown", (event) => {
    if (event.key === "F5" || (event.ctrlKey && event.code === "KeyR")) event.preventDefault();
  }, true);
  addEventListener("beforeunload", (event) => { if (unsaved()) event.preventDefault(); });
}
