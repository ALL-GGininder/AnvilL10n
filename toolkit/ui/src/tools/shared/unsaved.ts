// 關閉視窗或重新載入之前，先把打到一半的字存好。
//
// 按下視窗的關閉時，主程式先送出 `appclosing` 事件，等這裡回答；登出或關機時是 `appending`，只能存，不能問
// （`src-tauri/src/closing.rs`）。
import { answerClose } from "../../api";
import { button, dialog, message, setActions, text } from "../../kit";

export interface Keeper {
  /** 還有沒存檔的字。 */
  unsaved(): boolean;
  /** 能存的都存好；要使用者決定的會留著。 */
  save(): Promise<void>;
  /** 沒存的是什麼；沒有給就是譯文。 */
  what?: string;
}
/** 每個分頁各登記自己的，藏起來的分頁也可能有打到一半的字。 */
const keepers = new Set<Keeper>();
const unsaved = () => [...keepers].some((keeper) => keeper.unsaved());

/** 登記一個畫面，回傳取消登記的函式。 */
export function keep(next: Keeper): () => void {
  keepers.add(next);
  return () => keepers.delete(next);
}

/**
 * 關閉視窗前要先說明的事，例如伺服器還在背景執行。傳回 `true` 時由它決定：呼叫 `leave` 才會關閉，
 * 使用者選擇留下時呼叫 `stay`。
 */
export type Notice = (leave: () => void, stay: () => void) => Promise<boolean>;
const notices: Notice[] = [];
export const beforeClosing = (notice: Notice) => void notices.push(notice);

/** 做到一半的工作，中斷了可能留下不完整的檔案，例如還原、換版本。 */
interface Work {
  what: string;
  cancel(): void;
}
const works = new Set<Work>();
let onWork = (_failed: boolean) => {};

/** 登記一個工作；做完（或取消完）時呼叫傳回的函式，`failed` 是有原因要讓使用者看。 */
export function working(what: string, cancel: () => void): (failed?: boolean) => void {
  const work = { what, cancel };
  works.add(work);
  return (failed = false) => {
    if (works.delete(work)) onWork(failed);
  };
}

/** 問要不要等工作做完。傳回 `true` 是已經取消而且停下來了，可以關閉。 */
const stopWorks = () => new Promise<boolean>((done) => {
  let [cancelling, failed] = [false, false];
  const names = [...works].map(({ what }) => `「${what}」`).join("、");
  const note = text("現在關閉的話，要先取消並恢復原狀。", "normal", { wrap: true });
  const box = dialog({
    title: "還有工作沒有做完", calm: true,
    body: [message("warning", `正在進行${names}。`), note],
    actions: [button("繼續等", () => box.close()), button("取消後關閉", () => {
      cancelling = true;
      setActions(box, []);
      note.textContent = "正在取消，停下來之後就會關閉…";
      works.forEach((work) => work.cancel());
    })],
    onClose: () => {
      onWork = () => {};
      done(cancelling && !failed && !works.size);
    },
  });
  onWork = (bad) => {
    failed ||= bad;
    if (!works.size) box.close();
  };
});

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
  /** 沒有要存的了：還有工作或要說明的就先說，否則關閉。`told` 是已經回答過主程式先不要關。 */
  const finish = async (told: boolean) => {
    if (!notices.length && !works.size) return answerClose(true);
    busy = true;
    // 主程式只等 2 秒，看伺服器的狀態可能更久，所以先回答。
    if (!told) await answerClose(false);
    if (works.size && !(await stopWorks())) {
      busy = false;
      return;
    }
    for (const notice of notices) {
      const shown = await notice(() => void answerClose(true), () => { busy = false; }).catch(() => false);
      if (shown) return;
    }
    busy = false;
    return answerClose(true);
  };
  const closing = async () => {
    if (busy) return answerClose(false);
    if (warned) return performance.now() - since > SEEN_MS ? finish(false) : answerClose(false);
    if (!unsaved()) return finish(false);
    busy = true;
    try {
      await answerClose(false);
      await Promise.race([store(), new Promise((done) => setTimeout(done, STORE_MS))]);
    } finally { busy = false; }
    if (!unsaved()) return finish(true);
    since = performance.now();
    warned = dialog({
      title: `還有${[...keepers].find((keeper) => keeper.unsaved())?.what ?? "譯文"}沒有存檔`, calm: true,
      body: [message("warning", "請先決定要不要保留，再關閉視窗。直接關閉的話，沒存檔的字會不見。")],
      actions: [button("回去處理", () => warned?.close()), button("放棄並關閉", () => finish(true))],
      onClose: () => { warned = null; },
    });
  };
  addEventListener("appclosing", () => void closing());
  addEventListener("appending", () => void store().catch(() => {}).then(() => answerClose(false)));
  // 這是程式，不是網頁：重新載入只會弄丟打到一半的字，和正在做的工作的進度。
  addEventListener("keydown", (event) => {
    if (event.key === "F5" || (event.ctrlKey && event.code === "KeyR")) event.preventDefault();
  }, true);
  // 右鍵選單裡也有「重新整理」。打字的地方和選了文字時沒有那一項，要留著才能用滑鼠貼上和複製；終端機也是。
  addEventListener("contextmenu", (event) => {
    const typing = (event.target as Partial<Element> | null)?.closest?.("input, textarea, .xterm");
    if (!typing && getSelection()?.isCollapsed !== false) event.preventDefault();
  });
  addEventListener("beforeunload", (event) => { if (unsaved() || works.size) event.preventDefault(); });
}
