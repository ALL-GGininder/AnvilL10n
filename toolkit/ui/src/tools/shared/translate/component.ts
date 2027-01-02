// 元件工具的型別與呼叫（docs/介面規格.md 第 3 節）。畫面不直接呼叫 invoke。
import { type ComponentError, type ErrorCode, type Kind, callComponent } from "../../../api";
import type { TipText } from "../../../kit";

export type Stage = "names" | "waiting_for_person" | "text" | "done";
export type Filter = "all" | "pending" | "person" | "failed" | "translated" | "skipped" | "hidden";
export type Action = "confirm" | "release" | "skip" | "unskip" | "separate" | "join";

export type Counts = Progress["counts"];
export interface Progress {
  workspace: string;
  stage: Stage;
  revision: number;
  counts: {
    total: number; pending: number; translated: number; waiting_for_person: number; failed: number; skipped: number;
    /** 因為含有玩家名稱，沒有送給 AI、保留英文的，不算在 `total` 裡。元件 1.2.3 才有。 */
    hidden?: number;
  };
  person: number;
  names: { total: number; confirmed: number };
  /**
   * 還原還沒做完：譯文換好了，但新的成品還沒換上。`batches` 是 `null` 代表那份紀錄已損壞，要另選一份。
   * 還原的工作正在執行時也會有。
   */
  unfinished_restore: { batches: number[] | null } | null;
  /** 只有地圖。`missing`：舊的工作區還沒有顏色資料，用 `add_styles` 補上。 */
  styles?: "ready" | "missing";
  /** 只有模組：還要幾批。 */
  estimate?: number;
}

/** 有顏色的原文與譯文；沒有樣式、譯文的標記不合格，或還沒有顏色資料時是 `null`。 */
interface Spans { text_spans: TipText[] | null; translation_spans: TipText[] | null }

export interface TextItem extends Spans {
  id: string;
  kind: "name" | "text";
  /** 細分的類型；`mod_name` 是模組裡物品、方塊等的名稱，英文相同的共用譯文。 */
  type?: string;
  where: string;
  text: string;
  translation: string | null;
  /** 篩選用的四種以外，還有 `skip`（不翻譯）、`hidden`（含有玩家名稱，可以自己填）和 `unsupported`（不能修改）。 */
  status: "pending" | "translated" | "person" | "failed" | "skip" | "hidden" | "unsupported";
  reason: string | null;
  by: string | null;
  confirmed: boolean;
  /** 名稱：同名但意思不同，單獨翻譯。 */
  separate: boolean;
  version: string;
}

export interface NameItem extends Spans {
  id: string;
  source: string;
  target: string | null;
  /** 帶標記的原文與譯文；原文沒有標記時都是 `null`。 */
  markup: string | null;
  marked: string | null;
  confirmed: boolean;
  places: number;
  separate: boolean;
  version: string;
}

export interface Workspace {
  name: string;
  map_name: string;
  version: string;
  stage: Stage;
  translated: number;
  total: number;
  selected: boolean;
  /** 原圖的形式，匯出時相同；模組翻譯的專案是 `mods`。 */
  form: "zip" | "folder" | "mods";
  /** 紀錄損壞、現在打不開的原因和下一步；還原之前的紀錄就能再用。正常時是 `null`。 */
  problem: string | null;
}

