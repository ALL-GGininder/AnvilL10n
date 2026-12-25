// 選模組的一頁：開啟之前的專案，或選新的模組。
import { pickFiles, pickPath } from "../../api";
import * as kit from "../../kit";
import { chooser, withFreeName } from "../shared/translate/choose";
import { type Inspected, type Stage, type Workspace, plainName } from "../shared/translate/component";
import type { Desk } from "../shared/translate/dialogs";
import type { Page } from "../shared/translate/screen";
import { takeArrived } from "./arrive";

const STAGES: Record<Stage, string> = { names: "正在翻常用詞", waiting_for_person: "等你確認常用詞", text: "正在翻文字", done: "都翻好了" };
const detail = (w: Workspace) => (w.total === 0 ? "還沒有選要翻的模組" : `${STAGES[w.stage]}．已翻好 ${w.translated}／${w.total}`);

/** 選模組所在的資料夾，或好幾個 jar；取消時是 `null`。 */
export async function pickMods(kind: "folder" | "files"): Promise<string[] | null> {
  if (kind === "files") {
    const paths = await pickFiles("選擇模組（可以一次選好幾個）", ["jar"]);
    return paths.length ? paths : null;
  }
  const folder = await pickPath({ kind: "folder", title: "選擇 mods 資料夾，或整合包的資料夾" });
  return folder === null ? null : [folder];
}

/** 選擇已經有人翻好的資源包。只用來跳過，所以要自己另外放進遊戲。 */
export function communityPack() {
  let pack: string | null = null;
  const chosen = kit.text("例如 RPMTW。只用來知道哪些已經有人翻好，不會放進你的成品，所以兩個資源包要一起放進遊戲。", "muted", { wrap: true });
  const pick = async () => {
    pack = await pickPath({ kind: "open", title: "選擇社群的繁中資源包", extensions: ["zip"] }).catch(() => null) ?? pack;
    if (pack) kit.setText(chosen, pack);
  };
  return { nodes: [kit.button("附上社群的繁中資源包", pick), chosen], path: () => pack };
}

/** 剛讀好、還沒打開過的專案：打開時直接顯示模組清單。 */
export const fresh = new Set<string>();

/** 遊戲版本的下拉選單；`found` 是從整合包讀到的，讀不到時要使用者自己選。 */
export function versionPicker(versions: string[], found: string | null, onChange: (version: string) => void) {
  const known = found !== null && versions.includes(found);
  return kit.dropdown([...(known ? [] : [{ value: "", label: "請選擇" }]), ...versions.map((value) => ({ value, label: value }))], known ? found : "", onChange, "遊戲版本：");
}

export const choosePage = (desk: Desk, workspaces: Workspace[], onOpen: () => void): Page => (panel, tools) => {
  const { call, failed, notice, runJob } = desk;
  const { open, isLeft, leave, back, entries } = chooser(desk, workspaces, onOpen, detail);

  const bring = async (paths: string[], version: string, pack: string | null) => {
    try {
      const done = plainName(await withFreeName((name) => runJob("讀取模組", () => call("import_mods", {
        paths, version, ...(name ? { name } : {}), ...(pack ? { community_pack: pack } : {}),
      }))));
      // 在背景讀取時，使用者已經打開別的專案，不能把它換掉。
      if (done.warnings.length === 0) fresh.add(done.workspace);
      if (isLeft()) kit.toast("模組讀好了", `${done.map_name}，${done.mods} 個模組。按「換專案」就看得到。`, 10);
      else await open(done.workspace);
      if (done.warnings.length) notice("模組讀好了，請留意", ...warned(done.warnings));
      else if (!isLeft()) kit.toast("模組讀好了", `${done.mods} 個模組，缺 ${done.missing} 筆繁體中文`);
    } catch (error) {
      failed("模組沒有讀取", error);
    }
  };
  const inspect = async (paths: string[]) => {
    try {
      const found = await runJob("看看模組", () => call("inspect_mods", { paths }));
      // 等的時候可能已經打開別的專案，或切到地圖分頁去打字。
      desk.later("讀取模組", () => { if (!isLeft()) importDialog(desk, paths, found, (version, pack) => void bring(paths, version, pack)); });
    } catch (error) {
      failed("不能讀取這些模組", error);
    }
  };
  const pick = async (kind: "folder" | "files") => {
    try {
      const paths = await pickMods(kind);
      if (paths) void inspect(paths);
    } catch (error) {
      failed("不能開啟檔案", error);
    }
  };
  tools.replaceChildren(...back);
  panel.replaceChildren(kit.page(
    kit.text("翻譯模組"),
    kit.text("把模組缺少的繁體中文翻好，做成一個資源包。模組不會被修改，支援 1.17 到 26.4.1 的 Forge、NeoForge、Fabric、Quilt。", "soft", { wrap: true }),
    kit.button("選擇 mods 或整合包資料夾", () => pick("folder"), { tone: "primary" }),
    kit.button("選擇模組檔案（jar）", () => pick("files")),
    ...(entries.length ? [kit.text("之前的專案"), ...entries] : [])));
  const brought = takeArrived();
  if (brought !== null) void inspect([brought]);
  return leave;
};

/** 警告可能有好幾百個，放在可以捲動的區域。 */
export const warned = (warnings: string[]): HTMLElement[] =>
  [kit.scrollArea("要留意的地方", ...warnings.map((line) => kit.message("warning", line)))];

function importDialog(desk: Desk, paths: string[], found: Inspected, onImport: (version: string, pack: string | null) => void): void {
  let version = found.version !== null && found.versions.includes(found.version) ? found.version : "";
  const pack = communityPack();
  const ok = kit.button("讀取", () => { box.close(); onImport(version, pack.path()); }, { tone: "primary", disabled: version === "" });
  const box: HTMLDialogElement = desk.boundDialog({
    title: "讀取模組", calm: true,
    body: [
      kit.text(paths.length === 1 ? paths[0] : `${paths.length} 個模組檔案`, "soft", { wrap: true }),
      kit.message("info", `${found.mods} 個模組，缺 ${found.missing} 筆繁體中文。讀取之後再選要翻哪幾個。`),
      versionPicker(found.versions, found.version, (next) => { version = next; ok.disabled = next === ""; }),
      ...(version === "" ? [kit.text(found.version === null ? "看不出是哪個遊戲版本，請自己選。" : `不支援 ${found.version}，請選最接近的版本。`, "warning", { wrap: true })] : []),
      ...pack.nodes,
    ],
    actions: [kit.button("取消", () => box.close()), ok],
  });
}
