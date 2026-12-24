// 設定：程式的狀態、介面大小、非官方聲明和「關於」。按鈕是頁籤左邊的齒輪。
import { DISCLAIMER, aboutDialog } from "./about";
import { enchantOrderDialog } from "./enchant-order";
import { type AppInfo, appInfo, changeSettings } from "../api";
import * as kit from "../kit";

type Size = "auto" | "2" | "4";

export interface SettingsButton extends HTMLButtonElement {
  /** 重新讀取程式的狀態，例如換了遊戲資料夾之後。讀不到，或設定檔有問題時回傳說明。 */
  refresh(): Promise<string | null>;
}

function sizeDropdown(onSaved: () => void, onError: (error: unknown) => void): HTMLElement {
  const options: { value: Size; label: string }[] = [
    { value: "auto", label: "自動" }, { value: "2", label: "2 倍（小）" }, { value: "4", label: "4 倍（大）" },
  ];
  // 選了馬上套用並存檔。
  return kit.dropdown<Size>(options, String(kit.scaleChoice() ?? "auto") as Size, (value) => {
    const scale = value === "auto" ? null : (Number(value) as kit.Scale);
    kit.setScale(scale);
    changeSettings({ scale }).then(onSaved, onError);
  }, "介面大小：");
}

export function settingsButton(): SettingsButton {
  const status = kit.el("div");
  let info: AppInfo | null = null;

  const open = () => {
    const said = kit.el("div");
    const fail = (error: unknown) => said.replaceChildren(kit.message("error", String(error)));
    const about = kit.button("關於", () => {
      box.close();
      if (info) aboutDialog(info);
    }, { disabled: info === null });
    const box: HTMLDialogElement = kit.dialog({
      title: "設定",
      body: [
        status, sizeDropdown(() => { said.replaceChildren(); void refresh(); }, fail), kit.text("自動：視窗夠大時用 4 倍，不夠大時用 2 倍。", "soft", { wrap: true }),
        kit.button("附魔優先順序", () => enchantOrderDialog().catch(fail)), said,
        kit.text(DISCLAIMER, "muted", { wrap: true }),
      ],
      actions: [about, kit.button("關閉", () => box.close())],
    });
  };
  const node = kit.iconButton("gear", "設定", open);
  /** 有問題時在齒輪上加驚嘆號，因為平常看不到裡面的說明。 */
  const say = (kind: kit.MessageKind, content: string, problem?: string | null) => {
    status.replaceChildren(kit.message(kind, content), ...(problem ? [kit.message("warning", problem)] : []));
    if (problem) [kind, content] = ["warning", problem];
    node.classList.toggle("shell-attention", kind !== "done");
    node.title = node.ariaLabel = kind === "done" ? "設定" : `設定：${content}`;
  };
  const refresh = async () => {
    try {
      info = await appInfo();
      const { version, game, settings_problem: problem } = info;
      if ("found" in game) say("done", `AnvilKit ${version}．使用遊戲 ${game.found.version} 的圖示與譯名`, problem);
      else say("warning", `AnvilKit ${version}．${game.missing.reason}`, problem);
      return problem ?? null;
    } catch (error) {
      say("error", `讀不到程式狀態：${String(error)}`);
      return String(error);
    }
  };
  return Object.assign(node, { refresh });
}
