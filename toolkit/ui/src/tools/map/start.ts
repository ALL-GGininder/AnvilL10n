// 還沒進入表格之前的兩頁：安裝元件、選地圖。
import { type ComponentStatus, componentStatus, installComponent, pickPath } from "../../api";
import * as kit from "../../kit";
import { agentDialog } from "../shared/agent";
import { type Imported, type Stage, type Workspace, call, codeOf, plainName, reason } from "../shared/translate/component";
import { failed, notice, runJob, snapshotsDialog } from "../shared/translate/dialogs";
import { settingsDialog } from "./settings";

/** 一頁畫面。回傳離開時要做的事。 */
export type Page = (panel: HTMLElement, tools: HTMLElement, tab: kit.TabHandle) => () => void;

export const STAGES: Record<Stage, string> = { names: "正在翻名稱", waiting_for_person: "等你確認名稱", text: "正在翻文字", done: "都翻好了" };

type Source = ComponentStatus["sources"][number];

const megabytes = (bytes: number) => `${Math.ceil(bytes / (1 << 20))} MB`;

/** 匯入地圖。元件用檔名當工作區的名稱；用過時在後面加上編號，檔名相同的第二張地圖才進得來。 */
async function importMap(path: string, pack: string | null): Promise<Imported> {
  const run = (name?: string) => runJob("匯入地圖", () => call("import_map", { path, ...(name ? { name } : {}), ...(pack ? { resource_pack: pack } : {}) }));
  let first: string | undefined;
  for (let number = 2; ; number++) {
    try {
      return plainName(await run(first && `${first.slice(0, 60)}-${number - 1}`));
    } catch (error) {
      const taken = codeOf(error) === "workspace_exists" ? (error as { workspace?: string }).workspace : undefined;
      if (!taken || number > 100) throw error;
      first ??= taken;
    }
  }
}

/** `problem` 是剛才發生的問題，例如元件啟動失敗。 */
export const installPage = (status: ComponentStatus, onReady: () => void, problem?: string): Page => (panel, _tools, tab) => {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let left = false;
  const again = !["missing", "installing"].includes(status.state);
  const said = kit.el("div");
  const bar = kit.progress("安裝進度", 0);
  bar.hidden = true;
  const say = (kind: kit.MessageKind, text?: string) => said.replaceChildren(...(text ? [kit.message(kind, text)] : []));

  /** 是這一頁按下的安裝。重新整理畫面後，要靠查詢才知道有沒有裝完。 */
  let own = false;
  const follow = async () => {
    const now = await componentStatus().catch(() => null);
    // 等的時候已經裝完了。
    if (left || bar.hidden) return;
    if (now?.state === "installing") {
      say("info", now.message);
      bar.value = now.percent ?? 0;
      tab.setProgress(now.message ?? "正在安裝", now.percent);
    } else if (now && !own) {
      working(false);
      if (now.state === "ready") return onReady();
      return say("error", now.message ?? "安裝沒有完成。請再按一次安裝。");
    }
    timer = setTimeout(() => void follow(), 300);
  };
  const working = (on: boolean) => {
    clearTimeout(timer);
    bar.hidden = !on;
    for (const button of buttons) button.disabled = on;
    if (on) void follow();
    else tab.setProgress(null);
  };
  const install = async (source: Source) => {
    try {
      const path = source === "zip" ? await pickPath({ kind: "open", title: "選擇元件壓縮檔", extensions: ["zip"] })
        : source === "folder" ? await pickPath({ kind: "folder", title: "選擇元件資料夾（裡面有 component.json）" }) : null;
      if (source !== "download" && path === null) return;
      say("info", "準備中");
      own = true;
      working(true);
      await installComponent(path);
      working(false);
      if (!left) onReady();
    } catch (error) {
      working(false);
      say("error", reason(error));
    } finally {
      own = false;
    }
  };
  const update = !again && status.previous;
  const verb = again ? "重新安裝" : update ? "更新" : "安裝";
  const label: Record<Source, string> = { download: verb, zip: `從本機壓縮檔${verb}`, folder: `從本機資料夾${verb}` };
  const buttons = status.sources.map((source) => kit.button(label[source], () => install(source), { tone: source === status.sources[0] ? "primary" : "normal" }));
  if (again) buttons.push(kit.button("再試一次", onReady));

  if (status.state === "installing") working(true);
  else if (problem ?? status.message) say("error", problem ?? status.message);
  const size = status.size > 0 ? `，要下載 ${megabytes(status.size)}` : "";
  panel.replaceChildren(kit.page(
    kit.text(again ? "地圖翻譯需要重新安裝" : `${verb}地圖翻譯`),
    kit.text(update ? `這一版要用新的翻譯元件 ${status.version}，目前裝的是 ${status.previous}${size}。已經匯入的地圖和譯文都會留著。`
      : `把英文地圖翻成繁體中文，可以自己翻，也可以交給你的 Agent。這個功能要另外安裝${size}。`, "soft", { wrap: true }),
    kit.text(`${verb}時可以先用物品產生器，它不受影響。`, "muted", { wrap: true }),
    ...(status.file ? [kit.text(`不能下載時，也可以從 ${status.page} 下載「${status.file}」，再從本機壓縮檔安裝。`, "muted", { wrap: true })] : []),
    said, bar, ...buttons, kit.button("連接其他 Agent", () => agentDialog("map"))));
  return () => {
    left = true;
    working(false);
  };
};

