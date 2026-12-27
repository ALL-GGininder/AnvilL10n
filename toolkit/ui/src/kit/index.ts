// 介面元件（S1 負責）。各工具只從這裡取用元件，不自己寫樣式。
//
// - 每個函式回傳一個元素，直接放進畫面；要從外面改值時用元素上的 `set…` 方法。
// - 標題等文字直接傳字串，元件會轉成像素字。自己要放文字時用 `text()`，不要直接放字串。
// - 每個元件都能用鍵盤操作，並有名稱與狀態給螢幕閱讀器。
// - 元件總表：`npm run gallery`。
export * from "./base";
export * from "./controls";
export * from "./display";
export * from "./hasty";
export * from "./layout";
export * from "./list";
export * from "./menu";
export * from "./overlay";
export * from "./search";