/** `restyled`：打的是沒有標記的字，樣式已自動分配。 */
export type Edited = { item: TextItem; restyled?: boolean } | { conflict: true; mine: string; theirs: string | null; item: TextItem };
export interface Problems { errors: string[]; warnings: string[] }
/** 會留在地圖裡的英文。 */
export interface Leftover { file: string; where: string; text: string; reason?: string | null }
export type Checked = Problems & { leftovers: Leftover[] };
export interface Imported { workspace: string; map_name: string; version: string; total: number; warnings: string[] }
export interface Built { written: number; kept_english: { name: string; reason: string }[]; changed_files: number; seconds: number; report: Problems }
export interface Exported { path: string; files: number; not_built: number }
export interface Snapshot { id: string; time: string; note: string; translated: number }
export interface TableChange { id: string; before: string | null; after: string }
export interface TableImport {
  changes: TableChange[];
  skipped: { sheet?: string; row: number; id?: string | null; reason: string }[];
  /** 會套用，但要請人看一下的。 */
  notices?: { id: string; reason: string }[];
  applied: boolean;
}
export interface Inspected { version: string | null; name: string; jars: number; mods: number; missing: number; /** 可以選的遊戲版本，新的在前。 */ versions: string[] }
/** `outdated`：模組改變了，還沒有重新讀取。 */
export interface ModsSource { paths: string[]; version: string; versions: string[]; outdated: boolean }
export interface ImportedMods { workspace: string; map_name: string; version: string; mods: number; missing: number; warnings: string[] }
/** `dropped` 是還沒翻、但已經不必翻的：不在模組裡了，或模組自己附了繁中。 */
export interface Reloaded { added: number; changed: number; removed: number; dropped: number; restored: number; provided: number; new_terms: number; warnings: string[] }
/** `chosen` 是勾選的模組的 `id`；`missing` 是還要翻幾筆，`batches` 是 AI 大約要幾批。 */
export interface Chosen { chosen: string[]; missing: number; new_terms: number; batches: number }
export interface Packed { path: string; mods: number; entries: number; untranslated: number }
/** 一個模組（命名空間）。`same` 是附了繁中、內容卻還是英文的。 */
export interface ModItem {
  id: string; name: string; version: string; jar: string; inside: string[];
  keys: number; own: number; community: number; same: number; missing: number; translated: number; chosen: boolean;
}
export interface JobView { state: "running" | "done" | "failed"; message: string; percent: number; result?: unknown; error?: string; code?: ErrorCode; workspace?: string }

/** 寫入的工具都有這個參數：目前選的不是這張地圖時拒絕，不寫入。畫面用的 `here` 會填，見 `screen.ts`。 */
interface Target { workspace?: string }

/** 工具 → [參數, 回傳]。 */
interface Tools {
  progress: [{}, Progress];
  list_workspaces: [{}, { workspaces: Workspace[] }];
  select_workspace: [{ name: string }, { workspace: string }];
  import_map: [{ path: string; name?: string; resource_pack?: string }, Job<Imported>];
  list_texts: [{ filter?: Filter; kind?: "name" | "text"; query?: string; offset?: number; limit?: number; /** 只有模組：只列這個模組的。 */ mod?: string }, { total: number; revision: number; items: TextItem[] }];
  list_names: [{ offset?: number; limit?: number; query?: string }, { total: number; items: NameItem[] }];
  edit_text: [{ id: string; translation: string; base_version: string; keep_simplified?: boolean } & Target, Edited];
  /** 補上顏色資料，不會改變譯文。 */
  add_styles: [Target, Job<{ styles: number }>];
  /** 退回含有玩家名稱的：自己填過的只會遮回去（`hidden` 筆）；還遮著的不會改變（`names` 筆），使用者同意交給 AI 之後才帶 `allow_names`。 */
  set_status: [{ ids: string[]; action: Action; allow_names?: boolean } & Target, { changed: number; hidden?: number; names?: number }];
  confirm_names: [{ ids?: string[]; all?: boolean } & Target, { confirmed: number; stage: Stage }];
  /** 省略 `batches` 是全部；上次還原沒做完時，是那份紀錄當時選的。 */
  build: [{ batches?: number[] } & Target, Job<Built>];
  check: [{}, Checked];
  /** `replace`：使用者同意取代已有的 zip。 */
  export: [{ path: string; replace?: boolean } & Target, Job<Exported>];
  list_snapshots: [{}, { snapshots: Snapshot[] }];
  restore: [{ id: string } & Target, Job<Built>];
  export_table: [{ path: string } & Target, { rows: number; too_long: unknown[]; names_only?: boolean }];
  /** `keep_simplified` 是確認要保留簡體字寫法的 `id`。 */
  import_table: [{ path: string; apply: boolean; keep_simplified?: string[] } & Target, TableImport];
  job_status: [{ job: string }, JobView];

