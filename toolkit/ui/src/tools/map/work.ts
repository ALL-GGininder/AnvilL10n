// 地圖翻譯在主要畫面裡專用的部分：建立中文地圖、檢查、匯出、還原、補上顏色。
import { pickPath } from "../../api";
import * as kit from "../../kit";
import type { Built, Counts, Job, Leftover, Progress } from "../shared/translate/component";
import type { Flavor, Work } from "../shared/translate/screen";
import { buildDialog, builtDialog, checkedDialog, exportedDialog } from "./dialogs";
import { settingsDialog } from "./settings";

/** 三個地方都要用：下方的按鈕、上方的「匯出地圖」，和還原沒做完時的提醒。 */
function actionsOf(work: Work) {
  const { desk, project, file, here, act, refresh } = work;
  /** 最近一次問到的；和其他進度分開記，因為它變的時候版本不一定會變。 */
  const now: { restoring: Progress["unfinished_restore"] } = { restoring: null };

  const exportMap = async () => {
    try {
      const zip = project.form !== "folder";
      const path = await pickPath({ kind: "save", title: "匯出中文地圖", name: `${file}-中文${zip ? ".zip" : ""}`, ...(zip ? { extensions: ["zip"] } : {}) });
      if (path === null) return;
      // 選到已有的檔案時，Windows 的視窗已經問過要不要取代。
      exportedDialog(desk, await desk.runJob("匯出地圖", () => here("export", zip ? { path, replace: true } : { path })));
    } catch (error) {
      desk.failed("地圖沒有匯出", error);
    }
  };
  /**
   * `building`：建立時 Agent 可能還在翻，做完才問筆數的話，會和寫進去的對不起來，所以先問。還原會換掉譯文，做完才問。
   * `partial`：只選了一部分的項目。
   */
  const built = async (title: string, start: () => Promise<Job<Built>>, { building = false, partial = false } = {}): Promise<void> => {
    try {
      const ask = async (): Promise<Counts | undefined> => (await here("progress", {}).catch(() => null))?.counts;
      const before = building ? await ask() : undefined;
      let leftovers: Leftover[] | null = null;
      // 大地圖要找好幾秒，所以進度留在畫面上。找不到清單不影響已經做好的成品。
      const list = async () => { leftovers = work.isLeft() ? null : await here("check", {}).then((found) => found.leftovers).catch(() => null); };
      const result = await desk.runJob(title, start, "原來的中文地圖沒有改變。", { step: "整理殘留英文清單", run: list });
      // 已經換到別張地圖：匯出會變成那一張，所以只通知。
      if (work.isLeft()) kit.toast(`${title}：完成`, `「${project.map_name}」已經做好，換回這張地圖就可以匯出。`, 10);
      else {
        const counts = before ?? await ask();
        builtDialog(desk, `${title}：完成`, { result, leftovers, counts, partial }, () => void exportMap());
      }
    } catch (error) {
      desk.failed(work.isLeft() ? `「${project.map_name}」${title}：沒有完成` : `${title}：沒有完成`, error);
    }
    await refresh();
  };
  const build = () => work.act("不能建立", async () => {
    // 打好字直接按這裡時，那一筆正在存。
    if (!(await work.saved()) || work.isLeft()) return;
    const { counts } = await here("progress", {});
    if (work.isLeft()) return;
    const unfinished = Boolean(now.restoring?.batches);
    buildDialog(desk, counts, unfinished,
      (batches, partial) => void built("建立中文地圖", () => here("build", batches ? { batches } : {}), { building: !unfinished, partial }));
  });
  const restore = () => act("不能還原", async () => {
    const { snapshots } = await here("list_snapshots", {});
    if (work.isLeft()) return;
    desk.snapshotsDialog(snapshots, ({ id }) => void built("還原", () => here("restore", { id })));
  });
  const finish = () => built("還原", () => here("build", {}));
  return { now, exportMap, build, restore, finish };
}

const made = new WeakMap<Work, ReturnType<typeof actionsOf>>();
const of = (work: Work) => {
  const found = made.get(work) ?? actionsOf(work);
  made.set(work, found);
  return found;
};

