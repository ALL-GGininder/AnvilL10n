// 蓋在畫面上的東西：彈出選單、彈窗、通知。
import { type Child, content, el, guiPixel, newId, text } from "./base";
import { fresh, steady } from "./hasty";

/** 彈出的東西要放在最上層的彈窗裡，否則會被彈窗蓋住。 */
const host = (near: Element) => near.closest("dialog") ?? document.querySelector("#app") ?? document.body;

/**
 * 在 `anchor` 下方彈出 `node`；下方放不下就往上。點外面、按 Esc 或用 Tab 離開都會關閉；焦點還在裡面時回到 `anchor`。
 * 回傳關閉的函式。
 */
export function popup(anchor: HTMLElement, node: HTMLElement, onClose: () => void = () => {}): () => void {
  const g = guiPixel();
  const at = anchor.getBoundingClientRect();
  node.classList.add("kit-popup");
  node.style.minWidth = `${at.width}px`;
  node.style.left = `${at.left}px`;
  node.style.top = `${at.bottom + 2 * g}px`;
  host(anchor).append(node);

  const size = node.getBoundingClientRect();
  const below = innerHeight - at.bottom - 4 * g;
  const above = at.top - 4 * g;
  if (size.height > below && above > below) {
    node.style.maxHeight = `${above}px`;
    node.style.top = `${at.top - 2 * g - Math.min(size.height, above)}px`;
  } else {
    node.style.maxHeight = `${below}px`;
  }
  if (size.right > innerWidth) node.style.left = `${Math.max(0, at.right - size.width)}px`;

  const close = () => {
    document.removeEventListener("pointerdown", outside, true);
    document.removeEventListener("focusin", outside, true);
    document.removeEventListener("keydown", escape, true);
    // 可能已經跟著外面的彈窗一起拿掉了。
    if (!node.isConnected) return;
    const inside = node.contains(document.activeElement);
    node.remove();
    if (inside) anchor.focus();
    onClose();
  };
  const outside = (event: Event) => {
    const target = event.target as Node;
    if (!node.contains(target) && !anchor.contains(target)) close();
  };
  const escape = (event: KeyboardEvent) => {
    if (event.key !== "Escape") return;
    if (!node.isConnected) return close();
    // 不讓外層的彈窗也跟著關閉。
    event.preventDefault();
    event.stopPropagation();
    close();
  };
  document.addEventListener("pointerdown", outside, true);
  document.addEventListener("focusin", outside, true);
  document.addEventListener("keydown", escape, true);
  return close;
}

export interface DialogOptions {
  title: string;
  icon?: Node;
  body: Child[];
  /** 底部的按鈕。 */
  actions: HTMLElement[];
  onClose?: () => void;
  /** 內容要並列或很長時用寬的。放不下時中間會捲動，標題和按鈕一直看得到。 */
  wide?: boolean;
  /**
   * 不是使用者剛按出來的。焦點放在彈窗本身，不放在欄位或按鈕上，這時打的字和按的 Enter 才不會進去。
   */
  calm?: boolean;
}

/** 換掉底部的按鈕。 */
export function setActions(box: HTMLDialogElement, actions: HTMLElement[]): void {
  const row = box.querySelector<HTMLElement>(".kit-actions")!;
  row.replaceChildren(...actions);
  row.style.setProperty("--count", String(actions.length));
}

/** 彈窗。開啟後焦點留在裡面，按 Esc 關閉。用回傳的 `close()` 關閉。 */
export function dialog(options: DialogOptions): HTMLDialogElement {
  const title = text(options.title, "normal", { wrap: true });
  title.id = newId("title");
  const node = el("dialog", { className: "kit-dialog" },
    el("div", { className: `kit-dialog-box skin${options.wide ? " kit-wide" : ""}` },
      el("div", { className: "kit-row" }, ...(options.icon ? [options.icon] : []), title),
      el("div", { className: "kit-dialog-body" }, ...options.body.map((child) => content(child))),
      el("div", { className: "kit-actions" })));
  setActions(node, options.actions);
  node.setAttribute("aria-labelledby", title.id);
  node.addEventListener("close", () => {
    node.remove();
    options.onClose?.();
  });
  document.body.append(node);
  node.showModal();
  // 彈窗的按鈕可能剛好在原本那一顆的上面，按兩下的第二下不能當成確定。
  steady(node);
  fresh(node);
  // 有欄位時直接可以打字；否則焦點在第一顆按鈕，不停在可以捲動的內容上。
  if (options.calm) {
    node.tabIndex = -1;
    node.focus();
  } else (node.querySelector<HTMLElement>("input, textarea") ?? node.querySelector<HTMLElement>("button:not([disabled])"))?.focus();
  return node;
}

/**
 * 右上角的通知，5 秒後消失。只用在會自己結束的事，因為它會蓋住右上角的按鈕；
 * 需要使用者處理的事用 `message` 或 `dialog`。
 */
export function toast(title: string, detail = "", seconds = 5): void {
  setTimeout(toastUntil(title, detail), seconds * 1000);
}

/** 和 `toast` 相同，但是留到呼叫回傳的函式為止；用在正在做、不知道要多久的事。 */
export function toastUntil(title: string, detail = ""): () => void {
  let region = document.querySelector<HTMLElement>(".kit-toasts");
  if (!region) {
    region = el("div", { className: "kit-toasts", role: "status", ariaLive: "polite" });
    (document.querySelector("#app") ?? document.body).append(region);
  }
  const lines = [text(title, "warning", { wrap: true }), ...(detail ? [text(detail, "normal", { wrap: true })] : [])];
  const node = el("div", { className: "kit-toast skin" }, ...lines);
  // 一直按「複製」時只留一則，最多三則，才不會蓋住整個右邊。
  [...region.children].find((other) => other.textContent === node.textContent)?.remove();
  while (region.childElementCount >= 3) region.firstElementChild!.remove();
  region.append(node);
  return () => node.remove();
}
