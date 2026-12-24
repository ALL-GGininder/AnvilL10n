// 終端機：在 AnvilKit 裡和 Claude Code 對話，或登入。裡面只跑這兩種程式，不是一般的命令列。
import { Channel } from "@tauri-apps/api/core";
import "@xterm/xterm/css/xterm.css";
import { type Kind, type TerminalScreen, closeTerminal, openTerminal, resizeTerminal, writeTerminal } from "../../../api";
import * as kit from "../../../kit";

export interface TerminalOptions {
  title: string;
  /** 放在終端機上方的說明。 */
  hint: string;
  kind: Kind;
  login: boolean;
  model: string | null;
  allowApiKey: boolean;
  /** 按一下就送進去的一行；登入時沒有。 */
  prompt?: string;
  /** 程式結束，或使用者關閉之後。 */
  onEnd(): void;
}

/** 開不起來時丟出原因（和 `openTerminal` 相同），不留下視窗。 */
export async function terminalDialog(options: TerminalOptions): Promise<void> {
  // 平常用不到，要用時才載入。
  const [{ Terminal }, { FitAddon }] = await Promise.all([import("@xterm/xterm"), import("@xterm/addon-fit")]);
  const place = kit.el("div", { className: "claude-terminal" });
  const said = kit.el("div");
  let ended = false;
  let ready = false;

  const terminal = new Terminal({
    // 等寬字型裡沒有中文時，由後面的補上；寬度由 xterm 依字元決定。
    fontFamily: '"Cascadia Mono", Consolas, "Microsoft JhengHei", monospace', fontSize: 16, scrollback: 5000,
    theme: { background: "#0c0c0c" },
  });
  const fit = new FitAddon();
  terminal.loadAddon(fit);

  // 一次只送一段，字才不會前後顛倒。
  let waiting = "";
  let sending: Promise<void> = Promise.resolve();
  const send = (text: string) => {
    if (ended) return;
    waiting += text;
    sending = sending.then(async () => {
      if (!waiting || !ready || ended) return;
      const now = waiting;
      waiting = "";
      await writeTerminal(now);
    }).catch(() => {});
  };
  terminal.onData(send);
  terminal.onResize(({ cols, rows }) => { if (ready && !ended) void resizeTerminal(cols, rows).catch(() => {}); });
  terminal.attachCustomKeyEventHandler((event) => {
    if (event.type !== "keydown" || !event.ctrlKey || event.altKey) return true;
    const key = event.key.toLowerCase();
    if (key === "c" && terminal.hasSelection()) {
      // 有選取時是複製，沒有選取時照平常送出 Ctrl+C。
      void navigator.clipboard.writeText(terminal.getSelection()).then(() => kit.toast("已複製"), () => {});
      terminal.clearSelection();
      event.preventDefault();
      return false;
    }
    // 讓瀏覽器自己貼上，xterm 會收到。
    return key !== "v";
  });

  const go = options.prompt === undefined ? null : kit.button("送出翻譯指示", () => {
    // 換行就是送出，所以只有一行。
    send(`${options.prompt!.replace(/\s+/g, " ")}\r`);
    terminal.focus();
  }, { tone: "primary" });
  const quit = kit.button("關閉", () => box.close());
  let closed = false;
  const box: HTMLDialogElement = kit.dialog({
    title: options.title, wide: true,
    body: [kit.text(options.hint, "soft", { wrap: true }), place, said],
    actions: [...(go ? [go] : []), quit],
    onClose() {
      watcher.disconnect();
      closed = true;
      // 還沒開好就關掉：現在沒有東西可以關，開好之後再關（見最下面）。
      if (!ready && !ended) return terminal.dispose();
      // 程式還在執行時才要關；已經結束的不必再問一次。
      const closing = ended ? Promise.resolve() : closeTerminal().catch((error) => kit.toast("終端機沒有關閉", String(error), 10));
      ended = true;
      terminal.dispose();
      void closing.then(options.onEnd);
    },
  });
  box.classList.add("claude-terminal-box");
  // Esc 是給 Claude 的（中斷），不是關閉視窗。
  box.addEventListener("cancel", (event) => event.preventDefault());
  box.addEventListener("keydown", (event) => { if (event.key === "Escape") event.preventDefault(); });

  terminal.open(place);
  const resize = () => { if (place.clientWidth > 0) fit.fit(); };
  const watcher = new ResizeObserver(resize);
  watcher.observe(place);
  resize();
  terminal.focus();

  const finish = () => {
    if (ended) return;
    ended = true;
    if (go) go.disabled = true;
    terminal.options.disableStdin = true;
    said.replaceChildren(kit.message("info", options.login ? "登入的程式結束了，可以關閉這個視窗。" : "Claude Code 已經結束，不能再輸入。"));
    quit.focus();
  };
  const screen = new Channel<TerminalScreen>();
  screen.onmessage = (part) => {
    if (part.kind === "text") {
      if (!ended) terminal.write(part.text);
      return;
    }
    // 登入完成就不用再看了。
    const login = options.login && !ended;
    finish();
    if (login) box.close();
  };
  try {
    await openTerminal({ kind: options.kind, login: options.login, columns: terminal.cols, rows: terminal.rows, model: options.model, allowApiKey: options.allowApiKey, screen });
    ready = true;
    if (closed) {
      ended = true;
      await closeTerminal().catch((error) => kit.toast("終端機沒有關閉", String(error), 10));
      return options.onEnd();
    }
    if (waiting) send("");
    // 等的時候視窗可能改過大小。
    void resizeTerminal(terminal.cols, terminal.rows).catch(() => {});
  } catch (error) {
    // 使用者已經不要了，不必再說為什麼開不起來。
    if (closed) return options.onEnd();
    ended = true;
    box.close();
    throw error;
  }
}
