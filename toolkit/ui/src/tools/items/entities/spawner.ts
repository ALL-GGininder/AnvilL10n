// 生怪磚的畫面（T4）：左側是生成的條件，中央是會生成的生物，右側是選取的生物。
import { type Effect, type EquipSlot, type Item, type Light, type Mob, type Spawner, parseSpawner, previewSpawner } from "../../../api";
import * as kit from "../../../kit";
import { clean, plainText } from "../shared/draft";
import { type Editor, type View, entityPage, extraEditor, flags, heading, inside, keepFocus, named, summary, tidy } from "./entities";
import { levelText } from "../shared/labels";
import { pickItem } from "../shared/library";
import { type Page, type Shell, itemSearch, mobSearch, short } from "../shared/shell";
import { textLine } from "../shared/texts";

const SLOTS: [EquipSlot, string][] = [["mainhand", "主手"], ["offhand", "副手"], ["head", "頭"], ["chest", "身體"], ["legs", "腿"], ["feet", "腳"]];
/** 遊戲每秒 20 tick；畫面上用秒。 */
const TICKS = 20;
const NATIVE = { delay: 20, min_delay: 200, max_delay: 800, count: 4, range: 4, max_nearby: 6, player_range: 16 };
/** 原版掉落裝備的機率（%）。 */
const DROP = 8.5;
/** 狀態效果最長幾秒。 */
const LONGEST = Math.floor(2_147_483_647 / TICKS);
const MAX_LIGHT = 15;

const first = (): Spawner => ({ mobs: [{ id: "zombie" }] });
const percent = (part: number) => `${Number((part * 100).toFixed(part < 0.1 ? 1 : 0))}%`;
const round = (value: number) => Number(value.toFixed(4));

const cleanMob = (mob: Mob): Mob => ({
  ...tidy({
    ...mob, name: named(mob.name), weight: mob.weight === 1 ? undefined : mob.weight,
    equipment: Object.fromEntries(Object.entries(mob.equipment ?? {}).map(([slot, item]) => [slot, clean(item)])),
  }),
  id: mob.id,
});
const cleanSpawner = (value: Spawner): Spawner => ({
  // `light` 是空的也有意義：不限亮度。
  ...tidy({ ...value, light: undefined }), ...(value.light ? { light: value.light } : {}), mobs: value.mobs.map(cleanMob),
});

export const spawnerPage = (shell: Shell): Page => entityPage<Spawner>(shell, {
  kind: "spawner", title: "生怪磚", forms: { command: "放置指令", give: "給予生怪磚" }, first, view, clean: cleanSpawner,
  preview: previewSpawner, parse: parseSpawner,
  suggest: ({ mobs }, things) => mobs.filter(({ id }) => id !== "").slice(0, 3).map(({ id, name }) => (named(name) ? plainText(name!).trim() : "") || things.mob(id).name).join("、") || "生怪磚",
  example: "貼上 /setblock … spawner{…}、給予生怪磚的 /give，或 {…}",
});

