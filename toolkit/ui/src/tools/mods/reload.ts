// 模組增加、更新或移除之後重新讀取；也可以換位置、換遊戲版本。不用 AI。
import * as kit from "../../kit";
import type { ModsSource, Reloaded } from "../shared/translate/component";
import type { Work } from "../shared/translate/screen";
import { dropFilter } from "./work";
import { communityPack, pickMods, versionPicker, warned } from "./start";

export async function reloadDialog(work: Work): Promise<void> {
  const source = await work.here("mods_source", {});
  if (work.isLeft()) return;
  let { paths, version } = source;
  const place = kit.text(where(paths), "soft", { wrap: true });
  const pick = async (kind: "folder" | "files") => {
    try {
      paths = await pickMods(kind) ?? paths;
      kit.setText(place, where(paths));
    } catch (error) {
      work.desk.failed("不能開啟檔案", error);
    }
  };
  const pack = communityPack();
  let box: HTMLDialogElement;
  // 讀好時使用者可能已經切到別的分頁。
  work.desk.later("重新讀取模組", () => { box = work.desk.boundDialog({
    title: "重新讀取模組",
    body: [
      kit.text("模組增加、更新或移除之後再讀一次。英文沒有改變的譯文都會留著，這一步不用 AI。", "soft", { wrap: true }),
      place, kit.row(kit.button("換資料夾", () => pick("folder")), kit.button("改選 jar", () => pick("files"))),
      versionPicker(source.versions, version, (next) => { version = next; }), ...pack.nodes,
    ],
    actions: [kit.button("取消", () => box.close()), kit.button("重新讀取", () => {
      box.close();
      void reload(work, { ...(paths === source.paths ? {} : { paths }), ...(version === source.version ? {} : { version }), ...(pack.path() ? { community_pack: pack.path()! } : {}) });
    }, { tone: "primary" })],
  }); }, { map: true });
}

const where = (paths: string[]) => (paths.length === 1 ? paths[0] : `${paths.length} 個模組檔案，例如 ${paths[0]}`);

/** 只改有給的；省略的照原來的。 */
async function reload(work: Work, changes: Partial<Pick<ModsSource, "paths" | "version">> & { community_pack?: string }): Promise<void> {
  const { desk, here, project } = work;
  try {
    const done = await desk.runJob("重新讀取模組", () => here("reload_mods", changes), "原來的譯文都還在。");
    if (work.isLeft()) kit.toast("模組讀好了", `「${project.map_name}」已經更新。`, 10);
    else {
      await dropFilter(work);
      desk.later("模組讀好了", () => showReloaded(done));
    }
  } catch (error) {
    desk.failed(work.isLeft() ? `「${project.map_name}」沒有重新讀取` : "模組沒有重新讀取", error);
  }
  await work.refresh();
}

function showReloaded(done: Reloaded): void {
  const lines = ([
    [done.added, "筆是新的。新加入的模組不會自動勾選，要翻請按「選擇模組」"], [done.changed, "筆的英文改過了，要重翻；看得到之前的譯文"],
    [done.provided, "筆改用模組或社群新附的繁中"], [done.removed, "筆已經不在模組裡，譯文先留著，裝回來就會恢復"], [done.restored, "筆恢復了之前的譯文"],
    [done.dropped, "筆還沒翻的不必翻了：已經不在模組裡，或模組自己附了繁中"],
    [done.new_terms, "個新的常用詞要確認"],
  ] as const).flatMap(([count, what]) => (count > 0 ? [kit.message("info", `${count} ${what}。`)] : []));
  const box: HTMLDialogElement = kit.dialog({
    title: "模組讀好了", calm: true, wide: done.warnings.length > 0,
    body: [...(lines.length ? lines : [kit.message("done", "模組沒有改變。")]), ...(done.warnings.length ? warned(done.warnings) : [])],
    actions: [kit.button("關閉", () => box.close())],
  });
}