export const mapFlavor: Flavor = {
  tools: (work, { onChoose, onRestart }) => [
    kit.button("換地圖", () => work.leaving(onChoose)), kit.button("匯出地圖", () => of(work).exportMap()),
    kit.button("設定", () => settingsDialog(work.desk, onRestart, work.setFont)),
  ],

  step(work, { stage, counts, person, names }) {
    const waiting = person + counts.failed;
    const hidden = counts.hidden ?? 0;
    return {
      names: () => [kit.message("info", `先翻名稱（還差 ${names.total - names.confirmed} 個確認）。可以交給 Agent，也可以自己填。`)],
      waiting_for_person: () => [kit.message("warning", person > 0 ? "有些名稱 Agent 翻不好，請自己填譯名。全部確認之後才會翻其他文字。" : "名稱都翻好了。確認之後，Agent 才會翻其他文字。"),
        ...(work.view() === "names" ? [] : [kit.button("看名稱", () => work.show("names"))]), kit.button("全部確認", () => work.confirmAll(), { tone: "primary" })],
      text: () => [kit.message("info", `正在翻其他文字，還有 ${counts.pending} 筆。`)],
      done: () => [
        waiting > 0 ? kit.message("warning", `Agent 能翻的都翻好了，還有 ${waiting} 筆要由你決定${hidden ? `，另外 ${hidden} 筆含有玩家名稱，要自己填` : ""}。`)
          : hidden > 0 ? kit.message("warning", `其他的都翻好了。${hidden} 筆含有玩家名稱，沒有送給 AI，不自己填就會保留英文。`)
            : kit.message("done", "都翻好了，可以建立中文地圖。"),
        ...(hidden > 0 && work.view() !== "hidden" ? [kit.spacer(), kit.button("看這幾筆", () => work.show("hidden"))] : []),
      ],
    }[stage]();
  },

  notes(work) {
    const { desk, project, here } = work;
    const { now, finish, restore } = of(work);
    /** 還原沒做完時提醒，關掉主程式再開也看得到。 */
    const reminder = kit.el("div");
    let reminded = "null";
    const drawRestoring = () => {
      // 還原正在執行時也會有這個值，這時不是沒做完。
      const shown = desk.runningJob() ? null : now.restoring;
      if (JSON.stringify(shown) === reminded) return;
      reminded = JSON.stringify(shown);
      reminder.replaceChildren(...(shown === null ? [] : [kit.row(...(shown.batches
        ? [kit.message("warning", "上次的還原還沒做完：譯文換回去了，中文地圖還是舊的。"), kit.spacer(), kit.button("做完還原", finish)]
        : [kit.message("warning", "上次的還原沒有做完，用的那份紀錄也損壞了。請另選一份還原。"), kit.spacer(), kit.button("選一份還原", restore)]))]));
    };
    /** 舊的地圖沒有顏色資料，按一下就能補上。 */
    const colors = kit.el("div");
    const drawColors = (isMissing: boolean) => {
      if (!isMissing || desk.runningJob()) return colors.replaceChildren();
      if (colors.childElementCount > 0) return;
      colors.replaceChildren(kit.row(kit.message("info", "這張地圖還沒有顏色資料。補上之後才看得到顏色，名稱的樣式也分配得比較準。"), kit.spacer(), kit.button("補上顏色", addColors)));
    };
    const addColors = async () => {
      try {
        await desk.runJob("補上顏色", () => here("add_styles", {}), "譯文沒有改變。");
        // 已經換到別張地圖時，要說清楚是哪一張。
        if (work.isLeft()) kit.toast("顏色已補上", `「${project.map_name}」的譯文沒有改變。`, 10);
        else kit.toast("顏色已補上", "譯文沒有改變。");
      } catch (error) {
        desk.failed(work.isLeft() ? `「${project.map_name}」沒有補上顏色` : "沒有補上顏色", error);
      }
      await work.refresh();
    };
    return {
      nodes: [reminder, colors],
      draw({ unfinished_restore, styles }) {
        now.restoring = unfinished_restore;
        drawRestoring();
        drawColors(styles === "missing");
      },
    };
  },

  side(work) {
    /** 大地圖要檢查好幾秒，按鈕上要看得出正在做。 */
    const checker = kit.button("檢查", async () => {
      const say = (label: string) => kit.setText(checker.querySelector<HTMLElement>(".t")!, label);
      say("檢查中…");
      await work.act("沒有檢查", async () => {
        const result = await work.here("check", {});
        if (!work.isLeft()) checkedDialog(work.desk, result);
      });
      say("檢查");
    });
    return [checker, kit.button("還原", of(work).restore)];
  },

  main: (work) => kit.button("建立中文地圖", of(work).build, { tone: "primary" }),
};
