// 備份頁：備份存到哪裡、多久一次、留幾份，以及還原和換遊戲版本。
import { Channel } from "@tauri-apps/api/core";
import {
  type BackupPlan, type ServerBackups, type ServerDoing, type ServerRefusal, backupServer, cancelServer, goBackServer, newerVersions, pickPath, restoreServer, saveBackupPlan, serverBackups, showInFolder, upgradeServer,
} from "../../api";
import * as kit from "../../kit";
import { confirm, failed } from "./desk";
import type { Context, Section } from "./server";
import { reasonOf, timeText } from "./words";

const DAYS = ["日", "一", "二", "三", "四", "五", "六"];
export const size = (bytes: number) => (bytes >= 1e9 ? `${(bytes / 1e9).toFixed(1)} GB` : `${Math.max(0.1, bytes / 1e6).toFixed(1)} MB`);

function doingText(doing: ServerDoing): [string, number] {
  const percent = "total" in doing ? 100 * (doing.done / (doing.total || 1)) : 0;
  switch (doing.step) {
    case "backup": return [`正在備份（${size(doing.done)}／${size(doing.total)}）`, percent];
    case "restore": return [`正在還原（${size(doing.done)}／${size(doing.total)}）`, percent];
    case "import": return [`正在複製（${size(doing.done)}／${size(doing.total)}）`, percent];
    case "jar": return ["正在下載伺服器", percent];
    case "java": return ["正在下載 Java", percent];
    default: return ["準備中", 0];
  }
}

/** 需要一段時間、可以取消的工作。做完傳回 `true`；取消或失敗是 `false`，失敗會說明。 */
export async function job(title: string, run: (progress: Channel<ServerDoing>) => Promise<unknown>): Promise<boolean> {
  const label = kit.text("準備中", "normal", { wrap: true });
  const bar = kit.progress(title, 0);
  let done = false;
  const cancel = kit.button("取消", () => { cancel.disabled = true; void cancelServer(); });
  const show = () => kit.dialog({ title, body: [label, bar], actions: [cancel], calm: true, onClose: () => { if (!done) { void cancelServer(); box = show(); cancel.disabled = true; } } });
  let box = show();
  const progress = new Channel<ServerDoing>();
  progress.onmessage = (doing) => {
    const [words, percent] = doingText(doing);
    kit.setText(label, words);
    bar.value = percent;
  };
  try {
    await run(progress);
    return true;
  } catch (error) {
    if ((error as ServerRefusal).kind !== "cancelled") setTimeout(() => failed(`沒有做完：${title}`, error));
    return false;
  } finally {
    done = true;
    box.close();
  }
}

