// 物品、村民商人、生怪磚三個畫面共用的部分：切換、版本選單、指令列、搜尋欄。
import { type Catalog, type Found, type Item, type VersionInfo, describeItem, describeMob, searchItems, searchMobs } from "../../../api";
import * as kit from "../../../kit";
import { canHost } from "../../servers/host";
import { sendDialog } from "../../servers/send";
import { notesDialog } from "./dialogs";
import type { Note } from "./draft";
import type { Library } from "./library";
import { pictureUrl } from "./picture";

/** 三個畫面。 */
export type Kind = "item" | "villager" | "spawner";

/** 外層：記住目前的版本，在三個畫面之間切換。 */
export interface Shell {
  /** 新的在前。 */
  readonly versions: VersionInfo[];
  readonly version: string;
  /** 三個畫面一起換版本。 */
  setVersion(version: string): void;
  show(kind: Kind): void;
  /** 切到物品畫面設定一個物品；按「完成」後回到原來的畫面，並交出設定好的物品。 */
  edit(item: Item, title: string, done: (item: Item) => void): void;
}

export interface Page {
  node: HTMLElement;
  /** 版本或遊戲換了，重新取得清單再重畫。 */
  reload(): void;
  /** 切過來時，把焦點放到第一個可以操作的地方。 */
  focus(): void;
}

export const short = (id: string) => id.replace(/^minecraft:/, "");
export const reasonOf = (error: unknown): string => (typeof error === "string" ? error : (error as { message?: string } | null)?.message ?? String(error));
/** 圖示來自哪個遊戲版本；沒有譯名，或那個版本的圖讀不到時用最新的正式版。 */
export const pictures = ({ source }: Catalog): string => ("game" in source && source.game.pictures ? source.game.version : "latest");
/** 大版本：`1.21.4` 是 `1.21`，`26.4.1` 是 `26`。 */
const major = (version: string) => /^(1\.\d+|\d+)/.exec(version)![0];

/** 左側最上面的「產生：」。選了別的就切過去，這裡仍然顯示自己。 */
export function kindMenu(shell: Shell, own: Kind): HTMLElement {
  const node = kit.dropdown<Kind>([{ value: "item", label: "物品" }, { value: "villager", label: "村民商人" }, { value: "spawner", label: "生怪磚" }], own, (kind) => {
    node.setValue(own);
    shell.show(kind);
  }, "產生：");
  return node;
}

export interface PageMenu { node: HTMLElement; /** 顯示目前的版本。 */ sync(): void }

/** 中央左上角的箭頭：匯入指令、存檔和指令版本。 */
export function pageMenu(shell: Shell, onImport: () => void, saves: Library): PageMenu {
  // 大多數版本的狀態相同，所以寫在選單最下面，不必每個都標。
  const inferred = shell.versions.filter(({ support }) => support !== "verified").length;
  const some = inferred > 0 && inferred < shell.versions.length;
  const groups: kit.OptionGroup<string>[] = [];
  for (const { version, support } of shell.versions) {
    if (groups.at(-1)?.label !== major(version)) groups.push({ label: major(version), options: [] });
    groups.at(-1)!.options.push({ value: version, label: version, note: some && support !== "verified" ? "?" : undefined });
  }
  const versions = kit.sideMenu(groups, shell.version, (next) => shell.setVersion(next), "指令版本：", some ? "有 ? 的是推定" : inferred ? "以上都是推定" : "");
  const node = kit.flyout("", kit.button("匯入指令", onImport), kit.button("存檔", saves.save), kit.button("開啟存檔", saves.open), versions);
  const sync = () => {
    versions.setValue(shell.version);
    // 收起來時看不到版本，所以寫在箭頭的名稱裡。
    node.setLabel(`功能，指令版本 ${shell.version}`);
  };
  sync();
  return { node, sync };
}

// ---------- 指令列 ----------

export interface Output {
  /** 放在底部：訊息，以及「重置、指令、複製」。 */
  nodes: HTMLElement[];
  /** `text` 是空的時候不能複製。 */
  show(text: string, notes: Note[]): void;
  fail(reason: string): void;
}

