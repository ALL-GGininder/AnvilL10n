// 地圖翻譯的設定：資料夾、表格字型、介面大小。都存在主程式的設定檔。
import { type Settings, changeSettings, getSettings, pickPath } from "../../api";
import * as kit from "../../kit";
import { pickGame, useGame } from "../game";
import { reason } from "./component";
import { failed, runningJob } from "./dialogs";

type Font = Settings["table_font"];
let font: Font = "system";
export const tableFont = (): Font => font;
/** 進入表格前先讀好；讀不到就用系統字型。 */
export const loadFont = async (): Promise<void> => { font = (await getSettings().catch(() => null))?.table_font ?? font; };

/** `onMove` 在換了地圖資料夾後呼叫。 */
export async function settingsDialog(onMove: () => void, onFont: (font: Font) => void = () => {}): Promise<void> {
  try {
    const now = await getSettings();
    const place = kit.text(now.workspaces, "soft", { wrap: true });
    const game = kit.text("", "soft", { wrap: true });
    const said = kit.el("div");
    const say = (kind: kit.MessageKind, text: string) => said.replaceChildren(kit.message(kind, text));
    /** 做完說明結果；不能用時說明原因。 */
    const attempt = async (action: () => Promise<string | null>) => {
      try {
        const done = await action();
        if (done) say("done", done);
      } catch (error) {
        say("error", reason(error));
      }
    };
    const save = (changes: Partial<Settings>) => void changeSettings(changes).catch((error) => say("error", reason(error)));

    const automatic = kit.button("改回自動尋找", () => void attempt(async () => {
      await useGame(null);
      drawGame(null);
      return "會自動尋找遊戲。";
    }));
    const drawGame = (folder: string | null) => {
      kit.setText(game, folder ?? "自動尋找");
      automatic.hidden = folder === null;
    };
    drawGame(now.game_folder);

    const box: HTMLDialogElement = kit.dialog({
      title: "設定",
      body: [
        kit.text("地圖存放在", "muted"), place,
        kit.button("換地圖資料夾", () => void attempt(async () => {
          // 換資料夾要重新啟動元件，做到一半的工作會中斷。
          const job = runningJob();
          if (job) throw new Error(`「${job}」還在進行，現在換資料夾會讓它中斷。請等它完成再換。`);
          const folder = await pickPath({ kind: "folder", title: "選擇存放地圖的資料夾" });
          if (folder === null) return null;
          kit.setText(place, (await changeSettings({ workspaces: folder })).workspaces);
          onMove();
          return "已更換。原來的地圖還留在舊的資料夾，換回去就看得到。";
        })),
        kit.text("遊戲資料夾", "muted"), game,
        kit.button("換遊戲資料夾", () => void attempt(async () => {
          if (!(await pickGame())) return null;
          drawGame((await getSettings()).game_folder);
          return "已更換，圖示與譯名改從這裡讀取。";
        })), automatic, said,
        kit.dropdown([{ value: "system", label: "系統字型" }, { value: "game", label: "遊戲字型" }], now.table_font, (next) => {
          font = next;
          save({ table_font: next });
          onFont(next);
        }, "譯文表格："),
        kit.dropdown([{ value: "2", label: "2 倍" }, { value: "4", label: "4 倍（4K 螢幕）" }], String(kit.scale()) as "2" | "4", (value) => {
          const scale = Number(value) as kit.Scale;
          kit.setScale(scale);
          save({ scale });
        }, "介面大小："),
      ],
      actions: [kit.button("關閉", () => box.close())],
    });
  } catch (error) {
    failed("不能開啟設定", error);
  }
}
