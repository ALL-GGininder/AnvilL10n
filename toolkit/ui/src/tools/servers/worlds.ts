// 世界頁：列出、切換、建立、加入和刪除。每個世界有自己的設定和圖示。
import {
  type ServerWorld, createWorld, deleteWorld, importWorld, pickPath, serverWorlds, switchWorld, worldSize,
} from "../../api";
import * as kit from "../../kit";
import { confirm, failed, job, size } from "./desk";
import type { Context, Section } from "./server";
import { reasonOf } from "./words";

const MODES = [["survival", "生存"], ["creative", "創造"], ["adventure", "冒險"], ["spectator", "旁觀"]] as const;
const LEVELS = [["peaceful", "和平"], ["easy", "簡單"], ["normal", "普通"], ["hard", "困難"]] as const;
const TYPES = [["minecraft:normal", "一般"], ["minecraft:flat", "超平坦"], ["minecraft:large_biomes", "巨大生態域"], ["minecraft:amplified", "放大化"]] as const;
const options = (list: readonly (readonly [string, string])[]) => list.map(([value, label]) => ({ value, label }));

export function worldsSection(context: Context): Section {
  const { id } = context;
  const list = kit.el("div");
  const stopped = () => context.card().condition === "stopped";
  let turn = 0;
  /** 大小要算一陣子，算過的先留著。 */
  const sizes = new Map<string, string>();
  /** 還在算的不再要一次：每次都要把整個世界的檔案看一遍，也不能取消。 */
  const counting = new Map<string, Promise<string>>();
  const measure = (name: string) => {
    const going = counting.get(name) ?? worldSize(id, name).then(size).finally(() => counting.delete(name));
    counting.set(name, going);
    return going;
  };

  const about = ({ level, problem, fresh }: ServerWorld): string => {
    if (fresh) return "還沒產生，下次啟動時遊戲才會做";
    if (!level) return `讀不到 level.dat（${problem}）`;
    const parts = [
      level.version, level.mode === null ? null : MODES[level.mode]?.[1], level.hardcore ? "極限模式" : level.difficulty === null ? null : LEVELS[level.difficulty]?.[1],
      level.seed === null ? null : `種子 ${level.seed}`, level.played ? `上次遊玩 ${new Date(level.played).toLocaleDateString("zh-TW")}` : null,
    ];
    return parts.filter(Boolean).join("．");
  };
  const change = async (what: string, action: () => Promise<unknown>, done: string) => {
    try {
      await action();
      kit.toast(done);
    } catch (error) { failed(what, error); }
    await load();
  };
  const row = (world: ServerWorld): HTMLElement => {
    const note = kit.text(about(world), world.problem ? "error" : "muted", { wrap: true });
    const amount = kit.text(world.fresh ? "" : sizes.get(world.name) ?? "", "muted");
    if (!world.fresh && !sizes.has(world.name)) {
      void measure(world.name).then((text) => { sizes.set(world.name, text); kit.setText(amount, text); }, () => {});
    }
    return kit.record(world.name,
      kit.row(kit.text(world.name, "normal", { wrap: true }), ...(world.active ? [kit.text("使用中", "done")] : []), amount, kit.spacer(),
        ...(world.active ? [] : [
          kit.button("切換過去", () => change("沒有切換", () => switchWorld(id, world.name), `換成「${world.name}」了`), { disabled: !stopped() }),
          kit.apart(kit.button("刪除", () => confirm(`刪除「${world.name}」？`, [
            `大小：${sizes.get(world.name) ?? "還在計算"}。會移到資源回收筒。`, "這個世界的備份不會刪除。", "太大放不進資源回收筒時，Windows 會先問；按取消就不會刪。",
          ], "刪除", () => change("沒有刪除", () => deleteWorld(id, world.name).then(() => sizes.delete(world.name)), "已經移到資源回收筒")), { disabled: !stopped() })),
        ])),
      note);
  };

  const create = () => {
    let [name, seed, type, mode, difficulty, structures, hardcore] = ["", "", "minecraft:normal", "survival", "easy", true, false] as [string, string, string, string, string, boolean, boolean];
    const problem = kit.text("", "error", { wrap: true });
    const ok = kit.button("建立", async () => {
      try {
        await createWorld(id, name.trim(), { "level-seed": seed, "level-type": type, gamemode: mode, difficulty, "generate-structures": String(structures), hardcore: String(hardcore) });
        box.close();
        kit.toast("建立好了", "切換過去並啟動，遊戲就會產生它");
        await load();
      } catch (error) { kit.setText(problem, reasonOf(error)); }
    }, { tone: "primary", disabled: true });
    const box = kit.dialog({
      title: "建立新的世界",
      body: [
        kit.field("名稱（也是資料夾的名稱）", kit.textField("", (next) => { name = next; ok.disabled = next.trim() === ""; })),
        kit.field("種子（留空是隨機）", kit.textField("", (next) => { seed = next; })),
        kit.field("類型", kit.dropdown(options(TYPES), type, (next) => { type = next; })),
        kit.field("模式", kit.dropdown(options(MODES), mode, (next) => { mode = next; })),
        kit.field("難度", kit.dropdown(options(LEVELS), difficulty, (next) => { difficulty = next; })),
        kit.checkbox("產生村莊等結構", structures, (next) => { structures = next; }),
        kit.checkbox("極限模式：死亡之後只能旁觀", hardcore, (next) => { hardcore = next; }),
        problem,
      ],
      actions: [kit.button("取消", () => box.close()), ok],
    });
  };
  const bring = async (kind: "folder" | "open") => {
    const path = await pickPath(kind === "folder" ? { kind, title: "選擇世界的資料夾" } : { kind, title: "選擇世界的 zip", extensions: ["zip"] }).catch(() => null);
    if (path !== null && !context.left()) await addWorld(id, path, load);
  };

  const load = async () => {
    const mine = ++turn;
    try {
      const worlds = await serverWorlds(id);
      if (mine !== turn) return;
      list.replaceChildren(...worlds.map(row));
    } catch (error) { list.replaceChildren(kit.message("error", reasonOf(error))); }
  };
  const note = kit.text("", "soft", { wrap: true });
  const update = () => {
    kit.setText(note, stopped() ? "難度、模式、種子、圖示等設定，每個世界各自一份。" : "切換、加入和刪除世界要先停止伺服器。");
    void load();
  };
  context.onChange(update);
  return {
    node: kit.fill(kit.row(kit.button("建立新的世界", create, { tone: "primary" }), kit.button("加入世界資料夾", () => bring("folder")), kit.button("加入 zip", () => bring("open"))), note, kit.scrollArea("世界", list)),
    shown: () => { sizes.clear(); update(); },
  };
}

/** 加入一個世界：先取名稱，再複製。地圖翻譯匯出之後也用它。 */
export async function addWorld(id: string, path: string, onDone: () => unknown): Promise<void> {
  let name = path.split(/[\\/]/).filter(Boolean).at(-1)?.replace(/\.zip$/i, "") ?? "world";
  const ok = kit.button("加入", async () => {
    box.close();
    if (await job("加入世界", (progress) => importWorld(id, path, name.trim(), progress))) kit.toast("加入好了", "切換過去就能使用");
    await onDone();
  }, { tone: "primary" });
  const box = kit.dialog({
    title: "加入世界",
    body: [kit.text(path, "soft", { wrap: true }), kit.field("叫什麼名稱", kit.textField(name, (next) => { name = next; ok.disabled = next.trim() === ""; })), kit.message("info", "會複製一份，原來的不會改變。")],
    actions: [kit.button("取消", () => box.close()), ok],
  });
}
