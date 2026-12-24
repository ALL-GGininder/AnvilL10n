// 村民商人的畫面（T4）：中央是交易清單，右側是選取的那一格和那一筆交易。
import { type Item, type Trade, type Villager, parseVillager, previewVillager } from "../../../api";
import * as kit from "../../../kit";
import { clean, plainText } from "../shared/draft";
import { pickItem } from "../shared/library";
import { type Editor, type View, entityPage, extraEditor, flags, heading, inside, keepFocus, named, summary, tidy } from "./entities";
import { type Page, type Shell, itemSearch, short } from "../shared/shell";
import { textLine } from "../shared/texts";

type Side = "buy" | "buy_b" | "sell";
const SIDES: Record<Side, string> = { buy: "付出", buy_b: "第二種付出", sell: "商品" };
/** 遊戲沒有生態域種類的譯名。 */
const BIOMES: Record<string, string> = { plains: "平原", desert: "沙漠", jungle: "叢林", savanna: "莽原", snow: "雪地", swamp: "沼澤", taiga: "針葉林" };
const LEVELS = ["1（最低）", "2", "3", "4", "5（最高）"];
const FACINGS: [string, string][] = [["", "不指定"], ["0", "南"], ["90", "西"], ["180", "北"], ["-90", "東"]];

const first = (): Villager => ({ profession: "farmer", trades: [{ buy: { id: "emerald" }, sell: { id: "bread" } }] });

const cleanTrade = (trade: Trade): Trade => ({
  ...tidy(trade), buy: clean(trade.buy), sell: clean(trade.sell), ...(trade.buy_b ? { buy_b: clean(trade.buy_b) } : {}),
});

export const villagerPage = (shell: Shell): Page => entityPage<Villager>(shell, {
  kind: "villager", title: "村民商人", forms: { command: "召喚指令", give: "給予生怪蛋" }, first, view,
  clean: (value) => tidy({
    ...value, name: named(value.name), trades: (value.trades ?? []).map(cleanTrade),
    // 換成流浪商人時，欄位已經藏起來，換回來還要在，所以只是不送出。
    ...(value.kind === "wandering_trader" ? { profession: undefined, biome: undefined, level: undefined } : {}),
  }),
  preview: previewVillager, parse: parseVillager,
  suggest: ({ name }) => (named(name) ? plainText(name!).trim() : "") || "村民商人",
  example: "貼上 /summon villager…、給予生怪蛋的 /give，或 {…}",
});

