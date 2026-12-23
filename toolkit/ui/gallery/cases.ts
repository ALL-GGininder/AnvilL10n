// 基本元件的像素測試：左邊是怎麼做出元件，右邊是它應該長什麼樣子，座標都是 GUI 像素。
//
// `expect` 由上往下疊。標準圖由 tests-pixel/reference.ts 照這份說明和原始材質另外畫出，
// 不經過樣式表、SVG 濾鏡和產生的字型檔。
import type * as Kit from "../src/kit";

export type Part =
  /** `width` 是字串時，寬度是那段字加上左右各 12。`clip` 是只畫左邊這麼寬。 */
  | { skin: string; x: number; y: number; width: number | string; height: number; clip?: number }
  | { tile: string; x: number; y: number; width: number; height: number }
  | { image: string; x: number; y: number; width: number; height: number }
  | { fill: string; x: number; y: number; width: number; height: number }
  | { frame: string; x: number; y: number; width: number; height: number }
  /** `y` 是這一行的頂端，行高 10。`align` 相對於 x：左緣、中央、右緣。`arrow` 在字的右邊畫下拉箭頭。`back` 是字後面墊的顏色，左邊多 1、高 9。 */
  | { text: string; x: number; y: number; color: string; flat?: boolean; align?: "center" | "right"; arrow?: boolean; back?: string };

export interface Case { name: string; width: number; height: number; make(kit: typeof Kit): HTMLElement; expect(theme: "vanilla" | "builtin"): Part[] }

