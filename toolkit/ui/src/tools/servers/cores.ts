// 伺服器的種類：建立時的選擇、換種類、更新 Paper。
import {
  type PaperBuilds, type ServerBackups, type ServerCore, newerVersions, openPaperFile, paperBuilds, paperNewer, paperVersions, serverAddons, serverPaperFiles, showServerPage, switchCore, updatePaper, upgradeServer,
} from "../../api";
import * as kit from "../../kit";
import { failed, job } from "./desk";
import type { Context } from "./server";
import { CORES, reasonOf } from "./words";

export const ABOUT: Record<ServerCore, string> = {
  vanilla: "Mojang 官方的伺服器，不能裝模組。",
  fabric: "可以裝模組。很多模組要玩家自己的電腦也裝相同的。",
  paper: "可以裝外掛，人多時比較順。世界換成 Paper 之後不能直接換回來，只能用備份。",
};

/** 例如「Paper 1.21.11（第 133 版）」。 */
export const fullName = (core: ServerCore, version: string, build: number | null): string => `${CORES[core]} ${version}${build === null ? "" : `（第 ${build} 版）`}`;

/** Paper 要另外選的：要不要用測試版、要不要送匿名統計。`usable` 是目前的選擇能不能用。 */
export function paperChoice(onChange: () => void, asksStatistics = true) {
  const node = kit.stack();
  let builds: PaperBuilds | null = null;
  let [test, statistics, turn] = [false, false, 0];
  const statisticsBox = () => [
    kit.checkbox("傳送匿名統計給 bStats", statistics, (next) => { statistics = next; }),
    kit.text("Paper 原本預設會傳，AnvilKit 預設關閉。", "muted", { wrap: true }),
  ];
  const draw = () => {
    if (!builds) return;
    const { stable, test: newest } = builds;
    node.replaceChildren(
      kit.text(stable ? `穩定版：第 ${stable.number} 版` : "這個遊戲版本的 Paper 還沒有穩定版。", stable ? "soft" : "warning", { wrap: true }),
      ...(newest ? [
        kit.checkbox(`使用測試版（第 ${newest.number} 版）`, test, (next) => { test = next; draw(); onChange(); }),
        ...(test ? [kit.message("warning", "測試版可能弄壞世界，請常常備份。")] : []),
      ] : []),
      ...(asksStatistics ? statisticsBox() : []));
  };
  return {
    node,
    get testBuild() { return test; },
    get statistics() { return statistics; },
    usable: () => builds !== null && (test ? builds.test !== null : builds.stable !== null),
    async load(version: string) {
      const mine = ++turn;
      builds = null;
      test = false;
      onChange();
      node.replaceChildren(kit.text("正在向 PaperMC 查有哪些版本…", "muted"));
      try {
        const found = await paperBuilds(version);
        if (mine !== turn) return;
        builds = found;
        draw();
      } catch (error) {
        if (mine === turn) node.replaceChildren(kit.message("error", reasonOf(error)), kit.button("再試一次", () => void this.load(version)));
      }
      if (mine === turn) onChange();
    },
  };
}

