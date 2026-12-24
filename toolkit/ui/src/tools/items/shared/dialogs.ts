// 匯入指令、清除設定、列出全部提醒。
import type { ParseError } from "../../../api";
import * as kit from "../../../kit";
import type { Note } from "./draft";

/** 貼上指令匯入，由 `parse` 解讀。讀不懂時留在彈窗裡，選取出錯的地方。 */
export function importDialog<T>(version: string, placeholder: string, parse: (command: string, version: string) => Promise<T>, onDone: (parsed: T) => void): void {
  let text = "";
  const said = kit.stack();
  said.hidden = true;
  const area = kit.textArea("", (typed) => {
    text = typed;
    ok.disabled = typed.trim() === "";
    area.setInvalid(null);
    said.hidden = true;
  }, { rows: 5, label: "指令", placeholder });
  const run = async () => {
    ok.disabled = true;
    try {
      const parsed = await parse(text, version);
      box.close();
      onDone(parsed);
    } catch (error) {
      const { position, message, more = [] } = typeof error === "string" ? { position: null, message: error } as ParseError : (error as ParseError);
      const line = (at: number | null, reason: string) => kit.message("error", at === null ? reason : `第 ${at + 1} 個字：${reason}`);
      said.replaceChildren(line(position, message), ...more.slice(0, 3).map((issue) => line(issue.position, issue.message)),
        ...(more.length > 3 ? [kit.text(`還有 ${more.length - 3} 個問題。`, "muted")] : []));
      said.hidden = false;
      area.setInvalid(message);
      area.input.focus();
      if (position !== null) area.input.setSelectionRange(position, Math.min(text.length, position + 1));
      ok.disabled = false;
    }
  };
  const ok = kit.button("匯入", () => void run(), { tone: "primary", disabled: true });
  const box: HTMLDialogElement = kit.dialog({
    title: "匯入指令", wide: true,
    body: [kit.text(`以 ${version} 的寫法解讀。目前的設定會被取代。`, "muted", { wrap: true }), kit.scrollArea("指令", area), said],
    actions: [kit.button("取消", () => box.close()), ok],
  });
}

export function confirmDialog(title: string, detail: string, action: string, onYes: () => void): void {
  const box: HTMLDialogElement = kit.dialog({
    title, body: [kit.text(detail, "soft", { wrap: true })],
    actions: [kit.button("取消", () => box.close()), kit.button(action, () => { box.close(); onYes(); }, { tone: "primary" })],
  });
}

export function notesDialog(title: string, notes: Note[]): void {
  const box: HTMLDialogElement = kit.dialog({
    title, wide: true,
    body: [kit.scrollArea(title, ...notes.map(({ kind, text }) => kit.message(kind, text)))],
    actions: [kit.button("關閉", () => box.close())],
  });
}