function view(editor: Editor<Spawner>): View {
  const { read, change, things, fields } = editor;
  const mobs = () => read().mobs;
  let at = 0;

  // ---------- 左側：生成的條件 ----------

  type Rule = keyof typeof NATIVE;
  const rule = (label: string, key: Rule, options: { min?: number; max?: number } = {}) =>
    fields.number(label, () => key, (value) => change({ [key]: value }), { placeholder: String(NATIVE[key]), max: 32767, ...options });
  const seconds = (label: string, key: "min_delay" | "max_delay" | "delay") =>
    fields.number(label, () => key, (value) => change({ [key]: value === undefined ? undefined : Math.round(value * TICKS) }),
      { placeholder: String(NATIVE[key] / TICKS), whole: false, step: 0.5, max: 1638 });
  const delays = { min_delay: seconds("最短間隔", "min_delay"), max_delay: seconds("最長間隔", "max_delay"), delay: seconds("第一次生成", "delay") };
  const DELAYS = ["min_delay", "max_delay", "delay"] as const;
  const rules = {
    count: rule("每次幾隻", "count", { min: 1 }), range: rule("生成範圍", "range"),
    max_nearby: rule("附近上限", "max_nearby", { min: 1 }), player_range: rule("玩家距離", "player_range", { min: -1 }),
  };

  type Lighting = "native" | "any" | "own";
  const lighting = kit.dropdown<Lighting>([{ value: "native", label: "照原版" }, { value: "any", label: "不限" }, { value: "own", label: "自訂" }], "native", (value) => {
    change({ light: value === "native" ? undefined : value === "any" ? {} : { block_max: 7 } });
    drawLight();
  }, "亮度與地形：");
  const limits: Record<keyof Light, kit.NumberControl> = {
    block_min: limit("火把等光源最低", "block_min", 0), block_max: limit("火把等光源最高", "block_max", MAX_LIGHT),
    sky_min: limit("天空的光最低", "sky_min", 0), sky_max: limit("天空的光最高", "sky_max", MAX_LIGHT),
  };
  function limit(label: string, key: keyof Light, native: number) {
    return fields.number(label, () => `light.${key}`, (value) => change({ light: { ...read().light, [key]: value } }), { placeholder: String(native), max: MAX_LIGHT });
  }
  const own = kit.stack(
    kit.field("火把等光源（最低～最高）", kit.columns(limits.block_min, limits.block_max)),
    kit.field("天空的光（最低～最高）", kit.columns(limits.sky_min, limits.sky_max)));
  const lightNote = kit.el("div");
  const drawLight = () => {
    // 欄位藏起來之後，打錯的內容不能繼續擋住指令。
    fields.clear("light.");
    const { light } = read();
    const now: Lighting = !light ? "native" : Object.values(light).some((v) => v !== undefined) ? "own" : "any";
    lighting.setValue(now);
    own.hidden = now !== "own";
    lightNote.replaceChildren(kit.text(now === "native" ? "怪物要在暗處、站得住的地方才會生成。" : "不再看原版的條件，白天和任何方塊上都能生成。", "muted", { wrap: true }));
    for (const key of Object.keys(limits) as (keyof Light)[]) limits[key].setNumber(light?.[key]);
  };
  const extra = extraEditor(() => read().extra ?? {}, (next) => change({ extra: next }), "keepPacked=0b");
  const drawLeft = () => {
    const now = read();
    for (const key of DELAYS) delays[key].setNumber(now[key] === undefined ? undefined : now[key] / TICKS);
    for (const key of ["count", "range", "max_nearby", "player_range"] as const) rules[key].setNumber(now[key]);
    drawLight();
    extra.draw();
  };

  // ---------- 中央：會生成的生物 ----------

  const list = kit.scrollArea("會生成的生物");
  const add = kit.button("新增生物", () => {
    change({ mobs: [...mobs(), { id: "" }] });
    at = mobs().length - 1;
    void draw().then(() => search.input.focus());
  });
  const main = kit.deck("會生成的生物", list, add);

  const about = (mob: Mob): string => {
    const { equipment = {}, effects = [], attributes = {}, extra: own = {} } = mob;
    const count = (n: number, words: string) => (n > 0 ? [words.replace("#", String(n))] : []);
    const on = [["baby", "幼年"], ["no_ai", "不會動"], ["invulnerable", "不會受傷"]].filter(([key]) => mob[key as keyof Mob]).map(([, label]) => label);
    return [
      ...(named(mob.name) ? [`「${plainText(mob.name!)}」`] : []), ...(mob.health === undefined ? [] : [`血量 ${mob.health}`]),
      ...count(Object.keys(equipment).length, "裝備 # 件"), ...count(effects.length, "效果 # 種"), ...count(Object.keys(attributes).length, "屬性 # 項"),
      ...on, ...count(Object.keys(own).length, "其他 NBT # 項")].join("、");
  };
  let turn = 0;
  const drawList = async () => {
    const mine = ++turn;
    const items = mobs().flatMap((mob) => Object.values(mob.equipment ?? {}).map((item) => item.id));
    // 提醒會提到原版的武器，所以名稱也要先查好。
    await things.load(items, mobs().map((mob) => mob.id));
    await things.load(mobs().flatMap((mob) => things.mob(mob.id).weapon ?? []), []);
    if (mine !== turn) return false;
    const total = mobs().reduce((sum, mob) => sum + (mob.weight ?? 1), 0);
    const focused = list.contains(document.activeElement) && document.activeElement !== list;
    const { scrollTop } = list;
    list.replaceChildren(...mobs().map((mob, i) => {
      const { name, url } = mob.id === "" ? { name: "還沒選", url: null } : things.mob(mob.id);
      return kit.entry(name, mobs().length > 1 ? percent((mob.weight ?? 1) / total) : "", about(mob), () => {
        at = i;
        void draw();
      }, { icon: kit.itemIcon(url), selected: i === at });
    }));
    list.scrollTop = scrollTop;
    const chosen = list.children[at] as HTMLElement | undefined;
    chosen?.scrollIntoView({ block: "nearest" });
    if (focused) chosen?.focus({ preventScroll: true });
    return true;
  };

  // ---------- 右側：選取的生物 ----------

  const body = kit.scrollArea("選取的生物");
  const right = kit.panel("menu", body);
  const now = () => mobs()[at];
  /** 改了選取的生物。清單的說明要跟著變，右側不用重畫，正在打的字才不會被打斷。 */
  const set = (changes: Partial<Mob>) => {
    change({ mobs: mobs().map((mob, i) => (i === at ? { ...mob, ...changes } : mob)) });
    drawHand();
    void drawList();
  };
  const field = (name: string) => () => `mobs.${at}.${name}`;
  const search = mobSearch(editor.where, (id) => {
    set({ id });
    void draw();
  });
  const name = textLine("名稱", undefined, (value) => set({ name: value }), "不顯示名稱", false);
  const health = fields.number("血量", field("health"), (value) => set({ health: value }), { whole: false, min: 0 });
  const weight = fields.number("機率（比重）", field("weight"), (value) => set({ weight: value }), { placeholder: "1", min: 1, max: 32767 });
  const states = flags([
    ["name_visible", "一直顯示名稱"], ["baby", "幼年"], ["no_ai", "不會動"], ["silent", "不發出聲音"],
    ["invulnerable", "不會受傷"], ["glowing", "發光外框"], ["persistent", "玩家走遠也不消失"]], (key, on) => set({ [key]: on }));
  const own2 = extraEditor(() => now()?.extra ?? {}, (next) => set({ extra: next }), "powered=1b");
  const equipment = kit.el("div", { className: "kit-equip" });
  const hand = kit.el("div");
  const effects = kit.stack();
  const attributes = kit.stack();

  const drawEquipment = () => {
    const { equipment: worn = {} } = now();
    equipment.replaceChildren(...SLOTS.map(([slot, label]) => {
      const item = worn[slot];
      const thing = item ? things.item(item.id) : null;
      return kit.row(kit.slot({
        label: `${label}：${thing?.name ?? "沒有"}`, icon: thing ? kit.itemIcon(thing.url) : kit.el("b", { className: "kit-item" }), count: item?.count,
        onClick: () => editSlot(slot, label),
      }), kit.text(label, item ? "normal" : "muted"));
    }));
  };
  /** 原版會拿武器的生物，有自訂設定後就空手了；一鍵補回去。 */
  const drawHand = () => {
    const weapon = things.mob(now().id).weapon;
    const bare = weapon !== undefined && !now().equipment?.mainhand && Object.keys(cleanMob(now())).some((key) => key !== "id" && key !== "weight");
    hand.hidden = !bare;
    if (bare) hand.replaceChildren(kit.button(`主手拿${things.item(weapon).name}`, () => wear("mainhand", { id: weapon }, now().drop_chances?.mainhand)));
  };
  /** `chance` 沒有時照原版的機率。身上只能有一個，所以存檔或物品畫面設定的數量都不留。 */
  const wear = (slot: EquipSlot, item: Item | null, chance: number | undefined) => {
    const { [slot]: _, ...worn } = now().equipment ?? {};
    const { [slot]: __, ...chances } = now().drop_chances ?? {};
    set({ equipment: item ? { ...worn, [slot]: { ...item, count: undefined } } : worn, drop_chances: item && chance !== undefined ? { ...chances, [slot]: chance } : chances });
    void draw();
  };
  /** 選裝備的彈窗。`start` 是目前的物品。 */
  const editSlot = (slot: EquipSlot, label: string, start = now().equipment?.[slot]) => {
    let item = start;
    let chance = now().drop_chances?.[slot];
    let broken = false;
    const said = kit.el("div");
    const drawSaid = () => {
      const own = item ? summary(item) : "";
      said.hidden = own === "";
      said.replaceChildren(kit.text(`已設定：${own}`, "soft", { wrap: true }));
      ok.disabled = !item || broken;
      more.disabled = !item || broken;
    };
    const find = itemSearch(editor.where, (id) => {
      item = { ...(item ?? {}), id };
      drawSaid();
    });
    if (item) find.setValue(things.item(item.id).name);
    const stored = kit.button("從存檔選", () => pickItem(async (picked) => {
      // 先查好譯名，搜尋欄才不會只有 ID。
      await things.load([picked.id], []);
      item = { ...picked, count: undefined };
      find.setValue(things.item(picked.id).name);
      drawSaid();
    }));
    const drop = kit.numberField(chance === undefined ? undefined : round(chance * 100), (value) => {
      broken = value !== undefined && (value < 0 || value > 100);
      drop.setInvalid(broken ? "要在 0～100 之間。" : null);
      if (!broken) chance = value === undefined ? undefined : round(value / 100);
      drawSaid();
    }, { label: "死亡時掉落的機率", min: 0, max: 100, placeholder: String(DROP), onBroken: () => { broken = true; drawSaid(); } });
    const finish = (next: Item | null) => {
      box.close();
      wear(slot, next, chance);
    };
    const ok = kit.button("套用", () => finish(item!), { tone: "primary" });
    const more = kit.button("名稱、附魔等設定", () => {
      // 先套用選好的物品和機率；在那邊按取消，只是不要那邊的設定。
      finish(item!);
      editor.edit(item!, `「${things.mob(now().id).name}」的${label}`, (done) => wear(slot, done, chance));
    });
    const box: HTMLDialogElement = kit.dialog({
      title: label, body: [kit.field("物品", find), stored, said, more, kit.field("死亡時掉落的機率（%）", drop)],
      actions: [...(start ? [kit.button("拿掉", () => finish(null))] : []), kit.button("取消", () => box.close()), ok],
    });
    drawSaid();
  };

  const effectName = (id: string) => editor.lists().effects.find((e) => e.id === short(id))?.name ?? short(id);
  const drawEffects = () => effects.replaceChildren(
    ...(now().effects ?? []).map((effect, i) => kit.entry(effectName(effect.id), levelText(effect.level ?? 1),
      `${effect.duration === undefined ? "永久" : `${round(effect.duration / TICKS)} 秒`}${effect.hide_particles ? "，沒有粒子" : ""}`, () => editEffect(effect, i))),
    kit.button("新增效果", () => editEffect({ id: "speed" }, null)));
  const editEffect = (start: Effect, index: number | null) => {
    let next = { ...start };
    const wrong = new Set<string>();
    const check = (key: string, bad: boolean, control: kit.NumberControl, reason: string) => {
      if (bad) wrong.add(key);
      else wrong.delete(key);
      control.setInvalid(bad ? reason : null);
      ok.disabled = wrong.size > 0;
    };
    const finish = (list: Effect[]) => {
      box.close();
      set({ effects: list });
      drawEffects();
      (effects.children[index ?? effects.childElementCount - 1] as HTMLElement | undefined ?? effects.lastElementChild as HTMLElement).focus({ preventScroll: true });
    };
    const all = () => [...(now().effects ?? [])];
    const save = () => {
      const list = all();
      if (index === null) list.push(next);
      else list[index] = next;
      finish(list);
    };
    const ok = kit.button("套用", save, { tone: "primary" });
    const options = editor.lists().effects.map(({ id, name }) => ({ value: id, label: name ?? id, note: name ? id : undefined }));
    if (!options.some((o) => o.value === short(next.id))) options.unshift({ value: short(next.id), label: short(next.id), note: undefined });
    const level = kit.numberField(next.level, (value) => {
      check("level", value !== undefined && (!Number.isInteger(value) || value < 1 || value > 256), level, "要在 1～256 之間。");
      next = { ...next, level: value };
    }, { label: "等級", min: 1, max: 256, placeholder: "1", buttons: true, onBroken: () => check("level", true, level, "只能填數字。") });
    const time = kit.numberField(next.duration === undefined ? undefined : round(next.duration / TICKS), (value) => {
      check("time", value !== undefined && (value <= 0 || value > LONGEST), time, value! > 0 ? `最多 ${LONGEST} 秒；清空是永久。` : "要大於 0；清空是永久。");
      next = { ...next, duration: value === undefined ? undefined : Math.max(1, Math.round(value * TICKS)) };
    }, { label: "持續幾秒", min: 1, placeholder: "永久", onBroken: () => check("time", true, time, "只能填數字。") });
    const box: HTMLDialogElement = kit.dialog({
      title: index === null ? "新增效果" : effectName(start.id),
      body: [
        kit.field("效果", kit.dropdown(options, short(next.id), (id) => { next = { ...next, id }; })),
        kit.field("等級", level), kit.field("持續幾秒", time),
        kit.checkbox("不顯示粒子", next.hide_particles ?? false, (on) => { next = { ...next, hide_particles: on || undefined }; })],
      actions: [...(index === null ? [] : [kit.button("移除", () => finish(all().filter((_, i) => i !== index)))]), kit.button("取消", () => box.close()), ok],
    });
  };

  const attributeName = (id: string) => editor.catalog().attributes.find((a) => a.id === short(id))?.name ?? short(id);
  const drawAttributes = () => attributes.replaceChildren(
    ...Object.entries(now().attributes ?? {}).map(([id, value]) => kit.entry(attributeName(id), String(value), "", () => editAttribute(id, value))),
    kit.button("新增屬性", () => editAttribute(null, undefined)));
  /** `from` 是要改的那一項；`null` 是新增。 */
  const editAttribute = (from: string | null, start: number | undefined) => {
    // 已經有的不再列出來，選到才不會把它蓋掉。血量有自己的欄位。
    const used = ["max_health", ...Object.keys(now().attributes ?? {}).filter((key) => key !== from).map(short)];
    const options = editor.catalog().attributes.filter((a) => !used.includes(a.id)).map(({ id, name }) => ({ value: id, label: name, note: name === id ? undefined : id }));
    const first = options.find((o) => o.value === "movement_speed") ?? options[0];
    let [id, value] = [from === null ? first?.value ?? "" : short(from), start];
    const finish = (add: boolean) => {
      const { [from ?? ""]: _, ...others } = now().attributes ?? {};
      box.close();
      set({ attributes: add ? { ...others, [id]: value! } : others });
      drawAttributes();
      (attributes.lastElementChild as HTMLElement).focus({ preventScroll: true });
    };
    const ok = kit.button("套用", () => finish(true), { tone: "primary", disabled: value === undefined });
    if (!options.some((o) => o.value === id)) options.unshift({ value: id, label: id, note: undefined });
    const number = kit.numberField(value, (next) => { value = next; ok.disabled = next === undefined; },
      { label: "數值", step: 0.05, placeholder: "例如 0.35", onBroken: () => { ok.disabled = true; } });
    const box: HTMLDialogElement = kit.dialog({
      title: from === null ? "新增屬性" : attributeName(from),
      body: [
        kit.field("屬性", kit.dropdown(options, id, (next) => { id = next; })), kit.field("數值", number),
        kit.text("這是生物本身的數值，會取代原版的。一般殭屍的移動速度是 0.23，攻擊傷害是 3。", "muted", { wrap: true })],
      actions: [...(from === null ? [] : [kit.button("移除", () => finish(false))]), kit.button("取消", () => box.close()), ok],
    });
  };

  const drawRight = () => {
    fields.clear("mobs.");
    const mob = now();
    if (!mob) return body.replaceChildren(kit.stack(kit.text("還沒有生物。請按「新增生物」。", "soft", { wrap: true })));
    const chosen = mob.id !== "";
    const thing = things.mob(mob.id);
    search.setValue(chosen ? thing.name : "");
    name.setText(mob.name);
    health.setNumber(mob.health);
    weight.setNumber(mob.weight);
    states.draw(mob);
    // 沒有幼年的生物不用出現；匯入時已經勾了的要看得到才能關掉。
    states.nodes[1].hidden = !thing.baby && !mob.baby;
    own2.draw();
    drawEquipment();
    drawHand();
    drawEffects();
    drawAttributes();
    const remove = kit.button("移除這種生物", () => {
      change({ mobs: mobs().filter((_, i) => i !== at) });
      at = Math.max(0, at - 1);
      void draw();
    });
    body.replaceChildren(kit.stack(
      kit.text(`第 ${at + 1} 種生物`, "warning"), kit.field("生物", search),
      ...(chosen ? [
        ...(mobs().length > 1 ? [kit.field("機率（比重）", weight)] : []),
        kit.field("名稱", name), kit.field("血量", health),
        heading("裝備"), equipment, hand, heading("狀態效果"), effects, heading("屬性"), attributes,
        heading("其他"), ...states.nodes, own2.node] : []),
      ...(mobs().length > 1 ? [remove] : [])));
  };
  const draw = async () => { if (await drawList()) keepFocus(body, drawRight); };

  return {
    left: [
      heading("生成間隔（秒）"), kit.columns(kit.field("最短", delays.min_delay), kit.field("最長", delays.max_delay)),
      kit.field("放下後，第一次生成要等", delays.delay),
      heading("數量與範圍（格）"), kit.columns(kit.field("每次幾隻", rules.count), kit.field("生成範圍", rules.range)),
      kit.columns(kit.field("附近上限", rules.max_nearby), kit.field("玩家距離", rules.player_range)),
      kit.text("玩家距離填 -1 是不限。", "muted", { wrap: true }),
      lighting, own, lightNote, heading("其他 NBT"), extra.node],
    main, right,
    draw() {
      drawLeft();
      at = Math.max(0, Math.min(at, mobs().length - 1));
      void draw();
    },
    label(path) {
      const [, index, rest = ""] = /^mobs\.(\d+)\.?(.*)$/.exec(path) ?? [];
      if (index !== undefined) {
        const mob = mobs()[Number(index)];
        const who = mobs().length > 1 || !mob?.id ? `第 ${Number(index) + 1} 種生物` : things.mob(mob.id).name;
        const [key, second, ...more] = rest.split(".");
        const slot = SLOTS.find(([id]) => id === second)?.[1];
        if (key === "equipment" && slot) return `${who}的${slot}${inside(more.join("."), editor.catalog())}`;
        if (key === "drop_chances" && slot) return `${who}的${slot}掉落機率`;
        if (key === "effects") return `${who}的第 ${Number(second) + 1} 個效果`;
        if (key === "attributes") return `${who}的「${attributeName(rest.slice("attributes.".length))}」`;
        const words = { weight: "機率", name: "名稱", health: "血量", baby: "幼年", extra: second }[key];
        return words ? `${who}的「${words}」` : who;
      }
      const [key, second] = path.split(".");
      return { mobs: "生物", delay: "第一次生成", min_delay: "最短間隔", max_delay: "最長間隔", count: "每次幾隻", range: "生成範圍",
        max_nearby: "附近上限", player_range: "玩家距離", light: "亮度", extra: second, give: "給予生怪磚" }[key];
    },
    mark(errors) {
      const reason = (path: string) => errors.find((e) => e.field === path || e.field.startsWith(`${path}.`))?.message ?? null;
      for (const key of DELAYS) delays[key].setInvalid(reason(key));
      for (const key of ["count", "range", "max_nearby", "player_range"] as const) rules[key].setInvalid(reason(key));
      search.setInvalid(reason(`mobs.${at}.id`));
      name.setInvalid(reason(`mobs.${at}.name`));
      health.setInvalid(reason(`mobs.${at}.health`));
      weight.setInvalid(reason(`mobs.${at}.weight`));
    },
  };
}