const nothing = () => {};
const field = (skin: string, width: number, height = 20): Part => ({ skin, x: 0, y: 0, width, height });
const VALUE = "#E0E0E0";
const enchantInk = (theme: string) => (theme === "vanilla" ? "#231A08" : "#11141B");
const panelInk = (theme: string) => (theme === "vanilla" ? "#404040" : "#1B202A");
export const CASES: Case[] = [
  { name: "按鈕", width: 93, height: 20, make: (kit) => kit.button("複製指令", nothing),
    expect: () => [field("button", 93), { text: "複製指令", x: 46.5, y: 5, color: "#FFFFFF", align: "center" }] },
  { name: "主要按鈕", width: 110, height: 20, make: (kit) => kit.button("建立中文地圖 V2", nothing, { tone: "primary" }),
    expect: () => [field("button-hover", 110), { text: "建立中文地圖 V2", x: 55, y: 5, color: "#FFFFFF", align: "center" }] },
  { name: "停用的按鈕", width: 60, height: 20, make: (kit) => kit.button("套用", nothing, { disabled: true }),
    expect: () => [field("button-disabled", 60), { text: "套用", x: 30, y: 5, color: "#A0A0A0", align: "center" }] },
  { name: "文字欄", width: 130, height: 20, make: (kit) => kit.textField("王者之劍 Mk2", nothing, { label: "名稱" }),
    expect: () => [field("field", 130), { text: "王者之劍 Mk2", x: 5, y: 5, color: VALUE }] },
  { name: "文字欄的提示", width: 130, height: 20, make: (kit) => kit.textField("", nothing, { label: "敘述", placeholder: "每行一段，可留空" }),
    expect: () => [field("field", 130), { text: "每行一段，可留空", x: 5, y: 5, color: "#A0A0A0" }] },
  { name: "錯誤的數字欄", width: 77, height: 20,
    make: (kit) => { const node = kit.numberField(300, nothing, { label: "等級" }); node.setInvalid("最高 255"); return node; },
    expect: () => [field("field", 77), { text: "300", x: 5, y: 5, color: VALUE }, { frame: "#FF5555", x: 0, y: 0, width: 77, height: 20 }] },
  { name: "加減按鈕", width: 120, height: 20, make: (kit) => kit.numberField(5, nothing, { label: "等級", buttons: true }),
    expect: () => [
      { skin: "button", x: 0, y: 0, width: 20, height: 20 }, { text: "-", x: 10, y: 5, color: "#FFFFFF", align: "center" },
      { skin: "field", x: 24, y: 0, width: 72, height: 20 }, { text: "5", x: 29, y: 5, color: VALUE },
      { skin: "button", x: 100, y: 0, width: 20, height: 20 }, { text: "+", x: 110, y: 5, color: "#FFFFFF", align: "center" }] },
  { name: "多行文字", width: 130, height: 30, make: (kit) => kit.textArea("第一行 line 1\n第二行 line 2", nothing, { label: "敘述", rows: 2 }),
    expect: () => [field("field", 130, 30), { text: "第一行 line 1", x: 5, y: 5, color: VALUE }, { text: "第二行 line 2", x: 5, y: 15, color: VALUE }] },
  { name: "滑桿", width: 134, height: 20, make: (kit) => kit.slider("攻擊傷害", 7, nothing, { min: 0, max: 20 }),
    expect: () => [field("slider", 134), { skin: "slider-handle", x: 44, y: 0, width: 8, height: 20 }, { text: "攻擊傷害：7", x: 67, y: 5, color: "#FFFFFF", align: "center" }] },
  { name: "開關：關", width: 60, height: 20, make: (kit) => kit.checkbox("關 off", false, nothing),
    expect: () => [field("checkbox", 20), { text: "關 off", x: 26, y: 5, color: "#FFFFFF" }] },
  { name: "開關：開", width: 60, height: 20, make: (kit) => kit.checkbox("開 on", true, nothing),
    expect: () => [field("checkbox-on", 20), { text: "開 on", x: 26, y: 5, color: "#FFFFFF" }] },
  { name: "附魔列", width: 108, height: 19, make: (kit) => kit.enchantRow({ name: "掠奪", onClick: nothing }),
    expect: (theme) => [field("enchant", 108, 19), { image: "book", x: 2, y: 1.5, width: 16, height: 16 }, { text: "掠奪", x: 23, y: 4.5, color: enchantInk(theme), flat: true }] },
  { name: "已套用的附魔列", width: 108, height: 19, make: (kit) => kit.enchantRow({ name: "鋒利", level: "V", onClick: nothing }),
    expect: (theme) => [field("enchant-on", 108, 19), { image: "book", x: 2, y: 1.5, width: 16, height: 16 },
      { text: "鋒利", x: 23, y: 4.5, color: enchantInk(theme), flat: true }, { text: "V", x: 102, y: 4.5, color: enchantInk(theme), flat: true, align: "right" }] },
  { name: "互斥的附魔列", width: 108, height: 19, make: (kit) => kit.enchantRow({ name: "不死剋星", warning: "和「鋒利」互斥", onClick: nothing }),
    expect: (theme) => [field("enchant", 108, 19), { image: "book", x: 2, y: 1.5, width: 16, height: 16 },
      { text: "不死剋星", x: 23, y: 4.5, color: enchantInk(theme), flat: true }, { image: "warning-ink", x: 93, y: 5, width: 9, height: 9 }] },
  { name: "物品格", width: 18, height: 18, make: (kit) => kit.slot({ label: "鐵劍", icon: kit.itemIcon(null), onClick: nothing }),
    expect: () => [field("slot", 18, 18), { image: "unknown", x: 1, y: 1, width: 16, height: 16 }] },
  { name: "選取的物品格", width: 18, height: 18, make: (kit) => kit.slot({ label: "鐵劍", icon: kit.itemIcon(null), onClick: nothing, selected: true }),
    expect: () => [field("slot", 18, 18), { skin: "slot-back", x: -3, y: -3, width: 24, height: 24 }, { image: "unknown", x: 1, y: 1, width: 16, height: 16 }, { skin: "slot-front", x: -3, y: -3, width: 24, height: 24 }] },
  { name: "有數量的物品格", width: 18, height: 18, make: (kit) => kit.slot({ label: "鐵劍 × 12", icon: kit.itemIcon(null), count: 12, onClick: nothing }),
    expect: () => [field("slot", 18, 18), { image: "unknown", x: 1, y: 1, width: 16, height: 16 }, { text: "12", x: 18, y: 9, color: "#FFFFFF", align: "right", back: "#202020" }] },
  { name: "清單的一列", width: 120, height: 38, make: (kit) => kit.entry("甲", "50%", "血量 40", nothing, { icon: kit.itemIcon(null), selected: true }),
    expect: () => [field("button-hover", 120, 38), { image: "unknown", x: 8, y: 5, width: 16, height: 16 }, { text: "甲", x: 30, y: 8, color: "#FFFFFF" },
      { text: "50%", x: 112, y: 8, color: "#FFFFFF", align: "right" }, { text: "血量 40", x: 8, y: 23, color: "#FFFFFF" }] },
  ...(["info", "warning", "error", "done"] as const).map((kind): Case => ({
    name: `訊息 ${kind}`, width: 120, height: 10, make: (kit) => kit.message(kind, "共 12 筆，已複製"),
    expect: () => [{ image: kind, x: 0, y: 0.5, width: 9, height: 9 },
      { text: "共 12 筆，已複製", x: 15, y: 0, color: { info: "#D0D0D0", warning: "#FFFF55", error: "#FF6B6B", done: "#80FF20" }[kind] }],
  })),
  { name: "進度條", width: 182, height: 5, make: (kit) => kit.progress("進度", 50),
    expect: () => [{ skin: "bar-back", x: 0, y: 0, width: 182, height: 5 }, { skin: "bar", x: 0, y: 0, width: 182, height: 5, clip: 91 }] },
  { name: "說明框", width: 90, height: 54, make: (kit) => kit.tooltipBox([[{ text: "王者之劍 AB", color: "gold" }], [], [{ text: " 7 攻擊", color: "dark_green" }]]),
    expect: () => [{ skin: "tooltip-back", x: 0, y: 0, width: "王者之劍 AB", height: 54 }, { skin: "tooltip-frame", x: 0, y: 0, width: "王者之劍 AB", height: 54 },
      { text: "王者之劍 AB", x: 12, y: 11, color: "#FFAA00" }, { text: " 7 攻擊", x: 12, y: 33, color: "#00AA00" }] },
  { name: "下拉選單", width: 120, height: 20, make: (kit) => kit.dropdown([{ value: "a", label: "26.4" }], "a", nothing, "指令版本："),
    expect: () => [field("button", 120), { text: "指令版本：26.4", x: 54.5, y: 5, color: "#FFFFFF", align: "center", arrow: true }] },
  { name: "圖示按鈕", width: 20, height: 20, make: (kit) => kit.iconButton("gear", "設定", nothing),
    expect: () => [field("button", 20), { image: "gear", x: 3, y: 3, width: 14, height: 14 }] },
  { name: "箭頭選單", width: 20, height: 20, make: (kit) => kit.flyout("功能", kit.button("匯入指令", nothing)),
    expect: () => [field("button", 20), { image: "arrow", x: 4, y: 1.5, width: 12, height: 17 }] },
  { name: "選色按鈕", width: 20, height: 20, make: (kit) => kit.colorButton("顏色", "gold", nothing),
    expect: () => [field("field", 20), { fill: "#FFAA00", x: 3, y: 3, width: 14, height: 14 }] },
  { name: "頁籤", width: 200, height: 29, make: (kit) => kit.tabs([{ id: "p1", title: "物品產生器", mount: nothing }, { id: "p2", title: "地圖翻譯", mount: nothing }]),
    expect: () => [{ skin: "tab-on", x: 6, y: 3, width: 92, height: 24 }, { skin: "tab", x: 99, y: 3, width: 92, height: 24 },
      { text: "物品產生器", x: 52, y: 10, color: "#FFFFFF", align: "center" }, { text: "地圖翻譯", x: 145, y: 10, color: "#D0D0D0", align: "center" },
      { tile: "header", x: 0, y: 27, width: 200, height: 2 }] },
  { name: "容器面板與捲軸", width: 134, height: 72,
    make: (kit) => {
      const inside = document.createElement("div");
      inside.style.height = "calc(92 * var(--g))";
      return kit.panel("container", "附魔", kit.scrollArea("清單", inside));
    },
    // 捲動區高 48、內容高 92 加上下留白 4，所以滑塊高 48 × 48 ÷ 96 ＝ 24。
    expect: (theme) => [{ skin: "panel", x: 0, y: 0, width: 134, height: 72 }, { text: "附魔", x: 8, y: 7, color: panelInk(theme), flat: true },
      { skin: "scroller-back", x: 119, y: 19, width: 6, height: 48 }, { skin: "scroller", x: 119, y: 19, width: 6, height: 24 }] },
];

