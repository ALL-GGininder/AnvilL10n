// 和 Rust 之間的唯一通道。型別照 crates/core/src/item.rs 與 data.rs，兩邊一起改。
import { invoke } from "@tauri-apps/api/core";

export type Operation = "add_value" | "add_multiplied_base" | "add_multiplied_total";
export type Slot =
  | "any" | "hand" | "mainhand" | "offhand" | "armor"
  | "head" | "chest" | "legs" | "feet" | "body" | "saddle";

export interface Text {
  text: string;
  color?: string;
  bold?: boolean;
  italic?: boolean;
  underlined?: boolean;
  strikethrough?: boolean;
  obfuscated?: boolean;
  extra?: Text[];
}

export interface AttributeModifier {
  attribute: string;
  amount: number;
  operation: Operation;
  slot?: Slot;
  id?: string;
  /** 只有 1.20.5～1.20.6 的指令有，匯入時保留原文用。 */
  name?: string;
}

/** 物品中介格式（計畫 5.2）。沒有填的欄位代表「照原版」。 */
export interface Item {
  id: string;
  count?: number;
  custom_name?: Text;
  lore?: Text[];
  enchantments?: Record<string, number>;
  base_stats?: { attack_damage?: number; attack_speed?: number };
  attributes?: AttributeModifier[];
  max_damage?: number;
  damage?: number;
  unbreakable?: boolean;
  max_stack_size?: number;
  custom_model_data?: { floats?: number[]; flags?: boolean[]; strings?: string[]; colors?: number[] };
  glint?: boolean;
  hide_tooltip?: boolean;
  hidden?: string[];
  /** 元件 ID → SNBT 原文；`null` 代表移除這個元件。 */
  extra?: Record<string, string | null>;
}

export interface Notice { field: string; code: string; message: string }
export interface FieldError { field: string; message: string }
/** `more` 是同時找到的其他問題，照位置排列。 */
export interface ParseError { position: number | null; message: string; more?: { position: number; message: string }[] }

export interface Built {
  command: string;
  argument: string;
  /** 實體寫法；數量超過 99 時是空字串。 */
  stack_snbt: string;
  length_utf16: number;
  warnings: Notice[];
}

/** `selector` 是指令裡的對象；只匯入物品參數時沒有。 */
export interface Parsed { item: Item; selector?: string; warnings: Notice[] }

export interface VersionInfo {
  version: string;
  syntax: string;
  /** `verified` 標「已驗證」，`inferred` 標「推定」。 */
  support: "verified" | "inferred";
}

export interface AppInfo {
  version: string;
  home: string;
  game: { found: { version: string } } | { missing: { reason: string } };
}

export const appInfo = () => invoke<AppInfo>("app_info");
export const versions = () => invoke<VersionInfo[]>("versions");

/** 失敗時丟出 `FieldError[]`。 */
export const buildItem = (item: Item, version: string, options?: { selector: string }) =>
  invoke<Built>("build_item", { item, version, options });

/** 失敗時丟出 `ParseError`。 */
export const parseItem = (command: string, version: string) => invoke<Parsed>("parse_item", { command, version });

/** 遊戲 jar 裡的檔案，例如 `assetUrl("assets/minecraft/textures/item/apple.png")`。沒有時是 404。 */
export const assetUrl = (path: string, version = "latest") => `http://mcasset.localhost/${version}/${path}`;