/** 備份頁下面的「換遊戲版本或種類」。 */
export function changeNodes(context: Context, view: ServerBackups, running: boolean, reload: () => Promise<void>): HTMLElement[] {
  const { id } = context;
  const { core, build } = view;
  const { name } = context.card();
  const blocked = running || view.previous !== null;
  const after = async (done: boolean) => {
    if (done) kit.toast("換好了", "請啟動一次，確認世界沒有問題");
    context.refresh();
    await reload();
  };

  const upgrade = async () => {
    let versions: string[];
    try {
      versions = await newerVersions(id);
      if (core === "paper" && versions.length) {
        const has = await paperVersions();
        versions = versions.filter((version) => has.includes(version));
      }
    } catch (error) { return context.left() ? undefined : failed("查不到有哪些版本", error); }
    if (context.left()) return;
    if (!versions.length) return kit.toast("已經是最新的版本");
    let version = versions[0];
    const ok = kit.button("備份並更換", async () => {
      box.close();
      await after(await job("換遊戲版本", (progress) => upgradeServer(id, version, paper?.testBuild ?? false, progress)));
    }, { tone: "primary" });
    const paper = core === "paper" ? paperChoice(() => { ok.disabled = !paper!.usable(); }, false) : null;
    const box = kit.dialog({
      title: `換遊戲版本：${name}`,
      body: [kit.dropdown(versions.map((value) => ({ value, label: value })), version, (next) => { version = next; void paper?.load(next); }, "換成："),
        ...(paper ? [paper.node] : []),
        kit.message("warning", `會先備份，再從 ${context.card().version} 換過去。世界升級之後不能再用舊版開啟。`),
        ...(core === "vanilla" ? [] : [kit.text(`${core === "fabric" ? "模組" : "外掛"}也要換成新版本用的，不合的請先停用。`, "soft", { wrap: true })]),
        kit.text("朋友也要用相同的遊戲版本才進得來。", "soft", { wrap: true })],
      actions: [kit.button("取消", () => box.close()), ok],
    });
    void paper?.load(version);
  };

  const change = async (to: ServerCore) => {
    const { version } = context.card();
    // 換掉之後模組就不會載入，先列出來。
    const addons = core === "fabric" ? await serverAddons(id).catch(() => null) : [];
    const loaded = (addons ?? []).filter((addon) => addon.enabled);
    if (to === "paper") {
      const has = await paperVersions().catch((error) => { if (!context.left()) failed("查不到 Paper 的版本", error); return null; });
      if (!has || context.left()) return;
      if (!has.includes(version)) return failed("不能換成 Paper", `${version} 沒有 Paper。`);
    }
    if (context.left()) return;
    const ok = kit.button("備份並更換", async () => {
      box.close();
      await after(await job(`換成 ${CORES[to]}`, (progress) => switchCore(id, to, paper?.testBuild ?? false, paper?.statistics ?? false, progress)));
    }, { tone: "primary" });
    const paper = to === "paper" ? paperChoice(() => { ok.disabled = !paper!.usable(); }) : null;
    const box = kit.dialog({
      title: `把「${name}」換成 ${CORES[to]}？`, icon: kit.icon("warning-ink"),
      body: [
        kit.text(ABOUT[to], "soft", { wrap: true }), ...(paper ? [paper.node] : []),
        ...(loaded.length ? [kit.message("warning", `現在有 ${loaded.length} 個模組，換過去之後不會載入。它們加的方塊、物品和生物會消失。`), kit.text(loaded.map(({ name }) => name).join("、"), "muted", { wrap: true })] : []),
        ...(addons === null ? [kit.message("warning", "讀不到現在有哪些模組。換過去之後，模組都不會載入，它們加的方塊、物品和生物會消失。")] : []),
        ...(to === "paper" ? [kit.message("warning", "Paper 會搬動世界的檔案，之後不能直接換回原版或 Fabric。要回去的話，請用這次的備份。")] : []),
        kit.text("會先備份世界。備份沒有成功就不換。", "soft", { wrap: true }),
      ],
      actions: [kit.button("取消", () => box.close()), ok],
    });
    void paper?.load(version);
  };

  const update = async () => {
    const done = kit.toastUntil("正在向 PaperMC 查有沒有新的…");
    const next = await paperNewer(id).catch((error) => { if (!context.left()) failed("查不到有沒有新的 Paper", error); return undefined; }).finally(done);
    if (next === undefined || context.left()) return;
    if (next === null) return kit.toast("已經是最新的 Paper");
    const box = kit.dialog({
      title: `可以更新 Paper：${name}`,
      body: [kit.text(`第 ${build ?? "?"} 版 → 第 ${next.number} 版，遊戲版本不變。`, "normal", { wrap: true }), ...(next.stable ? [] : [kit.message("warning", "這是測試版，可能弄壞世界。")]),
        kit.text("會先備份世界。舊的檔案留到新的成功啟動為止。", "soft", { wrap: true })],
      actions: [kit.button("取消", () => box.close()), kit.button("備份並更新", async () => {
        box.close();
        await after(await job("更新 Paper", (progress) => updatePaper(id, progress)));
      }, { tone: "primary" })],
    });
  };

  const files = kit.row();
  if (core === "paper") {
    void serverPaperFiles(id).then((names) => files.replaceChildren(...(names.length ? [kit.text("Paper 自己的設定檔（用記事本開啟）：", "soft"),
      ...names.map((name) => kit.button(name.split("/").at(-1)!, () => openPaperFile(id, name).catch((error) => failed("沒有開啟", error))))] : [])), () => {});
  }
  return [
    kit.heading("換遊戲版本或種類"),
    kit.text(`現在是 ${fullName(core, context.card().version, build)}。換之前一定會先備份。世界換到新版之後就回不去，只能用備份。`, "soft", { wrap: true }),
    kit.row(
      kit.button("換成新的版本", upgrade, { disabled: blocked }),
      ...(core === "paper" ? [kit.button("檢查 Paper 更新", update, { disabled: blocked })]
        : (["vanilla", "fabric", "paper"] as const).filter((to) => to !== core).map((to) => kit.button(`換成 ${CORES[to]}`, () => change(to), { disabled: blocked })))),
    ...(core === "paper" ? [
      kit.row(kit.text("Paper 的世界不能直接換成原版。請用換成 Paper 之前的備份，或看官方的說明。", "soft", { wrap: true }), kit.button("官方說明", () => showServerPage("paper_migration").catch((error) => failed("沒有開啟", error)))),
      files,
    ] : []),
  ];
}
