// 文字像素測試的內容，自編。畫面（gallery.ts）和標準圖（tests-pixel）用同一份。
export interface Line { text: string; color: string; bold?: boolean; italic?: boolean; underlined?: boolean; strikethrough?: boolean; flat?: boolean }

export const TEXTS: Line[] = [
  { text: "鋒利 V 攻擊傷害：7", color: "#FFFFFF" },
  { text: "/give @p iron_sword[max_damage=250]", color: "#FFFFFF" },
  { text: "在慣用手時：「舊港口鑰匙」，第 3 頁。", color: "#FFAA00" },
  { text: " 1.6 攻擊速度 灣龜鬱籲 ÀÉéñ", color: "#00AA00" },
  { text: "附魔 橫掃之刃 V 灣龜鬱籲", color: "#404040", flat: true },
  { text: "少了「%s」。請放回句子裡", color: "#FF5555" },
  { text: "Bold 粗體 12", color: "#55FFFF", bold: true },
  { text: "Italic 斜體 Wjy", color: "#FF55FF", italic: true },
  { text: "Under 底線 gjpq", color: "#FFFF55", underlined: true },
  { text: "全形　空白　A", color: "#FFFFFF" },
  { text: "Strike 刪除線", color: "#AAAAAA", strikethrough: true },
];
