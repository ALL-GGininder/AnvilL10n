// 備份頁：備份存到哪裡、多久一次、留幾份，以及還原和換遊戲版本。
import {
  type BackupPlan, type ServerBackup, type ServerBackups, backupServer, goBackServer, pickPath, restoreServer, saveBackupPlan, serverBackups, showInFolder,
} from "../../api";
import * as kit from "../../kit";
import { changeNodes, fullName } from "./cores";
import { arrange, backUpRunning, backupWarnings, confirm, failed, job, redraw, size } from "./desk";
import type { Context, Section } from "./server";
import { CORES, reasonOf, savingText, timeText } from "./words";

const DAYS = ["日", "一", "二", "三", "四", "五", "六"];

interface Typed {
  node: HTMLElement;
  /** 重讀到的內容；不會蓋掉正在打的，和填錯還沒改好的。`null` 是用不到這一欄。 */
  show(value: string | null): void;
  /** 換頁再回來：填錯的不留。 */
  drop(): void;
}
/** 打字的一欄。離開或按 Enter 才存；填錯時說明原因。 */
function typed(
  label: string, control: HTMLElement & Pick<kit.TextControl<HTMLInputElement>, "input" | "setInvalid">,
  { fits, wrong, set, store }: { fits(text: string): boolean; wrong: string; set(text: string): void; store(text: string): void },
): Typed {
  const { input } = control;
  const problem = kit.text("", "error", { wrap: true });
  const say = (bad: boolean) => {
    problem.hidden = !bad;
    kit.setText(problem, bad ? wrong : "");
    control.setInvalid(bad ? wrong : null);
  };
  say(false);
  /** 存好的，或已經送出去存的。和它不同就是正在打。 */
  let known = input.value;
  input.addEventListener("input", () => { if (!problem.hidden) say(false); });
  input.addEventListener("change", () => {
    say(!fits(input.value));
    if (!problem.hidden || input.value === known) return;
    known = input.value;
    store(known);
  });
  return {
    node: kit.stack(kit.field(label, control), problem),
    show(value) {
      const typing = value !== null && input.value !== known && (document.activeElement === input || !problem.hidden);
      known = value ?? input.value;
      if (typing) return;
      if (value !== null) set(value);
      say(false);
    },
    drop() {
      if (problem.hidden || document.activeElement === input) return;
      set(known);
      say(false);
    },
  };
}

