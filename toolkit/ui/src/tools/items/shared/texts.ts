// 名稱與敘述：一行字加上顏色與樣式。
import type { Text } from "../../../api";
import * as kit from "../../../kit";
import { plainText } from "./draft";

type Style = "bold" | "italic" | "underlined" | "strikethrough" | "obfuscated";
const STYLES: [Style, string][] = [["bold", "粗體"], ["italic", "斜體"], ["underlined", "底線"], ["strikethrough", "刪除線"], ["obfuscated", "亂碼"]];

export interface LineControl extends HTMLDivElement {
  readonly input: HTMLInputElement;
  setText(value: Text | undefined): void;
  setInvalid(reason: string | null): void;
}

/**
 * 一行字和它的顏色按鈕。物品的名稱與敘述在遊戲裡預設是斜體，所以「斜體」一開始就是勾選的；生物的名稱不是，`slanted` 給 `false`。
 * 匯入的字可能分成好幾段、各有顏色；只要改了字，就會變成一段。
 */
export function textLine(label: string, value: Text | undefined, onChange: (value: Text) => void, placeholder = "", slanted = true): LineControl {
  let now: Text = value ?? { text: "" };
  const set = (changes: Partial<Text>) => {
    now = { ...now, ...changes };
    onChange(now);
  };
  const box = kit.textField(plainText(now), (text) => set({ text, extra: undefined }), { label, placeholder });
  const color = kit.colorButton(`${label}的顏色與樣式`, now.color, (next) => set({ color: next }), () => {
    const boxes = STYLES.map(([style, name]) =>
      kit.checkbox(name, now[style] ?? (slanted && style === "italic"), (on) => set({ [style]: on === (slanted && style === "italic") ? undefined : on })));
    return [kit.columns(kit.stack(...boxes.slice(0, 3)), kit.stack(...boxes.slice(3)))];
  });
  // 斜體字型第一次用到才下載。打字前先準備好，否則開頭會閃過別的字型。
  box.input.addEventListener("focus", () => void document.fonts?.load("italic 16px Game"), { once: true });
  return Object.assign(kit.row(box, color), {
    input: box.input,
    setInvalid: box.setInvalid,
    setText(next: Text | undefined) {
      now = next ?? { text: "" };
      box.setValue(plainText(now));
      color.setColor(now.color);
    },
  });
}

export interface LoreControl extends HTMLDivElement {
  setLines(lines: Text[]): void;
  /** 每行的錯誤，沒有錯誤的是 `null`。 */
  setInvalid(reasons: (string | null)[]): void;
}

/** 敘述，一列是一行，最後永遠留一列空的。Enter 跳到下一列，貼上多行會自動分開。 */
export function loreEditor(onChange: (lines: Text[]) => void): LoreControl {
  let lines: Text[] = [];
  let rows: LineControl[] = [];
  const node = kit.stack();

  const report = () => onChange([...lines]);
  const make = (): LineControl => {
    const at = () => rows.indexOf(row);
    const row = textLine("敘述", undefined, (value) => {
      const i = at();
      // 打在最後的空白列：補上新的一列。
      while (lines.length <= i) lines.push({ text: "" });
      lines[i] = value;
      fit();
      report();
    }, "每行一段，可留空");
    row.input.addEventListener("keydown", (event) => {
      if (event.isComposing) return;
      const i = at();
      if (event.key === "Enter") rows[Math.min(i + 1, rows.length - 1)].input.focus();
      else if (event.key === "Backspace" && row.input.value === "" && i < lines.length) {
        lines.splice(i, 1);
        draw();
        rows[Math.max(0, i - 1)].input.focus();
        report();
      } else return;
      event.preventDefault();
    });
    row.input.addEventListener("paste", (event) => {
      const pasted = event.clipboardData?.getData("text/plain") ?? "";
      if (!/[\r\n]/.test(pasted)) return;
      event.preventDefault();
      const i = at();
      const { value, selectionStart, selectionEnd } = row.input;
      const parts = (value.slice(0, selectionStart ?? 0) + pasted + value.slice(selectionEnd ?? value.length)).split(/\r\n?|\n/);
      // 沿用這一列的顏色與樣式。
      const style = { ...lines[i], extra: undefined };
      lines.splice(i, 1, ...parts.map((text) => ({ ...style, text })));
      draw();
      rows[Math.min(i + parts.length, rows.length) - 1].input.focus();
      report();
    });
    return row;
  };
  /** 列數＝行數加一列空的。 */
  const fit = () => {
    while (rows.length > lines.length + 1) rows.pop()!.remove();
    while (rows.length < lines.length + 1) {
      const row = make();
      rows.push(row);
      node.append(row);
    }
  };
  const draw = () => {
    fit();
    rows.forEach((row, i) => row.setText(lines[i]));
  };
  draw();
  return Object.assign(node, {
    setLines(next: Text[]) {
      lines = [...next];
      draw();
    },
    setInvalid(reasons: (string | null)[]) { rows.forEach((row, i) => row.setInvalid(reasons[i] ?? null)); },
  });
}
