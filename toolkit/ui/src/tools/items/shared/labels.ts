// 屬性的部位與算法，畫面上的說法。
import type { Operation, Slot } from "../../../api";
import type { Option } from "../../../kit";

export const SLOTS: Option<Slot>[] = [
  { value: "any", label: "任何部位" }, { value: "mainhand", label: "主手" }, { value: "offhand", label: "副手" }, { value: "hand", label: "任一手" },
  { value: "head", label: "頭" }, { value: "chest", label: "身體" }, { value: "legs", label: "腿" }, { value: "feet", label: "腳" },
  { value: "armor", label: "任何盔甲" }, { value: "body", label: "動物盔甲" }, { value: "saddle", label: "鞍" },
];

export const OPERATIONS: Option<Operation>[] = [
  { value: "add_value", label: "加上數值" }, { value: "add_multiplied_base", label: "加上基礎值的 %" }, { value: "add_multiplied_total", label: "最後再乘上 %" },
];

const tidy = (value: number) => Number(value.toFixed(6));
/** 百分比的算法在畫面上用百分比填，10 就是 10%。 */
export const toShown = (amount: number, operation: Operation) => (operation === "add_value" ? amount : tidy(amount * 100));
export const fromShown = (shown: number, operation: Operation) => (operation === "add_value" ? shown : tidy(shown / 100));

export const amountText = (amount: number, operation: Operation) =>
  `${amount < 0 ? "" : "+"}${toShown(amount, operation)}${operation === "add_value" ? "" : "%"}`;

const ROMAN = ["", "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X"];
/** 附魔清單上的等級。說明框裡的由 Rust 照遊戲的寫法決定。 */
export const levelText = (level: number) => ROMAN[level] ?? String(level);
