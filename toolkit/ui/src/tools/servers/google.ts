// 備份頁裡和 Google 帳號有關的部分：連結、中斷、上傳的進度。
import { type ServerBackups, type ServerRefusal, cancelServer, linkGoogle, showGooglePage, unlinkGoogle, uploadServer } from "../../api";
import * as kit from "../../kit";
import { confirm, failed, size } from "./desk";

const page = (which: "permissions" | "privacy") => showGooglePage(which).catch((error) => failed("沒有開啟", error));

/** 先說清楚 AnvilKit 看得到什麼，再開啟瀏覽器登入。連結好了才呼叫 `onDone`。 */
export function askToLink(onDone: () => unknown): void {
  const box = kit.dialog({
    title: "連結 Google 帳號",
    body: [
      kit.text("會開啟瀏覽器，在 Google 的頁面登入並決定要不要允許。AnvilKit 看不到你的密碼。", "normal", { wrap: true }),
      kit.text("AnvilKit 只看得到自己放上去的備份，看不到你雲端硬碟裡的其他檔案。備份直接傳到你的 Google 雲端硬碟，不經過作者。", "normal", { wrap: true }),
      kit.text("這台電腦上全部的伺服器共用這個帳號，隨時可以中斷連結。", "soft", { wrap: true }),
      kit.button("隱私權說明", () => page("privacy")),
    ],
    actions: [kit.button("取消", () => box.close()), kit.button("開啟瀏覽器登入", () => { box.close(); void link(onDone); }, { tone: "primary" })],
  });
}

async function link(onDone: () => unknown): Promise<void> {
  let done = false;
  const cancel = () => { if (!done) void cancelServer(); };
  const box = kit.dialog({
    title: "等你在瀏覽器裡登入",
    body: [kit.text("登入並允許之後，這裡會自己繼續。沒有看到瀏覽器時，請看工作列。五分鐘內沒有完成就會放棄。", "normal", { wrap: true })],
    actions: [kit.button("取消", () => box.close())], calm: true, onClose: cancel,
  });
  try {
    await linkGoogle();
    done = true;
    box.close();
    kit.toast("連結好了");
    await onDone();
  } catch (error) {
    done = true;
    box.close();
    if ((error as ServerRefusal).kind !== "cancelled") failed("沒有連結", error);
  }
}

function unlink(onDone: () => unknown): void {
  confirm("中斷和 Google 的連結？", [
    "這台電腦上全部的伺服器都會停止上傳。之後的備份留在這台電腦，不會自動刪除。",
    "已經在 Google 雲端硬碟裡的備份不會刪除，但要重新連結才能從這裡還原。",
  ], "中斷連結", async () => {
    try {
      if (await unlinkGoogle()) kit.toast("已經中斷連結");
      else {
        const box = kit.dialog({
          title: "還差一步",
          body: [kit.message("warning", "這台電腦上的授權刪掉了，但沒有聯絡到 Google。請到 Google 帳號的頁面，自己移除 AnvilKit。")],
          actions: [kit.button("開啟 Google 帳號的頁面", () => page("permissions")), kit.button("知道了", () => box.close())],
        });
      }
    } catch (error) { failed("沒有中斷連結", error); }
    await onDone();
  });
}

/** 選了 Google 時，「備份存到哪裡」下面的說明。 */
export function googlePlan({ google }: ServerBackups, reload: () => unknown): HTMLElement[] {
  const account = google?.account;
  if (!google) return [kit.message("error", "這一版 AnvilKit 不能直接上傳到 Google。備份先留在這台電腦，不會自動刪除。請改選別的位置，或換成官方的版本。")];
  if (!account || account.revoked) {
    return [
      kit.message("warning", `${account ? "Google 的授權已經失效" : "還沒有連結 Google 帳號"}。備份先留在這台電腦，不會自動刪除；連結之後會接著上傳。`),
      kit.button("連結 Google 帳號", () => askToLink(reload), { tone: "primary" }),
    ];
  }
  return [
    kit.text(`先存在這台電腦，再上傳到 ${account.email || account.name} 的 Google 雲端硬碟，放在「AnvilKit 備份」。Google 確認內容相同之後，每個世界在本機只留最新的一份。`, "soft", { wrap: true }),
    kit.message("warning", "帳號出問題，或雲端的檔案被刪掉時，就只剩本機最新的那一份。"),
    kit.row(kit.button("中斷連結", () => unlink(reload)), kit.button("隱私權說明", () => page("privacy"))),
  ];
}

/** 正在上傳，或還有沒放上去的。 */
export function uploadRows(id: string, { plan, google, uploading, waiting, trouble }: ServerBackups, reload: () => unknown): HTMLElement[] {
  if (plan.to !== "google" || !google?.account || google.account.revoked) return [];
  const turn = (on: boolean) => uploadServer(id, on).catch((error) => failed(on ? "沒有開始上傳" : "沒有停下來", error)).then(reload);
  if (uploading) {
    const percent = Math.floor(100 * (uploading.done / (uploading.total || 1)));
    return [
      kit.message("info", `正在上傳到 Google，${percent}%（${size(uploading.done)}／${size(uploading.total)}）。可以關掉 AnvilKit 或停止伺服器，不影響上傳。`),
      kit.progress("上傳到 Google", percent),
      kit.button("停止上傳", () => turn(false)),
    ];
  }
  if (!waiting) return [];
  return [
    kit.message("warning", `有 ${waiting} 份還沒放到 Google${trouble ? `（${trouble}）` : ""}。本機的都留著，下次備份或啟動時會再試。`),
    kit.button("現在上傳", () => turn(true)),
  ];
}
