// 元件的基礎：建立元素、像素字、材質與倍率。
//
// 尺寸單位是「GUI 像素」。CSS 變數 `--g` 是一個 GUI 像素有多大，由 `applyScale` 依倍率和
// Windows 縮放算出，讓它永遠等於整數個實體像素。樣式表裡的「20g」由 vite.config.ts 換算。

export type Child = Node | string;

/** 建立元素。`props` 直接設到元素的屬性上。 */
export function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Partial<Omit<HTMLElementTagNameMap[K], "style">> = {},
  ...children: Child[]
): HTMLElementTagNameMap[K] {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...children);
  return node;
}

let lastId = 0;
export const newId = (prefix: string) => `${prefix}-${++lastId}`;

// ---------- 文字 ----------

/**
 * 文字的語氣。`ink` 是淺灰面板上的深色字，不能換成其他顏色：
 * 黃、紅、綠在淺灰底的對比不到 2，只能放在深色背景（計畫 3.5）。
 */
export type Tone = "normal" | "soft" | "muted" | "warning" | "error" | "done" | "ink";

/** 陰影位移 1 個 GUI 像素的字，其他字位移半個。讀到主題後換成遊戲點陣圖裡實際有的字。 */
let bitmap = /[ -~]+/g;

/** 把一段文字放進元素，依陰影的位移分成 `<u>`（英數）和 `<i>`（中文）。 */
export function setText<E extends HTMLElement>(node: E, content: string): E {
  const parts: Node[] = [];
  let from = 0;
  for (const match of content.matchAll(bitmap)) {
    if (match.index > from) parts.push(el("i", {}, content.slice(from, match.index)));
    parts.push(el("u", {}, match[0]));
    from = match.index + match[0].length;
  }
  if (from < content.length) parts.push(el("i", {}, content.slice(from)));
  node.replaceChildren(...parts);
  return node;
}

/** 像素字。`wrap` 允許換行。 */
export function text(content: string, tone: Tone = "normal", options: { wrap?: boolean } = {}): HTMLSpanElement {
  const node = el("span", { className: `t kit-tone-${tone}` });
  if (options.wrap) node.classList.add("kit-wrap");
  return setText(node, content);
}

/** 一段的標題，和上一段隔開。 */
export function heading(content: string): HTMLSpanElement {
  const node = text(content, "warning", { wrap: true });
  node.classList.add("kit-heading");
  return node;
}

/** 字串轉成像素字，節點原樣使用。 */
export const content = (value: Child, tone?: Tone): Node => (typeof value === "string" ? text(value, tone) : value);

// ---------- 主題 ----------

/** 和 crates/theme 的 `Info` 相同。 */
export interface ThemeInfo {
  style: "vanilla" | "builtin";
  /** 材質取自哪個遊戲版本。 */
  version: string | null;
  /** 遊戲裡讀不到、由內建風格補上的項目。 */
  missing: string[];
  bitmap: string;
}

/**
 * 讀取材質與字型並套用。使用者換了遊戲資料夾時再呼叫一次，畫面上的字會一起更新。
 * 失敗時丟出錯誤，介面仍可使用，只是沒有材質。
 */
export async function loadTheme(base = "http://mcasset.localhost/theme"): Promise<ThemeInfo> {
  const get = async (name: string) => {
    const reply = await fetch(`${base}/${name}`, { cache: "no-store" });
    if (!reply.ok) throw new Error(`讀不到介面材質「${name}」：${await reply.text()}`);
    return reply;
  };
  const face = (name: string, descriptors: FontFaceDescriptors) =>
    get(name).then(async (reply) => new FontFace("Game", await reply.arrayBuffer(), descriptors));
  // 主程式收到 theme.json 才重新讀取遊戲，所以一定要先讀它。
  const info: ThemeInfo = await get("theme.json").then((reply) => reply.json());
  const [css, font] = await Promise.all([
    get("theme.css").then((reply) => reply.text()),
    face("regular.ttf", {}).then((font) => font.load()),
  ]);
  for (const old of [...document.fonts].filter((f) => f.family === "Game")) document.fonts.delete(old);
  document.fonts.add(font);
  // 斜體另外一份，第一次用到才下載。
  document.fonts.add(new FontFace("Game", `url("${base}/italic.ttf?${Date.now()}")`, { style: "italic" }));

  let sheet = document.querySelector<HTMLStyleElement>("#kit-theme");
  if (!sheet) document.head.append((sheet = el("style", { id: "kit-theme" })));
  sheet.textContent = css;
  document.documentElement.dataset.theme = info.style;
  const letters = info.bitmap.replace(/[\\\]^-]/g, "\\$&");
  // 內建字型全部是 Unifont，沒有要位移 1 個的字。
  bitmap = letters ? new RegExp(`[${letters}]+`, "gu") : /(?!)/g;
  for (const node of document.querySelectorAll<HTMLElement>(".t")) setText(node, node.textContent ?? "");
  applyScale();
  return info;
}