function view(editor: Editor<Villager>): View {
  const { read, change, things, fields } = editor;
  const trades = () => read().trades ?? [];
  let [row, side]: [number, Side] = [0, "buy"];
  /** 剛從物品畫面回來，焦點要回到原來的按鈕。 */
  let back = false;

  // ---------- 左側 ----------

  const name = textLine("名稱", undefined, (value) => change({ name: value }), "例如 老王的店", false);
  const kind = kit.dropdown<NonNullable<Villager["kind"]>>([{ value: "villager", label: "村民" }, { value: "wandering_trader", label: "流浪商人" }], "villager", (value) => {
    change({ kind: value });
    drawJob();
  }, "種類：");
  const profession = kit.dropdown<string>([], "", (value) => change({ profession: value === "none" ? undefined : value }), "職業：");
  const biome = kit.dropdown<string>([], "", (value) => change({ biome: value === "" ? undefined : value }), "外觀：");
  const level = kit.dropdown(LEVELS.map((label, i) => ({ value: String(i + 1), label })), "1", (value) => change({ level: Number(value) }), "等級：");
  const facing = kit.dropdown(FACINGS.map(([value, label]) => ({ value, label })), "", (value) => change({ facing: value === "" ? undefined : Number(value) }), "面向：");
  const states = flags([["name_visible", "一直顯示名稱"], ["no_ai", "不會動"], ["silent", "不發出聲音"], ["invulnerable", "不會受傷"]], (key, on) => change({ [key]: on }));
  const extra = extraEditor(() => read().extra ?? {}, (next) => change({ extra: next }), "Tags=[\"shop\"]");
  const drawJob = () => {
    const own = read().kind !== "wandering_trader";
    for (const node of [profession, biome, level]) node.hidden = !own;
  };
  const drawLeft = () => {
    const now = read();
    const { professions, biomes } = editor.lists();
    const known = <T extends { value: string; label: string }>(list: T[], value: string) =>
      (value === "" || list.some((o) => o.value === value) ? list : [...list, { value, label: value }]);
    const job = short(now.profession ?? "none");
    const look = short(now.biome ?? "");
    profession.setOptions(known(professions.map(({ id, name }) => ({ value: id, label: id === "none" ? "沒有" : name ?? id })), job));
    profession.setValue(job);
    biome.setOptions(known([{ value: "", label: "不指定" }, ...biomes.map(({ id }) => ({ value: id, label: BIOMES[id] ?? id }))], look));
    biome.setValue(look);
    name.setText(now.name);
    kind.setValue(now.kind ?? "villager");
    level.setValue(String(now.level ?? 1));
    const at = now.facing === undefined ? "" : String(now.facing);
    facing.setOptions([...FACINGS, ...(FACINGS.some(([value]) => value === at) ? [] : [[at, `${at} 度`] as [string, string]])].map(([value, label]) => ({ value, label })));
    facing.setValue(at);
    states.draw(now);
    extra.draw();
    drawJob();
  };

  // ---------- 中央：交易清單 ----------

  const list = kit.scrollArea("交易清單");
  const add = kit.button("新增交易", () => {
    const last = trades().at(-1);
    // 新的一筆沿用上一筆的付出，通常都是綠寶石。
    void edit([...trades(), { buy: last ? { id: last.buy.id } : { id: "emerald" }, sell: { id: "" } }], trades().length, "sell")
      .then(() => search.input.focus());
  });
  const main = kit.deck("交易（付出 → 商品）", list, add);

  /** 換了交易的內容，並選取其中一格。 */
  const edit = (next: Trade[], at = row, on = side) => {
    change({ trades: next });
    [row, side] = [Math.max(0, Math.min(at, next.length - 1)), on];
    return draw();
  };
  const set = (changes: Partial<Trade>) => trades().map((trade, i) => (i === row ? { ...trade, ...changes } : trade));

  const slot = (trade: Trade, at: number, on: Side) => {
    const item = trade[on];
    const thing = item && item.id !== "" ? things.item(item.id) : null;
    const name = thing ? `${thing.name}${(item!.count ?? 1) > 1 ? ` × ${item!.count}` : ""}` : on === "buy_b" ? "沒有" : "還沒選";
    // 空的格子要看得出來還沒選，第二種付出則本來就可以是空的。
    const icon = thing ? kit.itemIcon(thing.url) : on === "buy_b" ? kit.el("b", { className: "kit-item" }) : kit.itemIcon(null);
    const node = kit.slot({ label: `${SIDES[on]}：${name}`, icon, count: item?.count, selected: at === row && on === side, onClick: () => {
      [row, side] = [at, on];
      void draw();
    } });
    node.dataset.at = `${at} ${on}`;
    return node;
  };
  const note = ({ max_uses }: Trade) => (max_uses === undefined ? "不限次數" : `${max_uses} 次`);

  // ---------- 右側：選取的格子與交易 ----------

  const body = kit.scrollArea("選取的交易");
  const right = kit.panel("menu", body);
  const search = itemSearch(editor.where, (id) => pick({ ...(trades()[row][side] ?? {}), id }));
  const pick = (item: Item) => void edit(set({ [side]: item }));
  const field = (name: string) => () => `trades.${row}.${name}`;
  const count = fields.number("數量", () => `trades.${row}.${side}.count`, (value) => {
    change({ trades: set({ [side]: { ...trades()[row][side]!, count: value } }) });
    void drawList();
  }, { placeholder: "1", min: 1, max: 99 });
  const uses = fields.number("最多次數", field("max_uses"), (value) => { change({ trades: set({ max_uses: value }) }); void drawList(); }, { placeholder: "不限", min: 1 });
  const xp = fields.number("村民經驗", field("xp"), (value) => change({ trades: set({ xp: value }) }), { placeholder: "0" });
  const multiplier = fields.number("價錢浮動", field("price_multiplier"), (value) => change({ trades: set({ price_multiplier: value }) }), { placeholder: "0", whole: false, step: 0.05, max: 1000 });
  const reward = kit.checkbox("不給玩家經驗", false, (on) => change({ trades: set({ no_reward: on }) }));
  const move = (by: number) => {
    const next = [...trades()];
    next.splice(row + by, 0, ...next.splice(row, 1));
    void edit(next, row + by);
  };

  const drawRight = () => {
    fields.clear("trades.");
    const trade = trades()[row];
    if (!trade) return body.replaceChildren(kit.stack(kit.text("還沒有交易。沒有交易時，遊戲會產生原版的隨機交易。", "soft", { wrap: true })));
    const item = trade[side];
    const chosen = item !== undefined && item.id !== "";
    const title = `第 ${row + 1} 筆的${SIDES[side]}`;
    search.setValue(chosen ? things.item(item.id).name : "");
    count.setNumber(item?.count);
    uses.setNumber(trade.max_uses);
    xp.setNumber(trade.xp);
    multiplier.setNumber(trade.price_multiplier);
    reward.setChecked(trade.no_reward ?? false);
    const own = chosen ? summary(item) : "";
    const full = kit.button("名稱、附魔等設定", () => editor.edit(trades()[row][side]!, title, (done) => {
      back = true;
      pick(done);
    }));
    const up = kit.button("上移", () => move(-1), { disabled: row === 0 });
    const down = kit.button("下移", () => move(1), { disabled: row === trades().length - 1 });
    body.replaceChildren(kit.stack(
      kit.text(title, "warning"), kit.field("物品", search),
      kit.button("從存檔選", () => pickItem(pick)),
      ...(chosen ? [
        kit.field("數量", count),
        ...(own ? [kit.text(`已設定：${own}`, "soft", { wrap: true })] : []),
        full,
        ...(side === "buy_b" ? [kit.button("不用第二種", () => void edit(set({ buy_b: undefined }), row, "buy"))] : []),
      ] : side === "buy_b" ? [kit.text("沒有第二種付出。選一個物品就會加上。", "muted", { wrap: true })] : []),
      heading("這筆交易"),
      kit.columns(kit.field("最多次數", uses), kit.field("村民經驗", xp)),
      kit.field("價錢浮動", multiplier), reward,
      kit.columns(up, down),
      kit.button("刪除這筆交易", () => void edit(trades().filter((_, i) => i !== row)))));
    if (back) full.focus({ preventScroll: true });
    back = false;
  };
  const drawList = async () => {
    const mine = ++turn;
    await things.load(trades().flatMap((trade) => [trade.buy, trade.buy_b, trade.sell]).flatMap((item) => item?.id ?? []), []);
    // 等的時候又改了。
    if (mine !== turn) return false;
    const focused = (document.activeElement as HTMLElement | null)?.closest<HTMLElement>(".kit-trade [data-at]") ? `${row} ${side}` : null;
    const { scrollTop } = list;
    list.replaceChildren(...trades().map((trade, i) =>
      kit.tradeRow(`第 ${i + 1} 筆交易`, [slot(trade, i, "buy"), slot(trade, i, "buy_b")], slot(trade, i, "sell"), note(trade))));
    list.scrollTop = scrollTop;
    const chosen = list.querySelector<HTMLElement>(`[data-at="${row} ${side}"]`);
    chosen?.scrollIntoView({ block: "nearest" });
    if (focused) chosen?.focus({ preventScroll: true });
    return true;
  };
  let turn = 0;
  const draw = async () => { if (await drawList()) keepFocus(body, drawRight); };

  return {
    left: [kind, kit.field("名稱", name), profession, biome, level, facing, ...states.nodes, heading("其他 NBT"), extra.node],
    main, right,
    draw() {
      drawLeft();
      row = Math.max(0, Math.min(row, trades().length - 1));
      void draw();
    },
    label(path) {
      const [, at, on, rest = ""] = /^trades\.(\d+)\.?(buy_b|buy|sell)?\.?(.*)$/.exec(path) ?? [];
      if (at !== undefined) {
        const trade = `第 ${Number(at) + 1} 筆交易`;
        if (on) return `${trade}的${SIDES[on as Side]}${inside(rest === "id" ? "" : rest, editor.catalog())}`;
        return { max_uses: `${trade}的「最多次數」`, xp: `${trade}的「村民經驗」`, price_multiplier: `${trade}的「價錢浮動」` }[rest] ?? trade;
      }
      const [key, second] = path.split(".");
      return { name: "名稱", profession: "職業", biome: "外觀", level: "等級", trades: "交易", facing: "面向", extra: second }[key];
    },
    mark(errors) {
      const reason = (path: string) => errors.find((e) => e.field === path || e.field.startsWith(`${path}.`))?.message ?? null;
      name.setInvalid(reason("name"));
      count.setInvalid(reason(`trades.${row}.${side}.count`));
      search.setInvalid(reason(`trades.${row}.${side}.id`));
      for (const [key, control] of [["max_uses", uses], ["xp", xp], ["price_multiplier", multiplier]] as const) control.setInvalid(reason(`trades.${row}.${key}`));
    },
  };
}
