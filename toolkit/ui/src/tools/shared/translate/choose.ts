// 選專案的一頁共用的部分：開啟已匯入的、修復打不開的，和名稱重複時換一個。
import * as kit from "../../../kit";
import { type Workspace, codeOf } from "./component";
import type { Desk } from "./dialogs";

/** `detail` 是一個專案的說明，例如階段與翻好幾筆。`onOpen` 在換好之後呼叫。 */
export function chooser(desk: Desk, workspaces: Workspace[], onOpen: () => void, detail: (workspace: Workspace) => string) {
  const { call, words, failed, notice, runJob, snapshotsDialog } = desk;
  let left = false;
  let opening = false;
  const open = async (name: string) => {
    // 同時選兩個時，元件會搶著寫同一個檔案。
    if (opening) return;
    opening = true;
    try {
      await call("select_workspace", { name });
      onOpen();
    } catch (error) {
      failed(`不能開啟${words.one}`, error);
    } finally {
      opening = false;
    }
  };
  /** 紀錄損壞的：先說原因，有之前的紀錄時可以還原。 */
  const repair = async ({ name, map_name, problem }: Workspace) => {
    try {
      await call("select_workspace", { name });
      const { snapshots } = await call("list_snapshots", {});
      if (left) return;
      const said = kit.message("error", problem!);
      if (snapshots.length === 0) return notice(`「${map_name}」打不開`, said, kit.text(`${words.one}沒有可以還原的紀錄。`, "soft", { wrap: true }));
      snapshotsDialog(snapshots, ({ id }) => void runJob("還原", () => call("restore", { id, workspace: name }))
        .then(() => { if (!left) onOpen(); }, (error) => failed("還原：沒有完成", error)), said);
    } catch (error) {
      failed(`不能開啟${words.one}`, error);
    }
  };
  /** 可以匯入好幾次，名稱相同時要看得出是哪一份。 */
  const which = ({ name, map_name }: Workspace) => (workspaces.filter((w) => w.map_name === map_name).length > 1 ? `．${name}` : "");
  return {
    open,
    isLeft: () => left,
    leave: () => { left = true; },
    /** 回到剛才的專案；沒有時是空的。 */
    back: workspaces.some((w) => w.selected && !w.problem) ? [kit.button("返回", onOpen)] : [],
    entries: workspaces.map((w) => w.problem
      ? kit.entry(w.map_name, "打不開", `${w.version}．${w.problem}${which(w)}`, () => repair(w))
      : kit.entry(w.map_name, w.selected ? "使用中" : "", `${w.version}．${detail(w)}${which(w)}`, () => open(w.name))),
  };
}

/** 元件用檔名當工作區的名稱；用過時在後面加上編號，檔名相同的第二個才進得來。 */
export async function withFreeName<Result>(run: (name?: string) => Promise<Result>): Promise<Result> {
  let first: string | undefined;
  for (let number = 2; ; number++) {
    try {
      return await run(first && `${first.slice(0, 60)}-${number - 1}`);
    } catch (error) {
      const taken = codeOf(error) === "workspace_exists" ? (error as { workspace?: string }).workspace : undefined;
      if (!taken || number > 100) throw error;
      first ??= taken;
    }
  }
}
