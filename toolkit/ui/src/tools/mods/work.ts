// 模組翻譯在主要畫面裡專用的部分：步驟說明、只看一個模組、重新讀取的提醒、建立資源包。
import { pickPath, showInFolder } from "../../api";
import * as kit from "../../kit";
import type { ModItem, Packed } from "../shared/translate/component";
import type { Desk } from "../shared/translate/dialogs";
import type { Flavor, Work } from "../shared/translate/screen";
import { nowWorking } from "./arrive";
import { modsDialog } from "./mods";
import { reloadDialog } from "./reload";
import { fresh } from "./start";

/** 目前只看哪個模組的文字。 */
const only = new WeakMap<Work, { mod: ModItem | null; draw: () => void }>();

const showOnly = (work: Work, mod: ModItem | null) => {
  const filter = only.get(work)!;
  if (mod === null && filter.mod === null) return;
  filter.mod = mod;
  filter.draw();
  work.show("all", mod?.id ?? null);
};
/** 只看的那個模組移除了，或不再勾選：換回全部，不然清單會是空的。 */
export async function dropFilter(work: Work): Promise<void> {
  const mod = only.get(work)?.mod;
  if (!mod) return;
  const { items } = await work.here("list_mods", { query: mod.id, limit: 500 });
  if (!items.some(({ id, chosen }) => id === mod.id && chosen)) showOnly(work, null);
}
const choose = (work: Work) => work.act("不能選擇模組", () => modsDialog(work, (mod) => showOnly(work, mod), () => dropFilter(work)));
const reload = (work: Work) => work.act("不能重新讀取", () => reloadDialog(work));
const skipTerms = (work: Work) => work.desk.ask("略過常用詞？", "沒確認的常用詞都不用，直接翻其他文字。同一個英文字在不同地方，可能會翻得不一樣。", "略過",
  () => void work.act("沒有略過", () => work.here("skip_terms", {})));

async function build(work: Work): Promise<void> {
  const { desk, here, file, project } = work;
  try {
    const path = await pickPath({ kind: "save", title: "資源包要存在哪裡（遊戲的 resourcepacks 資料夾）", name: `${file}-繁中.zip`, extensions: ["zip"] });
    if (path === null) return;
    // 選到已有的檔案時，Windows 的視窗已經問過要不要取代。
    const done = await desk.runJob("建立資源包", () => here("build_pack", { path, replace: true }), "原來的資源包沒有改變。");
    if (work.isLeft()) kit.toast("資源包做好了", `「${project.map_name}」存在 ${done.path}`, 10);
    else desk.later("資源包做好了", () => packedDialog(desk, done));
  } catch (error) {
    desk.failed("資源包沒有建立", error);
  }
  await work.refresh();
}

function packedDialog(desk: Desk, { path, mods, entries, untranslated }: Packed): void {
  const box: HTMLDialogElement = kit.dialog({
    title: "資源包做好了", calm: true,
    body: [
      kit.message("done", `${mods} 個模組，${entries} 筆譯文。`), kit.text(path, "soft", { wrap: true }),
      ...(untranslated > 0 ? [kit.message("warning", `還有 ${untranslated} 筆沒翻好，遊戲裡會顯示英文。之後翻好再建立一次就好。`)] : []),
      ...["1. 把檔案放進遊戲的 resourcepacks 資料夾。", "2. 在遊戲的「選項」→「資源包」裡啟用。", "3. 語言選「繁體中文（台灣）」。"].map((line) => kit.text(line, "soft", { wrap: true })),
    ],
    actions: [kit.button("在資料夾中顯示", () => void showInFolder(path).catch((error) => desk.failed("不能顯示", error))), kit.button("關閉", () => box.close())],
  });
}