/** 每一張材質，用元件實際的大小和幾個刁鑽的大小。 */
export const SKINS = ([
  ["button", 93, 20], ["button-hover", 134, 20], ["button-disabled", 60, 20], ["button", 230, 31], ["field", 130, 20], ["field-focus", 77, 33],
  ["slider", 134, 20], ["slider-handle", 8, 20], ["checkbox", 20, 20], ["checkbox-on", 20, 20], ["tab", 92, 24], ["tab-on", 92, 24],
  ["enchant", 108, 19], ["enchant-on", 108, 19], ["enchant-disabled", 108, 19], ["enchant", 145, 19], ["slot", 18, 18], ["slot-back", 24, 24], ["slot-front", 24, 24],
  ["bar-back", 182, 5], ["bar", 182, 5], ["tooltip-back", 90, 82], ["tooltip-frame", 90, 82], ["scroller", 6, 45], ["scroller", 6, 90], ["scroller-back", 6, 97],
  ["toast", 172, 36], ["popup", 236, 97], ["panel", 134, 97],
] as [string, number, number][]).map(([skin, width, height]) => ({ skin, width, height }));

/** 把一串不同大小的東西由左而右、由上而下排好，回傳每一個的位置。畫面和標準圖用同一套位置。 */
export function* places(sizes: { width: number; height: number }[]): Generator<[number, number]> {
  let [x, y, tallest] = [8, 8, 0];
  for (const { width, height } of sizes) {
    if (x + width > 620) [x, y, tallest] = [8, y + tallest + 8, 0];
    yield [x, y];
    x += width + 8;
    tallest = Math.max(tallest, height);
  }
}
