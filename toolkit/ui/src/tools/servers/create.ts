// 建立伺服器、匯入現有的伺服器。
import { Channel } from "@tauri-apps/api/core";
import { type ServerRefusal, type ServerStep, adoptServer, cancelServer, createServer, pickPath, serverChoices } from "../../api";
import * as kit from "../../kit";
import { failed } from "./desk";
import { reasonOf } from "./words";

const megabytes = (bytes: number) => Math.round(bytes / 1e6);

/** 做到哪裡，以及大約百分之幾。 */
function stepText(step: ServerStep): [string, number] {
  switch (step.step) {
    case "list": return ["正在看有哪些檔案", 0];
    case "jar": return [`正在下載伺服器（${megabytes(step.done)}／${megabytes(step.total)} MB）`, 5 + 45 * (step.done / (step.total || 1))];
    case "java": return [`正在下載 Java（${megabytes(step.done)}／${megabytes(step.total)} MB）`, 50 + 35 * (step.done / (step.total || 1))];
    case "settings": return ["正在產生設定檔", 90];
  }
}

export interface CreateParts {
  onDone(id: string): void;
  onBack(): void;
}

/** 填資料的一頁。會連到 Mojang 看有哪些版本。 */
export async function createPage(panel: HTMLElement, { onDone, onBack }: CreateParts): Promise<void> {
  panel.replaceChildren(kit.page(kit.message("info", "正在向 Mojang 查有哪些版本…")));
  let choices;
  try {
    choices = await serverChoices();
  } catch (error) {
    panel.replaceChildren(kit.page(kit.message("error", reasonOf(error)),
      kit.button("再試一次", () => createPage(panel, { onDone, onBack }), { tone: "primary" }), kit.button("返回", onBack)));
    return;
  }
  let [name, version, memory] = ["我的伺服器", choices.versions[0], choices.memory_mb as number | undefined];
  let folder: string | null = null;
  const most = Math.max(1024, choices.total_mb - 2048);
  const problem = kit.message("error", "");
  problem.hidden = true;
  const say = (reason: string | null) => {
    problem.hidden = reason === null;
    problem.replaceChildren(...kit.message("error", reason ?? "").childNodes);
  };

  const nameField = kit.textField(name, (next) => { name = next; ready(); });
  const memoryField = kit.numberField(memory, (next) => { memory = next; ready(); }, { min: 1024, max: most, step: 512, buttons: true, onBroken: () => { memory = undefined; ready(); } });
  const place = kit.text("放在 AnvilKit 的資料夾", "muted", { wrap: true });
  const pick = async () => {
    const next = await pickPath({ kind: "folder", title: "選擇空的資料夾，放伺服器的檔案" }).catch(() => null);
    if (next === null) return;
    folder = next;
    kit.setText(place, next);
  };
  const create = kit.button("建立", () => void go(), { tone: "primary" });
  const memoryReason = () => (memory === undefined || !Number.isInteger(memory) ? "請填整數" : memory < 1024 ? "最少 1024 MB" : memory > most ? `最多 ${most} MB，要留 2 GB 給 Windows` : null);
  const ready = () => {
    const reason = memoryReason();
    memoryField.setInvalid(reason);
    create.disabled = reason !== null || name.trim() === "";
    say(reason && `記憶體：${reason}。`);
  };

  const form = kit.page(
    kit.text("建立伺服器"),
    kit.field("名稱", nameField),
    kit.field("遊戲版本", kit.dropdown(choices.versions.map((value) => ({ value, label: value })), version, (next) => { version = next; })),
    kit.field("記憶體（MB）", memoryField),
    kit.row(kit.button("選別的位置", pick), place),
    kit.message("info", "伺服器檔案（約 60 MB）直接從 Mojang 下載並核對。電腦上沒有合適的 Java 時，也會從 Mojang 下載一份（約 100 MB）。"),
    problem,
    kit.row(kit.button("返回", onBack), kit.spacer(), create));
  const show = () => {
    panel.replaceChildren(form);
    nameField.input.focus();
  };

  const go = async () => {
    say(null);
    const label = kit.text("準備中", "normal", { wrap: true });
    const bar = kit.progress("建立伺服器", 0);
    const cancel = kit.button("取消", () => { cancel.disabled = true; void cancelServer(); });
    panel.replaceChildren(kit.page(kit.text(`正在建立「${name.trim()}」`), label, bar, cancel));
    const progress = new Channel<ServerStep>();
    progress.onmessage = (step) => {
      const [words, percent] = stepText(step);
      kit.setText(label, words);
      bar.value = percent;
    };
    try {
      onDone(await createServer({ name: name.trim(), version, memory_mb: memory!, folder }, progress));
    } catch (error) {
      const refusal = error as ServerRefusal;
      show();
      if (refusal.kind !== "cancelled") say(reasonOf(error));
    }
  };
  ready();
  show();
}

/** 選一個現有的伺服器資料夾。不搬動、不複製，也不修改裡面的檔案。 */
export async function adopt(onDone: (id: string) => void): Promise<void> {
  const path = await pickPath({ kind: "folder", title: "選擇現有的伺服器資料夾" }).catch(() => null);
  if (path === null) return;
  let name = path.split(/[\\/]/).filter(Boolean).at(-1)?.slice(0, 60) ?? "伺服器";
  const problem = kit.scrollArea("沒有匯入的原因");
  problem.hidden = true;
  const ok = kit.button("匯入", async () => {
    ok.disabled = true;
    const done = kit.toastUntil("正在核對伺服器的檔案…");
    try {
      const id = await adoptServer(name, path);
      box.close();
      onDone(id);
    } catch (error) {
      problem.hidden = false;
      problem.replaceChildren(kit.message("error", reasonOf(error)));
      ok.disabled = false;
    } finally { done(); }
  }, { tone: "primary" });
  const box = kit.dialog({
    title: "匯入現有的伺服器",
    body: [
      kit.text(path, "soft", { wrap: true }),
      kit.field("名稱", kit.textField(name, (next) => { name = next; ok.disabled = next.trim() === ""; })),
      kit.message("info", "檔案留在原來的地方，不會搬動或修改。目前只支援 1.20.5 以後的官方原版；會連到 Mojang 核對是不是官方檔案。"),
      problem,
    ],
    actions: [kit.button("取消", () => box.close()), ok],
  });
}

export const adoptFailed = (error: unknown) => failed("沒有匯入", error);
