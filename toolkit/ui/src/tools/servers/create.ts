// 建立伺服器、匯入現有的伺服器。
import { Channel } from "@tauri-apps/api/core";
import { type ServerCore, type ServerRefusal, type ServerStep, type WorldPeek, adoptServer, cancelServer, createServer, importWorld, paperVersions, peekWorld, pickPath, removeServer, saveServerSettings, serverChoices, switchWorld } from "../../api";
import * as kit from "../../kit";
import { ABOUT, paperChoice } from "./cores";
import { confirm, failed, tell } from "./desk";
import { working } from "../shared/unsaved";
import type { Screen } from "./server";
import { CORES, reasonOf } from "./words";

/** 伺服器名稱的上限。照字算，表情符號才不會被切成一半。 */
const shorten = (name: string) => [...name].slice(0, 60).join("");

const megabytes = (bytes: number) => Math.round(bytes / 1e6);

/** 做到哪裡，以及大約百分之幾。 */
function stepText(step: ServerStep): [string, number] {
  switch (step.step) {
    case "list": return ["正在看有哪些檔案", 0];
    case "jar": return [`正在下載伺服器（${megabytes(step.done)}／${megabytes(step.total)} MB）`, 5 + 45 * (step.done / (step.total || 1))];
    case "java": return [`正在下載 Java（${megabytes(step.done)}／${megabytes(step.total)} MB）`, 50 + 35 * (step.done / (step.total || 1))];
    case "core": return ["正在下載 Fabric", 50];
    case "settings": return ["正在產生設定檔", 90];
  }
}

export interface CreateParts {
  /** 從地圖翻譯來的：世界先選好。 */
  map?: string;
  onDone(id: string): void;
  onBack(): void;
}

/** 填資料的一頁。會連到 Mojang 看有哪些版本。 */
export function createPage(panel: HTMLElement, parts: CreateParts): Screen {
  let left = false;
  let leaving: Leaving = () => false;
  void fill(panel, parts, () => left, (next) => { leaving = next; });
  return { close: () => { left = true; }, leaving: (go) => leaving(go) };
}

/** 和 `Screen.leaving` 相同：正在建立時做完再換，填到一半時先問。 */
type Leaving = (go: () => void) => boolean;