/** `ready` 等畫面追上最後一次修改；`hint` 是複製後要提醒的事。 */
export function output(shell: Shell, clear: HTMLElement, ready: () => Promise<void>, hint: (text: string) => string): Output {
  const command = kit.textField("", () => {}, { label: "指令", readOnly: true });
  const said = kit.el("div");
  const copyCommand = async () => {
    await ready();
    const { value } = command.input;
    if (value === "") return;
    try {
      await navigator.clipboard.writeText(value);
      kit.toast("已複製", hint(value));
    } catch {
      // 讓使用者自己按 Ctrl+C。
      command.input.focus();
      command.input.select();
      kit.toast("沒有複製成功", "指令已經選取，請按 Ctrl+C。");
    }
  };
  const copy = kit.button("複製指令", () => void copyCommand(), { tone: "primary" });
  const send = kit.button("送到伺服器", async () => {
    await ready();
    if (command.input.value) sendDialog(command.input.value, shell.version);
  });
  const write = (text: string) => {
    command.setValue(text);
    copy.disabled = text === "";
    // 只有 NBT 或物品參數時不是指令，送了也沒有用。
    send.disabled = !/^\/?(give|summon|setblock) /.test(text);
  };
  return {
    nodes: [said, kit.row(clear, command, ...(canHost() ? [send] : []), copy)],
    show(text, all) {
      write(text);
      const [first] = all;
      if (!first) return said.replaceChildren();
      const more = kit.button(`全部 ${all.length} 則`, () => notesDialog("錯誤與提醒", all));
      said.replaceChildren(all.length === 1 ? kit.message(first.kind, first.text)
        : kit.row(kit.message(first.kind, first.text), kit.spacer(), more));
    },
    fail(reason) {
      write("");
      said.replaceChildren(kit.message("error", reason));
    },
  };
}

// ---------- 搜尋與圖示 ----------

/** 搜尋結果最多列幾個。 */
const LISTED = 40;
/** 查詢時要用的版本，和圖示來自哪個遊戲版本。 */
export type Where = () => { version: string; at: string };

const search = (find: (query: string, version: string, limit: number) => Promise<Found>, where: Where, what: string) => async (query: string) => {
  const { version, at } = where();
  const found = await find(query, version, LISTED);
  return {
    hits: await Promise.all(found.items.map(async ({ id, name, look }) =>
      ({ value: id, label: name ?? id, note: name ? id : undefined, icon: kit.itemIcon(await pictureUrl(look, at)) }))),
    message: found.total === 0 ? "沒有找到。請換一個比較短的字。" : found.approximate ? `沒有完全符合的，以上是相近的${what}。`
      : found.total > found.items.length ? `共 ${found.total} 個，只列出前 ${found.items.length} 個。` : undefined,
  };
};

export const itemSearch = (where: Where, onPick: (id: string) => void): kit.SearchControl =>
  kit.searchField("", { label: "物品", placeholder: "例如 iron_sword", search: search(searchItems, where, "物品"), onPick });
export const mobSearch = (where: Where, onPick: (id: string) => void): kit.SearchControl =>
  kit.searchField("", { label: "生物", placeholder: "例如 zombie", search: search(searchMobs, where, "生物"), onPick });

/** 一種物品或生物的名稱與圖示。`weapon`、`baby` 只有生物有。 */
export interface Thing { name: string; url: string | null; weapon?: string; baby?: boolean }

/** 畫面上用到的物品與生物。查過的會記住，換版本或遊戲時清掉。 */
export class Things {
  #known = new Map<string, Thing>();

  constructor(private readonly where: Where) {}

  clear(): void { this.#known.clear(); }

  /** 還沒查過時只有 ID。 */
  item = (id: string): Thing => this.#known.get(`item ${short(id)}`) ?? { name: short(id), url: null };
  mob = (id: string): Thing => this.#known.get(`mob ${short(id)}`) ?? { name: short(id), url: null };

  /** 把訊息裡「」包起來的 ID 換成看得懂的名稱。 */
  translate(message: string): string {
    return message.replaceAll(/「([a-z_]+)」/g, (all, id: string) => {
      const known = this.#known.get(`mob ${id}`) ?? this.#known.get(`item ${id}`);
      return known ? `「${known.name}」` : all;
    });
  }

  /** 查好之後才能畫。查不到的（例如這個版本沒有）只顯示 ID。 */
  async load(items: string[], mobs: string[]): Promise<void> {
    const { version, at } = this.where();
    const find = async (key: string, ask: () => Promise<Thing>) => {
      if (this.#known.has(key)) return;
      const thing = await ask().catch(() => null);
      if (thing && this.where().version === version) this.#known.set(key, thing);
    };
    const each = (ids: string[]) => [...new Set(ids.map(short))].filter((id) => id !== "");
    await Promise.all([
      ...each(items).map((id) => find(`item ${id}`, async () => {
        const { name, look } = await describeItem(id, version);
        return { name: name ?? id, url: await pictureUrl(look, at) };
      })),
      ...each(mobs).map((id) => find(`mob ${id}`, async () => {
        const { name, look, weapon, baby } = await describeMob(id, version);
        return { name: name ?? id, url: await pictureUrl(look, at), weapon, baby };
      })),
    ]);
  }
}
