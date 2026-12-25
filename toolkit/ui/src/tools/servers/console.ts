// 主控台：搜尋、只看警告與錯誤、複製，以及送指令。
import type { ServerLine } from "../../api";
import * as kit from "../../kit";
import type { LogLine } from "../../kit";
import { failed } from "./desk";
import type { Context, Section } from "./server";

const TONES = { info: "normal", warn: "warning", error: "error" } as const;
/** 記住打過的指令，用上下鍵找回來。 */
const HISTORY = 100;

export function consoleSection({ live }: Context): Section {
  let [words, serious] = ["", false];
  const wanted = (line: ServerLine) => (!serious || line.level === "warn" || line.level === "error") && line.text.toLowerCase().includes(words);
  const show = (line: ServerLine): LogLine => ({ text: line.text, tone: TONES[line.level ?? "info"] });
  const log = kit.logView("主控台");
  /** 畫到第幾行。收到之後要等一下才通知，中間可能已經全部重畫過。 */
  let drawn = 0;
  const redraw = () => {
    log.setLines(live.lines.filter(wanted).map(show));
    drawn = live.lines.at(-1)?.number ?? 0;
  };
  live.onLines((added, all) => {
    if (all) return redraw();
    log.addLines(added.filter((line) => line.number > drawn && wanted(line)).map(show));
    drawn = Math.max(drawn, added.at(-1)?.number ?? 0);
  });

  const copy = async () => {
    const chosen = String(getSelection() ?? "");
    const text = chosen && log.contains(getSelection()!.anchorNode) ? chosen : live.lines.filter(wanted).map((line) => line.text).join("\n");
    await navigator.clipboard.writeText(text);
    kit.toast("已複製", chosen ? "選取的內容" : "目前看得到的全部");
  };

  const history: string[] = [];
  let at = 0;
  let text = "";
  const send = async () => {
    const command = text.trim();
    if (!command) return;
    history.push(command);
    if (history.length > HISTORY) history.shift();
    at = history.length;
    text = "";
    input.setValue("");
    try {
      await live.ask((id) => ({ do: "command", id, text: command }));
    } catch (error) { failed("沒有送出指令", error); }
  };
  const input = kit.textField("", (next) => { text = next; }, { label: "指令", placeholder: "輸入指令，例如 say 大家好", font: "system" });
  input.input.addEventListener("keydown", (event) => {
    // 正在選字時的 Enter 不是送出。
    if (event.isComposing) return;
    if (event.key === "Enter") return void send();
    const next = { ArrowUp: at - 1, ArrowDown: at + 1 }[event.key];
    if (next === undefined || next < 0 || next > history.length) return;
    event.preventDefault();
    at = next;
    text = history[at] ?? "";
    input.setValue(text);
  });
  const button = kit.button("送出", send, { tone: "primary" });
  const update = () => {
    const open = live.connected;
    input.input.disabled = !open;
    button.disabled = !open;
  };
  live.onStatus(update);
  update();
  redraw();
  return {
    node: kit.fill(
      kit.row(kit.textField("", (next) => { words = next.toLowerCase(); redraw(); }, { label: "搜尋主控台", placeholder: "搜尋" }),
        kit.checkbox("只看警告與錯誤", false, (next) => { serious = next; redraw(); }), kit.button("複製", copy)),
      log, kit.row(input, button)),
    shown: () => { log.scrollTop = log.scrollHeight; },
  };
}