export function backupsSection(context: Context): Section {
  const { id, live } = context;
  const now = kit.stack();
  const plan = kit.stack();
  const list = kit.stack();
  const node = kit.scrollArea("備份", now, plan, kit.text("備份清單", "warning"), list);
  let view: ServerBackups | null = null;

  const running = () => context.card().condition !== "stopped";
  const backUp = async () => {
    if (context.card().condition === "kept") {
      await live.ask((ask) => ({ do: "backup", id: ask })).catch((error) => failed("沒有備份", error));
    } else if (await job("備份", (progress) => backupServer(id, progress))) {
      kit.toast("備份好了");
      await load();
    }
  };

  const drawNow = () => {
    const status = live.status;
    const rows: HTMLElement[] = [];
    if (view?.previous) {
      rows.push(kit.message("warning", `剛換了版本，還沒有成功啟動過。啟動不了的話，可以連世界一起換回 ${view.previous}。`),
        kit.button(`換回 ${view.previous}`, () => confirm(`換回 ${view!.previous}？`, ["世界會回到換版本之前的樣子，之後的改變會留在改名過的資料夾裡。"], "換回去", async () => {
          if (await job("換回原來的版本", (progress) => goBackServer(id, progress))) { kit.toast("換回去了"); context.refresh(); await load(); }
        }), { disabled: running() }));
    }
    if (status?.autosave_off) rows.push(kit.message("error", "備份之後，沒有收到自動存檔已經恢復的確認。AnvilKit 會一直重試；停止伺服器時照樣會存檔。"));
    if (status?.not_in_cloud) rows.push(kit.message("warning", `有 ${status.not_in_cloud} 份還沒放到雲端，下次備份或啟動時再試。本機的都留著。`));
    if (status?.saving !== undefined) {
      rows.push(kit.message("info", `正在備份，${status.saving}%。玩家可以繼續玩。`), kit.progress("備份", status.saving),
        kit.button("取消備份", () => live.ask((ask) => ({ do: "cancel_backup", id: ask })).catch((error) => failed("沒有取消", error))));
    } else rows.push(kit.button("馬上備份", backUp, { tone: "primary", disabled: context.card().condition === "kept" ? status?.state !== "running" : running() }));
    now.replaceChildren(...rows);
  };

  /** 改了就存。從本機改成雲端時，先問舊的要不要一起放上去。 */
  const change = async (next: BackupPlan) => {
    const store = async (bring: boolean) => {
      try { await saveBackupPlan(id, next, bring); } catch (error) { failed("沒有存檔", error); }
      if (running()) kit.toast("已經存檔", "重新啟動伺服器後生效");
      await load();
    };
    const olds = view!.saved.filter((saved) => saved.here && !saved.there).length;
    if (view!.plan.to !== "local" || next.to === "local" || !olds) return store(true);
    const box = kit.dialog({
      title: "舊的備份要一起放上去嗎？",
      body: [kit.text(`這個伺服器有 ${olds} 份備份只在這台電腦。放上去並確認之後，每個世界在本機只留最新的一份。`, "normal", { wrap: true }),
        kit.text("不放的會一直留在這台電腦，不會自動刪除。", "soft", { wrap: true })],
      actions: [kit.button("不要，留在本機", () => { box.close(); void store(false); }), kit.button("一起放上去", () => { box.close(); void store(true); }, { tone: "primary" })],
    });
  };
  const pickCloud = async () => {
    const folder = await pickPath({ kind: "folder", title: "選擇雲端硬碟軟體的同步資料夾" }).catch(() => null);
    if (folder !== null) await change({ ...view!.plan, to: "cloud_folder", cloud_folder: folder });
  };

  const drawPlan = () => {
    const { plan: current, folder, synced } = view!;
    const set = (next: Partial<BackupPlan>) => void change({ ...current, ...next });
    const every = current.every;
    const number = (label: string, value: number, from: number, to: number, key: "number" | "keep") => {
      const node = kit.numberField(value, () => {}, { min: from, max: to });
      node.input.addEventListener("change", () => {
        const next = Number(node.input.value);
        if (Number.isInteger(next) && next >= from && next <= to) set({ [key]: next });
        else node.setInvalid(`要是 ${from} 到 ${to} 的整數`);
      });
      return kit.field(label, node);
    };
    const at = kit.textField(current.at, () => {}, { placeholder: "04:00" });
    at.input.addEventListener("change", () => {
      if (/^([01]\d|2[0-3]):[0-5]\d$/.test(at.input.value)) set({ at: at.input.value });
      else at.setInvalid("請填 00:00 到 23:59");
    });
    plan.replaceChildren(
      kit.text("備份存到哪裡", "warning"),
      kit.dropdown([{ value: "local", label: "本機" }, { value: "cloud_folder", label: "雲端硬碟（同步資料夾）" }], current.to === "local" ? "local" : "cloud_folder",
        (to) => (to === "local" ? set({ to }) : current.cloud_folder ? set({ to }) : void pickCloud())),
      ...(current.to === "local" ? [
        kit.text(`放在 ${folder}`, "soft", { wrap: true }),
        ...(synced ? [kit.message("warning", "這個資料夾看起來會同步到雲端。只想留在這台電腦的話，請換一個位置。")] : []),
      ] : [
        kit.text(`先存在這台電腦，再放進 ${current.cloud_folder}。確認內容相同之後，每個世界在本機只留最新的一份。`, "soft", { wrap: true }),
        kit.message("info", "請用 Google 雲端硬碟電腦版、OneDrive 等軟體的資料夾。AnvilKit 只能確認已經放進資料夾，不知道那個軟體上傳完了沒有。"),
        kit.message("warning", "雲端的帳號出問題，或檔案被刪掉時，就只剩本機最新的那一份。"),
        kit.button("換同步資料夾", pickCloud),
      ]),
      kit.button("換本機的備份位置", async () => {
        const next = await pickPath({ kind: "folder", title: "選擇放備份的資料夾" }).catch(() => null);
        if (next !== null) set({ folder: next });
      }),
      kit.text("自動備份", "warning"),
      kit.dropdown([{ value: "off", label: "關閉" }, { value: "hours", label: "每幾小時" }, { value: "day", label: "每天" }, { value: "week", label: "每週" }, { value: "month", label: "每月" }], every,
        (next) => set({ every: next, number: next === "hours" ? 6 : next === "week" ? 0 : 1 })),
      ...(every === "hours" ? [number("隔幾小時", current.number, 1, 1000, "number")] : []),
      ...(every === "week" ? [kit.dropdown(DAYS.map((day, index) => ({ value: String(index), label: `星期${day}` })), String(current.number % 7), (next) => set({ number: Number(next) }))] : []),
      ...(every === "month" ? [number("幾號（沒有這一天的月份改在最後一天）", current.number, 1, 31, "number")] : []),
      ...(["day", "week", "month"].includes(every) ? [kit.field("時間", at)] : []),
      ...(every === "off" ? [] : [kit.text("上次備份之後沒有人進來過就跳過。伺服器沒開時錯過的，下次啟動前補做。", "muted", { wrap: true })]),
      number("每個世界留幾份自動備份", current.keep, 1, 1000, "keep"),
      kit.text("超過時直接刪掉最舊的，不經過資源回收筒。手動備份不會自動刪除。", "muted", { wrap: true }));
  };

  const drawList = () => {
    const { saved, world } = view!;
    list.replaceChildren(...(saved.length ? saved.map((copy) => {
      const where = copy.here && copy.there ? "兩邊" : copy.here ? "本機" : copy.there ? "雲端" : "檔案不見了";
      const path = copy.here ? copy.local : copy.there ? copy.cloud : null;
      return kit.row(
        kit.text(`${timeText(copy.time)}　${copy.world}　${copy.version}　${size(copy.size)}　${copy.manual ? "手動" : "自動"}　在${where}`, path ? "normal" : "error", { wrap: true }), kit.spacer(),
        ...(path ? [kit.button("顯示", () => showInFolder(path).catch((error) => failed("沒有開啟", error)))] : []),
        kit.button("還原", () => confirm("還原這一份備份？", [
          `目前的世界「${world}」會換成 ${timeText(copy.time)} 的樣子。`,
          "現在的世界不會刪掉，會改名留在伺服器的資料夾裡。",
          ...(copy.here ? [] : [`這一份只在雲端（${size(copy.size)}），可能要先等同步軟體下載。`]),
        ], "還原", async () => {
          if (await job("還原", (progress) => restoreServer(id, copy.file, progress))) kit.toast("還原好了", "可以啟動伺服器看看");
          await load();
        }), { disabled: !path || running() }));
    }) : [kit.text("還沒有備份", "muted")]),
    ...(running() && saved.length ? [kit.text("要還原的話，請先停止伺服器。", "soft")] : []),
    kit.text("換遊戲版本", "warning"),
    kit.text("換之前一定會先備份。世界換到新版之後就回不去，只能用備份。", "soft", { wrap: true }),
    kit.button("換成新的版本", upgrade, { disabled: running() || view!.previous !== null }));
  };

  const upgrade = async () => {
    let versions: string[];
    try { versions = await newerVersions(id); } catch (error) { return failed("查不到有哪些版本", error); }
    if (!versions.length) return kit.toast("已經是最新的版本");
    let version = versions[0];
    const box = kit.dialog({
      title: "換遊戲版本",
      body: [kit.dropdown(versions.map((value) => ({ value, label: value })), version, (next) => { version = next; }, "換成："),
        kit.message("warning", `會先備份，再從 ${context.card().version} 換過去。世界升級之後不能再用舊版開啟。`),
        kit.text("朋友也要用相同的遊戲版本才進得來。", "soft", { wrap: true })],
      actions: [kit.button("取消", () => box.close()), kit.button("備份並更換", async () => {
        box.close();
        if (await job("換遊戲版本", (progress) => upgradeServer(id, version, progress))) kit.toast("換好了", "請啟動一次，確認世界沒有問題");
        context.refresh();
        await load();
      }, { tone: "primary" })],
    });
  };

  const load = async () => {
    try {
      view = await serverBackups(id);
      drawNow();
      drawPlan();
      drawList();
    } catch (error) { now.replaceChildren(kit.message("error", reasonOf(error))); }
  };
  let saving = false;
  live.onStatus(() => {
    drawNow();
    const busy = live.status?.saving !== undefined;
    if (saving && !busy) void load();
    saving = busy;
  });
  context.onChange(() => void load());
  return { node, shown: () => void load() };
}