// ---------- 倍率 ----------

export type Scale = 2 | 4;
/** 使用者選的介面大小；`null` 是自動。 */
export type ScaleChoice = Scale | null;
const SCALE_KEY = "kit-scale";
/** 排得下整個介面的最小範圍，單位是 GUI 像素：最小的視窗（960×540）在 2 倍時的大小。 */
const [MIN_WIDTH, MIN_HEIGHT] = [480, 270];

export function scaleChoice(): ScaleChoice {
  const saved = localStorage.getItem(SCALE_KEY);
  return saved === "2" ? 2 : saved === "4" ? 4 : null;
}

/** 目前的倍率：一個 GUI 像素是幾個實體像素。自動時，視窗排得下 4 倍就用 4 倍。 */
export function scale(): Scale {
  const fits = (side: number, least: number) => Math.round(side * (devicePixelRatio || 1)) >= least * 4;
  return scaleChoice() ?? (fits(innerWidth, MIN_WIDTH) && fits(innerHeight, MIN_HEIGHT) ? 4 : 2);
}

/** 只有 2 倍和 4 倍：中文是 16 點的字縮成一半，奇數倍的筆畫會粗細不均。`null` 是自動。 */
export function setScale(value: ScaleChoice): void {
  if (value === null) localStorage.removeItem(SCALE_KEY);
  else localStorage.setItem(SCALE_KEY, String(value));
  applyScale();
}

/** 一個 GUI 像素等於多少 CSS 像素。 */
export const guiPixel = () => scale() / (window.devicePixelRatio || 1);

/** 依倍率、Windows 縮放和視窗大小更新變數與濾鏡。 */
export function applyScale(): void {
  const g = guiPixel();
  const root = document.documentElement;
  const [width, height] = [innerWidth, innerHeight].map((side) => Math.floor((side * (devicePixelRatio || 1)) / scale() + 1e-6));
  root.style.setProperty("--g", `${g}px`);
  root.style.setProperty("--gui-width", String(width));
  root.style.setProperty("--gui-height", String(height));
  root.style.setProperty("--system", String(scale() / 2));
  // 高度不夠時，中央的物品要縮小，否則會碰到工具列。
  root.classList.toggle("kit-short", height < 320);
  // 寬度不夠時，四個頁籤要窄一點，才放得下右上角的按鈕。
  root.classList.toggle("kit-narrow", width < 570);
  updateFilters(g);
}

/**
 * 去掉像素字的毛邊並畫出陰影。
 *
 * Windows 的 ClearType 會在像素字邊緣加上彩色毛邊，字型和 CSS 設定都去不掉，所以只留下
 * 不透明度 65% 以上的點。陰影是文字顏色的四分之一。
 */
function updateFilters(g: number): void {
  const steps = Array.from({ length: 20 }, (_, step) => (step >= 13 ? 1 : 0)).join(" ");
  const cut = `<feComponentTransfer result="cut"><feFuncA type="discrete" tableValues="${steps}"/></feComponentTransfer>`;
  const bolder = (by: number) =>
    `<feOffset in="cut" dx="${by * g}" result="twin"/><feMerge result="cut"><feMergeNode in="cut"/><feMergeNode in="twin"/></feMerge>`;
  const shadow = (by: number) =>
    `<feColorMatrix in="cut" values=".25 0 0 0 0 0 .25 0 0 0 0 0 .25 0 0 0 0 0 1 0"/>` +
    `<feOffset dx="${by * g}" dy="${by * g}" result="shadow"/>` +
    `<feMerge><feMergeNode in="shadow"/><feMergeNode in="cut"/></feMerge>`;
  const filter = (id: string, body: string) =>
    `<filter id="${id}" x="-1" y="-1" width="3" height="3" color-interpolation-filters="sRGB">${body}</filter>`;
  let holder = document.querySelector("#kit-filters");
  if (!holder) document.body.append((holder = el("div", { id: "kit-filters", ariaHidden: "true" })));
  holder.innerHTML = `<svg width="0" height="0">${[
    filter("kit-flat", cut),
    filter("kit-shadow-1", cut + shadow(1)),
    filter("kit-shadow-half", cut + shadow(0.5)),
    filter("kit-bold-1", cut + bolder(1) + shadow(1)),
    filter("kit-bold-half", cut + bolder(0.5) + shadow(0.5)),
  ].join("")}</svg>`;
}

/** 啟動時呼叫一次：套用倍率、監看視窗與縮放的變化，並讀取主題。 */
export async function startKit(base?: string): Promise<ThemeInfo> {
  applyScale();
  addEventListener("resize", applyScale);
  const watch = () =>
    matchMedia(`(resolution: ${devicePixelRatio}dppx)`).addEventListener("change", () => { applyScale(); watch(); }, { once: true });
  watch();
  return loadTheme(base);
}
