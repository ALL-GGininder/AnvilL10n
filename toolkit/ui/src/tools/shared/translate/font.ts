// 譯文表格的字型，地圖和模組共用。存在主程式的設定檔。
import { type Settings, getSettings } from "../../../api";

export type Font = Settings["table_font"];
let font: Font = "system";
export const tableFont = (): Font => font;
export const rememberFont = (next: Font): void => { font = next; };
/** 進入表格前先讀好；讀不到就用系統字型。 */
export const loadFont = async (): Promise<void> => { font = (await getSettings().catch(() => null))?.table_font ?? font; };