/** `left` 回答畫面是不是已經換掉了；等過之後都要先看，才不會蓋掉別的畫面。 */
async function fill(panel: HTMLElement, parts: CreateParts, left: () => boolean, setLeaving: (next: Leaving) => void): Promise<void> {
  const { map, onDone, onBack } = parts;
  // 網路不通時要等一分多鐘才會失敗，這段時間要能回去看執行中的伺服器。
  panel.replaceChildren(kit.page(kit.message("info", "正在向 Mojang 查有哪些版本…"), kit.button("返回", onBack)));
  let choices;
  try {
    choices = await serverChoices();
  } catch (error) {
    if (left()) return;
    panel.replaceChildren(kit.page(kit.message("error", reasonOf(error)),
      kit.button("再試一次", () => fill(panel, parts, left, setLeaving), { tone: "primary" }), kit.button("返回", onBack)));
    return;
  }
  if (left()) return;
  let [name, version, memory] = ["我的伺服器", choices.versions[0], choices.memory_mb as number | undefined];
  let folder: string | null = null;
  const most = Math.max(1024, choices.total_mb - 2048);
  /** 要用的世界；`null` 是新的。 */
  let world: { path: string; peek: WorldPeek } | null = null;
  const options = { adventure: false, blocks: false, open: false };
  let core: ServerCore = "vanilla";
  /** 有 Paper 的版本；選了 Paper 才查。 */
  let papers: string[] | null = null;
  let asking: Promise<string[]> | null = null;
  /** 備份要放的同步資料夾；`null` 是只放在本機。 */
  let cloud: string | null = null;
  const order = choices.versions;
  /** 開得了這個世界的最舊版本；`undefined` 是全部都太舊，`null` 是看不出來。 */
  const oldest = ({ version: own, data_version: data }: WorldPeek["level"]): string | null | undefined => {
    if (own !== null && order.includes(own)) return own;
    if (data === null) return null;
    return order.findLast((value) => (choices.data_versions[value] ?? -1) >= data);
  };
  /** 世界比選的版本新，不能用。 */
  const tooNew = () => {
    const needs = world && oldest(world.peek.level);
    return needs === undefined || (needs !== null && order.indexOf(needs) < order.indexOf(version));
  };
  const problem = kit.message("error", "");
  problem.hidden = true;
  const say = (reason: string | null) => {
    problem.hidden = reason === null;
    problem.replaceChildren(...kit.message("error", reason ?? "").childNodes);
  };

  const nameField = kit.textField(name, (next) => { name = next; ready(); });
  const memoryField = kit.numberField(memory, (next) => { memory = next; ready(); }, { min: 1024, max: most, step: 512, buttons: true, onBroken: () => { memory = undefined; ready(); } });
  const memoryWhy = kit.text("", "error", { wrap: true });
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
    memoryWhy.hidden = reason === null;
    kit.setText(memoryWhy, reason ? `${reason}。` : "");
    create.disabled = reason !== null || name.trim() === "" || tooNew() || (peeking || (core === "paper" && !(papers && paper.usable())));
    say(null);
  };

  const paper = paperChoice(() => ready());
  const versions = kit.dropdown(order.map((value) => ({ value, label: value })), version, (next) => { version = next; changed(); });
  const coreAbout = kit.text(ABOUT.vanilla, "muted", { wrap: true });
  const source = kit.stack();
  const coreField = kit.dropdown((["vanilla", "fabric", "paper"] as const).map((value) => ({ value, label: CORES[value] })), core, async (next) => {
    core = next;
    kit.setText(coreAbout, ABOUT[core]);
    if (core === "paper" && !papers) {
      changed();
      try { papers = await (asking ??= paperVersions()); } catch (error) {
        asking = null;
        // 等的時候已經改選別的，或換了畫面。
        if (left() || core !== "paper") return;
        failed("查不到 Paper 的版本", error);
        core = "vanilla";
        coreField.setValue(core);
        kit.setText(coreAbout, ABOUT[core]);
      }
    }
    if (!left()) changed();
  });
  /** 種類或版本換了：Paper 沒有的版本不列出來。 */
  const changed = () => {
    const has = core === "paper" && papers ? order.filter((value) => papers!.includes(value)) : order;
    const without = order.filter((value) => !has.includes(value));
    versions.setOptions(has.map((value) => ({ value, label: value })));
    if (!has.includes(version)) {
      // 選最接近、而且不比原來舊的。
      version = has.filter((value) => order.indexOf(value) < order.indexOf(version)).at(-1) ?? has[0];
      versions.setValue(version);
    }
    source.replaceChildren(
      ...(core === "paper" ? [...(without.length ? [kit.text(`沒有 Paper 的版本：${without.join("、")}`, "muted", { wrap: true })] : []), papers ? paper.node : kit.text("正在向 PaperMC 查有哪些版本…", "muted")] : []),
      kit.message("info", `伺服器檔案（約 60 MB）直接從 Mojang 下載並核對。${{ vanilla: "", fabric: "Fabric 的檔案從 FabricMC 下載。", paper: "Paper（約 55 MB）從 PaperMC 下載。" }[core]}電腦上沒有合適的 Java 時，也會從 Mojang 下載一份（約 100 MB）。`));
    if (core === "paper" && papers) void paper.load(version);
    drawWorld();
    ready();
  };
  const worldBox = kit.stack();
  /** 還在看選的世界；這時建立的話，伺服器裡不會有它。 */
  let peeking = false;
  /** 選過幾次世界；先選的比較慢看完時不能蓋掉後來選的。 */
  let picked = 0;
  const drawWorld = () => {
    const picks = [kit.button("選世界資料夾", () => pickWorld("folder")), kit.button("選 zip", () => pickWorld("open"))];
    if (!world) return worldBox.replaceChildren(kit.row(kit.text(peeking ? "正在看選的世界…" : "世界：新的"), kit.spacer(), ...picks));
    const { path, peek: { level, resources } } = world;
    const old = level.version !== null && !order.includes(level.version) && !tooNew();
    worldBox.replaceChildren(
      kit.row(kit.text(`世界：${path}`, "normal", { wrap: true }), kit.spacer(), ...picks, kit.button("改用新的", () => { picked++; peeking = false; world = null; drawWorld(); ready(); })),
      kit.text("會複製一份，原來的檔案不會改變。", "muted", { wrap: true }),
      ...(tooNew() ? [kit.message("error", `這個世界是 ${level.version ?? "比較新的版本"} 存的，不能用比較舊的 ${version} 開啟。`)] : []),
      ...(level.version === null ? [kit.message("warning", "看不出這個世界是哪個版本存的，請自己選相同的版本。")] : []),
      ...(old ? [kit.message("warning", `這個世界是 ${level.version} 存的，沒有相同的版本可以選。它會升級到 ${version}，地圖的機關可能壞掉。`)] : []),
      ...(resources ? [kit.message("info", "這個世界附有資源包。伺服器不會自動給玩家：要先放到網路上，再到「資料包與資源包」填網址。公開之前請先看地圖的授權。")] : []),
      kit.text("地圖常用的設定（看不出需不需要，請看地圖的說明）", "soft", { wrap: true }),
      kit.checkbox("冒險模式：不能亂拆方塊", options.adventure, (next) => { options.adventure = next; }),
      ...(choices.command_blocks.includes(version) ? [kit.checkbox("指令方塊有作用", options.blocks, (next) => { options.blocks = next; })] : []),
      kit.checkbox("重生點附近不保護：一般玩家才能碰機關", options.open, (next) => { options.open = next; }));
  };
  const useWorld = async (path: string) => {
    const show = () => { if (!left()) { drawWorld(); ready(); } };
    const mine = ++picked;
    peeking = true;
    show();
    const peek = await peekWorld(path)
      .catch((error) => { if (mine === picked) throw error; return null; })
      .finally(() => { if (mine === picked) { peeking = false; show(); } });
    if (left() || mine !== picked || !peek) return;
    world = { path, peek };
    const { version: own } = peek.level;
    // 版本預設和世界相同；沒有相同的，用最接近而且開得了的。都開不了就用最新的，由 `ready` 說明。
    const needs = oldest(peek.level);
    if (needs) version = needs;
    else if (needs === undefined) version = order[0];
    else if (own !== null) version = order.at(-1)!;
    versions.setValue(version);
    changed();
    if (name === "我的伺服器") {
      name = shorten((path.split(/[\\/]/).filter(Boolean).at(-1) ?? name).replace(/\.zip$/i, ""));
      nameField.setValue(name);
    }
    drawWorld();
    ready();
  };
  const pickWorld = async (kind: "folder" | "open") => {
    const path = await pickPath(kind === "folder" ? { kind, title: "選擇世界的資料夾" } : { kind, title: "選擇世界的 zip", extensions: ["zip"] }).catch(() => null);
    if (path !== null && !left()) await useWorld(path).catch((error) => { if (!left()) failed("不能使用這個世界", error); });
  };

  const cloudBox = kit.stack();
  const drawCloud = () => cloudBox.replaceChildren(...(cloud === null
    ? [kit.text("每天備份一次，放在這台電腦。之後可以在「備份」頁改。", "muted", { wrap: true })]
    : [kit.row(kit.text(`先存在這台電腦，再放進 ${cloud}。`, "muted", { wrap: true }), kit.button("換同步資料夾", () => pickCloud()))]));
  const pickCloud = async () => {
    const next = await pickPath({ kind: "folder", title: "選擇雲端硬碟軟體的同步資料夾" }).catch(() => null);
    if (next !== null) cloud = next;
    backup.setValue(cloud === null ? "local" : "cloud_folder");
    drawCloud();
  };
  const backup = kit.dropdown([{ value: "local", label: "本機" }, { value: "cloud_folder", label: "雲端硬碟（同步資料夾）" }], "local", (to) => {
    if (to === "cloud_folder") return void pickCloud();
    cloud = null;
    drawCloud();
  });
  drawCloud();

  // 沒有建立成功的原因放在最上面：回來時焦點在「名稱」，下面的要捲動才看得到。
  const form = kit.page(
    kit.text("建立伺服器"), problem,
    kit.field("名稱", nameField),
    kit.field("種類", coreField), coreAbout,
    kit.field("遊戲版本", versions),
    worldBox,
    kit.field("記憶體（MB）", memoryField), memoryWhy,
    kit.row(kit.button("選別的位置", pick), place),
    kit.field("備份存到哪裡", backup), cloudBox,
    source,
    kit.row(kit.button("返回", onBack), kit.spacer(), create));
  /** 填了什麼；和 `untouched` 不同就是使用者改過。版本不算：換地圖時本來就會重選。 */
  const filled = () => JSON.stringify([name, memory ?? null, folder, world?.path, options, core, cloud]);
  let untouched = "";
  const asks: Leaving = (go) => {
    if (filled() === untouched) return false;
    confirm("改用剛才的地圖開伺服器？", ["現在填的內容會清掉。"], "使用地圖", go);
    return true;
  };
  const show = () => {
    panel.replaceChildren(form);
    nameField.input.focus();
    setLeaving(asks);
  };

  const go = async () => {
    say(null);
    const label = kit.text("準備中", "normal", { wrap: true });
    const bar = kit.progress("建立伺服器", 0);
    let cancelled = false;
    const stop = () => { cancelled = cancel.disabled = true; void cancelServer(); };
    const cancel = kit.button("取消", stop);
    const waiting = kit.message("info", "做完之後，再用剛才的地圖開另一個伺服器。");
    waiting.hidden = true;
    panel.replaceChildren(kit.page(kit.text(`正在建立「${name.trim()}」`, "normal", { wrap: true }), label, bar, waiting, cancel));
    let next: (() => void) | null = null;
    setLeaving((go) => { next = go; waiting.hidden = false; return true; });
    let bad = false;
    const end = working(`建立「${name.trim()}」`, stop);
    const progress = new Channel<ServerStep>();
    progress.onmessage = (step) => {
      const [words, percent] = stepText(step);
      kit.setText(label, words);
      bar.value = percent;
    };
    try {
      const id = await createServer({ core, name: name.trim(), version, memory_mb: memory!, folder, test_build: core === "paper" && paper.testBuild, statistics: core === "paper" && paper.statistics, ...(cloud === null ? {} : { backup: { to: "cloud_folder", cloud_folder: cloud } }) }, progress);
      if (world && cancelled) noWorld();
      else if (world) {
        cancel.disabled = false;
        kit.setText(label, "正在複製世界");
        bad = !(await bringWorld(id, world.path));
      }
      setLeaving(() => false);
      if (next) {
        kit.toast(`「${name.trim()}」建立好了`, "在伺服器的清單裡");
        (next as () => void)();
      } else onDone(id);
    } catch (error) {
      const refusal = error as ServerRefusal;
      bad = refusal.kind !== "cancelled";
      show();
      if (bad) say(reasonOf(error));
      if (next) confirm("改用剛才的地圖開伺服器？", ["上一個伺服器沒有建立。", "現在填的內容會清掉。"], "使用地圖", next);
    } finally { end(bad); }
  };
  /** 按取消時伺服器已經建立好了，只是少了世界。這時啟動會產生全新的，所以要說清楚。 */
  const noWorld = () => tell("伺服器建立好了，但是沒有加入世界",
    `你在加入世界之前按了取消。現在啟動「${name.trim()}」會產生全新的世界；要用選的那一個，請到「世界」頁加入。不要這個伺服器的話，可以在總覽移除。`);
  /** 複製世界、切換過去，再套用勾選的設定。傳回 `false` 是有一步沒做到，已經說明了。 */
  const bringWorld = async (id: string, path: string): Promise<boolean> => {
    const own = (path.split(/[\\/]/).filter(Boolean).at(-1) ?? "").replace(/\.zip$/i, "").replace(/[<>:"/\\|?*]/g, " ").replace(/[. ]+$/, "").trim() || "map";
    const folder = own.toLowerCase() === "world" ? "map" : own;
    try {
      await importWorld(id, path, folder, new Channel());
    } catch (error) {
      if ((error as ServerRefusal).kind === "cancelled") {
        noWorld();
        return true;
      }
      failed("伺服器建立好了，但是沒有加入世界", `${reasonOf(error)}可以到「世界」頁再試一次。`);
      return false;
    }
    try {
      await switchWorld(id, folder);
    } catch (error) {
      failed("世界加入了，但是還沒有切換過去", `${reasonOf(error)}可以到「世界」頁切換到「${folder}」。`);
      return false;
    }
    const changes = {
      ...(options.adventure ? { gamemode: "adventure" } : {}), ...(options.open ? { "spawn-protection": "0" } : {}),
      ...(options.blocks && choices.command_blocks.includes(version) ? { "enable-command-block": "true" } : {}),
    };
    try {
      if (Object.keys(changes).length) await saveServerSettings(id, changes, null);
      return true;
    } catch (error) {
      failed("世界加入了，但是勾選的設定沒有存檔", `${reasonOf(error)}可以到「設定」頁再改一次。`);
      return false;
    }
  };
  changed();
  untouched = filled();
  show();
  if (!map) return;
  await useWorld(map).catch((error) => { if (!left()) failed("不能使用這張地圖", error); });
  // 地圖自己填的不算使用者改過。
  untouched = filled();
}

/** 選一個現有的伺服器資料夾。不搬動、不複製，也不修改裡面的檔案。 */
export async function adopt(onDone: (id: string) => void): Promise<void> {
  const path = await pickPath({ kind: "folder", title: "選擇現有的伺服器資料夾" }).catch(() => null);
  if (path === null) return;
  let name = shorten(path.split(/[\\/]/).filter(Boolean).at(-1) ?? "伺服器");
  const problem = kit.scrollArea("沒有匯入的原因");
  problem.hidden = true;
  /** 正在核對，以及核對時按了取消。 */
  let [checking, dropped] = [false, false];
  const ok = kit.button("匯入", async () => {
    ok.disabled = checking = true;
    const done = kit.toastUntil("正在核對伺服器的檔案…");
    const end = working(`匯入「${name.trim()}」`, () => box.close());
    try {
      const id = await adoptServer(name, path);
      checking = false;
      // 按取消的那一刻剛好做完：從清單拿掉，原來的檔案不會動。
      if (dropped) return await removeServer(id).catch((error) => failed("取消之前已經匯入了", `沒有從清單拿掉：${reasonOf(error)}`));
      box.close();
      onDone(id);
    } catch (error) {
      checking = false;
      problem.hidden = false;
      problem.replaceChildren(kit.message("error", reasonOf(error)));
      ok.disabled = false;
    } finally { done(); end(); }
  }, { tone: "primary" });
  const box = kit.dialog({
    title: "匯入現有的伺服器",
    body: [
      kit.text(path, "soft", { wrap: true }),
      kit.field("名稱", kit.textField(name, (next) => { name = next; ok.disabled = next.trim() === ""; })),
      kit.message("info", "檔案留在原來的地方，不會搬動或修改。支援 1.20.5 以後的原版、Fabric 和 Paper；會連到 Mojang、FabricMC 或 PaperMC 核對是不是官方檔案。啟動檔裡自訂的參數不會帶進來。"),
      problem,
    ],
    actions: [kit.button("取消", () => box.close()), ok],
    onClose: () => {
      if (!checking) return;
      dropped = true;
      void cancelServer();
    },
  });
}

export const adoptFailed = (error: unknown) => failed("沒有匯入", error);