export function backupsSection(context: Context): Section {
  const { id, live } = context;
  const now = kit.stack();
  const plan = kit.stack();
  const list = kit.stack();
  let view: ServerBackups | null = null;

  const running = () => context.card().condition !== "stopped";
  let cancelled = false;
  const backUp = async () => {
    if (context.card().condition === "kept") {
      cancelled = false;
      try {
        await backUpRunning(context);
        kit.toast("備份好了");
      } catch (error) {
        // 自己取消的不用說明；離開之後，結果在總覽最近的事件。
        if (!cancelled && !context.left()) failed("沒有備份好", error);
      }
    } else if (await job("備份", (progress) => backupServer(id, progress))) {
      kit.toast("備份好了");
      await load();
    }
  };

  const drawNow = () => {
    const status = live.status;
    const rows: HTMLElement[] = [];
    if (view?.previous) {
      const { core, version, build } = view.previous;
      const before = fullName(core, version, build);
      rows.push(kit.message("warning", `剛換過，還沒有成功啟動過。啟動不了的話，可以連世界一起換回 ${before}。`),
        kit.button(`換回 ${before}`, () => confirm(`換回 ${before}？`, ["世界會回到換之前的樣子，之後的改變會留在改名過的資料夾裡。"], "換回去", async () => {
          if (await job("換回原來的", (progress) => goBackServer(id, progress))) { kit.toast("換回去了"); context.refresh(); await load(); }
        }), { disabled: running() }));
    }
    rows.push(...backupWarnings(status));
    if (view?.outside) rows.push(kit.message("warning", `世界「${view.world}」放在伺服器的資料夾外面。備份照樣會做，但是不能從下面的清單直接還原；要用的時候，請到「世界」頁按「加入 zip」，選那一份備份。`));
    if (status?.saving !== undefined) {
      rows.push(kit.message("info", status.state === "starting" ? `正在補做錯過的備份，${savingText(status.saving)}。做完就會啟動。` : `正在備份，${savingText(status.saving)}。玩家可以繼續玩。`), kit.progress("備份", status.saving),
        kit.button("取消備份", () => {
          cancelled = true;
          return live.ask((ask) => ({ do: "cancel_backup", id: ask })).catch((error) => { cancelled = false; failed("沒有取消", error); });
        }));
    } else rows.push(kit.button("馬上備份", backUp, { tone: "primary", disabled: context.card().condition === "kept" ? status?.state !== "running" : running() }));
    redraw(now, rows);
  };

  /** 還沒存好的有幾次。一次只存一個，後面的接著前面存好的改，才不會蓋掉。 */
  let storing = 0;
  let queue = Promise.resolve();
  /** 改了就存。會刪掉現有的備份時先問。 */
  const change = (next: Partial<BackupPlan>) => {
    const count = next.keep ?? view!.plan.keep;
    const over = count < view!.plan.keep ? tooMany(count) : 0;
    if (!over) return save(next);
    confirm(`只留 ${count} 份？`, [`現在的自動備份有 ${over} 份超過，下次自動備份時會從最舊的開始刪掉，不經過資源回收筒。`], `改成 ${count} 份`, () => save(next), () => drawPlan());
  };
  /** 每個世界只留 `keep` 份的話，會刪掉幾份。 */
  const tooMany = (keep: number) => {
    const { plan, saved } = view!;
    const counts = new Map<string, number>();
    saved.filter(({ manual, here, there }) => !manual && (plan.to === "local" ? here : there)).forEach(({ world }) => counts.set(world, (counts.get(world) ?? 0) + 1));
    return [...counts.values()].reduce((sum, count) => sum + Math.max(0, count - keep), 0);
  };
  /** 從本機改成雲端時，先問舊的要不要一起放上去。 */
  const save = (next: Partial<BackupPlan>) => {
    const olds = view!.saved.filter((saved) => saved.here && !saved.there).length;
    const store = (bring: boolean) => {
      storing++;
      queue = queue.then(async () => {
        try {
          // 另一個視窗可能剛改過別的：以現在存的為準，只換這一項。
          await saveBackupPlan(id, { ...(await serverBackups(id)).plan, ...next }, bring);
          const old = next.folder !== undefined && olds ? "以前的備份還在原來的位置，照樣可以還原" : "";
          kit.toast("已經存檔", [old, running() ? "重新啟動伺服器後生效" : ""].filter(Boolean).join("。"));
        } catch (error) { failed("沒有存檔", error); }
        if (--storing === 0) await load();
      });
    };
    if (view!.plan.to !== "local" || (next.to ?? "local") === "local" || !olds) return store(true);
    let answered = false;
    const answer = (bring: boolean) => { answered = true; box.close(); store(bring); };
    const box = kit.dialog({
      title: "舊的備份要一起放上去嗎？",
      body: [kit.text(`這個伺服器有 ${olds} 份備份只在這台電腦。放上去並確認之後，每個世界在本機只留最新的一份。`, "normal", { wrap: true }),
        kit.text("不放的會一直留在這台電腦，不會自動刪除。", "soft", { wrap: true })],
      actions: [kit.button("不要，留在本機", () => answer(false)), kit.button("一起放上去", () => answer(true), { tone: "primary" })],
      // 沒有回答就是不改，選單要換回來。
      onClose: () => { if (!answered) drawPlan(); },
    });
  };
  const pickCloud = async () => {
    const folder = await pickPath({ kind: "folder", title: "選擇雲端硬碟軟體的同步資料夾" }).catch(() => null);
    if (folder === null) return drawPlan();
    const go = () => change({ to: "cloud_folder", cloud_folder: folder });
    const { plan: { cloud_folder: before }, saved } = view!;
    const left = saved.filter(({ there }) => there).length;
    if (before === null || before === folder || !left) return go();
    confirm("換到這個同步資料夾？", [
      `之後的備份會放進 ${folder}。每個世界最新的一份，下次備份或啟動時也會放過去。`,
      `以前的 ${left} 份不會搬過去，還留在 ${before}，照樣可以還原。把它們刪掉，或停用那個帳號的話，就只剩最新的一份。`,
    ], "換過去", go, () => drawPlan());
  };

  // 這些一直用同一個，只改內容：換掉的話，打到一半的字會被瀏覽器當成打完了存起來，打開的選單也會自己關掉。
  const number = (label: string, from: number, to: number, store: (value: number) => void) => {
    const control = kit.numberField(undefined, () => {}, { min: from, max: to });
    return typed(label, control, {
      fits: (text) => /^\s*\d+\s*$/.test(text) && Number(text) >= from && Number(text) <= to, wrong: `要是 ${from} 到 ${to} 的整數。`,
      set: (text) => control.setNumber(Number(text)), store: (text) => store(Number(text)),
    });
  };
  const place = kit.dropdown([{ value: "local", label: "本機" }, { value: "cloud_folder", label: "雲端硬碟（同步資料夾）" }], "local",
    (to) => (to === "local" || view!.plan.cloud_folder ? change({ to }) : void pickCloud()));
  const about = kit.stack();
  const otherCloud = kit.button("換同步資料夾", () => pickCloud());
  const every = kit.dropdown([{ value: "off", label: "關閉" }, { value: "hours", label: "每幾小時" }, { value: "day", label: "每天" }, { value: "week", label: "每週" }, { value: "month", label: "每月" }], "day",
    (next) => change({ every: next, number: next === "hours" ? 6 : next === "week" ? 0 : 1 }));
  const hours = number("隔幾小時", 1, 1000, (value) => change({ every: "hours", number: value }));
  const weekday = kit.dropdown(DAYS.map((day, index) => ({ value: String(index), label: `星期${day}` })), "0", (next) => change({ every: "week", number: Number(next) }));
  const date = number("幾號（沒有這一天的月份改在最後一天）", 1, 31, (value) => change({ every: "month", number: value }));
  const clock = kit.textField("", () => {}, { placeholder: "04:00" });
  const at = typed("時間", clock, { fits: (text) => /^([01]\d|2[0-3]):[0-5]\d$/.test(text), wrong: "請填 00:00 到 23:59，例如 04:00。", set: clock.setValue, store: (text) => change({ at: text }) });
  const skips = kit.text("上次備份之後沒有人進來過就跳過。伺服器沒開時錯過的，下次啟動前補做。", "muted", { wrap: true });
  const keep = number("每個世界留幾份自動備份", 1, 1000, (value) => change({ keep: value }));
  const pickLocal = kit.button("換本機的備份位置", async () => {
    const next = await pickPath({ kind: "folder", title: "選擇放備份的資料夾" }).catch(() => null);
    if (next !== null) change({ folder: next });
  });
  const pickDefault = kit.button("改回預設的位置", () => change({ folder: null }));
  const [where, when] = [kit.heading("備份存到哪裡"), kit.heading("自動備份")];
  const limit = kit.text("超過時直接刪掉最舊的，不經過資源回收筒。手動備份不會自動刪除；世界換成另一個時，原來的最後一份也會另外留著。", "muted", { wrap: true });
  const drawPlan = () => {
    const { plan: current, folder, synced } = view!;
    const cloudy = current.to !== "local";
    const [hourly, weekly, monthly] = ["hours", "week", "month"].map((value) => current.every === value);
    const timed = weekly || monthly || current.every === "day";
    place.setValue(cloudy ? "cloud_folder" : "local");
    redraw(about, cloudy ? [
      kit.text(`先存在這台電腦，再放進 ${current.cloud_folder}。確認內容相同之後，每個世界在本機只留最新的一份。`, "soft", { wrap: true }),
      kit.message("info", "請用 Google 雲端硬碟電腦版、OneDrive 等軟體的資料夾。AnvilKit 只能確認已經放進資料夾，不知道那個軟體上傳完了沒有。"),
      kit.message("warning", "雲端的帳號出問題，或檔案被刪掉時，就只剩本機最新的那一份。"),
    ] : [
      kit.text(`放在 ${folder}`, "soft", { wrap: true }),
      ...(synced ? [kit.message("warning", "這個資料夾看起來會同步到雲端。只想留在這台電腦的話，請換一個位置。")] : []),
    ]);
    every.setValue(current.every);
    hours.show(hourly ? String(current.number) : null);
    weekday.setValue(String(current.number % 7));
    date.show(monthly ? String(current.number) : null);
    at.show(timed ? current.at : null);
    keep.show(String(current.keep));
    arrange(plan, [
      where, place, about, ...(cloudy ? [otherCloud] : []), pickLocal, ...(current.folder === null ? [] : [pickDefault]),
      when, every, ...(hourly ? [hours.node] : []), ...(weekly ? [weekday] : []), ...(monthly ? [date.node] : []), ...(timed ? [at.node] : []), ...(current.every === "off" ? [] : [skips]), keep.node, limit,
    ]);
  };

  /** 一律還原到目前使用的世界。它可能在另一個視窗切換過，所以問之前先重讀。 */
  const restore = async (copy: ServerBackup) => {
    const now = await serverBackups(id).catch((error) => void failed("沒有還原", error));
    if (!now || context.left()) return;
    const { world, core } = now;
    const time = timeText(copy.time);
    confirm("還原這一份備份？", [
      ...(copy.world === world ? [`目前的世界「${world}」會換成 ${time} 的樣子。`] : [
        `這是「${copy.world}」的備份，不是目前使用的「${world}」。還原之後，「${world}」裡面會變成「${copy.world}」在 ${time} 的樣子。`,
        `想還原「${copy.world}」的話，請先到「世界」頁切換過去。沒有這個世界時，先建立一個同名的，再切換。`,
      ]),
      ...(copy.core === core ? [] : [`這一份是 ${CORES[copy.core]} 做的，現在是 ${CORES[core]}。模組或外掛加的東西可能會消失。`]),
      "現在的世界不會刪掉，會改名留在伺服器的資料夾裡。",
      ...(copy.here ? [] : [`這一份只在雲端（${size(copy.size)}），可能要先等同步軟體下載。`]),
    ], "還原", async () => {
      if (await job("還原", (progress) => restoreServer(id, copy.file, world, progress))) kit.toast("還原好了", "可以啟動伺服器看看");
      await load();
    });
  };
  const drawList = () => {
    const { saved } = view!;
    list.replaceChildren(...(saved.length ? saved.map((copy) => {
      const where = copy.here && copy.there ? "兩邊" : copy.here ? "本機" : copy.there ? "雲端" : "檔案不見了";
      const path = copy.here ? copy.local : copy.there ? copy.cloud : null;
      return kit.row(
        kit.text(`${timeText(copy.time)}　${copy.world}　${copy.version}　${size(copy.size)}　${copy.manual ? "手動" : "自動"}　在${where}${copy.skipped ? `　沒有放進去：${copy.skipped.join("、")}` : ""}`, path ? "normal" : "error", { wrap: true }), kit.spacer(),
        ...(path ? [kit.button("顯示", () => showInFolder(path).catch((error) => failed("沒有開啟", error)))] : []),
        kit.button("還原", () => restore(copy), { disabled: !path || running() }));
    }) : [kit.text("還沒有備份", "muted")]),
    ...(running() && saved.length ? [kit.text("要還原的話，請先停止伺服器。", "soft")] : []),
    ...(view!.core === "paper" ? [
      kit.text("只備份目前使用的世界，和它的地獄、終界。外掛另外開的世界，和外掛自己的資料（plugins 資料夾），不在備份裡。", "muted", { wrap: true }),
      kit.text("Paper 的備份可能有三個世界資料夾，不能直接當單人世界用。", "muted", { wrap: true }),
    ] : []),
    ...changeNodes(context, view!, running(), load));
  };

  let turn = 0;
  const load = async () => {
    const mine = ++turn;
    try {
      const next = await serverBackups(id);
      // 還有沒存好的：存好之後會再讀一次。晚到的是舊的，不能拿來接著改。
      if (storing || mine !== turn) return;
      view = next;
      drawNow();
      drawPlan();
      drawList();
    } catch (error) { now.replaceChildren(kit.message("error", reasonOf(error))); }
  };
  // 打開這一頁時可能已經在備份。
  let saving = live.status?.saving !== undefined;
  live.onStatus(() => {
    drawNow();
    const busy = live.status?.saving !== undefined;
    if (saving && !busy) void load();
    saving = busy;
  });
  context.onChange(() => void load());
  return { node: kit.scrollArea("備份", now, plan, kit.heading("備份清單"), list), shown: () => { [hours, date, at, keep].forEach((one) => one.drop()); void load(); } };
}
