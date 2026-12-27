// Fabric 的模組、Paper 的外掛。只能在停止時改；AnvilKit 不代為下載，也不執行它們。
import { type ServerAddon, addAddons, pickFiles, removeAddon, serverAddons, serverPlace, showServerPage, toggleAddon } from "../../api";
import * as kit from "../../kit";
import { translateMods } from "../mods/arrive";
import { confirm, failed } from "./desk";
import type { Context, Section } from "./server";
import { reasonOf } from "./words";

/** 說明過「會用你的權限執行」了。 */
const TOLD = "servers-addons-told";

/** 這種伺服器裝的叫什麼；原版沒有。 */
export const addonWord = (core: string | null): "模組" | "外掛" => (core === "paper" ? "外掛" : "模組");

export function addonsSection(context: Context): Section {
  const { id } = context;
  const list = kit.stack();
  const tools = kit.row();
  const note = kit.text("", "soft", { wrap: true });
  const node = kit.scrollArea("模組與外掛", note, tools, list);
  let all: ServerAddon[] = [];
  const word = () => addonWord(context.card().core);
  const locked = () => context.card().condition !== "stopped";

  const act = async (title: string, action: () => Promise<unknown>) => {
    try { await action(); } catch (error) { failed(title, error); }
    await load();
  };
  const row = (addon: ServerAddon): HTMLElement => {
    const about = [addon.version, addon.game && `遊戲版本 ${addon.game}`, addon.name === addon.file ? "" : addon.file].filter(Boolean).join("．");
    return kit.stack(
      kit.row(kit.text(addon.name, "normal", { wrap: true }), addon.problem ? kit.text("不能使用", "error") : addon.enabled ? kit.text("啟用中", "done") : kit.text("停用", "muted"), kit.spacer(),
        kit.button(addon.enabled ? "停用" : "啟用", () => act("沒有改變", () => toggleAddon(id, addon.file, !addon.enabled)), { disabled: locked() }),
        kit.button("移除", () => confirm(`移除「${addon.name}」？`, ["會移到資源回收筒。", `它加進世界的東西可能會消失。建議先備份。`], "移除", () => act("沒有移除", () => removeAddon(id, addon.file))), { disabled: locked() })),
      ...(addon.problem ? [kit.text(`${addon.problem}。`, "error", { wrap: true })] : []),
      ...(about ? [kit.text(about, "muted", { wrap: true })] : []),
      ...(addon.missing.length ? [kit.text(`還缺：${addon.missing.join("、")}`, "warning", { wrap: true })] : []),
      ...(addon.client_only ? [kit.text("只能裝在玩家自己的電腦，伺服器用不到。", "warning", { wrap: true })] : []));
  };
  const draw = () => {
    const fabric = context.card().core === "fabric";
    kit.setText(note, `${fabric ? "模組" : "外掛"}放在伺服器的 ${fabric ? "mods" : "plugins"} 資料夾。AnvilKit 不代為下載，請從可以信任的地方取得。${locked() ? "要改的話，請先停止伺服器。" : ""}`);
    // Fabric API 的各個部分都叫 fabric-…。
    const api = fabric && all.some((addon) => addon.missing.some((name) => /^fabric(-|$)/i.test(name)));
    tools.replaceChildren(
      kit.button(`加入${word()}`, add, { tone: "primary", disabled: locked() }),
      ...(fabric && all.some((addon) => !addon.problem) ? [kit.button("翻譯這些模組", async () => {
        try { translateMods(`${(await serverPlace(id)).files}\\mods`); } catch (error) { failed("沒有開啟", error); }
      })] : []));
    list.replaceChildren(
      ...(api ? [kit.row(kit.message("warning", "有模組需要 Fabric API，還沒有裝。"), kit.button("Fabric API 的頁面", () => showServerPage("fabric_api").catch((error) => failed("沒有開啟", error))))] : []),
      ...(all.length ? all.map(row) : [kit.text(`還沒有${word()}`, "muted")]),
      ...(fabric && all.length ? [kit.text("玩家自己的電腦要裝哪些模組，請看各模組的說明。「翻譯這些模組」做出的資源包也是給玩家用的，不用放進伺服器。", "muted", { wrap: true })] : []));
  };
  const choose = async () => {
    const paths = await pickFiles(`選擇${word()}（可以一次選好幾個）`, ["jar"]).catch((error) => { failed("不能開啟檔案", error); return []; });
    if (paths.length) await act(`有些${word()}沒有加入`, () => addAddons(id, paths));
  };
  const add = () => {
    if (localStorage.getItem(TOLD)) return choose();
    confirm(`加入${word()}之前`, [
      `${word()}是程式，會用你的權限在這台電腦上執行，能做任何你能做的事。`,
      "只加入你信任的來源。AnvilKit 不會檢查它安不安全。",
      "會複製一份，原來的檔案不會改變。",
    ], "我知道了", () => { localStorage.setItem(TOLD, "1"); return choose(); });
  };
  let reading = 0;
  const load = async () => {
    const mine = ++reading;
    try {
      const next = await serverAddons(id);
      // 晚到的是舊的。
      if (mine !== reading) return;
      all = next;
      draw();
    } catch (error) { list.replaceChildren(kit.message("error", reasonOf(error))); }
  };
  context.onChange(() => { if (context.card().core !== "vanilla") void load(); });
  return { node, shown: () => void load() };
}