/** 選一張已匯入的地圖，或匯入新的。 */
export const choosePage = (workspaces: Workspace[], onOpen: () => void): Page => (panel, tools) => {
  let left = false;
  let opening = false;
  const open = async (name: string) => {
    // 同時選兩張時，元件會搶著寫同一個檔案。
    if (opening) return;
    opening = true;
    try {
      await call("select_workspace", { name });
      onOpen();
    } catch (error) {
      failed("不能開啟這張地圖", error);
    } finally {
      opening = false;
    }
  };
  /** 紀錄損壞的地圖：先說原因，有之前的紀錄時可以還原。 */
  const repair = async ({ name, map_name, problem }: Workspace) => {
    try {
      await call("select_workspace", { name });
      const { snapshots } = await call("list_snapshots", {});
      if (left) return;
      const said = kit.message("error", problem!);
      if (snapshots.length === 0) return notice(`「${map_name}」打不開`, said, kit.text("這張地圖沒有可以還原的紀錄。", "soft", { wrap: true }));
      snapshotsDialog(snapshots, ({ id }) => void runJob("還原", () => call("restore", { id, workspace: name }))
        .then(() => { if (!left) onOpen(); }, (error) => failed("還原：沒有完成", error)), said);
    } catch (error) {
      failed("不能開啟這張地圖", error);
    }
  };
  const bring = async (path: string, pack: string | null) => {
    try {
      const done = await importMap(path, pack);
      // 在背景匯入時，使用者已經打開別張地圖，不能把它換掉。
      if (left) kit.toast("已匯入", `${done.map_name}，共 ${done.total} 筆文字。按「換地圖」就看得到。`, 10);
      else await open(done.workspace);
      if (done.warnings.length) notice("已匯入，請留意", ...done.warnings.map((line) => kit.message("warning", line)));
      else if (!left) kit.toast("已匯入", `${done.map_name}，共 ${done.total} 筆文字`);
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
  /** 同一張地圖可以匯入好幾次，名稱相同時要看得出是哪一份。 */
  const which = ({ name, map_name }: Workspace) => (workspaces.filter((w) => w.map_name === map_name).length > 1 ? `．${name}` : "");
  tools.replaceChildren(
    ...(workspaces.some((w) => w.selected && !w.problem) ? [kit.button("返回", onOpen)] : []),
    kit.button("設定", () => settingsDialog(onOpen)));
  panel.replaceChildren(kit.page(
    kit.text("匯入地圖"),
    kit.text("支援 1.17 到 1.21.11 的地圖；26.1 到 26.4.1 是實驗性支援。原圖不會被修改。", "soft", { wrap: true }),
    kit.button("選擇壓縮檔（zip）", () => pick("open"), { tone: "primary" }),
    kit.button("選擇世界資料夾", () => pick("folder")),
    ...(workspaces.length ? [kit.text("已匯入的地圖"), ...workspaces.map((w) => w.problem
      ? kit.entry(w.map_name, "打不開", `${w.version}．${w.problem}${which(w)}`, () => repair(w))
      : kit.entry(w.map_name, w.selected ? "使用中" : "", `${w.version}．${STAGES[w.stage]}．已翻好 ${w.translated}／${w.total}${which(w)}`, () => open(w.name)))] : [])));
  return () => { left = true; };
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