export const modsFlavor: Flavor = {
  tools(work, { onChoose }) {
    nowWorking(work);
    return [kit.button("換專案", () => work.leaving(onChoose)), kit.button("選擇模組", () => choose(work)), kit.button("重新讀取", () => reload(work))];
  },

  step(work, { stage, counts, person, names, estimate = 0 }) {
    if (counts.total === 0) {
      return [kit.message("info", "先選要翻譯的模組。沒選的不會翻，也不會送給 AI。"), kit.spacer(), kit.button("選擇模組", () => choose(work), { tone: "primary" })];
    }
    const skip = kit.button("略過常用詞", () => skipTerms(work));
    const waiting = person + counts.failed;
    return {
      names: () => [kit.message("info", `先翻常用詞（還差 ${names.total - names.confirmed} 個確認），其他文字會參考它們。`), kit.spacer(), skip],
      waiting_for_person: () => [kit.message("warning", person > 0 ? "有些常用詞 Agent 翻不好，請自己填譯名，或略過。" : "常用詞都翻好了。確認之後，才會翻其他文字。"), kit.spacer(),
        ...(work.view() === "names" ? [] : [kit.button("看常用詞", () => work.show("names"))]), skip, kit.button("全部確認", () => work.confirmAll(), { tone: "primary" })],
      text: () => [kit.message("info", `正在翻其他文字，還有 ${counts.pending} 筆${estimate ? `，AI 大約要 ${estimate} 批` : ""}。`)],
      done: () => [waiting > 0 ? kit.message("warning", `Agent 能翻的都翻好了，還有 ${waiting} 筆要由你決定。`) : kit.message("done", "都翻好了，可以建立資源包。")],
    }[stage]();
  },

  notes(work) {
    const filtered = kit.el("div");
    const filter = {
      mod: null as ModItem | null,
      draw() {
        filtered.replaceChildren(...(filter.mod === null ? [] : [kit.row(kit.message("info", `只看「${filter.mod.name}」的文字。`), kit.spacer(), kit.button("看全部", () => {
          showOnly(work, null);
        }))]));
      },
    };
    only.set(work, filter);

    /** 模組改變了，還沒重新讀取。進來時看一次，之後每次切回這個視窗再看。 */
    const reminder = kit.el("div");
    /** 切回視窗時看不到這一頁，等切回來再看。 */
    let later = false;
    const look = async () => {
      if (work.isLeft()) return removeEventListener("focus", look);
      later = work.isAway();
      if (later || work.desk.runningJob()) return;
      const changed = (await work.here("mods_source", {}).catch(() => null))?.outdated ?? false;
      if (changed === (reminder.childElementCount > 0)) return;
      reminder.replaceChildren(...(changed ? [kit.row(kit.message("info", "模組有變動，重新讀取之後才會更新清單。"), kit.spacer(), kit.button("重新讀取", () => reload(work)))] : []));
    };
    addEventListener("focus", look);
    let revision = -1;
    return {
      nodes: [reminder, filtered],
      draw(now) {
        const isNew = now.revision !== revision;
        if (isNew || later) void look();
        if (!isNew) return;
        revision = now.revision;
        if (fresh.delete(work.project.name)) void choose(work);
      },
    };
  },

  side: (work) => [kit.button("還原", () => restore(work))],

  main: (work) => kit.button("建立資源包", () => build(work), { tone: "primary" }),
};

const restore = (work: Work) => work.act("不能還原", async () => {
  const { desk, here, project } = work;
  const { snapshots } = await here("list_snapshots", {});
  if (work.isLeft()) return;
  desk.snapshotsDialog(snapshots, ({ id }) => void (async () => {
    try {
      await desk.runJob("還原", () => here("restore", { id }), "目前的譯文沒有改變。");
      if (work.isLeft()) kit.toast("已還原", `「${project.map_name}」換回之前的狀態了。`, 10);
      else {
        await dropFilter(work);
        kit.toast("已還原", "要用這些譯文，請再建立一次資源包。", 10);
      }
    } catch (error) {
      desk.failed(work.isLeft() ? `「${project.map_name}」沒有還原` : "沒有還原", error);
    }
    await work.refresh();
  })());
});
