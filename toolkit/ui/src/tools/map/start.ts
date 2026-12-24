// 選地圖的一頁：開啟已匯入的，或匯入新的。
import { pickPath } from "../../api";
import * as kit from "../../kit";
import { chooser, withFreeName } from "../shared/translate/choose";
import { type Imported, type Stage, type Workspace, plainName } from "../shared/translate/component";
import type { Desk } from "../shared/translate/dialogs";
import type { Page } from "../shared/translate/screen";
import { settingsDialog } from "./settings";

const STAGES: Record<Stage, string> = { names: "正在翻名稱", waiting_for_person: "等你確認名稱", text: "正在翻文字", done: "都翻好了" };

const importMap = async ({ call, runJob }: Desk, path: string, pack: string | null): Promise<Imported> =>
  plainName(await withFreeName((name) => runJob("匯入地圖", () => call("import_map", { path, ...(name ? { name } : {}), ...(pack ? { resource_pack: pack } : {}) }))));

/** 選一張已匯入的地圖，或匯入新的。 */
export const choosePage = (desk: Desk, workspaces: Workspace[], onOpen: () => void): Page => (panel, tools) => {
  const { failed, notice } = desk;
  const { open, isLeft, leave, back, entries } = chooser(desk, workspaces, onOpen, (w) => `${STAGES[w.stage]}．已翻好 ${w.translated}／${w.total}`);
  const bring = async (path: string, pack: string | null) => {
    try {
      const done = await importMap(desk, path, pack);
      // 在背景匯入時，使用者已經打開別張地圖，不能把它換掉。
      if (isLeft()) kit.toast("已匯入", `${done.map_name}，共 ${done.total} 筆文字。按「換地圖」就看得到。`, 10);
      else await open(done.workspace);
      if (done.warnings.length) notice("已匯入，請留意", ...done.warnings.map((line) => kit.message("warning", line)));
      else if (!isLeft()) kit.toast("已匯入", `${done.map_name}，共 ${done.total} 筆文字`);
    } catch (error) {
      failed("地圖沒有匯入", error);
    }
  };
  const pick = async (kind: "open" | "folder") => {
    try {
      const path = await pickPath(kind === "open" ? { kind, title: "選擇地圖壓縮檔", extensions: ["zip"] } : { kind, title: "選擇世界資料夾（裡面有 level.dat）" });
      if (path !== null) importDialog(path, (pack) => void bring(path, pack));
    } catch (error) {
      failed("不能開啟檔案", error);
    }
  };
  tools.replaceChildren(...back, kit.button("設定", () => settingsDialog(desk, onOpen)));
  panel.replaceChildren(kit.page(
    kit.text("匯入地圖"),
    kit.text("支援 1.17 到 1.21.11 的地圖；26.1 到 26.4.1 是實驗性支援。原圖不會被修改。", "soft", { wrap: true }),
    kit.button("選擇壓縮檔（zip）", () => pick("open"), { tone: "primary" }),
    kit.button("選擇世界資料夾", () => pick("folder")),
    ...(entries.length ? [kit.text("已匯入的地圖"), ...entries] : [])));
  return leave;
};

function importDialog(path: string, onImport: (pack: string | null) => void): void {
  let pack: string | null = null;
  const chosen = kit.text("地圖附的材質包會自動處理。另外下載的才要在這裡選。", "muted", { wrap: true });
  const pickPack = async () => {
    pack = await pickPath({ kind: "open", title: "選擇材質包", extensions: ["zip"] }).catch(() => null) ?? pack;
    if (pack) kit.setText(chosen, pack);
  };
  const box: HTMLDialogElement = kit.dialog({
    title: "匯入地圖",
    body: [kit.text(path, "soft", { wrap: true }), kit.button("另外附上材質包", () => pickPack()), chosen],
    actions: [kit.button("取消", () => box.close()), kit.button("匯入", () => { box.close(); onImport(pack); }, { tone: "primary" })],
  });
}