  // 以下只有模組翻譯才有
  /** 看看選的模組，不建立專案。`version` 是整合包寫的遊戲版本，讀不到時是 `null`。 */
  inspect_mods: [{ paths: string[] }, Job<Inspected>];
  import_mods: [{ paths: string[]; version: string; name?: string; community_pack?: string }, Job<ImportedMods>];
  reload_mods: [{ paths?: string[]; version?: string; community_pack?: string } & Target, Job<Reloaded>];
  mods_source: [{}, ModsSource];
  list_mods: [{ query?: string; offset?: number; limit?: number }, { total: number; items: ModItem[]; include_same: boolean }];
  /** 換成勾選這些；`ids` 是完整的清單。`preview` 只看會有幾筆、大約幾批，不改變任何東西。 */
  choose_mods: [{ ids?: string[]; top?: number; all?: boolean; include_same?: boolean; preview?: boolean } & Target, Chosen];
  skip_terms: [Target, { skipped: number; stage: Stage }];
  build_pack: [{ path: string; replace?: boolean } & Target, Job<Packed>];
}

const WRITES: ReadonlySet<keyof Tools> = new Set(["edit_text", "add_styles", "set_status", "confirm_names", "build", "export", "restore", "export_table", "import_table",
  "reload_mods", "choose_mods", "skip_terms", "build_pack"]);
/** 有 `workspace` 參數，由元件核對是哪一張地圖。 */
export const isWrite = (tool: keyof Tools): boolean => WRITES.has(tool);

/** 背景工作的代號；`result` 只用來記住完成後的型別，實際上沒有這一欄。 */
export interface Job<Result> { job: string; result?: Result }

export type Call = <T extends keyof Tools>(tool: T, args: Tools[T][0]) => Promise<Tools[T][1]>;
/** 地圖與模組各有自己的元件程序，互不影響。 */
export const caller = (kind: Kind): Call => (tool, args) => callComponent(tool, args, kind);

/**
 * 拿掉地圖名稱裡的顏色代碼（例如 `§6`）。和遊戲一樣，`§` 連同後面的一個字都不顯示；拿掉後什麼都不剩時保留原樣。
 * 清單和匯入結果一讀進來就處理，後面的標題、訊息與預設檔名才會一致。
 */
export const plainName = <T extends { map_name: string }>(map: T): T => ({ ...map, map_name: map.map_name.replace(/§.?/gsu, "").trim() || map.map_name });

/** 元件的檢查訊息是寫給 Agent 的，換成畫面上的做法。 */
export const worded = (text: string): string => text.replace("請回傳 SKIP", "請按「不翻譯」");

/** 因為簡體字被退回；人確認用字正確後可以保留（介面規格 3.2）。 */
export const isSimplified = (reason: string): boolean => reason.includes("含有簡體字：");

/** 文字裡有 `<1>…</1>`、`<2/>` 這類標記。 */
export const hasMarks = (text: string): boolean => /(?<!\\)<\d+\/?>/.test(text);

/** 錯誤的說明文字。 */
export const reason = (error: unknown): string =>
  worded(typeof error === "string" ? error : (error as Partial<Error> | null)?.message ?? "發生沒有預期的錯誤，請再試一次。");

/** 元件本身不能用（沒安裝、當掉、啟動失敗），而不是工具拒絕這次操作。 */
export const isDown = (error: unknown): boolean => (error as Partial<ComponentError> | null)?.kind === "component";

/** 固定的錯誤代碼；沒有時是 `undefined`。 */
export const codeOf = (error: unknown): ErrorCode | undefined => (error as Partial<ComponentError> | null)?.code;

const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms));

/** 元件在工作做到一半時停止了。重新啟動後，它不記得先前的工作。 */
export class Interrupted extends Error {}

/** 等背景工作做完，回傳結果；失敗時丟出原因。 */
export async function finish<Result>(call: Call, { job }: Job<Result>, onProgress: (message: string, percent: number) => void): Promise<Result> {
  for (;;) {
    const now = await call("job_status", { job }).catch((error) => { throw new Interrupted(reason(error)); });
    if (now.state === "done") return now.result as Result;
    if (now.state === "failed") throw Object.assign(new Error(now.error ?? "工作沒有完成，請再試一次。"), { code: now.code, workspace: now.workspace });
    onProgress(now.message, now.percent);
    await sleep(500);
  }
}
